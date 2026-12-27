"""On-demand network and input settings. Never read connection secrets or change the system automatically."""
import configparser
import os
from pathlib import Path
import shutil
import stat
import subprocess as sp
import threading


def network_devices(text):
    devices = []
    fields = {"GENERAL.TYPE": "type", "GENERAL.STATE": "state", "GENERAL.CONNECTION": "connection",
              "IP4.ADDRESS": "addresses", "IP6.ADDRESS": "addresses", "IP4.DNS": "dns", "IP6.DNS": "dns",
              "IP4.GATEWAY": "gateway", "IP6.GATEWAY": "gateway"}
    for line in text.splitlines():
        key, _, value = line.partition(":")
        key = key.partition("[")[0]
        value = value.strip()
        if key == "GENERAL.DEVICE":
            devices.append({"name": value})
        elif devices and key in fields and value not in ("", "--"):
            name = fields[key]
            previous = devices[-1].get(name)
            devices[-1][name] = f"{previous}, {value}" if previous else value
    return [d for d in devices if d["name"] != "lo" and d.get("type") != "loopback"]


def network_snapshot():
    fields = ("GENERAL.DEVICE,GENERAL.TYPE,GENERAL.STATE,GENERAL.CONNECTION,"
              "IP4.ADDRESS,IP4.GATEWAY,IP4.DNS,IP6.ADDRESS,IP6.GATEWAY,IP6.DNS")
    result = sp.run(["nmcli", "-c", "no", "-t", "-e", "no", "-m", "multiline",
                     "-f", fields, "device", "show"], capture_output=True, text=True, errors="replace",
                    env=dict(os.environ, LC_ALL="C"), timeout=4, check=True)
    return network_devices(result.stdout)


def profile_info(folder):
    def read(name):
        profile = configparser.ConfigParser(interpolation=None, strict=False)
        try:
            fd = os.open(folder / name, os.O_RDONLY | os.O_NONBLOCK | os.O_NOCTTY)
            with os.fdopen(fd, "rb") as file:
                if stat.S_ISREG(os.fstat(fd).st_mode):
                    profile.read_string(file.read(65536).decode())
        except (OSError, configparser.Error, UnicodeError):
            pass
        return profile
    profile = read("profile")
    config = read("config")
    group = profile.get("GroupOrder", "0", fallback="Default")
    method = next((profile.get(key, "DefaultIM", fallback="") for key in profile.sections()
                   if key.startswith("Groups/") and key.count("/") == 1
                   and profile.get(key, "Name", fallback="") == group), "")
    trigger = config.get("Hotkey/TriggerKeys", "0", fallback="Control+space")
    return ({"cangjie3": "Cangjie 3", "cangjie": "Cangjie", "pinyin": "Pinyin"}.get(method, method)
            or "Fcitx5 default", trigger.replace("Control+", "Ctrl+").replace("space", "Space"))


def action(area, row, status, preview, title, description, label, command):
    from gi.repository import Gtk
    button = Gtk.Button(label=label, sensitive=not preview and bool(shutil.which(command[0])))
    if not button.get_sensitive():
        description += " Unavailable in preview." if preview else " Missing " + command[0] + "."
    row(area, title, description, button)

    def launch(_):
        try:
            sp.Popen(command, close_fds=True)
        except OSError as error:
            status.set_text(str(error))
    button.connect("clicked", launch)


def network_page(area, row, status, preview):
    from gi.repository import Gtk, GLib
    refresh = Gtk.Button(label="Refresh", sensitive=not preview)
    refresh.set_name("network-refresh")
    row(area, "Network devices", "Addresses, gateway and DNS from NetworkManager.", refresh)
    cards = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
    area.append(cards)
    for title, desc, label, command in (
            ("Wired network", "Edit Ethernet, IP, DNS and proxy settings.", "Network", ["picklede-tools", "settings", "network"]),
            ("Wi-Fi", "Choose an access point or manage saved networks.", "Wi-Fi", ["picklede-tools", "settings", "wifi"]),
            ("Connections and VPN", "Edit saved connections or add a VPN profile.", "Edit connections", ["nm-connection-editor"])):
        action(area, row, status, preview, title, desc, label, command)

    def show(devices, message):
        while cards.get_first_child():
            cards.remove(cards.get_first_child())
        if not devices:
            cards.append(Gtk.Label(label=message, xalign=0, wrap=True))
        for device in devices:
            box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=5)
            box.add_css_class("pref-row")
            line = Gtk.Box(spacing=8)
            kind = {"ethernet": "Ethernet", "wifi": "Wi-Fi"}.get(device.get("type"))
            title = f"{kind}   ·   {device['name']}" if kind else device["name"]
            heading = Gtk.Label(label=title, xalign=0, wrap=True, hexpand=True)
            heading.add_css_class("heading")
            line.append(heading)
            value = device.get("state", "Unknown")
            code, _, detail = value.partition(" (")
            if code.isdigit() and detail.endswith(")"):
                value = detail[:-1].capitalize()
            line.append(Gtk.Label(label=value, xalign=1, wrap=True))
            box.append(line)
            for key, title in (("connection", "Profile"), ("addresses", "IP"), ("gateway", "Gateway"), ("dns", "DNS")):
                if key in device:
                    text = Gtk.Label(label=title + "    " + device[key], xalign=0, wrap=True, selectable=True, max_width_chars=64)
                    box.append(text)
            cards.append(box)
        refresh.set_sensitive(not preview)
        return False

    def query():
        try:
            devices = network_snapshot()
            message = "No network devices found."
        except (OSError, sp.SubprocessError):
            devices = []
            message = "NetworkManager is unavailable. Check the service and nmcli."
        GLib.idle_add(show, devices, message)

    def update(*_):
        if preview:
            show([], "Preview only. Network settings stay unchanged.")
        elif refresh.get_sensitive():
            refresh.set_sensitive(False)
            threading.Thread(target=query, daemon=True).start()
    refresh.connect("clicked", update)
    return update


def input_page(area, row, status, preview, opts, state):
    from gi.repository import Gtk
    folder = Path(os.environ.get("XDG_CONFIG_HOME", Path.home() / ".config")) / "fcitx5"
    method, shortcut = profile_info(folder)
    modes = ("auto", "fcitx5", "off")
    mode = Gtk.DropDown.new_from_strings(["Automatic", "Fcitx5", "Off"])
    mode.set_name("input-method-mode")
    mode.set_selected(modes.index(opts.get("input_method", "auto")))
    managed = state.get("managed_input_method", False)
    mode.set_sensitive(managed)
    detail = ("Automatic follows your existing Fcitx5 profile. Off stops the PickleDE input service."
              if managed else "Your custom session profile manages this setting.")
    if not shutil.which("fcitx5"):
        detail += " Install fcitx5 to use Chinese input."
    row(area, "Input service", detail, mode)
    action(area, row, status, preview, "Chinese input", f"{method}   ·   {shortcut}   ·   Your Fcitx5 profile",
           "Configure", ["fcitx5-configtool"])
    action(area, row, status, preview, "Keyboard layouts", "Manage input sources, layout and key repeat.",
           "Keyboard", ["picklede-tools", "settings", "keyboard"])
    entry = Gtk.Entry(placeholder_text="Test typing here. PickleDE does not save this text.")
    entry.set_name("input-method-test")
    area.append(entry)

    def collect(new):
        if managed:
            value = modes[mode.get_selected()]
            if value == "auto":
                new.pop("input_method", None)
            elif value == "fcitx5" and not shutil.which("fcitx5"):
                raise ValueError("Install fcitx5 before selecting Fcitx5.")
            else:
                new["input_method"] = value
    return collect
