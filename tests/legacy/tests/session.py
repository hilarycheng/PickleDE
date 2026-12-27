"""Headless session tests. The Rust harness supplies an empty home and a private bus."""
import faulthandler
import json
import os
import runpy
import select
import shlex
import shutil
import signal
import socket
import struct
from pathlib import Path
import subprocess as sp
import time
import tomllib
import types
import unittest
import warnings
from unittest.mock import Mock, patch

if os.environ.get("GSETTINGS_BACKEND") != "memory" or os.getenv("HOME") != os.environ["DESTDIR"]:
    raise RuntimeError("Run through the isolated Rust harness")

# Preserve the blocked call site when either private harness reaches its deadline.
faulthandler.register(signal.SIGTERM, all_threads=True, chain=True)

STAGE = Path(os.environ["DESTDIR"])
ROOT = STAGE / "opt/PickleDE"
SHARE = ROOT / "share/picklede"
PACKAGE = os.getenv("PICKLEDE_TEST_PACKAGE")
if PACKAGE:
    # Extract below the private runtime so archive permissions cannot change its mode.
    payload = Path.home() / "payload"
    sp.run(["dpkg-deb", "--extract", PACKAGE, payload], check=True, timeout=10)
    external = {str(p.relative_to(payload)) for p in payload.rglob("*")
                if (p.is_file() or p.is_symlink()) and not p.is_relative_to(payload / "opt/PickleDE")}
    if external != {"usr/share/wayland-sessions/PickleDE.desktop",
                    "usr/share/xdg-desktop-portal/picklede-portals.conf"}:
        raise RuntimeError(f"Unexpected package layout: {external}")
    for link in payload.rglob("*"):
        if link.is_symlink() and not link.resolve(strict=True).is_relative_to(payload / "opt/PickleDE"):
            raise RuntimeError(f"Package link escapes the application directory: {link}")
    for tree in ("usr", "opt"):
        (payload / tree).rename(STAGE / tree)
else:
    sp.run(["sh", "scripts/install-session"], check=True, timeout=8)


def load(name):
    path = ROOT / "bin" / name
    module = types.ModuleType(name)
    module.__file__ = str(path)
    exec(compile(path.read_text(), str(path), "exec"), module.__dict__)
    return module


settings = load("picklede-settings")
settings.DBusGMainLoop(set_as_default=True)
tools = load("picklede-tools")
preferences = load("picklede-preferences")

SELECTION_TIMEOUT = 4
APPLY_MONITORS = "uua(iiduba(ssa{sv}))a{sv}"
# A killed Python driver cannot run addCleanup. Tie its long-lived children to its lifetime.
WITH_DRIVER = ("/usr/bin/setpriv", "--pdeathsig", "TERM", "--")


def stream_timeout(deadline, limit=4):
    if deadline is None:
        return limit
    remaining = deadline - time.monotonic()
    if remaining <= 0:
        raise AssertionError("Private session deadline expired before the next probe")
    return min(remaining, limit)


def has_owner(bus, name, deadline=None):
    # dbus-python's name_has_owner() uses the default bus timeout for every probe.
    return bus.call_blocking("org.freedesktop.DBus", "/org/freedesktop/DBus",
                             "org.freedesktop.DBus", "NameHasOwner", "s", (name,),
                             timeout=stream_timeout(deadline, 2))


def return_inhibitor(login, fd):
    descriptors = Mock()
    descriptors.get_length.return_value = 1
    descriptors.get.return_value = fd
    login.call_with_unix_fd_list_sync.return_value = settings.GLib.Variant("(h)", (0,)), descriptors


def await_ready(condition, message=None, timeout=4):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        ready = condition(deadline)
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            break
        if ready:
            return
        time.sleep(min(0.04, remaining))
    reason = message or f"Private stream did not converge at {condition.__name__}"
    raise AssertionError(f"{reason} (session.py line {condition.__code__.co_firstlineno})")


def pipewire_objects(data):
    # A disconnect during pw-dump can put a removal batch before or after the graph.
    text = data.decode().strip()
    decoder = json.JSONDecoder()
    objects = {}
    while text:
        batch, end = decoder.raw_decode(text)
        if not isinstance(batch, list):
            raise ValueError("Expected a PipeWire array")
        for entry in batch:
            if "type" not in entry and entry["info"] is None:
                objects.pop(entry["id"], None)
            else:
                objects[entry["id"]] = entry
        text = text[end:].lstrip()
    if not any(entry["type"] == "PipeWire:Interface:Core" for entry in objects.values()):
        raise ValueError("Missing PipeWire graph")
    return objects.values()


def output_strips(png):
    """Read both output samples from one compositor frame without opening a display."""
    import gi
    try:
        gi.require_version("GdkPixbuf", "2.0")
        from gi.repository import GdkPixbuf
    except (ImportError, ValueError):
        raise unittest.SkipTest("GdkPixbuf unavailable for two-output checks")
    loader = GdkPixbuf.PixbufLoader.new_with_type("png")
    loader.write(png)
    loader.close()
    frame = loader.get_pixbuf()
    if (frame.get_width(), frame.get_height(), frame.get_n_channels()) != (2560, 1, 3):
        raise AssertionError("Expected one RGB scanline across two virtual outputs")
    data = frame.get_pixels()
    return [data[:1280*3], data[1280*3:]]


def session_menu_visible(strips):
    # Match a solid section of a packaged Fuzzel row. An output repaint alone is insufficient.
    colors = preferences.THEMES["Cinder"]
    return any(bytes.fromhex(colors[i]) * 16 in row for row in strips for i in (0, 3))


def drive_selection(token, started, changed_outputs, reply, send):
    """Wait for both overlays and the portal reply within one selection deadline."""
    context = settings.GLib.MainContext.default()
    deadline = started + SELECTION_TIMEOUT
    changed = None

    def check(stage):
        context.iteration(False)
        result = reply()
        now = time.monotonic()
        details = f"{token} SelectSources {stage} after {now - started:.3f}s, outputs={changed}"
        if isinstance(result, Exception):
            raise AssertionError(f"{details}: {result}") from result
        if result is not None and stage == "before input":
            raise AssertionError(f"{details}: early response code {int(result)}")
        if now >= deadline:
            raise AssertionError(f"{details}: deadline expired")
        return result is not None

    for visible, stage in ((True, "before input"), (False, "after input")):
        while True:
            check(stage)
            try:
                changed = changed_outputs(deadline)
            except sp.TimeoutExpired as error:
                raise AssertionError(f"{token} SelectSources {stage}: screenshot timed out") from error
            if changed == [visible, visible]:
                break
            time.sleep(0.025)
        if visible:
            check(stage)
            send()
    while not check("waiting for reply"):
        time.sleep(0.025)


class TrayItem(settings.dbus.service.Object):
    def __init__(self, bus):
        super().__init__(bus, "/StatusNotifierItem")
        dbus = settings.dbus
        self.properties = {
            "Category": "ApplicationStatus", "Id": "picklede-test", "Title": "Test icon",
            "Status": "Active", "IconName": "",
            "IconPixmap": dbus.Array([(16, 16, dbus.ByteArray(b"\xff\xff\0\0" * 256))], signature="(iiay)"),
        }

    @settings.dbus.service.method(settings.PROPERTIES, in_signature="s", out_signature="a{sv}")
    def GetAll(self, interface):
        return self.properties if interface == "org.kde.StatusNotifierItem" else {}

    @settings.dbus.service.method(settings.PROPERTIES, in_signature="ss", out_signature="v")
    def Get(self, interface, name):
        return self.GetAll(interface)[name]


class Session(unittest.TestCase):
    def test_network_settings_read_device_fields_without_connection_secrets(self):
        views = runpy.run_path(str(SHARE / "connections.py"))
        sample = """GENERAL.DEVICE:eno1
GENERAL.TYPE:ethernet
GENERAL.STATE:100 (connected)
GENERAL.CONNECTION:Wired: office
IP4.ADDRESS[1]:192.0.2.4/24
IP4.GATEWAY:192.0.2.1
IP4.DNS[1]:192.0.2.1
IP4.DNS[2]:192.0.2.2
IP6.ADDRESS[1]:2001:db8::1/64
IP6.DNS[1]:2001:db8::4
GENERAL.DEVICE:lo
GENERAL.TYPE:loopback
GENERAL.DEVICE:wlan0
GENERAL.TYPE:wifi
GENERAL.STATE:30 (disconnected)
GENERAL.CONNECTION:--
IP4.GATEWAY:--
"""
        with patch.object(sp, "run", return_value=Mock(stdout=sample)) as run:
            devices = views["network_snapshot"]()
        args = run.call_args.args[0]
        self.assertEqual(args[0], "nmcli")
        self.assertEqual(args[-2:], ["device", "show"])
        self.assertNotIn("--show-secrets", args)
        self.assertEqual(run.call_args.kwargs["env"]["LC_ALL"], "C")
        self.assertLessEqual(run.call_args.kwargs["timeout"], 4)
        self.assertEqual(devices, [
            {"name": "eno1", "type": "ethernet", "state": "100 (connected)", "connection": "Wired: office",
             "addresses": "192.0.2.4/24, 2001:db8::1/64", "gateway": "192.0.2.1",
             "dns": "192.0.2.1, 192.0.2.2, 2001:db8::4"},
            {"name": "wlan0", "type": "wifi", "state": "30 (disconnected)"},
        ])
        self.assertEqual(views["network_devices"](""), [])

    def test_fcitx_profile_and_login_follow_user_choice_without_writing_it(self):
        views = runpy.run_path(str(SHARE / "connections.py"))
        root = Path.home() / "ime-test"
        directory = root / "fcitx5"
        directory.mkdir(parents=True)
        self.assertEqual(views["profile_info"](directory), ("Fcitx5 default", "Ctrl+Space"))
        bindir = root / "bin"
        bindir.mkdir()
        for name, code in {
                "picklede": 'printf "%s-%s" "$PICKLEDE_FCITX5" "$PICKLEDE_FCITX5_EXTERNAL"',
                "fcitx5": "exit 99", "dbus-send": 'echo "boolean $OWNER"'
        }.items():
            script = bindir / name
            script.write_text("#!/bin/sh\n" + code + "\n")
            script.chmod(0o700)
        (bindir / "tr").symlink_to("/usr/bin/tr")
        env = dict(HOME=str(root), XDG_CONFIG_HOME=str(root), XDG_RUNTIME_DIR=str(root),
                   PATH=str(bindir), SWAYSOCK=str(root / "absent"), DBUS_SESSION_BUS_ADDRESS="unix:path=/test")

        def login(**changes):
            return sp.check_output([ROOT / "bin/picklede-session", "--desktop"],
                                   env=env | changes, text=True, timeout=3)
        self.assertEqual(login(), "-")
        self.assertEqual(login(XMODIFIERS="@im=fcitx"), "1-")
        profile = "[Groups/0]\nName=Work\nDefaultIM=cangjie3\n[GroupOrder]\n0=Work\n"
        (directory / "profile").write_text(profile)
        (directory / "config").write_text("[Hotkey/TriggerKeys]\n0=Control+space\n")
        self.assertEqual(views["profile_info"](directory), ("Cangjie 3", "Ctrl+Space"))
        self.assertEqual(login(), "1-")
        self.assertEqual(login(OWNER="true"), "1-1")
        self.assertEqual(login(PICKLEDE_PREVIEW_DIR=str(root)), "-")
        self.assertEqual((directory / "profile").read_text(), profile)
        (directory / "profile").write_bytes(b"\xff")
        self.assertEqual(views["profile_info"](directory), ("Fcitx5 default", "Ctrl+Space"))
        for invalid in (False, "exec command", ["auto"]):
            with self.assertRaises(ValueError):
                preferences.validate_keyboard_shortcuts({"input_method": invalid})

    def test_terminal_uses_local_ptyra_then_path_then_alacritty(self):
        root = Path.home() / "term-test"
        local = root / ".local/bin/ptyra"
        bindir = root / "bin"
        local.parent.mkdir(parents=True)
        bindir.mkdir()
        for path, label in [(local, "local"), (bindir / "ptyra", "path"), (bindir / "alacritty", "fallback")]:
            path.write_text('#!/bin/sh\nprintf "%s" "' + label + ' $*"\n')
            path.chmod(0o700)
        def launch(*args):
            return sp.check_output([ROOT / "bin/picklede-terminal", *args], env=dict(HOME=str(root), PATH=str(bindir)),
                                   timeout=2, text=True)
        self.assertEqual(launch(), "local ")
        self.assertEqual(launch("-e", "program"), "fallback -e program")
        local.chmod(0o600)
        self.assertEqual(launch(), "path ")
        (bindir / "ptyra").unlink()
        self.assertEqual(launch(), "fallback ")

    def test_first_login_marker_and_manual_welcome(self):
        root = Path.home() / "first-login"
        root.mkdir(mode=0o700)
        marker = root / "picklede/welcome-v1"
        stub = root / "bin/picklede"
        stub.parent.mkdir()
        stub.write_text('#!/bin/sh\nprintf "%s %s\\n" "$PICKLEDE_FIRST_LOGIN" "$PICKLEDE_AUTOSTART"\n')
        stub.chmod(0o700)
        env = dict(os.environ, XDG_RUNTIME_DIR=str(root), XDG_CONFIG_HOME=str(root), PATH=str(stub.parent),
                   SWAYSOCK=str(root / "absent"), WAYLAND_DISPLAY="picklede-0", PICKLEDE_SESSION="1")
        env.pop("PICKLEDE_PREVIEW_DIR", None)
        entry = [ROOT / "bin/picklede-session", "--desktop"]

        def login(**overrides):
            return sp.check_output(entry, env=env | overrides, timeout=3, text=True)

        self.assertEqual(login(), "1 1\n")
        self.assertEqual(login(PICKLEDE_PREVIEW_DIR=str(root), PICKLEDE_FIRST_LOGIN="1"), " 1\n")
        self.assertTrue((SHARE / "guide.py").is_file())
        guide = Mock(side_effect=lambda ctl, colors, finish, motion: finish() or 0)
        with patch.dict(os.environ, env, clear=True), \
                patch.object(preferences, "ROOT", marker.parent), \
                patch.object(preferences, "OPTIONS", marker.parent / "desktop.json"), \
                patch.object(preferences, "guide_views", return_value={"welcome": guide}), \
                patch.object(preferences, "ctl", return_value='{"windows":[]}') as ctl:
            with patch.dict(os.environ, PICKLEDE_PREVIEW_DIR=str(root)):
                self.assertEqual(preferences.open_welcome(automatic=True), 0)
                ctl.assert_not_called()
                self.assertEqual(preferences.open_welcome(), 0)
                self.assertFalse(marker.exists())
            ctl.return_value = '{"windows":[{"id":9,"app_id":"org.picklede.Welcome"}]}'
            self.assertEqual(preferences.open_welcome(), 0)
            ctl.assert_called_with("focus", "window", "9")
            ctl.return_value = '{"windows":[],"locked":true}'
            self.assertEqual(preferences.open_welcome(automatic=True), 0)
            self.assertFalse(marker.exists())
            ctl.return_value = '{"windows":[]}'
            self.assertEqual(preferences.open_welcome(automatic=True), 0)
            self.assertEqual(marker.read_bytes(), b"completed\n")
            self.assertEqual(marker.stat().st_mode & 0o777, 0o600)
            self.assertEqual(preferences.open_welcome(automatic=True), 0)
            self.assertEqual(guide.call_count, 2)
            self.assertEqual(preferences.open_welcome(), 0)
            self.assertEqual(guide.call_count, 3)
            self.assertFalse(preferences.OPTIONS.exists())
        self.assertEqual(login(PICKLEDE_FIRST_LOGIN="1"), " 1\n")

    def test_keyboard_shortcut_validation_and_live_reload(self):
        runtime = Path.home() / "keyboard-test"
        runtime.mkdir(mode=0o700)
        directory = runtime / "picklede"
        directory.mkdir()
        config = directory / "config.toml"
        profile = '[bindings]\n"Super+d"="launcher"\n"Ctrl+z"="exec private-program --private-argument"\n'
        config.write_text(profile)
        options = directory / "desktop.json"
        changes = {"Super+d": "Super+Ctrl+r"}
        for invalid in (None, [], {"Super+d": 1}, {"Super+d": "exec private-program"},
                        {"Super+d": "Ctrl+Ctrl+r"}, changes | {"Super+w": "Super+Ctrl+r"}):
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                preferences.validate_keyboard_shortcuts({"keyboard_shortcuts": invalid})
        env = dict(os.environ, XDG_RUNTIME_DIR=str(runtime), XDG_CONFIG_HOME=str(runtime),
                   PICKLEDE_PREVIEW_DIR=str(runtime), PICKLEDE_OUTPUT_SIZE="800x600")
        binary = ROOT / "bin/picklede"
        options.write_text(json.dumps({"keyboard_shortcuts": changes}))
        server = sp.Popen([*WITH_DRIVER, binary, "--serve", "--config", config], env=env, stdout=sp.DEVNULL)
        self.addCleanup(server.wait, timeout=3)
        self.addCleanup(server.terminate)
        await_ready(lambda _: (runtime / "picklede-0.ctl").is_socket(), "Missing shortcut server")
        env["WAYLAND_DISPLAY"] = "picklede-0"

        def report():
            result = sp.check_output([binary, "--ctl", "shortcuts"], env=env, timeout=3, text=True)
            self.assertNotIn("private-", result)
            return json.loads(result)

        def launcher():
            return next(item["current"] for item in report()["actions"] if item["key"] == "Super+d")

        self.assertEqual(launcher(), changes["Super+d"])
        self.assertIn("Ctrl+z", report()["reserved"])
        for occupied in ("Ctrl+z", "Super+1", "Super+w", "a", "Shift+b"):
            options.write_text(json.dumps({"keyboard_shortcuts": {"Super+d": occupied}}))
            failed = sp.run([binary, "--ctl", "reload"], env=env, timeout=3, capture_output=True)
            self.assertNotEqual(failed.returncode, 0)
            self.assertEqual(launcher(), changes["Super+d"])
        options.write_text("{}")
        sp.check_output([binary, "--ctl", "reload"], env=env, timeout=3)
        self.assertEqual(launcher(), "Super+d")
        self.assertEqual(config.read_text(), profile)

    def test_preferences_reject_concurrent_edits_and_recover_failed_first_save(self):
        root = Path.home() / "simultaneous-edits"
        path = root / "desktop.json"
        with patch.object(preferences, "ROOT", root), patch.object(preferences, "OPTIONS", path):
            with patch.object(preferences, "ctl", side_effect=sp.TimeoutExpired("reload", 4)):
                with self.assertRaisesRegex(ValueError, "could not be applied"):
                    preferences.apply_options({}, {"default_layout": "vertical"})
            self.assertFalse(path.exists())
            def overlapping(*_):
                with self.assertRaisesRegex(ValueError, "in progress"):
                    preferences.apply_options({"theme": "Forest"}, {"theme": "Glacier"})
            with patch.object(preferences, "ctl", side_effect=overlapping):
                preferences.apply_options({}, {"theme": "Forest"})
            with self.assertRaisesRegex(ValueError, "changed elsewhere"):
                preferences.apply_options({}, {"default_layout": "stacked"})
            self.assertEqual(preferences.read_options(), {"theme": "Forest"})

    def test_panel_switches_preserve_launcher_and_session_controls(self):
        root = Path.home() / "panel-test"
        root.mkdir()
        with patch.object(preferences, "ROOT", root), patch.object(preferences, "OPTIONS", root / "desktop.json"):
            hidden = list(preferences.MODULES)
            profile = preferences.panel_profile()
            preferences.write_options({"hidden_modules": hidden})
            path, = (root / "generated").glob("waybar-*.json")
            result = json.loads(path.read_text())
            self.assertEqual(result["modules-left"], profile["modules-left"])
            self.assertEqual(result["modules-center"], [])
            self.assertEqual(result["modules-right"], ["cpu", "memory", "custom/settings", "custom/power"])
            self.assertEqual(result["custom/settings"]["on-click"],
                             "picklede-preferences")
            self.assertEqual(preferences.panel_profile(), profile)
            with self.assertRaises(ValueError):
                preferences.write_options({"hidden_modules": ["custom/power"]})
            self.assertEqual(preferences.read_options(), {"hidden_modules": hidden})

    def test_waybar_tooltip_delay_uses_presets_and_preserves_the_existing_profile(self):
        self.assertEqual(preferences.PANEL_DEFAULTS["tooltip_delay"], 200)
        profile = preferences.panel_profile()
        root = Path.home() / "tooltip-delay"
        root.mkdir()
        with patch.object(preferences, "ROOT", root), patch.object(preferences, "OPTIONS", root / "desktop.json"):
            for delay in (100, 200, 400, 700, 0):
                preferences.write_options({"panel": {"tooltip_delay": delay}})
                saved = preferences.read_options()
                if delay == 200:
                    self.assertNotIn("panel", saved)
                else:
                    self.assertEqual(saved["panel"], {"tooltip_delay": delay})
                self.assertEqual(preferences.panel_profile(), profile)
            for invalid in (True, "off", 400.0, -1, 201, 900, None):
                with self.assertRaises(ValueError):
                    preferences.write_options({"panel": {"tooltip_delay": invalid}})
            self.assertEqual(preferences.read_options()["panel"]["tooltip_delay"], 0)

    def test_waybar_styles_preserve_dragged_positions_palette_and_commands(self):
        profile = json.loads((SHARE / "waybar.json").read_text())
        self.assertEqual(profile["name"], "picklede-studio")
        self.assertEqual(preferences.PANEL_DEFAULTS["style"], "studio")
        root = Path.home() / "style-test"
        positions = {"modules-left": ["custom/start", "memory"], "modules-center": ["clock"],
                     "modules-right": ["cpu", "custom/power"]}
        with patch.object(preferences, "ROOT", root), patch.object(preferences, "OPTIONS", root / "desktop.json"):
            for invalid in [False, [], None, "other", "Studio"]:
                with self.assertRaises(ValueError):
                    preferences.write_options({"panel": {"style": invalid}})
            for style in ("classic", "compact", "studio"):
                for theme in ("Paper", "Harbour"):
                    preferences.write_options({"panel": {"style": style, "volume_step": 2,
                                                        "theme": theme, "positions": positions}})
                    current = preferences.read_options()
                    folder = root / "generated" / f"appearance-{current['appearance_slot']}"
                    panel = json.loads((folder / "waybar.json").read_text())
                    css = (folder / "panel.css").read_text()
                    self.assertEqual(panel["name"], "picklede-" + style)
                    self.assertIn("#" + preferences.THEMES[theme][2], css)
                    self.assertEqual(panel["modules-left"][:2], positions["modules-left"])
                    self.assertEqual(panel["modules-right"][:2], positions["modules-right"])
                    self.assertEqual(panel["modules-center"], ["clock"])
                    self.assertEqual(panel["pulseaudio"]["scroll-step"], 2)
                    for key in ("custom/start", "custom/power", "custom/settings", "network", "pulseaudio"):
                        for method in ("on-click", "on-click-right", "tooltip-format"):
                            self.assertEqual(panel[key].get(method), profile[key].get(method))
                    self.assertEqual("alpha" in panel["clock"]["format"], style != "classic")
            self.assertEqual(profile, preferences.panel_profile())

    def test_waybar_adopts_studio_once_for_an_older_generated_profile(self):
        root = Path.home() / "old-panel-style"
        binaries = root / ".local/bin"
        binaries.mkdir(parents=True)
        for program in ("waybar-sysmon", "picklede-task-manager"):
            (binaries / program).symlink_to("/usr/bin/false")
        panel = {"height": 32, "monitors": list(preferences.MONITORS), "theme": "Paper",
                 "positions": {"modules-left": ["custom/start", "custom/memory_info"]}}
        with patch.object(preferences, "ROOT", root), patch.object(preferences, "OPTIONS", root / "desktop.json"), \
                patch.dict(os.environ, HOME=str(root), PATH=str(binaries)):
            def apply():
                preferences.write_options({"panel": panel})
                slot = preferences.read_options()["appearance_slot"]
                path = root / f"generated/appearance-{slot}/waybar.json"
                return path, json.loads(path.read_text())

            path, bar = apply()
            self.assertEqual(bar.pop("name"), "picklede-studio")
            self.assertFalse(bar["fixed-center"])
            self.assertEqual(bar["modules-center"], ["clock"])
            self.assertEqual(bar["custom/cpu_stats"]["on-click"], "picklede-tools tasks")
            self.assertEqual(bar["custom/memory_info"]["on-click"], "picklede-tools tasks")
            path.write_text(json.dumps(bar))
            updated, current = apply()
            self.assertNotEqual(updated, path)
            self.assertEqual(current, bar | {"name": "picklede-studio"})
            self.assertEqual(apply(), (updated, current))
            self.assertEqual(preferences.read_options()["panel"], panel)

    def test_sway_layout_is_optional_and_validates_network_and_notifications(self):
        profile = preferences.panel_profile()
        preset = json.loads((ROOT / "config/waybar-sway.json").read_text())
        self.assertEqual(profile["name"], "picklede-studio")
        self.assertIn("cpu", profile["modules-right"])
        self.assertIn("memory", profile["modules-right"])
        self.assertNotIn("custom/codex", profile)
        self.assertTrue(preferences.PANEL_DEFAULTS["charts"])
        root = Path.home() / "sway-layout"
        root.mkdir()
        (root / "waybar.json").write_text(json.dumps(profile))
        with patch.object(preferences, "ROOT", root), patch.object(preferences, "OPTIONS", root / "desktop.json"), \
                patch.dict(os.environ, PICKLEDE_PREVIEW_DIR=str(root)):
            preferences.write_options({"panel":preset, "hidden_modules":["bluetooth"]})
            path = root / "generated" / f"appearance-{preferences.read_options()['appearance_slot']}" / "waybar.json"
            loaded = json.loads(path.read_text())
            for section in preferences.SECTIONS:
                self.assertEqual(loaded[section], preset["positions"][section])
            self.assertIn("Codex", loaded["custom/codex"]["format"])
            self.assertNotIn("exec", loaded["custom/codex"])
            self.assertEqual(loaded["clock"]["interval"], 1)
            self.assertNotIn("border-bottom", (path.parent / "panel.css").read_text())
            preferences.write_options({"panel":{"interface":"wlan0","clock_format":"short"}})
            path = root / "generated" / f"appearance-{preferences.read_options()['appearance_slot']}" / "waybar.json"
            wifi = json.loads(path.read_text())
            self.assertEqual(wifi["network"]["interface"], "wlan0")
            self.assertEqual(wifi["clock"]["interval"], 60)
            for invalid in ({"panel":{"interface":"; invalid"}}, {"notifications":{"timeout":True}},
                            {"notifications":{"position":"left; exit"}}, {"software_renderer": "yes"}):
                with self.assertRaises(ValueError):
                    preferences.write_options(invalid)
        self.assertEqual(preferences.panel_profile(), profile)

    def test_waybar_action_icons_remove_desktop_name_and_keep_actions(self):
        profile = json.loads((SHARE / "waybar.json").read_text())
        defaults = preferences.PANEL_DEFAULTS
        self.assertEqual(defaults["icons"], "actions")
        controls = ("custom/start", "custom/settings", "custom/power")
        self.assertEqual(dict(preferences.panel_labels(defaults)), {k: profile[k]["format"] for k in controls})
        self.assertNotIn("PickleDE", profile["custom/start"]["format"])
        self.assertIn("▦", profile["custom/start"]["format"])
        for key, label, icon in (("custom/settings", "Settings", "⚙"), ("custom/power", "Session", "⏻")):
            self.assertIn(icon, profile[key]["format"])
            self.assertNotIn(label, profile[key]["format"])
            self.assertIn(label, profile[key]["tooltip-format"])
        root = Path.home() / "action-icons"
        root.mkdir()
        with patch.object(preferences, "ROOT", root), patch.object(preferences, "OPTIONS", root / "desktop.json"):
            for style in ("text", "icons", "both", "actions"):
                preferences.write_options({"panel": {"icons": style, "font_size": 16}})
                slot = preferences.read_options()["appearance_slot"]
                active = root / "generated" / f"appearance-{slot}"
                tuned = json.loads((active / "waybar.json").read_text())
                for key, text, glyph in zip(controls, ("Apps", "Settings", "Session"), "▦⚙⏻", strict=True):
                    markup = tuned[key]["format"]
                    shown = style in ("text", "both")
                    self.assertEqual(text in markup, shown)
                    self.assertEqual(glyph in markup, not shown or style == "both")
                    for prop in ("on-click", "on-click-right", "tooltip-format"):
                        self.assertEqual(profile[key].get(prop), tuned[key].get(prop))

    def test_locker_receives_only_the_solid_palette_background(self):
        runtime = Path.home() / "lock-palette"
        profile = runtime / "picklede"
        profile.mkdir(parents=True)
        (profile / "config.toml").write_text("")
        palette = ["050a11", "f6f1e9", "e6b786", "39322e"]
        (profile / "desktop.json").write_text(json.dumps({
            "theme": "Dusk", "custom_themes": {"Dusk": palette}, "wallpaper": "nightfall"}))
        stub = runtime / "swaylock"
        stub.write_text('#!/bin/sh\nprintf "%s\\n" "$@" > "$XDG_RUNTIME_DIR/args"\n')
        stub.chmod(0o700)
        binary = ROOT / "bin/picklede"
        env = dict(os.environ, XDG_CONFIG_HOME=str(runtime), XDG_RUNTIME_DIR=str(runtime),
                   PICKLEDE_PREVIEW_DIR=str(runtime), WAYLAND_DISPLAY="picklede-0", PATH=str(runtime))
        server = sp.Popen([*WITH_DRIVER, binary, "--serve"], env=env, stdout=sp.DEVNULL)
        try:
            await_ready(lambda _: (runtime / "picklede-0.ctl").is_socket(), "Missing lock test display")
            sp.run([binary, "--ctl", "lock-session"], env=env, check=True, timeout=3)
            await_ready(lambda _: (runtime / "args").exists() and (runtime / "args").stat().st_size >= 10,
                        "Missing lock color")
            self.assertEqual((runtime / "args").read_text().splitlines(), ["-c", "050a11"])
        finally:
            server.terminate()
            server.wait(timeout=3)

    def test_gtk_edits_wait_for_reload_and_respect_other_gnome_edits(self):
        root = Path.home() / "gtk-session"
        with patch.object(preferences, "ROOT", root), patch.object(preferences, "OPTIONS", root / "desktop.json"), \
                patch.dict(os.environ, PICKLEDE_SESSION="1"), patch.object(preferences, "ctl") as ctl:
            self.assertEqual(os.environ["GSETTINGS_BACKEND"], "memory")
            interface = preferences.interface_settings()
            original = interface.get_string("color-scheme")
            old_size = interface.get_int("cursor-size")
            self.addCleanup(interface.reset, "color-scheme")
            self.addCleanup(interface.reset, "cursor-size")
            preferences.apply_options({}, {"theme": "Midnight"})
            self.assertEqual(interface.get_string("color-scheme"), original)
            first = preferences.read_options()
            updated = dict(first, gtk_follow=True)
            changes = {"cursor-size": (old_size, 40)}
            ctl.side_effect = sp.TimeoutExpired("reload", 4)
            with self.assertRaisesRegex(ValueError, "could not be applied"):
                preferences.apply_options(first, updated, changes)
            self.assertEqual(interface.get_string("color-scheme"), original)
            self.assertEqual(interface.get_int("cursor-size"), old_size)
            self.assertEqual(preferences.read_options(), first)
            ctl.side_effect = None
            preferences.apply_options(first, updated, changes)
            self.assertEqual(interface.get_string("color-scheme"), "prefer-dark")
            self.assertEqual(interface.get_int("cursor-size"), 40)
            interface.set_int("cursor-size", 32)
            with self.assertRaisesRegex(ValueError, "changed elsewhere"):
                preferences.apply_options(updated, dict(updated, theme="Paper"), {"cursor-size": (40, 28)})
            self.assertEqual(preferences.read_options(), updated)
            self.assertEqual(interface.get_int("cursor-size"), 32)
            with self.assertRaisesRegex(ValueError, "Invalid value"):
                preferences.apply_options(updated, updated.copy(), {"text-scaling-factor": (None, 42.0)})
            with patch.object(sp, "run", return_value=Mock(returncode=0, stdout="    Paper\n")):
                preferences.select_theme()
            self.assertEqual(interface.get_string("color-scheme"), "prefer-light")
            with patch.object(sp, "run", return_value=Mock(returncode=0, stdout="    Profile default\n")):
                preferences.select_theme()
            self.assertEqual(interface.get_string("color-scheme"), "default")
            preferences.apply_options(preferences.read_options(), {}, {"cursor-size": (32, None)})
            self.assertIsNone(interface.get_user_value("cursor-size"))
            with self.assertRaises(ValueError):
                preferences.write_options({"gtk_follow": "false"})

    def test_desktop_effects_and_device_widgets(self):
        root = Path.home() / "desktop-effects"
        with patch.object(preferences, "ROOT", root), patch.object(preferences, "OPTIONS", root / "desktop.json"):
            for bad in (1, "true", None, []):
                with self.assertRaises(ValueError):
                    preferences.write_options({"gaming_mode": bad})
            for bad in (None, [], {"border": 7}, {"outer_gap": -1}, {"inner_gap": 49},
                        {"smart_gaps": 1}, {"animation": "on"}, {"duration_ms": 90}, {"blur": True}, {"border": False}):
                with self.assertRaises(ValueError):
                    preferences.write_options({"effects": bad})
            for key in preferences.PANEL_WIDGETS:
                with self.assertRaises(ValueError):
                    preferences.write_options({"panel": {key: 1}})
            effects = {"border": 6, "outer_gap": 48, "inner_gap": 3, "smart_gaps": True,
                       "animation": "reveal", "duration_ms": 80}
            preferences.write_options({"effects": effects, "panel": dict.fromkeys(preferences.PANEL_WIDGETS, True)})
            saved = preferences.read_options()
            self.assertEqual(saved["effects"], effects)
            path = root / f"generated/appearance-{saved['appearance_slot']}/waybar.json"
            bar = json.loads(path.read_text())
            for key in preferences.PANEL_WIDGETS:
                self.assertEqual(bar["modules-right"].count(key), 1)
                self.assertNotIn("exec", bar[key])
            self.assertEqual(bar["mpris"]["interval"], 5)

    def test_waybar_sysmon_preserves_actions_order_and_fallbacks(self):
        root = Path.home() / "monitor user's home"
        binary = root / ".local/bin/waybar-sysmon"
        binary.parent.mkdir(parents=True)
        binary.write_text('#!/bin/sh\nprintf "%s\\n" "$1" >> "$HOME/started"\n')
        binary.chmod(0o700)
        original = preferences.panel_profile()
        path = root / "generated/appearance-1/waybar.json"
        ids = ["tibo", "codex", "eno1_io", "md_io", "amdgpu", "cpu_stats", "cpu_temp",
               "memory_info", "ping", "volume", "weather"]
        modules = ["custom/" + key for key in ids]
        settings = {"monitors": list(preferences.MONITORS), "monitor_style": "compact",
                    "tray_spacing": 10, "cpu": True, "memory": True}
        opts = {"panel": settings, "appearance_slot": 1}
        with patch.object(preferences, "ROOT", root), patch.object(preferences, "OPTIONS", root / "desktop.json"), \
                patch.dict(os.environ, HOME=str(root), PATH=str(binary.parent)):
            for invalid in (None, ["weather", "weather"], ["cpu; touch /tmp/file"], ["volume-up"], [{}], "gpu"):
                with self.assertRaises(ValueError):
                    preferences.write_options({"panel": {"monitors": invalid}})
            with self.assertRaises(ValueError):
                preferences.write_options({"panel": {"monitor_style": "external"}})
            preferences.write_options(opts)
            actual = json.loads(path.read_text())
            self.assertEqual(preferences.read_options()["panel"], settings)
            self.assertEqual(actual["modules-right"], modules + ["clock", "tray", "bluetooth",
                                                                "custom/settings", "custom/power"])
            self.assertFalse(actual["modules-center"])
            self.assertFalse(actual["fixed-center"])
            self.assertIn("%Y-%m-%d", actual["clock"]["format"])
            self.assertIn("%H:%M:%S", actual["clock"]["format"])
            self.assertEqual(actual["tray"]["spacing"], 10)
            self.assertFalse((root / "started").exists())
            for key, name in zip(settings["monitors"], modules, strict=True):
                widget = actual[name]
                expected = (["exec", "picklede", "--network-monitor", key, "auto"] if key in ("ping", "network")
                            else ["exec", str(binary), key])
                self.assertEqual(shlex.split(widget["exec"]), expected)
                self.assertEqual(widget["return-type"], "json")
                self.assertEqual(widget["restart-interval"], 5)
                self.assertTrue(widget["tooltip"])
                self.assertFalse(widget["exec-on-event"])
                if key in ("tibo", "codex"):
                    self.assertEqual(widget["max-length"], 26 if key == "tibo" else 32)
                    self.assertEqual(widget["min-length"], 12 if key == "tibo" else 16)
            volume = actual["custom/volume"]
            self.assertEqual(volume["on-click"], "picklede-tools settings sound")
            mixer = binary.with_name("wpctl")
            mixer.write_text('#!/bin/sh\necho "$*" >> "$HOME/started"\n')
            mixer.chmod(0o700)
            for action in ("on-scroll-up", "on-scroll-down", "on-click-right"):
                sp.run(["/bin/sh", "-c", volume[action]], check=True, timeout=2)
            sp.run(["/bin/sh", "-c", actual["custom/tibo"]["on-click"]], check=True, timeout=2)
            self.assertEqual((root / "started").read_text().splitlines(),
                             ["set-volume -l 1 @DEFAULT_AUDIO_SINK@ 5%+", "set-volume @DEFAULT_AUDIO_SINK@ 5%-",
                              "volume-toggle", "tibo-open"])
            css = (path.parent / "panel.css").read_text()
            for rule in ("#custom-ping.plc-red", "#custom-cpu_temp.temp-green", "#custom-volume.volume-muted",
                         "#custom-weather.unavailable", "#custom-tibo.unread", "#custom-codex.expiring"):
                self.assertIn(rule, css)
            binary.with_name("pavucontrol").symlink_to(binary)
            settings["monitors"] = ["volume", "gpu"]
            preferences.generate_panel([], opts)
            reduced = json.loads(path.read_text())
            self.assertEqual(reduced["custom/volume"]["on-click"], "pavucontrol")
            self.assertEqual(reduced["modules-right"][:4], ["custom/volume", "custom/amdgpu", "clock", "cpu"])
            self.assertIn("network", reduced["modules-right"])
            self.assertNotIn("custom/codex", reduced)
            binary.unlink()
            preferences.generate_panel([], opts)
            fallback = json.loads(path.read_text())
            self.assertNotIn("custom/volume", fallback)
            self.assertIn("pulseaudio", fallback["modules-right"])
            order = preferences.WaybarOrder(original, settings)
            self.assertFalse(order.available)
            order.preview(preferences.PANEL_DEFAULTS | settings, {})
            for section in preferences.SECTIONS:
                self.assertEqual(order.sections[section], fallback[section])
            self.assertTrue(order.move("pulseaudio", "modules-left"))
            self.assertEqual(order.monitors, ["volume", "gpu"])
            order.preview(preferences.PANEL_DEFAULTS | settings, {})
            self.assertEqual(order.sections["modules-left"][-1], "pulseaudio")
            self.assertEqual(preferences.panel_profile(), original)
            (root / "waybar.json").write_text(json.dumps(original))
            settings["monitors"] = list(preferences.MONITORS)
            with patch.dict(os.environ, PICKLEDE_PREVIEW_DIR=str(root)), \
                    patch.object(preferences, "sysmon_program", side_effect=AssertionError):
                preferences.generate_panel([], opts)
            preview = json.loads(path.read_text())
            for name in modules:
                expected = {"format", "tooltip-format"}
                if name in ("custom/tibo", "custom/codex"):
                    expected.update(("min-length", "max-length", "align"))
                self.assertEqual(set(preview[name]), expected)
                self.assertTrue(preview[name]["format"])

    def test_title_bar_preferences_preserve_the_saved_height_and_validate_the_style(self):
        root = Path.home() / "title-styles"
        root.mkdir()
        with patch.object(preferences, "ROOT", root), patch.object(preferences, "OPTIONS", root / "desktop.json"):
            for name in ("standard", "compact", "thin_3d"):
                options = {"tab_height": 46, "title_bar": name, "theme": "Mist · Steel"}
                preferences.write_options(options)
                self.assertEqual(preferences.read_options(), options)
            for name in ("", "standard ", "thin", {}, 3, True, None):
                with self.assertRaisesRegex(ValueError, "title bar"):
                    preferences.write_options({"title_bar": name})
                self.assertEqual(preferences.read_options(), options)

    def test_waybar_status_text_is_readable_on_every_supplied_palette(self):
        import re

        def luminance(rgb):
            channels = [value / 255 for value in bytes.fromhex(rgb)]
            linear = [c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4 for c in channels]
            return sum(weight * c for weight, c in zip((0.2126, 0.7152, 0.0722), linear, strict=True))

        self.assertGreaterEqual(len(preferences.THEMES), 48)
        self.assertEqual(len(set(map(tuple, preferences.THEMES.values()))), len(preferences.THEMES))
        for name, colors in preferences.THEMES.items():
            for foreground, background in ((1, 0), (1, 3), (2, 0)):
                lo, hi = sorted((luminance(colors[foreground]), luminance(colors[background])))
                self.assertGreaterEqual((hi + 0.05) / (lo + 0.05), 4.5, name)
            for style in ("theme", "compact"):
                with self.subTest(theme=name, style=style):
                    panel = {"monitor_style": style, "monitors": list(preferences.MONITORS)}
                    css = preferences.add_monitors({}, panel, samples=True, light=not preferences.dark_palette(colors))
                    statuses = re.findall(r"color: #([0-9a-f]{6});", css[css.index("#custom-ping.plc-green"):])
                    self.assertEqual(len(statuses), 7)
                    base = luminance("000000" if style == "compact" else colors[0])
                    for value in statuses:
                        lo, hi = sorted((base, luminance(value)))
                        self.assertGreaterEqual((hi + 0.05) / (lo + 0.05), 4.5, value)

    def test_waybar_reload_tracks_monitor_and_mixer_availability(self):
        root = Path.home() / "bar-fallback"
        helper = root / ".local/bin/waybar-sysmon"
        helper.parent.mkdir(parents=True)
        options = {"panel": {"shortcuts": "color", "monitors": ["volume"]}}
        with patch.object(preferences, "ROOT", root), patch.object(preferences, "OPTIONS", root / "desktop.json"), \
                patch.dict(os.environ, HOME=str(root), PATH=str(helper.parent)):
            def apply():
                preferences.write_options(options)
                slot = preferences.read_options()["appearance_slot"]
                path = root / f"generated/appearance-{slot}/waybar.json"
                return slot, json.loads(path.read_text())[0]

            native, bar = apply()
            self.assertIn("pulseaudio", bar["modules-right"])
            helper.symlink_to("/usr/bin/false")
            live, bar = apply()
            self.assertNotEqual(live, native)
            self.assertEqual(bar["custom/volume"]["on-click"], "picklede-tools settings sound")
            self.assertEqual(apply(), (live, bar))
            helper.with_name("pavucontrol").symlink_to(helper)
            mixer, bar = apply()
            self.assertNotEqual(live, mixer)
            self.assertEqual(bar["custom/volume"]["on-click"], "pavucontrol")
            helper.unlink()
            fallback, bar = apply()
            self.assertNotEqual(mixer, fallback)
            self.assertIn("pulseaudio", bar["modules-right"])
            self.assertNotIn("custom/volume", bar)
            self.assertEqual(preferences.read_options()["panel"], options["panel"])

    def test_waybar_positions_follow_visibility_and_keep_placement_after_restart(self):
        root = Path.home() / "bar-layout"
        root.mkdir()
        profile = preferences.panel_profile()
        (root / "waybar.json").write_text(json.dumps(profile))
        with patch.object(preferences, "ROOT", root), patch.object(preferences, "OPTIONS", root / "desktop.json"), \
                patch.dict(os.environ, PICKLEDE_PREVIEW_DIR=str(root)):
            for invalid in (None, [], {"modules-top": []}, {"modules-left": ["custom/unknown"]},
                            {"modules-right": ["custom/tibo", "custom/tibo"]}, {"modules-right": [1]},
                            {"modules-left": ["clock"], "modules-center": ["clock"]}):
                with self.assertRaises(ValueError):
                    preferences.write_options({"panel": {"positions": invalid}})
            order = preferences.WaybarOrder(profile, {"monitors": list(preferences.MONITORS)})
            indicators = {key: Mock() for key in preferences.MODULES}
            for switch in indicators.values():
                switch.get_active.return_value = True

            def apply():
                panel = {"monitors": list(order.monitors), "positions": order.positions.copy(),
                         "workspace_buttons": True, "monitor_style": "compact", "cpu": True, "disk": True}
                hidden = [key for key, switch in indicators.items() if not switch.get_active()]
                order.preview(preferences.PANEL_DEFAULTS | panel, indicators)
                preferences.write_options({"panel": panel, "hidden_modules": hidden})
                live = preferences.read_options()
                bar = json.loads((root / f"generated/appearance-{live['appearance_slot']}/waybar.json").read_text())
                for section in preferences.SECTIONS:
                    self.assertEqual(order.sections[section], bar[section])
                ids = [key for section in preferences.SECTIONS for key in bar[section]]
                self.assertEqual(len(ids), len(set(ids)))
                return bar

            before = apply()
            sheet = root / f"generated/appearance-{preferences.read_options()['appearance_slot']}/panel.css"
            self.assertIn("#workspaces button label { transition: none; }", sheet.read_text())
            self.assertTrue(before["sway/workspaces"]["all-outputs"])
            self.assertEqual(before["custom/power"]["on-click"], "picklede --ctl exec picklede-tools power")
            self.assertFalse(order.move("unknown", "modules-center"))
            self.assertFalse(order.move("clock", "modules-center", "tray"))
            self.assertTrue(order.move("custom/volume", "modules-left", "sway/workspaces", True))
            apply()
            self.assertTrue(order.move("clock", "modules-center"))
            apply()
            self.assertTrue(order.move("tray", "modules-center", "clock"))
            apply()
            self.assertTrue(order.move("custom/amdgpu", "modules-center", "clock", True))
            arranged = apply()
            self.assertEqual(arranged["modules-left"][:2], ["sway/workspaces", "custom/volume"])
            self.assertEqual(arranged["modules-center"], ["tray", "clock", "custom/amdgpu"])
            self.assertEqual(order.monitors[:2], ["volume", "gpu"])
            order = preferences.WaybarOrder(profile, preferences.read_options()["panel"])
            self.assertEqual(apply(), arranged)
            indicators["tray"].get_active.return_value = False
            order.monitors.remove("volume")
            hidden = apply()
            self.assertIn("pulseaudio", hidden["modules-right"])
            self.assertNotIn("tray", hidden["modules-center"])
            self.assertNotIn("custom/volume", hidden)
            indicators["tray"].get_active.return_value = True
            order.monitors.append("volume")
            self.assertEqual(apply(), arranged)
            order.reset()
            self.assertEqual(apply(), before)
            self.assertEqual(preferences.panel_profile(), profile)

    def test_task_manager_linux_counters(self):
        if not shutil.which("cc") or not shutil.which("pkg-config"):
            self.skipTest("C toolchain unavailable")
        flags = sp.run(["pkg-config", "--cflags", "--libs", "glib-2.0"], text=True, capture_output=True, timeout=3)
        if flags.returncode:
            self.skipTest("GLib development files unavailable")
        probe = Path.home() / "task-samples-test"
        sp.run(["cc", "-std=c11", "-Wall", "-Wextra", "tests/task_samples.c", "-o", probe,
                *shlex.split(flags.stdout)], check=True, timeout=8)
        sp.run([probe], check=True, timeout=8)

    def test_task_manager_links_and_theme(self):
        config = tomllib.loads((SHARE / "config.toml").read_text())
        desktop = SHARE / "applications/org.picklede.TaskManager.desktop"
        shortcut = config["bindings"].get("Ctrl+Shift+Escape")
        if not (ROOT / "bin/picklede-task-manager").is_file():
            self.assertFalse(desktop.exists())
            self.assertIsNone(shortcut)
            return
        self.assertIn("Exec=picklede-tools tasks\n", desktop.read_text())
        self.assertEqual(shortcut, "exec picklede-tools tasks")
        self.assertFalse(any(r["app_id"] == "org.picklede.TaskManager" and r.get("floating") for r in config["rules"]))
        root = Path.home() / "task-panel"
        config_dir = root / "picklede"
        config_dir.mkdir(parents=True)
        (config_dir / "desktop.json").write_text('{"theme":"Harbour"}')
        opts = {"panel": {"cpu": True, "memory": True, "monitors": ["cpu", "memory"]}, "appearance_slot": 1}
        with patch.object(preferences, "ROOT", config_dir), patch.dict(
                os.environ, PATH=str(ROOT / "bin"), XDG_CONFIG_HOME=str(root), PICKLEDE_PREVIEW_DIR=str(root)):
            shutil.copy(SHARE / "waybar.json", config_dir)
            preferences.generate_panel([], opts)
            bar = json.loads((config_dir / "generated/appearance-1/waybar.json").read_text())
            for module in ("cpu", "memory", "custom/cpu_stats", "custom/memory_info"):
                self.assertEqual(bar[module]["on-click"], "picklede-tools tasks")
            with patch.object(tools, "ctl", return_value=b'{"windows":[]}'), patch.object(os, "execlp") as launch:
                tools.main("tasks")
                launch.assert_called_once_with("picklede-task-manager", "picklede-task-manager")
                self.assertEqual(os.environ["PICKLEDE_TASK_COLORS"], "#122330 #ffffff #65cabe")
            with patch.object(tools, "ctl", return_value=b'{"locked":true}'), patch.object(os, "execlp") as launch:
                tools.main("tasks")
                launch.assert_not_called()

    @unittest.skipUnless((ROOT / "bin/picklede-task-manager").is_file(), "Optional GTK 3 Task Manager unavailable")
    def test_task_manager_private_session(self):
        runtime = Path.home() / "task-session"
        runtime.mkdir(mode=0o700)
        env = dict(os.environ, XDG_RUNTIME_DIR=str(runtime), WAYLAND_DISPLAY="picklede-0",
                   XDG_CONFIG_HOME=str(runtime / "config"), PATH=f"{ROOT / 'bin'}:/usr/bin:/bin",
                   PICKLEDE_PREVIEW_DIR=str(runtime), GDK_BACKEND="wayland", NO_AT_BRIDGE="1",
                   G_DEBUG="fatal-warnings", LANG="C.UTF-8")
        endpoint = runtime / "picklede-0.ctl"
        server = sp.Popen([*WITH_DRIVER, "picklede", "--serve"], env=env, stdout=sp.DEVNULL)
        children = [server]

        def windows():
            data = sp.check_output(["picklede", "--ctl", "query"], env=env, timeout=3)
            return json.loads(data)["windows"]

        try:
            await_ready(lambda _: endpoint.is_socket())
            for _ in range(2):
                process = sp.Popen([*WITH_DRIVER, "picklede-tools", "tasks"], env=env)
                children.append(process)
                await_ready(lambda _: windows() or process.poll() is not None)
                self.assertIsNone(process.poll())
                first, = windows()
                self.assertEqual(first["app_id"], "org.picklede.TaskManager")
                for command in (["picklede-tools", "tasks"], ["picklede-task-manager"]):
                    sp.run(command, env=env, check=True, timeout=4)
                    self.assertEqual([w["id"] for w in windows()], [first["id"]])
                sp.run(["picklede", "--ctl", "close"], env=env, check=True, timeout=3, stdout=sp.DEVNULL)
                self.assertEqual(process.wait(timeout=4), 0)
                await_ready(lambda _: not windows())
        finally:
            for child in reversed(children):
                if child.poll() is None:
                    child.terminate()
                    child.wait(timeout=3)

    def test_usage_meters_are_optional_native_waybar_modules(self):
        root = Path.home() / "metered-bar"
        original = preferences.panel_profile()
        with patch.object(preferences, "ROOT", root), patch.object(preferences, "OPTIONS", root / "desktop.json"):
            for key in ("cpu", "memory", "disk"):
                self.assertEqual(key in original, key != "disk")
                for invalid in (1, "true", None, ["exec"]):
                    with self.assertRaises(ValueError):
                        preferences.validate_panel({"panel": {key: invalid}})
            opts = {"panel": {"cpu": True, "memory": True, "disk": True}, "appearance_slot": 1}
            path = root / "generated/appearance-1/waybar.json"
            preferences.generate_panel(["network"], opts)
            actual = json.loads(path.read_text())
            right = [k for k in original["modules-right"] if k not in ("network", "cpu", "memory")]
            self.assertEqual(actual["modules-right"], ["cpu", "memory", "disk", *right])
            action = {"on-click": "picklede-tools tasks"} if shutil.which("picklede-task-manager") else {}
            self.assertEqual(actual["cpu"], {"format": "CPU {usage}%", "interval": 5, **action})
            self.assertEqual(actual["memory"], {"format": "RAM {percentage}%", "interval": 10, **action})
            self.assertEqual(actual["disk"], {"format": "Disk {percentage_used}%", "interval": 30, "path": "/"})
            opts["panel"] = {"memory": True, "cpu": False}
            preferences.generate_panel([], opts)
            actual = json.loads(path.read_text())
            self.assertEqual(actual["modules-right"], [k for k in original["modules-right"] if k != "cpu"])
            self.assertNotIn("cpu", actual)
            self.assertNotIn("disk", actual)
            self.assertEqual(original, preferences.panel_profile())

    def test_waybar_appearance_keeps_actions_and_switches_generated_files_safely(self):
        root = Path.home() / "tuned-bar"
        path = root / "desktop.json"
        original = preferences.panel_profile()
        with patch.object(preferences, "ROOT", root), patch.object(preferences, "OPTIONS", path), \
                patch.object(preferences, "ctl") as ctl:
            panel = {"theme": "Plum", "height": 42, "font_size": 16, "icons": "both", "launcher_icon": "diamond",
                     "icon_size": 22, "tray_spacing": 11, "border": "dashed", "border_width": 2, "radius": 14}
            first = {"theme": "Paper", "panel": panel, "hidden_modules": ["network"]}
            preferences.apply_options({}, first)
            active = root / "generated" / f"appearance-{first['appearance_slot']}"
            style = (active / "panel.css").read_text()
            accent = preferences.THEMES["Plum"][2]
            for rule in ("font-size: 16px", f"border: 2px dashed #{accent}", "border-radius: 14px", "#301a2d"):
                self.assertIn(rule, style)
            profile = json.loads((active / "waybar.json").read_text())
            self.assertEqual(profile["height"], 42)
            self.assertEqual(profile["tray"], {"icon-size": 22, "spacing": 11})
            self.assertNotIn("network", profile["modules-right"])
            self.assertIn("◆", profile["custom/start"]["format"])
            for key, label, symbol in (("custom/start", "Apps", "◆"), ("custom/settings", "Settings", "⚙"),
                                       ("custom/power", "Session", "⏻")):
                self.assertIn(label, profile[key]["format"])
                self.assertIn(symbol, profile[key]["format"])
                for prop in ("on-click", "on-click-right"):
                    self.assertEqual(original[key].get(prop), profile[key].get(prop))
            still_pinned = dict(first, theme="Forest")
            preferences.apply_options(first, still_pinned)
            self.assertEqual(first["appearance_slot"], still_pinned["appearance_slot"])
            self.assertEqual(style, (active / "panel.css").read_text())
            tiny = {"icons": "icons", "height": 20, "icon_size": 36, "border": "double"}
            updated = dict(still_pinned, panel=tiny)
            ctl.side_effect = sp.TimeoutExpired("reload", 4)
            with self.assertRaisesRegex(ValueError, "could not be applied"):
                preferences.apply_options(still_pinned, updated)
            self.assertEqual(style, (active / "panel.css").read_text())
            self.assertEqual(preferences.read_options(), still_pinned)
            ctl.side_effect = None
            preferences.apply_options(still_pinned, updated)
            self.assertNotEqual(updated["appearance_slot"], first["appearance_slot"])
            changed = active.with_name(f"appearance-{updated['appearance_slot']}")
            self.assertIn("#122720", (changed / "panel.css").read_text())
            generated = json.loads((changed / "waybar.json").read_text())
            self.assertEqual(generated["height"], 57)
            self.assertNotIn("Settings", generated["custom/settings"]["format"])
            preferences.apply_options(updated, {"panel": preferences.PANEL_DEFAULTS})
            self.assertEqual(preferences.read_options(), {})
            self.assertEqual(preferences.panel_profile(), original)
            for bad in ({"height": 0}, {"height": True}, {"icon_size": 49}, {"tray_spacing": -1},
                        {"border": "none; color: red"}, {"theme": "../bad"}, {"theme": []}, {"radius": 25},
                        {"icons": "custom"}, {"shortcuts": True}, {"shortcuts": "external"},
                        {"font_size": 8}, {"css": "foo"}, "broken"):
                with self.assertRaises(ValueError):
                    preferences.write_options({"panel": bad})
            self.assertEqual(preferences.read_options(), {})

    def test_desktop_shortcuts_preserve_the_top_bar_and_launch_only_on_click(self):
        root = Path.home() / "desktop-shortcuts"
        root.mkdir()
        with patch.object(preferences, "ROOT", root), patch.object(preferences, "OPTIONS", root / "desktop.json"):
            for style in ("color", "symbolic"):
                preferences.write_options({"theme": "Paper", "panel": {"shortcuts": style}})
                slot = preferences.read_options()["appearance_slot"]
                folder = root / f"generated/appearance-{slot}"
                top, bottom = json.loads((folder / "waybar.json").read_text())
                self.assertEqual(top["modules-right"], preferences.panel_profile()["modules-right"])
                self.assertEqual(bottom["layer"], "bottom")
                self.assertFalse(bottom["exclusive"])
                self.assertEqual(len(bottom["modules-center"]), 5)
                self.assertEqual(bottom["custom/shortcut-files"]["on-click"], 'gio open "$HOME"')
                self.assertEqual(bottom["custom/shortcut-terminal"]["on-click"], "picklede-terminal")
                css = (folder / "panel.css").read_text()
                for module in bottom["modules-center"]:
                    self.assertNotIn("exec", bottom[module])
                    self.assertIn("on-click", bottom[module])
                    if style == "color":
                        asset = preferences.ASSETS / (module.split("/")[1] + ".svg")
                        self.assertTrue(asset.is_file())
                        self.assertIn(asset.as_uri(), css)
                self.assertIn('-gtk-icontheme("network-wired-symbolic")', css)
                self.assertEqual(css.split("window#waybar.shortcuts {", 1)[1].count("-gtk-icontheme("),
                                 5 if style == "symbolic" else 0)
            with patch.dict(os.environ, PICKLEDE_PREVIEW_DIR=str(root)):
                dock, _ = preferences.desktop_shortcuts(preferences.PANEL_DEFAULTS, preferences.THEMES["Cinder"])
                self.assertEqual(dock["custom/shortcut-terminal"]["on-click"], "picklede-terminal")
                self.assertNotIn("custom/shortcut-files", dock)
                self.assertEqual(dock["custom/shortcut-editor"]["on-click"], "gedit --standalone")

    def test_gtk_preview_scopes_themes_and_never_falls_back_to_the_user_backend(self):
        root = Path.home() / "gtk-preview"
        with patch.dict(os.environ, PICKLEDE_SESSION="0", PICKLEDE_PREVIEW_DIR=""):
            self.assertIsNone(preferences.interface_settings())
            os.environ.update(PICKLEDE_PREVIEW_DIR=str(root), PICKLEDE_SESSION="1", GSETTINGS_BACKEND="dconf")
            self.assertIsNone(preferences.interface_settings())
            os.environ["GSETTINGS_BACKEND"] = "keyfile"
            self.assertIsNone(preferences.interface_settings())
            os.environ["XDG_CONFIG_HOME"] = str(root / "home/config")
            os.environ["HOME"] = str(root / "home")
            for path in (".themes/Fog/gtk-3.0/gtk.css", ".themes/Night/gtk-4.0/gtk.css",
                         ".themes/Shell/gnome-shell/gnome-shell.css", ".icons/Bird/index.theme",
                         ".icons/Pointer/cursors/left_ptr"):
                location = Path.home() / path
                location.parent.mkdir(parents=True, exist_ok=True)
                location.touch()
            found = preferences.installed_themes()
            self.assertTrue({"Fog", "Night", "Adwaita"} <= found["gtk-theme"])
            self.assertNotIn("Shell", found["gtk-theme"])
            self.assertIn("Bird", found["icon-theme"])
            self.assertIn("Pointer", found["cursor-theme"])
            self.assertNotIn("Pointer", found["icon-theme"])
            # GLib chooses a backend once per process. Use separate clients to prove persistence.
            code = ("import runpy; p=runpy.run_path(" + repr(str(ROOT / "bin/picklede-preferences")) + "); "
                    "s=p['stage_interface']({}, {'theme':'Denim','gtk_follow':True}, {}); "
                    "s.apply(); p['Gio'].Settings.sync()")
            sp.run(["/usr/bin/python3", "-B", "-c", code], timeout=4, check=True)
            actual = sp.check_output(["gsettings", "get", "org.gnome.desktop.interface", "color-scheme"],
                                     timeout=4, text=True)
            self.assertEqual(actual.strip(), "'prefer-dark'")
            self.assertTrue((root / "home/config/glib-2.0/settings/keyfile").is_file())

    def test_custom_palettes_keep_active_files_until_reload_succeeds(self):
        root = Path.home() / "custom-colors"
        path = root / "desktop.json"
        name = "海港 Blue"
        colors = ["113355", "f8f9ff", "90caff", "224466"]
        first = {"theme": name, "custom_themes": {name: colors}}
        with patch.object(preferences, "ROOT", root), patch.object(preferences, "OPTIONS", path):
            with patch.object(preferences, "ctl"):
                preferences.apply_options({}, first)
            self.assertEqual(preferences.read_options(), first)
            active = root / "generated" / f"appearance-{first['appearance_slot']}"
            original = (active / "style.css").read_bytes()
            self.assertIn(b"#113355", original)
            self.assertIn("selection=224466ff", (active / "fuzzel.ini").read_text())
            changed = dict(first, custom_themes={name: ["193045", *colors[1:]]})
            with patch.object(preferences, "ctl", side_effect=sp.TimeoutExpired("reload", 4)):
                with self.assertRaisesRegex(ValueError, "could not be applied"):
                    preferences.apply_options(first, changed)
            self.assertEqual(preferences.read_options(), first)
            self.assertEqual((active / "style.css").read_bytes(), original)
            with patch.object(preferences, "ctl"):
                preferences.apply_options(first, changed)
                self.assertNotEqual(first["appearance_slot"], changed["appearance_slot"])
                preferences.apply_options(changed, {"custom_themes": changed["custom_themes"]})
                with patch.object(sp, "run", return_value=Mock(returncode=0, stdout=f"    {name}\n")):
                    preferences.select_theme()
            current = preferences.read_options()
            self.assertEqual(current["theme"], name)
            self.assertEqual(len(list((root / "generated").iterdir())), 2)
            for invalid in ({"../bad": colors}, {"paper": colors}, {"a": [*colors[:3], "a;bad;"]},
                            {"a": colors[:3]}, {str(i): colors for i in range(33)}):
                with self.assertRaises(ValueError):
                    preferences.write_options({"custom_themes": invalid})
            self.assertEqual(preferences.read_options(), current)

    def test_theme_assets_preserve_custom_launchers_and_cancel_safely(self):
        root = Path.home() / "color-test"
        root.mkdir()
        options = root / "desktop.json"
        original = "[main]\nterminal=private-terminal -e\nwidth=64\n[colors]\nborder=ffaa00ff\n"
        (root / "fuzzel.ini").write_text(original)
        with patch.object(preferences, "ROOT", root), patch.object(preferences, "OPTIONS", options):
            self.assertGreaterEqual(len(preferences.THEMES), 10)
            for name, (base, text, accent, selection) in preferences.THEMES.items():
                settings = {"theme": name, "applets": ["network"], "default_layout": "tabbed"}
                preferences.write_options(settings)
                folder = root / "generated" / name
                style = (folder / "style.css").read_text()
                launcher = (folder / "fuzzel.ini").read_text()
                for color in [base, text, accent]:
                    self.assertIn("#" + color, style)
                    self.assertIn(color + "ff", launcher)
                self.assertIn("selection=" + selection + "ff", launcher)
                self.assertIn("terminal=private-terminal -e", launcher)
                self.assertEqual(preferences.read_options(), settings)
            self.assertEqual((root / "fuzzel.ini").read_text(), original)
            swapped = preferences.panel_css(["f6f1e9", "e6b786", "1c1a19"])
            self.assertIn("background: #f6f1e9; color: #e6b786", swapped)
            self.assertIn("background: #1c1a19; color: #f6f1e9", swapped)
            self.assertEqual(options.stat().st_mode & 0o777, 0o600)
            with patch.object(sp, "run", return_value=Mock(returncode=1, stdout="")), \
                    patch.object(preferences, "ctl") as ctl:
                preferences.select_theme()
                ctl.assert_not_called()
                self.assertEqual(preferences.read_options(), settings)
            with self.assertRaises(ValueError):
                preferences.write_options({"theme": "../invalid"})
            self.assertEqual(preferences.read_options(), settings)
            with patch.dict(os.environ, PICKLEDE_PREVIEW_DIR=str(root), PICKLEDE_SESSION="1"), \
                    patch.object(preferences, "ctl") as ctl:
                preferences.startup()
                ctl.assert_not_called()

    @unittest.skipUnless(all(shutil.which(app) for app in ("waybar", "fuzzel")), "Desktop tools unavailable")
    def check_cangjie_input(self):
        host = os.environ["PICKLEDE_TEST_HOST"]
        self.assertRegex(host, r"^wayland-[0-7]$")
        if (not shutil.which("fcitx5") or not shutil.which("fcitx5-remote")
                or not Path("/usr/share/fcitx5/table/cangjie3.main.dict").is_file()):
            self.skipTest("Fcitx5 and Cangjie 3 are optional")
        root = Path.home()
        profile = root / "config/fcitx5"
        profile.mkdir(parents=True)
        (profile / "profile").write_text(
            "[Groups/0]\nName=Default\nDefault Layout=us\nDefaultIM=cangjie3\n"
            "[Groups/0/Items/0]\nName=keyboard-us\nLayout=\n"
            "[Groups/0/Items/1]\nName=cangjie3\nLayout=\n[GroupOrder]\n0=Default\n")
        (profile / "config").write_text("[Hotkey/TriggerKeys]\n0=Control+space\n")
        config = root / "input.toml"
        config.write_text("focus_on_map=true\n[plugins]\ninput-method='auto'\n")
        binary = ROOT / "bin/picklede"
        env = dict(os.environ, WAYLAND_DISPLAY=host, PICKLEDE_SESSION="1", PICKLEDE_FCITX5="1",
                   PATH=str(ROOT / "bin") + ":/usr/bin:/bin", LANG="C.UTF-8", GDK_BACKEND="wayland",
                   GTK_IM_MODULE="wayland", GDK_DEBUG="no-portals", GSK_RENDERER="cairo", GTK_A11Y="none")

        def spawn(*args):
            child = sp.Popen([*WITH_DRIVER, *args], env=env, stdin=sp.DEVNULL, stdout=sp.DEVNULL)
            self.addCleanup(child.wait, timeout=3)
            self.addCleanup(child.terminate)
            return child

        server = spawn(binary, "--serve", "--nested", "--config", config)
        env["WAYLAND_DISPLAY"] = "picklede-0"
        bus = settings.dbus.SessionBus()

        def ready(end):
            self.assertIsNone(server.poll())
            return has_owner(bus, "org.fcitx.Fcitx5", end)
        await_ready(ready, "Missing the private Fcitx5 service", timeout=6)
        field = spawn("/usr/bin/python3", "-B", "-c", """
import gi
from pathlib import Path
gi.require_version("Gtk", "4.0")
from gi.repository import GLib, Gtk
window = Gtk.Window(title="Private input")
entry = Gtk.Entry()
entry.connect("changed", lambda e: (Path.home() / "typed").write_text(e.get_text()))
window.set_child(entry)
window.present()
entry.grab_focus()
GLib.MainLoop().run()
""")
        def method(name):
            def check(end):
                self.assertIsNone(field.poll())
                active = sp.run(["fcitx5-remote", "-n"], env=env, capture_output=True, text=True,
                                timeout=stream_timeout(end, 2))
                return active.stdout.strip() == name
            await_ready(check, f"Fcitx5 did not select {name}", timeout=6)

        def text(value):
            path = root / "typed"
            await_ready(lambda _: path.exists() and path.read_text() == value, "Missing text in GTK entry")

        method("keyboard-us")
        os.write(0, b"K")
        text("x")
        os.write(0, b"I")
        method("cangjie3")
        os.write(0, b"NO")
        text("x\u65e5")
        os.write(0, b"I")
        method("keyboard-us")
        os.write(0, b"K")
        text("x\u65e5x")
        options = preferences.ROOT / "desktop.json"
        options.parent.mkdir(exist_ok=True)
        options.write_text('{"input_method":"off"}')
        sp.run([binary, "--ctl", "reload"], env=env, check=True, timeout=3)
        await_ready(lambda end: not has_owner(bus, "org.fcitx.Fcitx5", end))
        self.assertIsNone(field.poll())

    def check_preferences_window(self):
        import gi
        gi.require_version("GdkPixbuf", "2.0")
        from gi.repository import GdkPixbuf
        host = os.environ["PICKLEDE_TEST_HOST"]
        self.assertRegex(host, r"^wayland-[0-7]$")
        root = Path.home()
        # Refuse any system application discovered outside the private XDG tree.
        safe = root / "safe"
        safe.mkdir()
        gate = safe / "picklede"
        gate.write_text('#!/bin/sh\nif [ "$1" = --ctl ] && [ "$2" = exec ]; then\n'
                        '  [ "$#" = 3 ] && [ "$3" = picklede-preferences ] || exit 2\nfi\n'
                        'exec "$HOME/opt/PickleDE/bin/picklede" "$@"\n')
        gate.chmod(0o700)
        (root / "xdg").mkdir()
        (root / "cache").mkdir()
        env = dict(os.environ, WAYLAND_DISPLAY=host, PICKLEDE_PREVIEW_DIR=str(root),
                   PATH=f"{safe}:{ROOT / 'bin'}:/usr/bin:/bin", GDK_BACKEND="wayland", GSK_RENDERER="cairo",
                   XDG_DATA_DIRS=str(SHARE), XDG_DATA_HOME=str(root / "xdg"), XDG_CACHE_HOME=str(root / "cache"),
                   GSETTINGS_SCHEMA_DIR="/usr/share/glib-2.0/schemas", LANG="C.UTF-8",
                   GTK_A11Y="none", GDK_DEBUG="no-portals", XDG_CURRENT_DESKTOP="PickleDE")
        preferences.ROOT.mkdir(parents=True)
        shutil.copy(SHARE / "fuzzel.ini", preferences.ROOT)
        bindings = tomllib.loads((SHARE / "config.toml").read_text())["bindings"]
        panel = preferences.ROOT / "waybar.json"
        settings_button = json.loads((SHARE / "waybar.json").read_text())["custom/settings"]
        original = {"layer": "top", "height": 30, "modules-center": ["clock"],
                    "modules-left": ["custom/settings"], "custom/settings": settings_button,
                    "modules-right": ["tray"]}
        panel.write_text(json.dumps(original))
        shutil.copy(SHARE / "style.css", preferences.ROOT)
        command = f'waybar -c {panel} -s {preferences.ROOT / "style.css"}'
        cfg = root / "window.toml"
        preferences.OPTIONS.write_text('{"wayland_only":true}')
        cfg.write_text('default_layout="tabbed"\ntab_height=28\nfocus_on_map=true\nxwayland=true\n[bindings]\n'
                       + "".join(f'"{key}"={json.dumps(bindings[key])}\n'
                                 for key in ("Super+Ctrl+space", "Super+Alt+space", "Super+Ctrl+Shift+space", "Super+d"))
                       + f'[plugins]\nbar={json.dumps(command)}\n')
        server = sp.Popen([*WITH_DRIVER, "picklede", "--serve", "--nested", "--config", cfg],
                          env=env, stdout=sp.DEVNULL, stdin=sp.DEVNULL)
        self.addCleanup(server.wait, timeout=3)
        self.addCleanup(server.terminate)
        env["WAYLAND_DISPLAY"] = "picklede-0"
        await_ready(lambda _: (root / "picklede-0.ctl").is_socket(), "Missing compositor")
        def windows(end):
            data = sp.check_output(["picklede", "--ctl", "query"], env=env, timeout=stream_timeout(end))
            return json.loads(data)["windows"]
        def has_color(y, color, end, border=None):
            data = sp.check_output(["picklede", "--ctl", "screenshot", "0", str(y), "1280", "1"],
                                   env=env, timeout=stream_timeout(end))
            loader = GdkPixbuf.PixbufLoader.new_with_type("png")
            loader.write(data)
            loader.close()
            pixels = loader.get_pixbuf().get_pixels()
            # The Settings background can match Fuzzel. Check both sides of its border too.
            if border and any(bytes.fromhex(border) not in half for half in (pixels[:1920], pixels[1920:])):
                return False
            return bytes.fromhex(color) * 16 in pixels
        def clock_matches(visible, end):
            data = sp.check_output(["picklede", "--ctl", "screenshot", "540", "1", "200", "26"],
                                   env=env, timeout=stream_timeout(end))
            loader = GdkPixbuf.PixbufLoader.new_with_type("png")
            loader.write(data)
            loader.close()
            pixels = loader.get_pixbuf().get_pixels()
            color = bytes.fromhex("1c1a19" if visible else "f6f2e9")
            return pixels.startswith(color * 16) and (pixels == color * (200 * 26)) != visible
        await_ready(lambda end: has_color(8, "1c1a19", end), "Missing initial bar")
        await_ready(lambda end: clock_matches(True, end), "Missing initial clock")
        os.write(0, b"C")
        await_ready(lambda end: any(w["title"] == "PickleDE Settings" for w in windows(end)),
                    "Settings did not open", timeout=12)
        settings_id = windows(time.monotonic() + 3)[0]["id"]
        for command in (["scratchpad", "hide"], ["workspace", "2"]):
            sp.run(["picklede", "--ctl", *command], env=env, timeout=4, check=True)
        # Returning to an existing window must work without loading the GUI stack.
        blocker = root / "no-gui-imports"
        blocker.mkdir()
        (blocker / "gi.py").write_text('raise RuntimeError("Unnecessary GI import")\n')
        sp.run(["picklede-preferences"], env=dict(env, PYTHONPATH=str(blocker)), timeout=5, check=True)
        restored = json.loads(sp.check_output(["picklede", "--ctl", "query"], env=env, timeout=3))
        self.assertEqual(restored["active"], 1)
        self.assertEqual([w["id"] for w in restored["windows"]], [settings_id])
        self.assertEqual(restored["workspaces"][0]["focus"], settings_id)
        self.assertIsNotNone(restored["windows"][0]["rect"])
        os.write(0, b"k")
        await_ready(lambda _: "default_layout" in preferences.read_options(), "Settings did not save")
        self.assertEqual(preferences.read_options()["default_layout"], "tabbed")
        os.write(0, b"T")
        sp.run(["picklede-preferences", "--theme"], env=env, timeout=5, check=True)
        self.assertEqual([w["id"] for w in windows(None)], [settings_id])
        os.write(0, b"e")
        await_ready(lambda end: not windows(end), "Escape did not close Settings")
        before = preferences.read_options()
        preferences.write_options(before | {"theme": "Midnight"})
        sp.run(["picklede", "--ctl", "reload"], env=env, timeout=4, check=True)
        await_ready(lambda end: has_color(8, "121827", end), "Bar theme did not update")
        # Search for the session's Settings entry rather than relying on menu order.
        os.write(0, b"l")
        await_ready(lambda end: has_color(360, "121827", end, "95b7ff"), "Missing application launcher")
        os.write(0, b"f")
        await_ready(lambda end: any(w["title"] == "PickleDE Settings" for w in windows(end)),
                    "Settings did not open from Fuzzel", timeout=12)
        os.write(0, b"e")
        await_ready(lambda end: not windows(end), "Settings window still open")
        preferences.write_options(before)
        sp.run(["picklede", "--ctl", "reload"], env=env, timeout=4, check=True)
        await_ready(lambda end: has_color(8, "1c1a19", end), "Original bar color not restored")
        sp.run(["picklede", "--ctl", "restart", "bar"], env=env, timeout=4, check=True)
        await_ready(lambda end: clock_matches(True, end), "Panel did not restart")
        # Expose only one mock applet and two mock desktop applications to GTK.
        for name in ("nm-applet", "demo"):
            path = safe / name
            path.write_text('#!/bin/sh\necho "$0" >> "$HOME/unexpected-launch"\n')
            path.chmod(0o700)
        apps = root / "xdg/applications"
        apps.mkdir()
        for name in ("Demo", "Other"):
            (apps / f"{name}.desktop").write_text(
                f"[Desktop Entry]\nType=Application\nName={name}\nExec={safe}/demo\n")
        for action in ("change", "restore"):
            sp.run(["/usr/bin/python3", "-B", "tests/preferences_ui.py", action],
                   env=dict(env, PATH=f"{safe}:{ROOT / 'bin'}"), timeout=12, check=True)
            if action == "change":
                sp.run(["/usr/bin/python3", "-B", "tests/preferences_ui.py", "quick"],
                       env=dict(env, PATH=f"{safe}:{ROOT / 'bin'}"), timeout=12, check=True)
            expected = ({"default_layout": "stacked", "tab_height": 36, "theme": "Paper", "hidden_modules": ["clock"], "applets": ["network"],
                         "applications": ["Demo.desktop"], "applet_apps": ["Other.desktop"]} if action == "change"
                        else {"default_layout": "tabbed", "tab_height": 28, "applets": [], "applications": [],
                              "wayland_only": True})
            self.assertEqual(preferences.read_options(), expected)
            self.assertEqual(json.loads(panel.read_text()), original)
            reduced = preferences.ROOT / "generated/waybar-clock.json"
            self.assertEqual(json.loads(reduced.read_text()), dict(original, **{"modules-center": []}))
            live = json.loads(sp.check_output(["picklede", "--ctl", "query"], env=env, timeout=3))
            self.assertEqual(live["hidden_modules"], expected.get("hidden_modules", []))
            self.assertTrue(live["xwayland_configured"])
            self.assertFalse(live["xwayland"])
            self.assertIsNone(live["x11_display"])
            self.assertEqual(live["xwayland_next_login"], action == "change")
            await_ready(lambda end: clock_matches(action == "restore", end), "Incorrect clock visibility")
            for key in ("default_layout", "theme", "tab_height"):
                self.assertEqual(live.get(key), expected.get(key))
            self.assertFalse((root / "unexpected-launch").exists())
        for action, base in (("custom", "113355"), ("edit", "0a2e56"), ("delete", "1c1a19"), ("gtk", "1c1a19")):
            sp.run(["/usr/bin/python3", "-B", "tests/preferences_ui.py", action],
                   env=dict(env, PATH=f"{safe}:{ROOT / 'bin'}"), timeout=12, check=True)
            actual = preferences.read_options()
            if action in ("delete", "gtk"):
                self.assertEqual(actual, expected)
            else:
                self.assertEqual(actual["theme"], "海港 Blue")
                self.assertEqual(actual["custom_themes"], {"海港 Blue": [base, "fff9ff", "99dda9", "224466"]})
            live = json.loads(sp.check_output(["picklede", "--ctl", "query"], env=env, timeout=3))
            self.assertEqual(live["theme"], actual.get("theme"))
            await_ready(lambda end: has_color(8, base, end), f"Bar did not update after {action}")
        for action, height in (("panel", 46), ("panel-edit", 60), ("panel-reset", 30)):
            sp.run(["/usr/bin/python3", "-B", "tests/preferences_ui.py", action],
                   env=dict(env, PATH=f"{safe}:{ROOT / 'bin'}"), timeout=12, check=True)
            actual = preferences.read_options()
            live = json.loads(sp.check_output(["picklede", "--ctl", "query"], env=env, timeout=3))
            self.assertIsNone(live["theme"])
            self.assertEqual(live["panel"], preferences.PANEL_DEFAULTS | actual.get("panel", {}))
            self.assertEqual(live["panel"]["tooltip_delay"], {"panel": 400, "panel-edit": 0, "panel-reset": 200}[action])
            self.assertEqual(json.loads(panel.read_text()), original)
            if action == "panel-reset":
                self.assertEqual(actual, expected)
                await_ready(lambda end: clock_matches(True, end), "Reset did not restore the clock")
            else:
                self.assertEqual(actual["panel"]["height"], height)
                self.assertEqual(live["hidden_modules"], ["clock"])
                await_ready(lambda end: has_color(0, "91432b", end), "Missing Waybar border")
                await_ready(lambda end: has_color(height - 7, "f6f2e9", end), "Wrong panel style")
            os.write(0, b"w")
            await_ready(lambda end: any(w["title"] == "PickleDE Settings" and w["rect"]
                                        and w["rect"][1] == height + 28 for w in windows(end)),
                        f"Missing Settings window or wrong work area after {action}", timeout=12)
            os.write(0, b"e")
            await_ready(lambda end: not windows(end), "Waybar-launched Settings did not close")
        sp.run(["/usr/bin/python3", "-B", "tests/preferences_ui.py", "arrange"],
               env=dict(env, PATH=f"{safe}:{ROOT / 'bin'}"), timeout=12, check=True)
        sp.run(["/usr/bin/python3", "-B", "tests/preferences_ui.py", "clipboard"],
               env=dict(env, PATH=f"{safe}:{ROOT / 'bin'}"), timeout=12, check=True)
        self.assertEqual(preferences.read_options(), expected)
        self.assertFalse((root / "unexpected-launch").exists())

    @unittest.skipUnless(shutil.which("waybar") and shutil.which("dbus-send"), "Tray tools unavailable")
    def test_login_applet_registers_after_delayed_waybar(self):
        """A login applet that registers just once needs a live tray watcher."""
        import gi
        gi.require_version("GdkPixbuf", "2.0")
        from gi.repository import GdkPixbuf
        root = Path.home() / "applet-login"
        root.mkdir(mode=0o700)
        profile = root / "picklede"
        profile.mkdir()
        (profile / "desktop.json").write_text('{"applets":["network"]}')
        (root / "panel.json").write_text('{"layer":"top","height":30,"modules-right":["tray"]}')
        panel = root / "delayed-bar"
        panel.write_text(f'#!/bin/sh\nsleep 0.6\nexec waybar -c "{root}/panel.json" -s "{SHARE}/style.css"\n')
        panel.chmod(0o700)
        cfg = profile / "config.toml"
        cfg.write_text(f'[plugins]\nbar="{panel}"\n')
        binary = ROOT / "bin/picklede"
        mock = root / "nm-applet"
        mock.write_text('''#!/bin/sh
[ "$*" = --indicator ] || exit 1
dbus-send --session --print-reply --reply-timeout=2000 --dest=org.kde.StatusNotifierWatcher \\
    /StatusNotifierWatcher org.kde.StatusNotifierWatcher.RegisterStatusNotifierItem string:org.picklede.TrayFixture
echo "$?" >> "$XDG_RUNTIME_DIR/registered"
''')
        mock.chmod(0o700)
        env = dict(os.environ, PATH=f"{root}:{ROOT / 'bin'}:/usr/bin:/bin", XDG_CONFIG_HOME=str(root),
                   XDG_RUNTIME_DIR=str(root), GDK_BACKEND="wayland", GDK_DEBUG="no-portals", GTK_A11Y="none",
                   NO_AT_BRIDGE="1", PICKLEDE_SESSION="1", PICKLEDE_AUTOSTART="1")
        bus = settings.dbus.SessionBus(private=True)
        bus.set_exit_on_disconnect(False)
        self.addCleanup(bus.close)
        await_ready(lambda end: not has_owner(bus, "org.kde.StatusNotifierWatcher", end),
                    "Previous panel still owns the private tray")
        bus.request_name("org.picklede.TrayFixture", settings.dbus.bus.NAME_FLAG_DO_NOT_QUEUE)
        item = TrayItem(bus)
        server = sp.Popen([*WITH_DRIVER, binary, "--serve", "--config", cfg], env=env, stdout=sp.DEVNULL)
        self.addCleanup(server.wait, timeout=4)
        self.addCleanup(server.terminate)
        env["WAYLAND_DISPLAY"] = "picklede-0"
        log = root / "registered"
        await_ready(lambda _: log.is_file() and log.stat().st_size, "Applet did not start", timeout=9)
        self.assertEqual(log.read_text(), "0\n")
        context = settings.GLib.MainContext.default()
        def visible(deadline):
            context.iteration(False)
            data = sp.check_output([binary, "--ctl", "screenshot", "1160", "0", "120", "30"],
                                   env=env, timeout=stream_timeout(deadline))
            loader = GdkPixbuf.PixbufLoader.new_with_type("png")
            loader.write(data)
            loader.close()
            return b"\xff\x00\x00" * 6 in loader.get_pixbuf().get_pixels()
        await_ready(visible, "The selected login applet did not reach the tray")
        sp.check_output([binary, "--ctl", "reload"], env=env, timeout=4)
        self.assertEqual(log.read_text(), "0\n")

    def test_login_applet_timeout_and_hidden_tray_do_not_block_startup(self):
        bus = settings.dbus.SessionBus()
        await_ready(lambda end: not has_owner(bus, "org.kde.StatusNotifierWatcher", end),
                    "Private tray still running")
        for hidden in ([], ["tray"]):
            state = {"plugins": ["bar"], "hidden_modules": hidden}
            calls = []
            def ctl(*args):
                calls.append(args)
                return json.dumps(state)
            with patch.dict(os.environ, PICKLEDE_SESSION="1"), patch.object(preferences, "ctl", ctl), \
                    patch.object(preferences, "read_options", return_value={"applets": ["network"]}):
                start = time.monotonic()
                preferences.startup()
                elapsed = time.monotonic() - start
            if not hidden:
                self.assertGreaterEqual(elapsed, 2.95)
            self.assertLess(elapsed, 1 if hidden else 5)
            self.assertEqual(calls[-1], ("exec", "nm-applet", "--indicator"))

    def test_clipboard_preferences_validate_format_and_storage(self):
        root = Path.home() / "history-options"
        root.mkdir()
        opts = root / "desktop.json"
        with patch.object(preferences, "ROOT", root), patch.object(preferences, "OPTIONS", opts):
            for data in [{"clipboard_mib": n} for n in (-1, 17, 2.5, False, "4", None)] + [
                    {"clipboard_text_only": 1}, {"clipboard_text_only": "false"}]:
                opts.write_text(json.dumps(data))
                with self.assertRaises(ValueError):
                    preferences.read_options()
                with self.assertRaises(ValueError):
                    preferences.write_options(data)
            for value in (0, 4, 16):
                data = {"clipboard_mib": value, "clipboard_text_only": True}
                preferences.write_options(data)
                self.assertEqual(preferences.read_options(), data)

    def test_tray_applications_validate_ids_and_respect_login_scope(self):
        root = Path.home() / "tray-app-choices"
        root.mkdir()
        opts = root / "desktop.json"
        with patch.object(preferences, "ROOT", root), patch.object(preferences, "OPTIONS", opts):
            with self.assertRaisesRegex(ValueError, "XWayland"):
                preferences.write_options({"wayland_only": 1})
            for invalid in ("foo", [None], [".desktop"], ["../bad.desktop"], ["a\n.desktop"],
                            ["A" * 248 + ".desktop"], ["demo.desktop"] * 33):
                data = {"applet_apps": invalid}
                opts.write_text(json.dumps(data))
                with self.assertRaises(ValueError):
                    preferences.read_options()
                with self.assertRaises(ValueError):
                    preferences.write_options(data)
            opts.write_text("{}")
            config = {"applet_apps": ["demo.desktop", "missing.desktop", "demo.desktop"]}
            preferences.write_options(config)
            self.assertEqual(preferences.read_options(), config)
            app = Mock()
            with patch.dict(os.environ, PICKLEDE_SESSION="1"), \
                    patch.object(preferences, "applications", return_value={"demo.desktop": app}), \
                    patch.object(preferences, "ctl", return_value='{"plugins":["bar"]}') as ctl, \
                    patch.object(preferences, "wait_for_tray") as wait:
                with patch.dict(os.environ, PICKLEDE_PREVIEW_DIR=str(root)):
                    preferences.startup()
                with patch.dict(os.environ, PICKLEDE_SESSION="0"):
                    preferences.startup()
                ctl.assert_not_called()
                app.launch.assert_not_called()
                ctl.side_effect = ['{"plugins":["bar"]}', '{"locked":true}']
                preferences.startup()
                wait.assert_called_once_with()
                app.launch.assert_not_called()
                ctl.side_effect = None
                preferences.startup()
                app.launch.assert_called_once_with([], None)

    def test_desktop_startup_runs_selected_entries_once_per_login(self):
        runtime = Path.home() / "startup"
        runtime.mkdir(mode=0o700)
        apps = runtime / "data/applications"
        apps.mkdir(parents=True)
        config = runtime / "picklede"
        config.mkdir()
        cfg = config / "config.toml"
        cfg.write_text('default_layout="tabbed"\n')
        opts = config / "desktop.json"
        opts.write_text(json.dumps({"default_layout": "stacked", "applets": ["network", "network", "volume", "storage"],
                                    "applet_apps": ["tray.desktop", "hidden.desktop", "example.desktop", "gone.desktop"],
                                    "applications": ["example.desktop", "example.desktop"]}))
        for script in ("nm-applet", "blueman-applet", "pasystray", "udiskie", "example", "tray", "hidden"):
            path = runtime / script
            path.write_text('#!/bin/sh\n[ -z "$PICKLEDE_AUTOSTART" ] || exit 1\necho "$WAYLAND_DISPLAY $*" >> "$0.log"\n')
            path.chmod(0o700)
        (apps / "example.desktop").write_text(
            f"[Desktop Entry]\nType=Application\nName=Example\nExec={runtime}/example hello\n")
        (apps / "tray.desktop").write_text(
            f"[Desktop Entry]\nType=Application\nName=Tray\nExec={runtime}/tray ready\n")
        (apps / "hidden.desktop").write_text(
            f"[Desktop Entry]\nType=Application\nName=Hidden\nExec={runtime}/hidden\nNoDisplay=true\n")
        env = dict(os.environ, PATH=f"{runtime}:{ROOT / 'bin'}:/usr/bin:/bin",
                   XDG_CONFIG_HOME=str(runtime), XDG_RUNTIME_DIR=str(runtime), XDG_DATA_HOME=str(apps.parent),
                   XDG_DATA_DIRS=str(apps.parent), PICKLEDE_SESSION="1", PICKLEDE_AUTOSTART="1")
        binary = ROOT / "bin/picklede"
        def start():
            server = sp.Popen([*WITH_DRIVER, binary, "--serve", "--config", cfg],
                              env=env, stdout=sp.DEVNULL)
            self.addCleanup(server.wait, timeout=3)
            self.addCleanup(server.terminate)
            await_ready(lambda _: (runtime / "picklede-0.ctl").is_socket(), "Missing compositor")
        start()
        env["WAYLAND_DISPLAY"] = "picklede-0"
        def ctl(action):
            return sp.check_output([binary, "--ctl", action], env=env, timeout=3)
        self.assertEqual(json.loads(ctl("query"))["default_layout"], "stacked")
        def started(_):
            return all((runtime / name).exists() and (runtime / name).stat().st_size
                       for name in ["nm-applet.log", "pasystray.log", "udiskie.log", "example.log", "tray.log"])
        await_ready(started, "Missing applet or startup app", timeout=8)
        opts.write_text('{"default_layout":"vertical","applets":["bluetooth"]}')
        ctl("reload")
        self.assertEqual(json.loads(ctl("query"))["default_layout"], "vertical")
        self.assertEqual((runtime / "nm-applet.log").read_text(), "picklede-0 --indicator\n")
        self.assertEqual((runtime / "pasystray.log").read_text(), "picklede-0 \n")
        self.assertEqual((runtime / "udiskie.log").read_text(), "picklede-0 --tray --no-automount\n")
        self.assertEqual((runtime / "example.log").read_text(), "picklede-0 hello\n")
        self.assertEqual((runtime / "tray.log").read_text(), "picklede-0 ready\n")
        self.assertFalse((runtime / "hidden.log").exists())
        self.assertFalse((runtime / "blueman-applet.log").exists())
        self.assertEqual(cfg.read_text(), 'default_layout="tabbed"\n')
        original = opts.read_bytes()
        for malformed in ("{", '{"theme":"../invalid"}', '{"hidden_modules":["unknown"]}', '{"tab_height":17}',
                          '{"default_layout":"wrong"}', '{"applications":["bad/file"]}', '{"applet_apps":["sh"]}',
                          '{"applet_apps":["../test.desktop"]}', 'x' * 65537):
            opts.write_text(malformed)
            rejected = sp.run([binary, "--ctl", "reload"], env=env, timeout=3, capture_output=True)
            self.assertNotEqual(rejected.returncode, 0)
            self.assertIn(b"desktop.json", rejected.stderr)
            self.assertEqual(json.loads(ctl("query"))["default_layout"], "vertical")
        opts.write_bytes(original)
        cfg.write_text("invalid = true\n")
        with patch.dict(os.environ, env), patch.object(preferences, "ROOT", config), \
                patch.object(preferences, "OPTIONS", opts):
            with self.assertRaisesRegex(ValueError, "could not be applied"):
                preferences.apply_options(preferences.read_options(), {"default_layout": "horizontal"})
        self.assertEqual(opts.read_bytes(), original)
        self.assertEqual(json.loads(ctl("query"))["default_layout"], "vertical")

    def test_pipewire_disconnect_batches_do_not_hide_the_graph(self):
        core = {"id": 0, "type": "PipeWire:Interface:Core"}
        node = {"id": 13, "type": "PipeWire:Interface:Node"}
        removed = json.dumps([{"id": 13, "info": None}], indent=2).encode() + b"\n"
        graph = json.dumps([core, node]).encode() + b"\n"
        self.assertEqual(list(pipewire_objects(removed + graph)), [core, node])
        self.assertEqual(list(pipewire_objects(graph + removed)), [core])
        self.assertEqual(list(pipewire_objects(removed + graph + removed)), [core])
        for broken in (removed, graph + b"[", b""):
            with self.assertRaises(ValueError):
                pipewire_objects(broken)

    def test_session_menu_ignores_transient_output_repaints(self):
        red, blue = b"\xff\0\0" * 1280, b"\0\0\xff" * 1280
        blank = bytes(len(red))
        self.assertFalse(session_menu_visible([red, blue]))
        self.assertFalse(session_menu_visible([red, blank]))
        self.assertFalse(session_menu_visible([blank, blank]))
        theme = (SHARE / "fuzzel.ini").read_text().splitlines()
        for key in ("background=", "selection="):
            color = bytes.fromhex(next(line for line in theme if line.startswith(key))[len(key):])[:3]
            row = red[:1200] + color * 480 + red[2640:]
            self.assertTrue(session_menu_visible([row, blue]))
            self.assertTrue(session_menu_visible([red, row]))

    def test_private_stream_probes_share_one_deadline_and_reject_late_success(self):
        clock = 0
        def sample(deadline):
            nonlocal clock
            self.assertEqual(stream_timeout(deadline, 3), 3)
            clock = 3.75
            self.assertEqual(stream_timeout(deadline), 0.25)
            clock = 4.1
            return True
        with patch.object(time, "monotonic", side_effect=lambda: clock):
            with self.assertRaisesRegex(AssertionError, "did not converge at sample"):
                await_ready(sample)
            with self.assertRaisesRegex(AssertionError, "deadline expired"):
                stream_timeout(4)

    def test_service_owner_probes_never_outlive_the_stage(self):
        bus = Mock()
        name = settings.MUTTER
        with patch.object(time, "monotonic", return_value=3.75):
            has_owner(bus, name)
            self.assertEqual(bus.call_blocking.call_args.kwargs["timeout"], 2)
            has_owner(bus, name, 4)
            self.assertEqual(bus.call_blocking.call_args.kwargs["timeout"], 0.25)
            with self.assertRaisesRegex(AssertionError, "deadline expired"):
                has_owner(bus, name, 3.75)
        self.assertEqual(bus.call_blocking.call_count, 2)

    def test_chooser_waits_for_both_outputs_in_the_same_frame(self):
        frames = Mock(side_effect=[[True, False], [False, True], [True, True],
                                   [False, True], [False, False]])
        sent = []
        with patch.object(time, "sleep"):
            drive_selection("allowed", time.monotonic(), frames, lambda: 0 if sent else None,
                            lambda: sent.append(frames.call_count))
        self.assertEqual(sent, [3])
        self.assertEqual(frames.call_count, 5)

    def test_chooser_checks_for_early_replies_and_uses_one_deadline(self):
        send = Mock()
        sample = Mock(return_value=[True, True])
        with self.assertRaisesRegex(AssertionError, "declined SelectSources before input.*early response code 1"):
            drive_selection("declined", time.monotonic(), sample, lambda: 1, send)
        sample.assert_not_called()
        with self.assertRaisesRegex(AssertionError, "public SelectSources before input.*unavailable"):
            drive_selection("public", time.monotonic(), sample, lambda: RuntimeError("unavailable"), send)
        send.assert_not_called()
        # Finding the overlays does not reset the time available to dismiss them.
        with patch.object(time, "monotonic", side_effect=[0, 2, SELECTION_TIMEOUT + 0.1]):
            with self.assertRaisesRegex(AssertionError, "resize SelectSources after input.*deadline expired"):
                drive_selection("resize", 0, sample, lambda: None, send)
        sample.assert_called_once_with(SELECTION_TIMEOUT)
        send.assert_called_once_with()

    def test_bridge_detects_idle_control_socket_replacement(self):
        script = """import runpy, sys
from pathlib import Path
from types import SimpleNamespace
watch = runpy.run_path(sys.argv[1])["watch"]
if sys.argv[2] == "fallback":
    from gi.repository import Gio, GLib
    from unittest.mock import Mock
    Gio.Vfs.get_local = Mock(side_effect=GLib.Error("No local monitor"))
watch(None, SimpleNamespace(update=lambda state: Path("ready").touch()))
"""
        for action in ("replace", "unlink", "fallback"):
            with self.subTest(action=action), socket.socket(socket.AF_UNIX) as server:
                runtime = Path.home() / ("idle-watch-" + action)
                runtime.mkdir(mode=0o700)
                path = runtime / "stub.ctl"
                server.bind(str(path))
                server.listen()
                server.settimeout(4)
                env = dict(os.environ, PATH=str(ROOT / "bin"), XDG_RUNTIME_DIR=str(runtime),
                           WAYLAND_DISPLAY="stub")
                proc = sp.Popen(["/usr/bin/python3", "-B", "-c", script, ROOT / "bin/picklede-settings", action],
                                cwd=runtime, env=env)
                try:
                    with server.accept()[0] as connection:
                        connection.settimeout(3)
                        with connection.makefile("rb") as request:
                            self.assertEqual(request.readline(), b"watch desktop\n")
                        connection.sendall(b'{"active":1}\n')
                        await_ready(lambda _: (runtime / "ready").exists(), "Missing initial snapshot")
                        # Keep the old stream open without sending another event.
                        if action == "replace":
                            other = runtime / "replacement"
                            other.touch()
                            other.replace(path)
                        else:
                            path.unlink()
                        self.assertEqual(proc.wait(timeout=3), 0)
                        self.assertEqual(connection.recv(1), b"", "Old bridge still subscribed")
                finally:
                    if proc.poll() is None:
                        proc.kill()
                        proc.wait(timeout=2)

    def test_bridge_direct_watch_bounds_and_compatibility(self):
        script = """import runpy, sys
from pathlib import Path
from types import SimpleNamespace
watch = runpy.run_path(sys.argv[1])["watch"]
watch.__globals__["WATCH_REPLY_MS"] = 400
def record(state):
    with open("events", "a") as log:
        print(state["active"], file=log)
    if state["active"] == 3:
        Path("stub.ctl").unlink()
watch(None, SimpleNamespace(update=record))
"""
        for legacy in (False, True):
            with self.subTest(legacy=legacy), socket.socket(socket.AF_UNIX) as server:
                runtime = Path.home() / ("watch-stream-" + str(legacy))
                runtime.mkdir(mode=0o700)
                server.bind(str(runtime / "stub.ctl"))
                server.listen()
                server.settimeout(5)
                env = dict(os.environ, PATH=str(ROOT / "bin"), XDG_RUNTIME_DIR=str(runtime),
                           WAYLAND_DISPLAY="stub")
                proc = sp.Popen(["/usr/bin/python3", "-B", "-c", script, ROOT / "bin/picklede-settings"],
                                cwd=runtime, env=env, stderr=sp.PIPE)
                def subscribe(direct=True, request=b"watch desktop\n"):
                    connection = server.accept()[0]
                    self.addCleanup(connection.close)
                    connection.settimeout(3)
                    peer = struct.unpack("3i", connection.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12))
                    self.assertEqual(peer[0] == proc.pid, direct)
                    with connection.makefile("rb") as stream:
                        self.assertEqual(stream.readline(), request)
                    return connection
                try:
                    if legacy:
                        for direct in (True, False):
                            with subscribe(direct) as old:
                                old.sendall(b"error session locked\n")
                        live = subscribe(False, b"watch\n")
                    else:
                        with subscribe() as silent:
                            self.assertEqual(silent.recv(1), b"", "Initial snapshot wait did not expire")
                        with subscribe() as large:
                            large.sendall(b"x" * 65537)
                            self.assertEqual(large.recv(1), b"", "Oversized snapshot retained")
                        with subscribe() as partial:
                            partial.sendall(b'{"active":1}\n{"active":')
                            self.assertEqual(partial.recv(1), b"", "Incomplete event retained")
                        live = subscribe()
                    with live:
                        live.sendall(b'{"ac')
                        live.sendall(b'tive":2}\n')
                        events = runtime / "events"
                        await_ready(lambda _: events.exists() and "2" in events.read_text(), "Missing split event")
                        self.assertFalse(select.select([live], [], [], 0.55)[0], "Healthy idle watch closed")
                        live.sendall(b'{"active":3}\n{"active":4}\n')
                        self.assertEqual(proc.wait(timeout=3), 0)
                        self.assertEqual(events.read_text().splitlines(), ["2", "3"] if legacy else ["1", "2", "3"])
                finally:
                    if proc.poll() is None:
                        proc.kill()
                        proc.wait(timeout=2)
                    errors = proc.stderr.read().decode()
                    proc.stderr.close()
                    self.assertNotIn("Traceback", errors)
                    self.assertNotIn("CRITICAL", errors)

    def test_bridge_resubscribes_without_losing_the_sleep_inhibitor(self):
        fixture = Path.home() / "watch-fixture"
        fixture.mkdir()
        socket = fixture / "test.ctl"
        socket.touch()
        cli = fixture / "picklede"
        cli.write_text("""#!/bin/sh
if [ -e "$XDG_RUNTIME_DIR/first" ]; then
    echo '{"outputs":[{"x":0,"y":0}]}'
    echo '{"locked":true,"outputs":[{"x":1280,"y":0}]}'
else
    : > "$XDG_RUNTIME_DIR/first"
    echo '{"locked":true}'
fi
""")
        cli.chmod(0o700)
        bridge, login, displays = Mock(), Mock(), Mock()
        # Reuse the display name after the replacement subscription delivers its state.
        replacement = fixture / "another-session"
        replacement.touch()
        def replace_socket(_):
            if replacement.exists():
                replacement.replace(socket)
        displays.update.side_effect = replace_socket
        with open(os.devnull, "rb") as inhibitor, \
             patch.dict(os.environ, PATH=str(fixture), XDG_RUNTIME_DIR=str(fixture), WAYLAND_DISPLAY="test"):
            return_inhibitor(login, inhibitor.fileno())
            power = settings.Power(bridge, login)
            loop = settings.GLib.MainLoop()
            expired = []
            def stop():
                expired.append(True)
                loop.quit()
                return False
            timeout = settings.GLib.timeout_add(4000, stop)
            try:
                glib = Mock(wraps=settings.GLib, Error=settings.GLib.Error,
                            PRIORITY_DEFAULT=settings.GLib.PRIORITY_DEFAULT)
                glib.MainLoop.return_value = loop
                with patch.object(settings, "GLib", glib):
                    settings.watch(displays, power)
            finally:
                if not expired:
                    settings.GLib.source_remove(timeout)
            self.assertFalse(expired, "Settings watch did not stop within four seconds")
            displays.update.assert_called_once_with([{"x":0,"y":0}])
            self.assertFalse(power.locked, "Received a stale lock event after session replacement")
            bridge.apply.assert_called_once()
            login.call_with_unix_fd_list_sync.assert_called_once()
            os.fstat(power.fd)

    @unittest.skipUnless(all(Path("/usr/bin", app).is_file() for app in ("fuzzel", "waybar")),
                         "Waybar and Fuzzel unavailable")
    def test_layer_clients(self):
        config = json.loads((SHARE / "waybar.json").read_text())
        # Avoid device modules, portal activation and external actions.
        config["modules-center"] = []
        config["modules-right"] = ["tray"]
        host = os.getenv("PICKLEDE_TEST_HOST")
        if host:
            self.assertEqual(Path.home(), Path(os.environ["XDG_RUNTIME_DIR"]))
            self.assertRegex(host, r"^wayland-[0-7]$")
            self.assertTrue((Path.home() / host).is_socket())
            config["modules-left"] = ["custom/workspace"]
            theme = Path.home() / "config/picklede"
            theme.mkdir(parents=True)
            (theme / "fuzzel.ini").write_bytes((SHARE / "fuzzel.ini").read_bytes())
        # Exercise selection by the identifier Waybar derives from the XDG description.
        config["output"] = "PickleDE output 1"
        path = Path.home() / "bar.json"
        path.write_text(json.dumps(config))
        env = dict(os.environ, WAYLAND_DISPLAY="picklede-0", GDK_BACKEND="wayland",
                   PATH=str(ROOT / "bin") + ":/usr/bin:/bin", XDG_CURRENT_DESKTOP="PickleDE",
                   XDG_SESSION_TYPE="wayland", LANG="C.UTF-8",
                   GDK_DEBUG="no-portals", GIO_USE_VFS="local", GSK_RENDERER="cairo",
                   LIBGL_ALWAYS_SOFTWARE="1", GTK_A11Y="none", NO_AT_BRIDGE="1",
                   XDG_CACHE_HOME=str(Path.home() / "cache"))
        binary = str(ROOT / "bin/picklede")
        def stop(child):
            child.terminate()
            try:
                child.wait(timeout=2)
            except sp.TimeoutExpired:
                child.kill()
                child.wait(timeout=2)
        if host:
            server = sp.Popen([*WITH_DRIVER, binary, "--serve", "--nested"], env=dict(env, WAYLAND_DISPLAY=host),
                              stdin=sp.DEVNULL, stdout=sp.DEVNULL)
        else:
            server = sp.Popen([*WITH_DRIVER, binary, "--serve"], stdout=sp.DEVNULL)
        self.addCleanup(stop, server)
        def pixels(y, x=0, width=1280, deadline=None):
            return sp.check_output([binary, "--ctl", "screenshot", str(x), str(y), str(width), "48"],
                                   timeout=stream_timeout(deadline), env=env)
        def control_ready(_):
            self.assertIsNone(server.poll(), "Layer compositor exited")
            return (Path.home() / "picklede-0.ctl").is_socket()
        await_ready(control_ready, "Layer compositor did not start")
        dbus = settings.dbus
        daemon = dbus.Interface(dbus.SessionBus().get_object(
            "org.freedesktop.DBus", "/org/freedesktop/DBus", introspect=False), "org.freedesktop.DBus")
        for y, args in [(0, ["/usr/bin/waybar", "-c", str(path), "-s", str(SHARE / "style.css")]),
                        (330, ["/usr/bin/fuzzel", "--config=" + str(SHARE / "fuzzel.ini"), "--dmenu"])]:
            initial = pixels(y)
            proc = sp.Popen([*WITH_DRIVER, *args], env=env, stdin=sp.PIPE)
            self.addCleanup(stop, proc)
            proc.stdin.write(b"Headless test\n")
            proc.stdin.close()
            if y == 0:
                # GTK can still be starting. Avoid requesting screenshots until the tray exists.
                def tray_ready(deadline):
                    self.assertIsNone(proc.poll(), "Waybar exited before registering its tray")
                    return daemon.NameHasOwner("org.kde.StatusNotifierWatcher", timeout=stream_timeout(deadline))
                await_ready(tray_ready, "Waybar did not register its private tray", timeout=8)
            def visible(deadline):
                self.assertIsNone(proc.poll(), args[0])
                return pixels(y, deadline=deadline) != initial
            await_ready(visible, "No visible layer from " + args[0])
            if y == 0:
                if host:
                    def active(deadline=None):
                        data = sp.check_output([binary, "--ctl", "query"], env=env, timeout=stream_timeout(deadline))
                        return json.loads(data)["active"]
                    def wait_for(check, message):
                        def ready(deadline):
                            self.assertIsNone(proc.poll(), "Waybar exited")
                            return check(deadline)
                        await_ready(ready, message)
                    self.assertEqual(active(), 1)
                    self.check_tray(lambda end: pixels(0, 1180, 100, end))
                    label = pixels(0, 0, 64)
                    blank = pixels(330)
                    os.write(0, b"w")
                    wait_for(lambda end: pixels(330, deadline=end) != blank, "Waybar did not open the workspace menu")
                    os.write(0, b"2")
                    wait_for(lambda end: active(end) == 3 and pixels(330, deadline=end) == blank, "Workspace selection failed")
                    wait_for(lambda end: pixels(0, 0, 64, end) != label, "Workspace label did not change")
                    os.write(0, b"t")
                    wait_for(lambda end: active(end) == 10, "Super+0 did not select workspace 10")
                    os.write(0, b"h")
                    wait_for(lambda end: active(end) == 1 and pixels(0, 0, 64, end) == label,
                             "Super+1 did not restore the label")
                    return
                def transition(command, x, width, previous, restore=False):
                    sp.run([binary, "--ctl", *command.split()], env=env, timeout=4,
                           stdout=sp.DEVNULL, check=True)
                    # Ignore intermediate GTK repaints while the label changes size.
                    last = None
                    def stable(deadline):
                        nonlocal last
                        self.assertIsNone(proc.poll())
                        current = pixels(0, x, width, deadline)
                        matches_previous = current == previous
                        complete = current == last and matches_previous == restore
                        last = current
                        return complete
                    await_ready(stable, "Waybar did not update after " + command)
                # The sharing label extends beyond the single workspace number.
                plain = pixels(0, 175, 125)
                transition("share start", 175, 125, plain)
                transition("share stop", 175, 125, plain, restore=True)
                first = pixels(0, 32, 120)
                transition("workspace 2", 32, 120, first)
                transition("workspace 1", 32, 120, first, restore=True)
                self.check_tray(lambda end: pixels(0, 1180, 100, end))
            stop(proc)

    @unittest.skipUnless(Path("/usr/bin/weston-terminal").is_file(), "Weston terminal unavailable")
    def check_terminal_focus(self):
        self.terminal_focus(False)

    @unittest.skipUnless(all(shutil.which(app) for app in ("weston-terminal", "gedit", "swaybg", "waybar")),
                         "Preview applications unavailable")
    def check_preview_tabs(self):
        self.terminal_focus(True)

    @unittest.skipUnless(all(shutil.which(app) for app in ("weston-terminal", "gedit", "waybar", "fuzzel")),
                         "Preview applications unavailable")
    def check_private_preview(self, fullscreen=False, desktop=False):
        """Run the launcher only inside the headless harness with its own staged programs."""
        host = os.environ["PICKLEDE_TEST_HOST"]
        self.assertRegex(host, r"^wayland-[0-7]$")
        root = Path.home()
        self.assertEqual(root, Path(os.environ["XDG_RUNTIME_DIR"]))
        self.assertTrue((root / host).is_socket())
        repo = root / "preview"
        for name in ("scripts", "tests", "target/release", "session"):
            (repo / name).mkdir(parents=True)
        for name in ("scripts/picklede-preview-1080p.sh", "scripts/low-priority", "tests/session-bus.conf"):
            shutil.copy(name, repo / name)
        binary = ROOT / "bin/picklede"
        (repo / "target/release/picklede").symlink_to(binary)
        for name in ("picklede-tools", "picklede-preferences"):
            (repo / "session" / name).symlink_to(ROOT / "bin" / name)
        for name in ("style.css", "waybar.json", "fuzzel.ini"):
            (repo / "session" / name).symlink_to(SHARE / name)
        entry = "org.picklede.Preferences.desktop"
        (repo / "session" / entry).symlink_to(SHARE / "applications" / entry)
        # Confine the launcher's temporary directory to this test and never scan shared /tmp.
        temp = repo / "mktemp"
        temp.write_text('#!/bin/sh\n[ "$*" = "-d /tmp/picklede-interactive.XXXXXXXX" ] || exit 3\n'
                        'exec /usr/bin/mktemp -d "$HOME/picklede-interactive.XXXXXXXX"\n')
        temp.chmod(0o700)
        env = dict(os.environ, PATH=f"{repo}:/usr/bin:/bin", WAYLAND_DISPLAY=host,
                   DESKTOP_SESSION="Outer", XDG_SESSION_DESKTOP="Outer",
                   DESKTOP_STARTUP_ID="outer", XDG_ACTIVATION_TOKEN="outer", I3SOCK="outer")
        args = ["--fullscreen"] if fullscreen else []
        if desktop:
            args.append("--desktop")
        proc = sp.Popen([*WITH_DRIVER, "bash", repo / "scripts/picklede-preview-1080p.sh", *args],
                        cwd=root, env=env, stdin=sp.DEVNULL)
        self.addCleanup(proc.wait, timeout=5)
        self.addCleanup(proc.terminate)
        def ready(_):
            self.assertIsNone(proc.poll(), "Preview exited early")
            return any(root.glob("picklede-interactive.*/runtime/picklede-0.ctl"))
        await_ready(ready, "Preview control socket missing", timeout=15)
        live, = root.glob("picklede-interactive.*")
        env.update(XDG_RUNTIME_DIR=str(live / "runtime"), WAYLAND_DISPLAY="picklede-0")
        def query(deadline=None):
            self.assertIsNone(proc.poll())
            return json.loads(sp.check_output([binary, "--ctl", "query"], env=env,
                                              timeout=stream_timeout(deadline)))
        def mapped(end):
            windows = query(end)["windows"]
            return [w["rect"] for w in windows] == [[0, 30, 960, 1050], [960, 30, 960, 1050]]
        if desktop:
            import gi
            gi.require_version("GdkPixbuf", "2.0")
            from gi.repository import GdkPixbuf
            def strip(x, y, width, end):
                data = sp.check_output([binary, "--ctl", "screenshot", str(x), str(y), str(width), "1"],
                                       env=env, timeout=stream_timeout(end))
                loader = GdkPixbuf.PixbufLoader.new_with_type("png")
                loader.write(data)
                loader.close()
                return loader.get_pixbuf().get_pixels()
            def shortcuts_visible(end):
                return bytes.fromhex("4d2f20") * 4 in strip(820, 1023, 48, end)
            await_ready(shortcuts_visible, "Missing preview icons", timeout=12)
        else:
            await_ready(mapped, "Missing preview tools or 1080p output", timeout=16)
        # Query the test seat explicitly. The preview has its own private runtime.
        ipc, = root.glob("sway-ipc.*.sock")
        self.assertTrue(ipc.is_socket())
        def clients(node):
            if node.get("app_id"):
                yield node
            for child in node["nodes"] + node["floating_nodes"]:
                yield from clients(child)
        def host_window(deadline=None):
            tree = json.loads(sp.check_output(["swaymsg", "-s", ipc, "-r", "-t", "get_tree"],
                                              timeout=stream_timeout(deadline)))
            preview, = clients(tree)
            return preview
        preview = host_window()
        self.assertEqual(bool(preview["fullscreen_mode"]), fullscreen)
        self.assertEqual(preview["app_id"], "org.picklede.Preview")
        state = query()
        self.assertEqual(state["default_layout"], "horizontal")
        self.assertEqual(state["regions"], {"left": [0, 0, 960, 1080], "right": [960, 0, 960, 1080]})
        self.assertFalse(state["xwayland"])
        windows = state["windows"]
        if desktop:
            self.assertEqual(windows, [])
            self.assertEqual(state["panel"]["shortcuts"], "color")
            self.assertEqual(state["wallpaper"], "nightfall")
            def menu(end):
                return session_menu_visible([strip(690, 540, 540, end)])
            # The solid startup background shares Fuzzel's color until the wallpaper is ready.
            await_ready(lambda end: not menu(end), "Missing wallpaper behind the desktop menu", timeout=8)
            os.write(0, b"H")
            await_ready(menu, "Missing desktop menu", timeout=8)
            os.write(0, b"e")
            await_ready(lambda end: not menu(end), "Desktop menu did not close")
            for action in (b"Z", b"Y"):
                os.write(0, action)
                await_ready(lambda end: any(w["title"] == "PickleDE Settings" and not w["floating"]
                                            for w in query(end)["windows"]), "Settings shortcut failed", timeout=12)
                os.write(0, b"e")
                await_ready(lambda end: not query(end)["windows"], "Settings did not close")
            os.write(0, b"U")
            await_ready(lambda end: any("gedit" in w["app_id"].lower() and w["rect"]
                                        for w in query(end)["windows"]), "Editor shortcut failed", timeout=10)
            sp.run([binary, "--ctl", "close"], env=env, check=True, timeout=4)
            await_ready(lambda end: not query(end)["windows"] and shortcuts_visible(end), "Missing desktop after close")
            os.write(0, b"V")
            await_ready(lambda end: any("terminal" in w["app_id"].lower() and w["rect"] == [0, 40, 1920, 1040]
                                        for w in query(end)["windows"]), "Terminal shortcut or work area failed", timeout=10)
            self.assertFalse(shortcuts_visible(None))
            marker = live / "home/ready"
            os.write(0, b"j")
            await_ready(lambda _: marker.exists(), "Shortcut-launched terminal did not receive keys")
            marker.unlink()
            os.write(0, b"Y")
            os.write(0, b"j")
            await_ready(lambda _: marker.exists(), "Covered shortcut intercepted the terminal click")
            self.assertEqual(len(query()["windows"]), 1)
            os.write(0, b"Q")
            self.assertEqual(proc.wait(timeout=8), 0)
            self.assertFalse(live.exists(), "Desktop preview survived session exit")
            return
        self.assertIn("Welcome.md", windows[0]["title"], windows)
        self.assertIn("terminal", windows[1]["app_id"].lower(), windows)
        self.assertEqual(state["workspaces"][0]["focus"], windows[1]["id"])
        # The preview opens its first terminal directly, outside the compositor launch path.
        probe = live / "share/bin/touch"
        probe.write_text("""#!/bin/sh
printf '%s\\n' "$DESKTOP_SESSION" "$XDG_SESSION_DESKTOP" "$XDG_SESSION_TYPE" "$WAYLAND_DISPLAY" \\
    "$DESKTOP_STARTUP_ID$XDG_ACTIVATION_TOKEN$I3SOCK" > "$HOME/preview-session"
exec /usr/bin/touch "$@"
""")
        probe.chmod(0o700)
        marker = live / "home/ready"
        os.write(0, b"j")
        await_ready(lambda _: marker.exists(), "Initial shell did not receive keyboard input")
        self.assertEqual((live / "home/preview-session").read_text().splitlines(),
                         ["PickleDE", "PickleDE", "wayland", "picklede-0", ""])
        marker.unlink()
        actions = (b"a", b"b")
        if not fullscreen and shutil.which("grim"):
            command = (f'[con_id={preview["id"]}] floating enable, border none, '
                       'resize set width 960 px height 540 px, move position 160 px 90 px')
            sp.run(["swaymsg", "-s", ipc, "-q", "-t", "command", command], timeout=3, check=True)
            frame = dict(x=160, y=90, width=960, height=540)
            await_ready(lambda end: host_window(end)["rect"] == frame, "Preview window did not resize")
            # Sway reports the new rect before presenting it. Wait for the launcher at its new origin.
            def resized(end):
                strip = sp.check_output(["grim", "-t", "ppm", "-g", "162,93 28x1", "-"],
                                        env=dict(os.environ, WAYLAND_DISPLAY=host),
                                        timeout=stream_timeout(end))
                return bytes.fromhex("e6b786") * 12 in strip
            await_ready(resized, "Preview frame did not reach the resized window")
            self.assertTrue(mapped(None), "The parent resize changed the virtual desktop")
            actions = (b"[", b"]")
        for i, action in enumerate(actions):
            os.write(0, action)
            await_ready(lambda end: query(end)["workspaces"][0]["focus"] == windows[i]["id"],
                        "Preview tile ignored a click")
        os.write(0, b"j")
        await_ready(lambda _: marker.exists(), "Selected terminal did not receive keyboard input")
        os.write(0, b"i")
        await_ready(lambda end: any(w["title"] == "PickleDE Settings" for w in query(end)["windows"]),
                    "Preview Settings did not open", timeout=10)
        prefs = next(w for w in query()["windows"] if w["title"] == "PickleDE Settings")
        self.assertFalse(prefs["floating"], prefs)
        self.assertFalse(prefs["maximized"], prefs)
        self.assertEqual(query(None)["workspaces"][0]["focus"], prefs["id"])
        self.assertTrue(0 < prefs["rect"][2] < 1920, prefs)
        self.assertGreaterEqual(prefs["rect"][3], 1000)
        os.write(0, b"k")
        await_ready(lambda _: (live / "home/config/picklede/desktop.json").exists(),
                    "Settings escaped the preview profile")
        self.assertFalse(preferences.OPTIONS.exists())
        os.write(0, b"e")
        await_ready(lambda end: len(query(end)["windows"]) == 2, "Settings did not close")
        if fullscreen:
            # A parent desktop can reserve Super shortcuts. Exercise the Waybar exit path too.
            import gi
            gi.require_version("GdkPixbuf", "2.0")
            from gi.repository import GdkPixbuf
            def menu_visible(end):
                data = sp.check_output([binary, "--ctl", "screenshot", "660", "540", "600", "1"],
                                       env=env, timeout=stream_timeout(end))
                loader = GdkPixbuf.PixbufLoader.new_with_type("png")
                loader.write(data)
                loader.close()
                return session_menu_visible([loader.get_pixbuf().get_pixels()])
            await_ready(lambda end: not menu_visible(end), "Terminal still covered by a menu")
            os.write(0, b"X")
            await_ready(menu_visible, "Session did not open the preview menu")
            os.write(0, b"1")
            await_ready(lambda end: not menu_visible(end), "Keep running did not dismiss the menu")
            marker.unlink()
            os.write(0, b"j")
            await_ready(lambda _: marker.exists(), "Keep running did not restore terminal input")
            os.write(0, b"X")
            await_ready(menu_visible, "Session did not reopen the preview menu")
            os.write(0, b"0")
        else:
            os.write(0, b"Q")
        self.assertEqual(proc.wait(timeout=8), 0)
        self.assertFalse(live.exists(), "Preview directory survived session exit")

    def check_private_fullscreen_preview(self):
        self.check_private_preview(fullscreen=True)

    def check_private_desktop_preview(self):
        self.check_private_preview(fullscreen=True, desktop=True)

    @unittest.skipUnless(all(Path("/usr/bin", app).is_file() for app in ("weston-terminal", "waybar")),
                         "Waybar test applications unavailable")
    def check_waybar_widgets(self):
        root = Path.home()
        host = os.environ["PICKLEDE_TEST_HOST"]
        self.assertRegex(host, r"^wayland-[0-7]$")
        self.assertEqual(root, Path(os.environ["XDG_RUNTIME_DIR"]))
        self.assertEqual(preferences.ROOT, root / "config/picklede")
        profile = preferences.ROOT
        profile.mkdir(parents=True)
        for asset in ("waybar.json", "style.css"):
            shutil.copy(SHARE / asset, profile)
        command = f'waybar -c {profile / "waybar.json"} -s {profile / "style.css"}'
        (profile / "config.toml").write_text('focus_on_map=true\n[plugins]\nbar=' + json.dumps(command) + '\n')
        # Generate real streams with an isolated double. Never run a personal monitor, even if present in PATH.
        helper = root / ".local/bin/waybar-sysmon"
        helper.parent.mkdir(parents=True)
        helper.write_text("""#!/bin/sh
if [ -n "$PICKLEDE_TOOLTIP_DELAY$PICKLEDE_CHARTS$PICKLEDE_DENSE_WIDTH" ] || echo "$GTK_MODULES" | grep -q waybar-tooltips; then
    touch "$HOME/leaked-tooltip-environment"
fi
case "$1" in
    volume-*|tibo-open) echo "$1" >> "$HOME/events"; exit 0 ;;
esac
echo $$ > "$HOME/$1.pid"
printf '{"text":"%s","class":"temp-green","tooltip":"sample"}\\n' "$1"
if [ "$1" = volume ] && [ -p "$HOME/volume-updates" ]; then
    exec /bin/cat "$HOME/volume-updates"
fi
exec /bin/sleep 90
""")
        helper.chmod(0o700)
        volume = helper.with_name("wpctl")
        volume.write_text('#!/bin/sh\ncase "$*" in *"5%+") echo volume-up;; *"5%-") echo volume-down;; esac >> "$HOME/events"\n')
        volume.chmod(0o700)
        mixer = helper.with_name("pavucontrol")
        mixer.write_text('#!/bin/sh\necho mixer >> "$HOME/events"\n')
        mixer.chmod(0o700)
        self.assertEqual(preferences.sysmon_program(), str(helper))
        # Redirect both built-in readers to the same offline fixture as the other nine monitors.
        shim = helper.with_name("picklede")
        shim.write_text(f'#!/bin/sh\nif [ "$1" = --network-monitor ]; then exec "{helper}" "$2"; fi\n'
                        f'exec "{ROOT / "bin/picklede"}" "$@"\n')
        shim.chmod(0o700)
        opts = {"hidden_modules": ["network", "bluetooth", "pulseaudio"],
                "panel": {"monitors": list(preferences.MONITORS), "monitor_style": "compact",
                          "workspace_buttons": True}}
        preferences.write_options(opts)
        env = dict(os.environ, WAYLAND_DISPLAY=host, PICKLEDE_PREVIEW_DIR=str(root),
                   GDK_BACKEND="wayland", GTK_A11Y="none", GDK_DEBUG="no-portals", NO_AT_BRIDGE="1",
                   PATH=f"{helper.parent}:{ROOT / 'bin'}:/usr/bin:/bin")

        def launch(*args):
            proc = sp.Popen([*WITH_DRIVER, *args], env=env, stdin=sp.DEVNULL, stdout=sp.DEVNULL)
            self.addCleanup(proc.wait, timeout=4)
            self.addCleanup(proc.terminate)
            return proc

        server = launch("picklede", "--serve", "--nested")
        env["WAYLAND_DISPLAY"] = "picklede-0"
        await_ready(lambda _: (root / "picklede-0.ctl").is_socket(), "Missing private display")

        def ctl(*args, deadline=None):
            self.assertIsNone(server.poll())
            return sp.check_output(["picklede", "--ctl", *args], env=env, timeout=stream_timeout(deadline))

        def state(end):
            return json.loads(ctl("query", deadline=end))

        def first_button(end=None):
            return ctl("screenshot", "1", "2", "15", "24", deadline=end)

        pids = [root / f"{k}.pid" for k in preferences.MONITORS]
        await_ready(lambda _: all(f.exists() and f.stat().st_size for f in pids),
                    "Waybar did not start every selected monitor", timeout=8)
        children = [Path("/proc") / f.read_text().strip() for f in pids]
        launch("weston-terminal", "--shell=/bin/cat")
        await_ready(lambda end: state(end)["workspaces"][0]["focus"] is not None)
        initial = first_button()
        ctl("workspace", "2")
        launch("weston-terminal", "--shell=/bin/cat")
        await_ready(lambda end: state(end)["workspaces"][1]["focus"] is not None and first_button(end) != initial,
                    "No focus change on the first workspace button")
        os.write(0, b"w")
        await_ready(lambda end: state(end)["active"] == 1, "Workspace button did not switch to workspace 1")
        os.write(0, b"~")
        await_ready(lambda end: state(end)["active"] == 2, "Scrolling did not switch back to workspace 2")
        # Move Tibo to the first clickable slot and volume to the exact centre.
        for path in pids:
            path.unlink()
        os.mkfifo(root / "volume-updates", 0o600)
        updates = os.open(root / "volume-updates", os.O_RDWR | os.O_NONBLOCK)
        self.addCleanup(os.close, updates)
        opts["panel"] = {"monitors": ["tibo", "volume"],
                         "positions": {"modules-left": ["custom/tibo"], "modules-center": ["custom/volume"],
                                       "modules-right": ["clock", "tray"]}}
        with patch.dict(os.environ, PATH=env["PATH"]):
            preferences.write_options(opts)
        ctl("reload")
        await_ready(lambda _: not any(p.exists() for p in children), "Old monitor survived bar replacement")
        active = [root / "tibo.pid", root / "volume.pid"]
        await_ready(lambda _: all(f.exists() and f.stat().st_size for f in active), "Missing moved widgets")
        children = [Path("/proc") / f.read_text().strip() for f in active]
        self.assertEqual([f for f in pids if f.exists()], active)
        # A monitor starts before GTK maps the replacement bar. Wait for its text on both targets.
        from gi.repository import GdkPixbuf

        def drawn(end):
            data = ctl("screenshot", "0", "1", "1280", "26", deadline=end)
            loader = GdkPixbuf.PixbufLoader.new_with_type("png")
            loader.write(data)
            loader.close()
            bar = loader.get_pixbuf()
            for x in (3, 633):
                part = bar.new_subpixbuf(x, 0, 14, 26)
                pixels = part.copy().get_pixels()
                if bytes.fromhex("1c1a19") not in pixels or max(pixels) < 180:
                    return False
            return True

        await_ready(drawn, "The moved monitors did not reach the replacement panel")
        events = root / "events"
        for code, event in ((b"w", "tibo-open"), (b"<", "mixer"), (b">", "volume-toggle"),
                            (b"+", "volume-up"), (b"-", "volume-down")):
            os.write(0, code)
            await_ready(lambda _: events.exists() and event in events.read_text().splitlines(),
                        f"Missing action on the moved widget: {event}")
        self.assertEqual(events.read_text().splitlines(), ["tibo-open", "mixer", "volume-toggle", "volume-up", "volume-down"])
        self.assertFalse((root / "leaked-tooltip-environment").exists())
        if (ROOT / "lib/picklede/waybar-tooltips.so").is_file():
            def strip(end=None):
                return ctl("screenshot", "630", "1", "20", "26", deadline=end)

            def hint(end=None):
                return ctl("screenshot", "612", "38", "56", "20", deadline=end)

            os.write(0, b"?")
            await_ready(drawn, "The normal panel colors did not return on pointer leave")
            normal, clear = strip(), hint()
            for _ in range(2):
                os.write(0, b"!")
                await_ready(lambda end: strip(end) != normal, "The monitor did not highlight")
                await_ready(lambda end: hint(end) != clear, "The monitor tooltip did not appear")
                # A stream can briefly lose its details while the pointer stays on the same widget.
                os.write(updates, b'{"text":"volume","class":"temp-green","tooltip":""}\n')
                await_ready(lambda end: hint(end) == clear, "The empty reading left stale details")
                os.write(updates, b'{"text":"volume","class":"temp-green","tooltip":"updated"}\n')
                await_ready(lambda end: hint(end) != clear, "New details required a second pointer entry")
                os.write(0, b"?")
                await_ready(lambda end: strip(end) == normal and hint(end) == clear,
                            "The tooltip or highlight survived pointer leave")
            self.assertEqual(state(None)["active"], 2)
            # Inspect popup roles and dense summaries in a separate GTK 3 client.
            module = ROOT / "lib/picklede/waybar-tooltips.so"
            sp.run(["/usr/bin/python3", "-B", "tests/tooltip_ui.py"], timeout=8, check=True,
                   env=dict(env, GTK_MODULES=str(module), PICKLEDE_TOOLTIP_DELAY="100",
                            PICKLEDE_DENSE_WIDTH="1920", PICKLEDE_CHARTS="1"))
        preferences.write_options({"hidden_modules": opts["hidden_modules"]})
        ctl("reload")
        await_ready(lambda _: not any(p.exists() for p in children), "Disabled monitor process survived reload")
        self.assertEqual(state(None)["active"], 2)

    @unittest.skipUnless(all(Path("/usr/bin", app).is_file() for app in ("weston-terminal", "waybar", "fuzzel")),
                         "Window switcher applications unavailable")
    def check_window_switcher(self):
        root = Path.home()
        host = os.environ["PICKLEDE_TEST_HOST"]
        self.assertRegex(host, r"^wayland-[0-7]$")
        self.assertEqual(root, Path(os.environ["XDG_RUNTIME_DIR"]))
        self.assertTrue((root / host).is_socket())
        env = dict(os.environ, WAYLAND_DISPLAY=host, PATH=f"{ROOT / 'bin'}:/usr/bin:/bin",
                   GDK_BACKEND="wayland", GDK_DEBUG="no-portals", GTK_A11Y="none", NO_AT_BRIDGE="1",
                   XDG_CONFIG_HOME=str(root / "config"), XDG_CACHE_HOME=str(root / "cache"))
        cfg = root / "config/picklede"
        cfg.mkdir(parents=True)
        shutil.copy(SHARE / "fuzzel.ini", cfg)
        bindings = tomllib.loads((SHARE / "config.toml").read_text())["bindings"]
        self.assertEqual(bindings["Super+Tab"], "exec picklede-tools windows")
        (cfg / "config.toml").write_text('focus_on_map=true\n[bindings]\n"Super+Tab"='
                                         + json.dumps(bindings["Super+Tab"]) + "\n")
        panel = json.loads((SHARE / "waybar.json").read_text())
        panel.update({"modules-left": ["custom/workspace"], "modules-center": [], "modules-right": []})
        path = cfg / "waybar.json"
        path.write_text(json.dumps(panel))
        def spawn(*args):
            proc = sp.Popen([*WITH_DRIVER, *args], env=env, stdin=sp.DEVNULL, stdout=sp.DEVNULL)
            self.addCleanup(proc.wait, timeout=3)
            self.addCleanup(proc.terminate)
            return proc
        server = spawn("picklede", "--serve", "--nested")
        env["WAYLAND_DISPLAY"] = "picklede-0"
        await_ready(lambda _: (root / "picklede-0.ctl").is_socket(), "Missing switcher compositor")
        def ctl(*args, deadline=None):
            self.assertIsNone(server.poll())
            return sp.check_output(["picklede", "--ctl", *args], env=env, timeout=stream_timeout(deadline))
        def snapshot(end=None):
            return json.loads(ctl("query", deadline=end))
        def region(end=None):
            return ctl("screenshot", "400", "335", "480", "50", deadline=end)
        spawn("waybar", "-c", path, "-s", SHARE / "style.css")
        shell = root / "needle-shell"
        shell.write_text('#!/bin/sh\nprintf "\\033]0;Needle\\007"\nread -r line\ntouch "$HOME/received"\nexec cat\n')
        shell.chmod(0o700)
        spawn("weston-terminal", f"--shell={shell}")
        await_ready(lambda end: any("Needle" in w["title"] and w["rect"] and w["rect"][1] == 30
                                    for w in snapshot(end)["windows"]), "Missing named terminal or panel", timeout=8)
        target = snapshot()["windows"][0]["id"]
        ctl("scratchpad", "hide")
        ctl("workspace", "3")
        spawn("weston-terminal", "--shell=/bin/cat")
        await_ready(lambda end: len(snapshot(end)["windows"]) == 2, "Missing second terminal")
        self.cancel_menu_shortcut(b"W", region)
        current = snapshot()
        self.assertEqual(current["active"], 3)
        self.assertTrue(next(w for w in current["windows"] if w["id"] == target)["scratchpad"])
        before = region()
        os.write(0, b"q")
        await_ready(lambda end: region(end) != before, "Right-click did not open the window switcher")
        os.write(0, b"n")
        def recalled(end):
            state = snapshot(end)
            return (state["active"] == 1 and state["workspaces"][0]["focus"] == target and
                    any(w["id"] == target and w["rect"] and not w["scratchpad"] for w in state["windows"]))
        await_ready(recalled, "Fuzzel did not recall the matching scratchpad window")
        os.write(0, b"0")
        await_ready(lambda _: (root / "received").exists(), "Recalled terminal did not receive keyboard focus")

    @unittest.skipUnless(shutil.which("grim"), "Grim unavailable")
    def check_pointer_cursor(self):
        try:
            import gi
            gi.require_version("Gtk", "4.0")
            gi.require_version("Gdk", "4.0")
            gi.require_version("GdkPixbuf", "2.0")
        except (ImportError, ValueError):
            self.skipTest("GTK 4 unavailable")
        host = os.environ["PICKLEDE_TEST_HOST"]
        self.assertRegex(host, r"^wayland-[0-7]$")
        root = Path.home()
        self.assertTrue((root / host).is_socket())
        binary = ROOT / "bin/picklede"
        parent = dict(os.environ, WAYLAND_DISPLAY=host)
        server = sp.Popen([*WITH_DRIVER, binary, "--serve", "--nested"], env=parent)
        self.addCleanup(server.wait, timeout=4)
        self.addCleanup(server.terminate)
        await_ready(lambda _: (root / "picklede-0.ctl").is_socket(), "Missing nested compositor")
        os.environ.update(WAYLAND_DISPLAY="picklede-0", GDK_BACKEND="wayland", GSK_RENDERER="cairo",
                          GDK_DEBUG="no-portals", GTK_A11Y="none")
        from gi.repository import Gtk, Gdk, GLib, GdkPixbuf
        window = Gtk.Window()
        self.addCleanup(window.destroy)
        color = bytes.fromhex("a14273")
        texture = Gdk.MemoryTexture.new(12, 9, Gdk.MemoryFormat.R8G8B8A8,
                                        GLib.Bytes.new((color + bytes([255])) * 108), 48)
        cursor = Gdk.Cursor.new_from_texture(texture, 4, 3, None)
        window.set_cursor(cursor)
        window.present()
        context = GLib.MainContext.default()

        def pump():
            self.assertIsNone(server.poll())
            for _ in range(32):
                if not context.iteration(False):
                    break
            window.get_display().flush()

        def read(deadline):
            pump()
            data = sp.check_output(["grim", "-c", "-t", "ppm", "-g", "300,340 40x40", "-"],
                                   env=parent, timeout=stream_timeout(deadline))
            pixels = data.split(b"\n", 3)[-1]
            self.assertEqual(len(pixels), 40 * 40 * 3)
            return pixels

        def desktop():
            data = sp.check_output([binary, "--ctl", "screenshot", "300", "340", "40", "40"], timeout=3)
            loader = GdkPixbuf.PixbufLoader.new_with_type("png")
            loader.write(data)
            loader.close()
            pixels = loader.get_pixbuf().get_pixels()
            self.assertEqual(len(pixels), 40 * 40 * 3)
            return pixels

        def mapped(_):
            pump()
            return window.get_mapped()

        await_ready(mapped, "Missing GTK window")
        os.write(0, b"a")
        await_ready(lambda end: read(end).count(color) == 108, "Missing client cursor")
        pixels = read(None)
        self.assertEqual(pixels.index(color) // 3, 17 * 40 + 16, "Wrong cursor hotspot")
        background = desktop()
        self.assertEqual(background.count(color), 0, "Cursor leaked into the desktop framebuffer")
        window.set_cursor_from_name("none")
        await_ready(lambda end: read(end) == background, "Cursor still visible")
        window.set_cursor(cursor)
        await_ready(lambda end: read(end).count(color) == 108, "Client cursor did not return")
        oversized = Gdk.MemoryTexture.new(257, 9, Gdk.MemoryFormat.R8G8B8A8,
                                          GLib.Bytes.new((color + bytes([255])) * (257 * 9)), 257 * 4)
        window.set_cursor(Gdk.Cursor.new_from_texture(oversized, 0, 0, None))
        arrow = bytes.fromhex("101010")
        await_ready(lambda end: arrow in read(end), "Oversized cursor did not fall back")
        window.set_cursor(cursor)
        await_ready(lambda end: read(end).count(color) == 108, "Cursor did not recover")
        sp.run([binary, "--ctl", "workspace", "2"], check=True, timeout=3)
        await_ready(lambda end: arrow in read(end), "Default cursor did not return")
        sp.run([binary, "--ctl", "workspace", "1"], check=True, timeout=3)
        await_ready(lambda end: read(end).count(color) == 108, "Cursor did not follow the focused window")

    @unittest.skipUnless(shutil.which("weston-eventdemo"), "Weston event client unavailable")
    def check_pointer_scroll(self):
        host = os.environ["PICKLEDE_TEST_HOST"]
        self.assertRegex(host, r"^wayland-[0-7]$")
        root = Path.home()
        self.assertTrue((root / host).is_socket())
        binary = ROOT / "bin/picklede"
        env = dict(os.environ, WAYLAND_DISPLAY=host)
        server = sp.Popen([*WITH_DRIVER, binary, "--serve", "--nested"], env=env)
        self.addCleanup(server.wait, timeout=4)
        self.addCleanup(server.terminate)
        await_ready(lambda _: (root / "picklede-0.ctl").is_socket(), "Missing nested compositor")
        trace = root / "scroll.log"
        with trace.open("wb") as log:
            client = sp.Popen([*WITH_DRIVER, "weston-eventdemo"], stderr=log, stdout=sp.DEVNULL,
                              env=dict(env, WAYLAND_DISPLAY="picklede-0", WAYLAND_DEBUG="client"))
        self.addCleanup(client.wait, timeout=4)
        self.addCleanup(client.terminate)

        def events():
            self.assertIsNone(server.poll())
            self.assertIsNone(client.poll())
            return [line for line in trace.read_text().splitlines() if "wl_pointer@" in line]

        await_ready(lambda _: any(".enter(" in line for line in events()), "Client never received pointer focus")
        os.write(0, b"g")
        await_ready(lambda _: sum(".axis(" in line for line in events()) >= 2, "Missing scroll events")
        data = "\n".join(events())
        self.assertIn(".axis_source(0)", data)
        self.assertTrue(".axis_discrete(0, 1)" in data or ".axis_value120(0, 120)" in data, data)
        self.assertIn(".axis_source(1)", data)
        await_ready(lambda _: any(".axis_stop(" in line and ", 1)" in line for line in events()),
                    "Missing touchpad stop")

    def terminal_focus(self, tabbed):
        host = os.environ["PICKLEDE_TEST_HOST"]
        self.assertRegex(host, r"^wayland-[0-7]$")
        root = Path.home()
        binary = ROOT / "bin/picklede"
        env = dict(os.environ, WAYLAND_DISPLAY=host, PICKLEDE_OUTPUT_SIZE="1920x1080",
                   GDK_BACKEND="wayland", GDK_DEBUG="no-portals", GTK_A11Y="none", NO_AT_BRIDGE="1")

        def spawn(*args):
            child = sp.Popen([*WITH_DRIVER, *args], env=env, stdin=sp.DEVNULL, stdout=sp.DEVNULL)
            self.addCleanup(child.wait, timeout=3)
            self.addCleanup(child.terminate)
            return child

        config = root / "terminal.toml"
        config.write_text('default_layout="tabbed"\ntab_height=28\nfocus_on_map=true' if tabbed else "")
        server = spawn(binary, "--serve", "--nested", "--config", config)
        env["WAYLAND_DISPLAY"] = "picklede-0"
        def snapshot(deadline):
            self.assertIsNone(server.poll())
            return json.loads(sp.check_output([binary, "--ctl", "query"], env=env,
                                              timeout=stream_timeout(deadline)))
        await_ready(lambda _: (root / "picklede-0.ctl").is_socket(), "Missing compositor")
        if tabbed:
            panel = root / "waybar.json"
            panel.write_text('{"layer":"top","height":30,"modules-left":["clock"]}')
            spawn("waybar", "-c", panel, "-s", SHARE / "style.css")
            spawn("swaybg", "-c", "#1c1a19")
            spawn("gedit", "--standalone")
            def editor_ready(end):
                windows = snapshot(end)["windows"]
                return len(windows) == 1 and windows[0]["rect"] == [0, 58, 1920, 1022]
            await_ready(editor_ready, "Missing editor, Waybar or tab strip", timeout=12)
        for index in range(2):
            if tabbed and index == 0:
                continue
            shell = root / f"shell-{index}"
            shell.write_text(f'#!/bin/sh\nwhile read -r line; do echo y >> "$HOME/entered-{index}"; done\n')
            shell.chmod(0o700)
            spawn("/usr/bin/weston-terminal", f"--shell={shell}", "--font-size=14")
            await_ready(lambda end: len(snapshot(end)["windows"]) == index + 1,
                        f"Terminal {index} failed to map", timeout=8)
        windows = snapshot(None)["windows"]
        if tabbed:
            self.assertEqual([w["rect"] for w in windows], [None, [0, 58, 1920, 1022]])
            def strip():
                return sp.check_output([binary, "--ctl", "screenshot", "0", "30", "960", "28"],
                                       env=env, timeout=4)
            entered = root / "entered-1"
            os.write(0, b"0")
            await_ready(lambda _: entered.exists() and entered.read_text() == "y\n",
                        "New terminal did not get keyboard focus")
            before = strip()
            os.write(0, b"A")
            await_ready(lambda end: snapshot(end)["windows"][0]["rect"], "Editor tab ignored click")
            self.assertTrue(strip() != before, "Background obscured the active tab")
            os.write(0, b"B")
            await_ready(lambda end: snapshot(end)["windows"][1]["rect"], "Terminal tab ignored click")
            os.write(0, b"0")
            await_ready(lambda _: entered.read_text() == "y\ny\n", "Reactivated terminal lost keyboard input")
            os.write(0, b"w0")
            await_ready(lambda _: entered.read_text() == "y\ny\ny\n", "Clicking Waybar stole terminal input")
            return
        self.assertEqual([w["rect"] for w in windows], [[0, 0, 960, 1080], [960, 0, 960, 1080]])
        for index, action in enumerate((b"a", b"b")):
            os.write(0, action)
            await_ready(lambda end: snapshot(end)["workspaces"][0]["focus"] == windows[index]["id"],
                        f"Click did not focus terminal {index}")
            os.write(0, b"0")
            await_ready(lambda _: (root / f"entered-{index}").exists(),
                        f"Terminal {index} did not receive Return")
        sp.run([binary, "--ctl", "floating"], env=env, check=True, timeout=4)
        self.assertEqual(snapshot(None)["windows"][1]["rect"], [480, 270, 960, 540])

    def test_busy_tray_context_cannot_starve_pixel_checks(self):
        context = Mock()
        context.pending.return_value = True
        samples = Mock(side_effect=[b"empty", b"icon", b"empty"])
        def dispatch(_):
            if context.iteration.call_count > 8:
                self.fail("Pending callbacks prevented the next tray sample")
            return True
        context.iteration.side_effect = dispatch
        with patch.object(settings, "GLib") as glib, patch.object(settings.dbus, "SessionBus"), \
             patch(__name__ + ".TrayItem"):
            glib.MainContext.default.return_value = context
            self.check_tray(samples)
        self.assertEqual(samples.call_count, 3)
        self.assertGreaterEqual(context.iteration.call_count, 2)

    def check_tray(self, pixels):
        dbus = settings.dbus
        context = settings.GLib.MainContext.default()
        empty = pixels(None)
        def wait_for_icon(visible):
            def ready(deadline):
                # A continuously ready GLib source must not starve the screenshot or deadline.
                context.iteration(False)
                return (pixels(deadline) != empty) == visible
            await_ready(ready, f"Tray failed to reach visibility {visible}")
        bus = dbus.SessionBus(private=True)
        bus.set_exit_on_disconnect(False)
        try:
            item = TrayItem(bus)
            watcher = bus.get_object("org.kde.StatusNotifierWatcher", "/StatusNotifierWatcher",
                                     introspect=False)
            watcher.RegisterStatusNotifierItem("/StatusNotifierItem",
                dbus_interface="org.kde.StatusNotifierWatcher", timeout=3)
            wait_for_icon(True)
        finally:
            bus.close()
        wait_for_icon(False)

    @unittest.skipUnless(all(Path(p).is_file() for p in ("/usr/bin/pipewire", "/usr/bin/pw-dump",
                         "/usr/libexec/xdg-desktop-portal-wlr")), "PipeWire and portal backend unavailable")
    def test_private_portal_stream(self):
        dbus = settings.dbus
        bus = dbus.SessionBus()
        frontend = dbus.service.BusName("org.freedesktop.portal.Desktop", bus, do_not_queue=True)
        service = "org.freedesktop.impl.portal.desktop.wlr"
        self.assertFalse(has_owner(bus, service))
        folder = Path.home() / "config/xdg-desktop-portal-wlr"
        folder.mkdir(parents=True, exist_ok=True)
        backgrounds = Path("/usr/bin/swaybg").is_file()
        host = os.getenv("PICKLEDE_TEST_HOST")
        if host and not (backgrounds and Path("/usr/bin/slurp").is_file()):
            self.skipTest("Real chooser requires slurp and swaybg")
        output = "HEADLESS-2" if backgrounds else "HEADLESS-1"
        if host:
            (folder / "config").write_text("[screencast]\nmax_fps=5\n")
        else:
            chooser = folder / "chooser"
            chooser.write_text('#!/bin/sh\ncat > "$HOME/offered"\n'
                               'if [ -f "$HOME/selected" ]; then cat "$HOME/selected"; fi\n')
            chooser.chmod(0o700)
            (folder / "config").write_text(f"[screencast]\nchooser_type=dmenu\nmax_fps=5\nchooser_cmd={chooser}\n")
        path = Path.home() / "stream.toml"
        path.write_text("[plugins]\nscreencast='/usr/libexec/xdg-desktop-portal-wlr'\n")
        env = dict(os.environ, PIPEWIRE_RUNTIME_DIR=str(Path.home()), PIPEWIRE_REMOTE="picklede-test",
                   XDG_CURRENT_DESKTOP="PickleDE", LIBGL_ALWAYS_SOFTWARE="1")
        def spawn(*cmd):
            proc = sp.Popen([*WITH_DRIVER, *cmd], env=env, stdin=sp.DEVNULL, stdout=sp.DEVNULL)
            def stop():
                proc.terminate()
                try:
                    proc.wait(timeout=2)
                except sp.TimeoutExpired:
                    proc.kill()
                    proc.wait(timeout=2)
            self.addCleanup(stop)
            return proc
        media = spawn("/usr/bin/pipewire", "-c", str(Path("tests/pipewire.conf").resolve()))
        await_ready(lambda _: (Path.home() / "picklede-test").is_socket())
        binary = str(ROOT / "bin/picklede")
        if host:
            self.assertEqual(Path.home(), Path(os.environ["XDG_RUNTIME_DIR"]))
            self.assertRegex(host, r"^wayland-[0-7]$")
            self.assertTrue((Path.home() / host).is_socket())
            # Import only the session menu and revoke shortcuts into the private compositor.
            bindings = tomllib.loads((SHARE / "config.toml").read_text())["bindings"]
            with path.open("a") as config:
                config.write("[bindings]\n")
                for key in ("Super+Shift+Escape", "Super+Shift+p"):
                    config.write(f'"{key}"={json.dumps(bindings[key])}\n')
            theme = Path.home() / "config/picklede"
            theme.mkdir(parents=True)
            (theme / "fuzzel.ini").write_bytes((SHARE / "fuzzel.ini").read_bytes())
            env["PATH"] = f"{ROOT / 'bin'}:/usr/bin:/bin"
            env["WAYLAND_DISPLAY"] = host
            server = spawn(binary, "--serve", "--nested", "--config", str(path))
        else:
            server = spawn(binary, "--serve", "--config", str(path))
        daemon = dbus.Interface(bus.get_object("org.freedesktop.DBus", "/org/freedesktop/DBus",
                                               introspect=False), "org.freedesktop.DBus")
        await_ready(lambda end: daemon.NameHasOwner(service, timeout=stream_timeout(end)))
        env["WAYLAND_DISPLAY"] = "picklede-0"
        if backgrounds:
            sp.run([binary, "--ctl", "outputs", "2", "horizontal"], check=True, timeout=4, env=env)
            def samples(deadline=None):
                return {sp.check_output([binary, "--ctl", "screenshot", x, "10", "1", "1"],
                                        env=env, timeout=stream_timeout(deadline)) for x in ("10", "1290")}
            blank = samples()
            spawn("/usr/bin/swaybg", "-o", "HEADLESS-1", "-c", "#ff0000",
                  "-o", "HEADLESS-2", "-c", "#0000ff")
            await_ready(lambda end: len(samples(end) - blank) == 2)
        if host:
            def strips(deadline=None, y=48):
                timeout = stream_timeout(deadline, 3)
                png = sp.check_output([binary, "--ctl", "screenshot", "0", str(y), "2560", "1"],
                                      env=env, timeout=timeout)
                return output_strips(png)
            original = strips()
            self.assertTrue(original == [b"\xff\0\0" * 1280, b"\0\0\xff" * 1280],
                            "Missing red and blue output backgrounds")
            def choose(token, started, reply):
                def changed(deadline):
                    return [a != b for a, b in zip(original, strips(deadline))]
                drive_selection(token, started, changed, reply,
                                lambda: os.write(0, b"e" if token == "declined" else b"c"))
            self.drive_chooser = choose
        def share(mode):
            sp.run([binary, "--ctl", "share", mode], check=True, timeout=4, env=env)
        share("start")
        owner = daemon.GetNameOwner(service, timeout=4)
        def backend_replaced(deadline):
            try:
                return daemon.GetNameOwner(service, timeout=stream_timeout(deadline)) != owner
            except dbus.DBusException as error:
                if error.get_dbus_name() == "org.freedesktop.DBus.Error.NameHasNoOwner":
                    return False
                raise
        portal = bus.get_object(service, "/org/freedesktop/portal/desktop", introspect=False)
        cast = dbus.Interface(portal, "org.freedesktop.impl.portal.ScreenCast")
        request = "/org/freedesktop/portal/desktop/request/picklede/"
        session = "/org/freedesktop/portal/desktop/session/picklede/"
        def call(token, name, *args, options=None, expected=0):
            handle = dbus.ObjectPath(request + token + "_" + name)
            if host and name == "SelectSources":
                # Submit before sending input. Keep the test thread available for readiness checks.
                replies = []
                errors = []
                started = time.monotonic()
                cast.SelectSources(handle, dbus.ObjectPath(session + token), "org.picklede.Test",
                                   dbus.Dictionary(options, signature="sv"), timeout=SELECTION_TIMEOUT,
                                   reply_handler=lambda code, data: replies.append((code, data)),
                                   error_handler=errors.append)
                def received():
                    if errors:
                        return errors[0]
                    return replies[0][0] if replies else None
                self.drive_chooser(token, started, received)
                reply, result = replies[0]
                self.assertEqual(reply, expected, token)
                return result
            reply, result = getattr(cast, name)(handle, dbus.ObjectPath(session + token),
                "org.picklede.Test", *args, dbus.Dictionary(options or {}, signature="sv"), timeout=4)
            self.assertEqual(reply, expected, name)
            return result
        def nodes(deadline=None):
            objects = pipewire_objects(sp.check_output(["pw-dump"], env=env, timeout=stream_timeout(deadline, 3)))
            return {o["id"] for o in objects if o["type"] == "PipeWire:Interface:Node"}
        options = {"types": dbus.UInt32(1), "cursor_mode": dbus.UInt32(1), "persist_mode": dbus.UInt32(0)}
        initial = nodes()
        call("declined", "CreateSession")
        call("declined", "SelectSources", options=options, expected=1)
        if not host:
            offered = (Path.home() / "offered").read_text().splitlines()
            self.assertCountEqual(offered, ["HEADLESS-1", "HEADLESS-2"] if backgrounds else ["HEADLESS-1"])
        self.assertEqual(nodes(), initial)
        if not host:
            (Path.home() / "selected").write_text(output + "\n")
        call("allowed", "CreateSession")
        call("allowed", "SelectSources", options=options)
        streams = call("allowed", "Start", "")["streams"]
        self.assertEqual(len(streams), 1)
        node, properties = streams[0]
        self.assertEqual(tuple(properties["position"]), (1280 if backgrounds else 0, 0))
        self.assertEqual(tuple(properties["size"]), (1280, 720))
        self.assertIn(node, nodes())
        # Load only PipeWire and basic stream elements. No device providers or session manager.
        consumer = None
        plugins = list(Path("/usr/lib").glob("*/gstreamer-1.0/libgstpipewire.so"))
        if plugins and Path("/usr/bin/gst-launch-1.0").is_file():
            directory = Path.home() / "gst"
            directory.mkdir()
            for lib in ("libgstpipewire.so", "libgstcoreelements.so"):
                (directory / lib).symlink_to(plugins[0].parent / lib)
            env.update(GST_PLUGIN_SYSTEM_PATH_1_0=str(directory), GST_REGISTRY_1_0=str(directory / "registry"))
            raw = Path.home() / "frame"
            consumer = spawn("gst-launch-1.0", "-q", "pipewiresrc", f"path={node}", "num-buffers=10",
                             "!", "video/x-raw,width=1280,height=720",
                             "!", "filesink", "buffer-mode=unbuffered", f"location={raw}")
            def ports(deadline=None):
                objects = pipewire_objects(sp.check_output(["pw-dump"], env=env, timeout=stream_timeout(deadline, 3)))
                return {o["info"]["direction"]:o["id"] for o in objects
                        if o["type"] == "PipeWire:Interface:Port"}
            await_ready(lambda end: len(ports(end)) == 2)
            ids = ports()
            sp.run(["pw-link", str(ids["output"]), str(ids["input"])], env=env, check=True, timeout=3)
            frame_size = 1280 * 720 * 4
            await_ready(lambda _: raw.exists() and raw.stat().st_size >= frame_size)
            with raw.open("rb") as stream:
                frame = stream.read(frame_size)
            # Check every BGR pixel. The unused XRGB padding byte can vary.
            expected = b"\xff\0\0" if backgrounds else b"\0\0\0"
            for index, value in enumerate(expected):
                self.assertTrue(frame[index::4] == bytes([value]) * (1280 * 720),
                                f"Incorrect channel {index} from {output}")
            self.assertIsNone(consumer.poll())
        if host:
            def sharing(deadline=None):
                result = sp.check_output([binary, "--ctl", "query"], env=env, timeout=stream_timeout(deadline))
                return json.loads(result)["sharing"]
            self.assertTrue(sharing())
            os.write(0, b"s")
            await_ready(lambda end: not sharing(end))
        else:
            share("stop")
        await_ready(lambda end: node not in nodes(end))
        await_ready(backend_replaced)
        if consumer:
            consumer.terminate()
            consumer.wait(timeout=3)
        await_ready(lambda end: nodes(end) == initial)

        # Keep a second session open while reapplying, rejecting and changing the layout.
        if host:
            # The pointer remains at three quarters of the parent surface throughout.
            for n in ("1", "2"):
                sp.run([binary, "--ctl", "outputs", n, "horizontal"], check=True, timeout=4, env=env)
            await_ready(lambda end: strips(end) == original)
        owner = daemon.GetNameOwner(service, timeout=4)
        portal = bus.get_object(service, "/org/freedesktop/portal/desktop", introspect=False)
        cast = dbus.Interface(portal, "org.freedesktop.impl.portal.ScreenCast")
        if host and Path("/usr/bin/fuzzel").is_file():
            # Cancel once, then opt in. The pointer must stay still through both menus.
            def menu_visible(deadline):
                return session_menu_visible(strips(deadline, 350))
            def background_visible(deadline):
                return strips(deadline, 350) == original
            await_ready(background_visible)
            for answer in (b"e", b"1"):
                self.assertFalse(sharing())
                os.write(0, b"m")
                await_ready(menu_visible)
                os.write(0, answer)
                await_ready(background_visible)
                if answer == b"e":
                    self.assertFalse(sharing())
                    self.assertEqual(nodes(), initial)
            await_ready(sharing)
        else:
            share("start")
        call("resize", "CreateSession")
        call("resize", "SelectSources", options=options)
        resized_node, resized_props = call("resize", "Start", "")["streams"][0]
        self.assertEqual(tuple(resized_props["position"]), (1280 if backgrounds else 0, 0))
        count = "2" if backgrounds else "1"
        def configure(n):
            return sp.run([binary, "--ctl", "outputs", n, "horizontal"], env=env,
                          capture_output=True, timeout=4)
        configure(count).check_returncode()
        self.assertNotEqual(configure("0").returncode, 0)
        self.assertEqual(daemon.GetNameOwner(service, timeout=4), owner)
        self.assertIn(resized_node, nodes())
        configure("1" if backgrounds else "2").check_returncode()
        await_ready(lambda end: nodes(end) == initial)
        await_ready(backend_replaced)
        snapshot = json.loads(sp.check_output([binary, "--ctl", "query"], env=env, timeout=4))
        self.assertFalse(snapshot["sharing"])
        configure(count).check_returncode()
        if host:
            await_ready(lambda end: strips(end) == original)

        frontend_path = Path("/usr/libexec/xdg-desktop-portal")
        descriptor = Path("/usr/share/xdg-desktop-portal/portals/wlr.portal")
        if frontend_path.is_file() and descriptor.is_file():
            # Release the test frontend and route a public request through the packaged config.
            del frontend
            name = "org.freedesktop.portal.Desktop"
            self.assertFalse(has_owner(bus, name))
            directory = STAGE / "usr/share/xdg-desktop-portal"
            (directory / descriptor.name).symlink_to(descriptor)
            env.update(XDG_DESKTOP_PORTAL_DIR=str(directory), XDG_DATA_DIRS=str(directory.parent),
                       XDG_CONFIG_DIRS=str(Path.home() / "config"), XDG_DATA_HOME=str(Path.home() / "data"),
                       GSETTINGS_SCHEMA_DIR="/usr/share/glib-2.0/schemas",
                       GIO_USE_VFS="local", GDK_BACKEND="wayland", GTK_A11Y="none", NO_AT_BRIDGE="1")
            app = spawn(str(frontend_path))
            await_ready(lambda end: daemon.NameHasOwner(name, timeout=stream_timeout(end)))
            share("start")
            self.check_public_cast(bus, name, nodes, output)
            await_ready(lambda end: nodes(end) == initial)
            share("stop")
            self.assertIsNone(app.poll())
        self.assertIsNone(media.poll())
        self.assertIsNone(server.poll())

    def check_public_cast(self, bus, name, nodes, output):
        dbus = settings.dbus
        obj = bus.get_object(name, "/org/freedesktop/portal/desktop", introspect=False)
        portal = dbus.Interface(obj, "org.freedesktop.portal.ScreenCast")
        context = settings.GLib.MainContext.default()
        responses = {}
        def response(code, result, path):
            responses[path] = code, result
        signal = bus.add_signal_receiver(response, "Response", "org.freedesktop.portal.Request",
                                         bus_name=name, path_keyword="path")
        self.addCleanup(signal.remove)
        def request(method, *args, **options):
            options["handle_token"] = method.lower()
            interactive = method == "SelectSources" and hasattr(self, "drive_chooser")
            started = time.monotonic()
            handle = getattr(portal, method)(*args, dbus.Dictionary(options, signature="sv"),
                                             timeout=SELECTION_TIMEOUT if interactive else 5)
            if interactive:
                self.drive_chooser("public", started, lambda: responses[handle][0] if handle in responses else None)
            else:
                def ready(_):
                    context.iteration(False)
                    return handle in responses
                await_ready(ready)
            code, result = responses.pop(handle)
            self.assertEqual(code, 0, method)
            return result
        result = request("CreateSession", session_handle_token="public")
        session = dbus.ObjectPath(result["session_handle"])
        # Only allow the private portal to remember this choice for the requesting process.
        request("SelectSources", session, types=dbus.UInt32(1), cursor_mode=dbus.UInt32(1),
                persist_mode=dbus.UInt32(1))
        streams = request("Start", session, "")["streams"]
        self.assertEqual(len(streams), 1)
        node, properties = streams[0]
        self.assertIn(node, nodes())
        self.assertEqual(tuple(properties["position"]), (1280 if output == "HEADLESS-2" else 0, 0))
        remote = portal.OpenPipeWireRemote(session, dbus.Dictionary({}, signature="sv"), timeout=4)
        with socket.socket(fileno=remote.take()) as connection:
            self.assertEqual(connection.getpeername(), str(Path.home() / "picklede-test"))
        obj = bus.get_object(name, session, introspect=False)
        dbus.Interface(obj, "org.freedesktop.portal.Session").Close(timeout=4)

    @unittest.skipUnless(Path("/usr/bin/sway").is_file(), "Sway unavailable")
    def test_login_with_headless_seat_and_private_display_service(self):
        config = Path.home() / "config/picklede/config.toml"
        config.parent.mkdir(parents=True, exist_ok=True)
        config.write_text("[plugins]\nsettings='picklede-settings'\n")
        self.addCleanup(config.unlink)
        saved = settings.display_file()
        saved.write_text("null")
        self.addCleanup(saved.unlink)
        activation = ROOT / "bin/dbus-update-activation-environment"
        # Check the private bus while the synchronous activation command still blocks startup.
        activation.write_text(f"""#!/usr/bin/python3
import dbus, os, sys, json
from pathlib import Path
values = {{key: os.getenv(key) for key in sys.argv[1:] if not key.startswith("--")}}
(Path.home() / "activation-values").write_text(json.dumps(values))
bus = dbus.bus.BusConnection(os.environ["DBUS_SESSION_BUS_ADDRESS"])
owned = bus.call_blocking("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus",
                          "NameHasOwner", "s", ({settings.MUTTER!r},), timeout=2)
(Path.home() / "display-during-activation").write_text("owned" if owned else "absent")
""")
        activation.chmod(0o700)
        # The Sway process can exit before the session script finishes its EXIT trap.
        entry = Path.home() / "login-test"
        entry.write_text('#!/bin/sh\n"$HOME/opt/PickleDE/bin/picklede-session" "$@"\n'
                         'printf "%s\\n" "$?" > "$HOME/session-status"\n')
        entry.chmod(0o700)
        status = Path.home() / "session-status"
        host = Path.home() / "host.conf"
        host.write_text("output HEADLESS-1 mode 1920x1080\n" +
                        (SHARE / "host.conf").read_text().replace("/opt/PickleDE/bin/picklede-session", str(entry)))
        env = dict(os.environ, WLR_BACKENDS="headless", WLR_HEADLESS_OUTPUTS="1",
                   WLR_RENDERER="pixman", LIBGL_ALWAYS_SOFTWARE="1", WLR_LIBINPUT_NO_DEVICES="1",
                   XDG_CURRENT_DESKTOP="PickleDE", XDG_SESSION_TYPE="wayland",
                   PATH=str(ROOT / "bin") + ":/usr/bin:/bin")
        bus = settings.dbus.SessionBus()
        name = settings.MUTTER
        self.assertFalse(has_owner(bus, name))
        log = Path.home() / "private-seat.log"
        with log.open("wb") as errors:
            proc = sp.Popen([*WITH_DRIVER, "/usr/bin/sway", "--config", host], env=env, stderr=errors)
        try:
            def display_ready(end):
                self.assertIsNone(proc.poll(), "Private Sway exited before DisplayConfig startup")
                return has_owner(bus, name, end)
            await_ready(display_ready, "Private login did not publish DisplayConfig", timeout=7.5)
            # An implicit Introspect call has its own timeout before the first display query.
            obj = bus.get_object(name, "/org/gnome/Mutter/DisplayConfig", introspect=False)
            display = settings.dbus.Interface(obj, name)
            serial, heads, logical, props = display.GetCurrentState(timeout=3)
            self.assertEqual((Path.home() / "display-during-activation").read_text(), "absent",
                             "DisplayConfig advertised before activation finished")
            self.assertEqual(json.loads((Path.home() / "activation-values").read_text()), {
                "WAYLAND_DISPLAY": "picklede-0", "XDG_CURRENT_DESKTOP": "PickleDE",
                "XDG_SESSION_DESKTOP": "PickleDE", "XDG_SESSION_TYPE": "wayland",
                "DESKTOP_SESSION": "PickleDE",
            })
            self.assertEqual(len(heads), 1)
            self.assertEqual(logical[0][2], 1)
            before = json.loads(sp.check_output([ROOT / "bin/picklede", "--ctl", "query"],
                                env=dict(env, WAYLAND_DISPLAY="picklede-0"), timeout=3))
            self.assertEqual([(item["width"], item["height"]) for item in before["outputs"]], [(1920, 1080)])
            config = [(0, i * 1080, 1.0, 0, i == 0, [(f"HEADLESS-{i+1}", "1920x1080@60", {})]) for i in range(2)]
            display.ApplyMonitorsConfig(serial, 1, config, {}, signature=APPLY_MONITORS, timeout=3)
            result = display.GetCurrentState(timeout=3)
            self.assertEqual(result[2][1][1], 1080)
            # Only address the private headless host started by this test.
            ipc = Path.home() / f"sway-ipc.{os.getuid()}.{proc.pid}.sock"
            self.assertTrue(ipc.is_socket())
            def mapped(node):
                if node.get("app_id") == "org.picklede.Session":
                    return node["visible"] and node["fullscreen_mode"] != 0
                return any(mapped(child) for child in node["nodes"] + node["floating_nodes"])
            # D-Bus name ownership alone does not establish that Sway has mapped the desktop.
            def desktop_ready(end):
                self.assertIsNone(proc.poll(), "Private host exited before mapping the desktop")
                try:
                    tree = sp.check_output(["/usr/bin/swaymsg", "-s", str(ipc), "-r", "-t", "get_tree"],
                                           env=env, timeout=stream_timeout(end))
                except sp.TimeoutExpired:
                    self.fail("Private host did not return the window tree within the mapping deadline")
                return mapped(json.loads(tree))
            await_ready(desktop_ready, "Missing fullscreen PickleDE session on the private host", timeout=3)
            with patch.dict(os.environ, PICKLEDE_SESSION="1", SWAYSOCK=str(ipc)), \
                 patch.object(tools, "menu", return_value="exit"):
                tools.main("power")
            self.assertEqual(proc.wait(timeout=5), 0)
            await_ready(lambda _: status.is_file() and status.read_bytes().endswith(b"\n"),
                        "Session entry did not finish", timeout=3)
            self.assertEqual(status.read_text().strip(), "0", log.read_text())
        finally:
            proc.terminate()
            try:
                proc.wait(timeout=3)
            except sp.TimeoutExpired:
                proc.kill()
                proc.wait(timeout=2)
            await_ready(lambda end: not has_owner(bus, name, end),
                        "DisplayConfig remained active after logout", timeout=2)
        errors = log.read_text()
        self.assertIn("Invalid saved output layout", errors)
        self.assertEqual(saved.read_text(), "null")
        self.assertNotIn("BrokenPipe", errors, errors)
        self.assertNotIn("Unable to connect to", errors, errors)
        self.assertNotIn("Unable to receive IPC response", errors, errors)
        self.assertFalse((Path.home() / "picklede-0.ctl").exists())
        self.assertFalse((Path.home() / "picklede-0").exists())

    def check_notification_actions(self):
        host = os.environ["PICKLEDE_TEST_HOST"]
        profile = Path.home() / "notices.toml"
        command = tomllib.loads((SHARE / "config.toml").read_text())["plugins"]["notifications"]
        bar = Path.home() / "notice-bar.json"
        css = Path.home() / "notice-bar.css"
        bar.write_text(json.dumps({"height": 30, "modules-left": ["custom/place"], "custom/place": {"format": "Panel"}}))
        css.write_text("* { min-height: 0; } window#waybar { background: #284158; }")
        profile.write_text("[plugins]\nnotifications=" + json.dumps(command)
                           + "\nbar=" + json.dumps(f"waybar -c {bar} -s {css}") + "\n")
        binary = ROOT / "bin/picklede"
        env = dict(os.environ, WAYLAND_DISPLAY=host, PICKLEDE_SESSION="1")
        server = sp.Popen([*WITH_DRIVER, binary, "--serve", "--nested", "--config", profile],
                          env=env, stdout=sp.DEVNULL, stdin=sp.DEVNULL)
        self.addCleanup(server.wait, timeout=4)
        self.addCleanup(server.terminate)
        env["WAYLAND_DISPLAY"] = "picklede-0"
        bus = settings.dbus.SessionBus()
        await_ready(lambda end: has_owner(bus, "org.freedesktop.Notifications", end), "Mako did not start")
        def popup():
            cmd = ["notify-send", "-t", "0", "--wait", "-A", "default=Open", "Message", "Open this item"]
            p = sp.Popen([*WITH_DRIVER, *cmd], env=env, stdout=sp.PIPE, text=True)
            self.addCleanup(p.wait, timeout=2)
            self.addCleanup(p.terminate)
            return p
        def pixels(end):
            self.assertIsNone(server.poll())
            return sp.check_output([binary, "--ctl", "screenshot", "880", "0", "400", "240"],
                                   env=env, timeout=stream_timeout(end))
        def bar_pixels(end):
            return sp.check_output([binary, "--ctl", "screenshot", "890", "5", "365", "20"],
                                   env=env, timeout=stream_timeout(end))
        import gi
        gi.require_version("GdkPixbuf", "2.0")
        from gi.repository import GdkPixbuf
        def panel_visible(end):
            loader = GdkPixbuf.PixbufLoader.new_with_type("png")
            loader.write(bar_pixels(end))
            loader.close()
            return bytes.fromhex("284158") * 100 in loader.get_pixbuf().get_pixels()
        def close_buttons(end):
            loader = GdkPixbuf.PixbufLoader.new_with_type("png")
            loader.write(pixels(end))
            loader.close()
            image = loader.get_pixbuf()
            data = image.get_pixels()
            def bright(x, y):
                i = image.get_rowstride() * y + (x - 880) * image.get_n_channels()
                return min(data[i:i+3]) > 210
            # Find both diagonals, including the lower row of a stacked notification.
            return [y for y in range(44, 235)
                    if all(bright(1247+i, y-5+i) and bright(1256-i, y-5+i) for i in range(10))
                    and not bright(1252, y-5)]
        await_ready(panel_visible, "Missing panel above notifications")
        panel = bar_pixels(None)
        empty = pixels(None)
        for action in (b"D", b"R", None):
            start = time.monotonic()
            client = popup()
            await_ready(lambda end: close_buttons(end) == [58], "Missing top-right close button")
            self.assertEqual(panel, bar_pixels(None), "Notification covered the panel")
            if action:
                os.write(0, action)
            result, _ = client.communicate(timeout=3 if action else 8)
            self.assertEqual(result.strip(), "default" if action == b"D" else "")
            if not action:
                self.assertGreaterEqual(time.monotonic() - start, 4.8)
            await_ready(lambda end: pixels(end) == empty, "Notification did not close")

        first = popup()
        await_ready(lambda end: close_buttons(end) == [58])
        second = popup()
        await_ready(lambda end: len(close_buttons(end)) == 2, "Missing second close button")
        lower = close_buttons(None)[1]
        os.write(0, b"@" + struct.pack("<4H", 1252, lower, 1252, lower))
        await_ready(lambda end: close_buttons(end) == [58] and
                    sum(p.poll() is not None for p in (first, second)) == 1, "Wrong number of popups")
        closed, remaining = (first, second) if first.poll() is not None else (second, first)
        self.assertEqual(closed.communicate(timeout=1)[0].strip(), "")
        os.write(0, b"D")
        self.assertEqual(remaining.communicate(timeout=3)[0].strip(), "default")

    @unittest.skipUnless(shutil.which("mako") and shutil.which("notify-send"), "Mako or notify-send unavailable")
    def test_notification_lifecycle(self):
        import gi
        gi.require_version("GdkPixbuf", "2.0")
        from gi.repository import GdkPixbuf
        dbus = settings.dbus
        bus = dbus.SessionBus()
        service = "org.freedesktop.Notifications"
        self.assertFalse(has_owner(bus, service))
        command = tomllib.loads((SHARE / "config.toml").read_text())["plugins"]["notifications"]
        path = Path.home() / "notification.toml"
        path.write_text("[plugins]\nnotifications=" + json.dumps(command) + "\n")
        binary = ROOT / "bin/picklede"
        config = Path.home() / "notification-profile"
        options = config / "picklede/desktop.json"
        options.parent.mkdir(parents=True)
        env = dict(os.environ, XDG_CONFIG_HOME=str(config), PICKLEDE_SESSION="1")
        server = sp.Popen([*WITH_DRIVER, binary, "--serve", "--config", path], env=env, stdout=sp.DEVNULL)
        env["WAYLAND_DISPLAY"] = "picklede-0"
        def wait_for(condition, message):
            def ready(deadline):
                self.assertIsNone(server.poll(), "Notification compositor exited")
                return condition(deadline)
            await_ready(ready, message)
        def pixels(deadline=None):
            return sp.check_output([binary, "--ctl", "screenshot", "900", "0", "380", "160"],
                                   env=env, timeout=stream_timeout(deadline))
        def notify(title, *args):
            return int(sp.check_output(["notify-send", "-p", "-t", "0", *args, title], env=env, timeout=4))
        try:
            daemon_bus = dbus.Interface(bus.get_object("org.freedesktop.DBus", "/org/freedesktop/DBus",
                                                      introspect=False), "org.freedesktop.DBus")
            wait_for(lambda end: daemon_bus.NameHasOwner(service, timeout=stream_timeout(end)),
                     "Mako did not acquire its private bus name")
            daemon = dbus.Interface(bus.get_object(service, "/org/freedesktop/Notifications",
                                                   introspect=False), service)
            initial = pixels()
            notification = notify("First")
            wait_for(lambda end: pixels(end) != initial, "Missing notification")
            first = pixels()
            self.assertEqual(notify("Updated notification", "-r", str(notification)), notification)
            wait_for(lambda end: pixels(end) != first, "Notification did not update")
            daemon.CloseNotification(dbus.UInt32(notification), timeout=3)
            wait_for(lambda end: pixels(end) == initial, "Notification did not disappear")
            for theme, colors in (("Midnight", ("121827", "95b7ff")), (None, ("1c1a19", "e6b786"))):
                previous = daemon_bus.GetNameOwner(service, timeout=2)
                options.write_text(json.dumps({"theme": theme} if theme else {}))
                sp.check_output([binary, "--ctl", "reload"], env=env, timeout=4)
                def replaced(end):
                    return (has_owner(bus, service, end) and
                            daemon_bus.GetNameOwner(service, timeout=stream_timeout(end)) != previous)
                wait_for(replaced, "Mako did not restart with the selected colors")
                notify("Theme preview")
                def themed(end):
                    loader = GdkPixbuf.PixbufLoader.new_with_type("png")
                    loader.write(pixels(end))
                    loader.close()
                    data = loader.get_pixbuf().get_pixels()
                    return all(bytes.fromhex(color) * 12 in data for color in colors)
                wait_for(themed, f"Missing notification colors for {theme}")
        finally:
            server.terminate()
            try:
                server.wait(timeout=4)
            except sp.TimeoutExpired:
                server.kill()
                server.wait(timeout=2)
        # The bus may still be processing Mako's disconnect after the server has exited.
        await_ready(lambda end: not has_owner(bus, service, end),
                    "Mako did not release its bus name", timeout=2)

    def test_session_doctor_checks_tools_without_opening_a_foreign_display(self):
        import runpy
        doctor = runpy.run_path(str(SHARE / "health.py"))
        ctl = Mock(side_effect=AssertionError("Do not query a foreign desktop"))
        with patch.dict(os.environ, WAYLAND_DISPLAY="wayland-0"), patch.object(shutil, "which", return_value=None):
            report = doctor["snapshot"](ctl)
        self.assertEqual(report["services"], {})
        self.assertIn("mako", report["missing"])
        self.assertIn("polkit-mate-authentication-agent-1", report["missing"])
        self.assertNotIn("polkit-gnome-authentication-agent-1", report["missing"])
        self.assertIn("swaylock", report["missing"])
        self.assertIn("playerctld", report["optional"])
        ctl.assert_not_called()
        ctl.side_effect = sp.TimeoutExpired(["picklede"], 4)
        with patch.dict(os.environ, WAYLAND_DISPLAY="picklede-0"):
            self.assertEqual(doctor["snapshot"](ctl)["services"], {})
        ctl.assert_called_once_with("health")

    def test_session_doctor_checks_only_the_configured_authentication_agent(self):
        import runpy
        doctor = runpy.run_path(str(SHARE / "health.py"))
        for binary, path in (
            ("polkit-mate-authentication-agent-1", "/usr/libexec/polkit-mate-authentication-agent-1"),
            ("polkit-gnome-authentication-agent-1", "/usr/lib/policykit-1-gnome/polkit-gnome-authentication-agent-1"),
        ):
            service = {"authentication": {"binary": binary, "status": "failed"}}
            ctl = Mock(return_value=json.dumps({"services": service}))
            with patch.dict(os.environ, WAYLAND_DISPLAY="picklede-0"), patch.object(
                    shutil, "which", side_effect=lambda p: None if p == path else p):
                self.assertEqual(doctor["snapshot"](ctl)["missing"], {binary: "Authentication"})

    def test_session_health_limits_retries_and_removes_old_services(self):
        root = Path.home() / "health"
        root.mkdir(mode=0o700)
        profile = root / "config.toml"
        helper = root / "waybar"
        helper.write_text('#!/bin/sh\nprintf x >> "$XDG_RUNTIME_DIR/starts"\n'
                          'if [ -f "$XDG_RUNTIME_DIR/fixed" ]; then exec /bin/sleep 60; fi\nexit 7\n')
        helper.chmod(0o700)
        missing = root / "missing" / "mako"
        profile.write_text(f"[plugins]\nbar='{helper} private-argument'\nnotifications='{missing}'\n"
                           "settings='/bin/false'\nrfkill='/bin/true'\nother='/bin/false'\n")
        env = dict(os.environ, XDG_CONFIG_HOME=str(root), XDG_RUNTIME_DIR=str(root),
                   PICKLEDE_SESSION="1", PATH=f"{ROOT / 'bin'}:/usr/bin:/bin")
        binary = ROOT / "bin/picklede"
        server = sp.Popen([*WITH_DRIVER, binary, "--serve", "--config", profile], env=env, stdout=sp.DEVNULL)
        env["WAYLAND_DISPLAY"] = "picklede-0"

        def ctl(*args, ok=True):
            self.assertIsNone(server.poll())
            reply = sp.run([binary, "--ctl", *args], timeout=3, env=env, capture_output=True)
            self.assertEqual(reply.returncode == 0, ok, reply)
            return reply.stdout

        def services():
            raw = ctl("health")
            self.assertNotIn(b"private-argument", raw)
            self.assertNotIn(bytes(root), raw)
            return json.loads(raw)["services"]

        try:
            await_ready(lambda _: (root / "picklede-0.ctl").is_socket())
            await_ready(lambda _: services()["bar"]["status"] == "waiting")
            state = services()
            self.assertNotIn("other", state)
            self.assertFalse(state["bar"]["can_retry"])
            self.assertEqual(state["notifications"]["reason"], "launch")
            self.assertEqual(state["xwayland"]["status"], "disabled")
            for name in ("other", "bar", "xwayland", "unknown"):
                ctl("retry", name, ok=False)
            await_ready(lambda _: services()["bar"]["status"] == "failed", timeout=17)
            state = services()
            self.assertEqual(state["bar"]["attempts"], 3)
            self.assertTrue(state["bar"]["can_retry"])
            self.assertEqual((root / "starts").read_text(), "xxxx")
            self.assertEqual(state["settings"]["status"], "failed")
            self.assertEqual(state["settings"]["attempts"], 0)
            self.assertEqual(state["rfkill"]["status"], "stopped")
            report = json.loads(sp.check_output([ROOT / "bin/picklede-tools", "doctor", "session"],
                                                 env=env, timeout=5))
            self.assertEqual(report["services"], state)
            (root / "fixed").touch()
            ctl("retry", "bar")
            ctl("retry", "bar", ok=False)
            self.assertEqual(services()["bar"]["status"], "running")
            self.assertEqual(services()["bar"]["attempts"], 0)
            await_ready(lambda _: (root / "starts").read_text() == "xxxxx")
            profile.write_text("[plugins]\n")
            ctl("reload")
            self.assertEqual(set(services()), {"xwayland"})
            ctl("retry", "bar", ok=False)
            (root / "fixed").unlink()
            profile.write_text(f"[plugins]\nbar='{helper}'\n")
            ctl("reload")
            await_ready(lambda _: services()["bar"]["status"] == "waiting")
            profile.write_text("[plugins]\n")
            ctl("reload")
            time.sleep(2.1)
            self.assertEqual((root / "starts").read_text(), "xxxxxx")
            self.assertNotIn("bar", services())
        finally:
            server.terminate()
            server.wait(timeout=4)

    @unittest.skipUnless(all(shutil.which(name) for name in ("Xwayland", "xev", "weston-terminal"))
                         and hasattr(os, "pidfd_open") and hasattr(signal, "pidfd_send_signal"),
                         "Private XWayland recovery requires Xwayland, xev, weston-terminal and Linux pidfd")
    def test_session_health_restores_xwayland_and_keeps_native_windows(self):
        root = Path.home() / "health-x11"
        root.mkdir(mode=0o700)
        profile = root / "config.toml"
        profile.write_text("xwayland=true\nfocus_on_map=true\n")
        shim = root / "Xwayland"
        # A failed child can close its readiness pipe before releasing the Wayland socket.
        shim.write_text('#!/usr/bin/python3 -B\nimport os, sys, time\n'
                        'os.close(int(sys.argv[sys.argv.index("-displayfd") + 1]))\ntime.sleep(0.65)\n')
        shim.chmod(0o700)
        binary = ROOT / "bin/picklede"
        env = dict(os.environ, XDG_CONFIG_HOME=str(root), XDG_RUNTIME_DIR=str(root),
                   PICKLEDE_SESSION="1", LIBGL_ALWAYS_SOFTWARE="1", PATH=f"{root}:/usr/bin:/bin")
        server = sp.Popen([*WITH_DRIVER, binary, "--serve", "--config", profile], env=env, stdout=sp.DEVNULL)
        env["WAYLAND_DISPLAY"] = "picklede-0"

        def ctl(*args):
            self.assertIsNone(server.poll())
            return sp.check_output([binary, "--ctl", *args], timeout=3, env=env)

        def query():
            return json.loads(ctl("query"))

        def failed(_):
            return json.loads(ctl("health"))["services"]["xwayland"]["can_retry"]

        def cpu_time():
            fields = Path(f"/proc/{server.pid}/stat").read_text().split()
            return (int(fields[13]) + int(fields[14])) / os.sysconf("SC_CLK_TCK")

        try:
            await_ready(lambda _: (root / "picklede-0.ctl").is_socket())
            initial = cpu_time()
            await_ready(failed, "An early XWayland exit left the session busy")
            self.assertLess(cpu_time() - initial, 0.25, "Busy polling a closed XWayland readiness pipe")
            ctl("exec", "weston-terminal", "--shell=/bin/cat")
            await_ready(lambda _: len(query()["windows"]) == 1)
            native = query()["windows"][0]
            self.assertFalse(native.get("x11"))
            shim.write_text(f'#!/bin/sh\nprintf "%s" "$$" > {shlex.quote(str(root / "pid"))}\n'
                            'exec /usr/bin/Xwayland "$@" -shm -extension GLX\n')
            for attempt in range(2):
                ctl("retry", "xwayland")
                duplicate = sp.run([binary, "--ctl", "retry", "xwayland"], env=env, timeout=4, capture_output=True)
                self.assertNotEqual(duplicate.returncode, 0)
                await_ready(lambda _: query()["x11_display"], timeout=8)
                ctl("exec", "xev", "-event", "structure")
                await_ready(lambda _: any(w.get("x11") for w in query()["windows"]),
                            "New X11 window failed to map after recovery", timeout=8)
                self.assertIn(native["id"], [w["id"] for w in query()["windows"]])
                if shutil.which("xclip"):
                    display = query()["x11_display"]
                    self.assertRegex(display, r"^:[1-9][0-9]{3,4}$")
                    xenv = dict(env, DISPLAY=display)
                    window = next(w for w in query()["windows"] if w.get("x11"))
                    ctl("focus", "window", str(window["id"]))
                    command = ["xclip", "-selection", "clipboard", "-target", "UTF8_STRING"]
                    payload = b"Private selection before disconnect"
                    if attempt == 0:
                        owner = sp.Popen([*WITH_DRIVER, *command, "-i", "-quiet"], env=xenv,
                                         stdin=sp.PIPE, stdout=sp.DEVNULL, stderr=sp.DEVNULL)
                        self.addCleanup(owner.wait, timeout=3)
                        self.addCleanup(owner.terminate)
                        owner.stdin.write(payload)
                        owner.stdin.close()
                        await_ready(lambda _: json.loads(ctl("clipboard", "usage"))["count"] == 1,
                                    "Missing imported X11 selection")
                        self.assertIsNone(owner.poll())
                    else:
                        self.assertEqual(sp.check_output([*command, "-o"], env=xenv, timeout=4), payload)
                if attempt == 0:
                    pid = int((root / "pid").read_text())
                    fd = os.pidfd_open(pid)
                    try:
                        children = Path(f"/proc/{server.pid}/task/{server.pid}/children").read_text().split()
                        self.assertIn(str(pid), children)
                        self.assertTrue(Path(f"/proc/{pid}/exe").samefile("/usr/bin/Xwayland"))
                        signal.pidfd_send_signal(fd, signal.SIGKILL)
                    finally:
                        os.close(fd)
                    await_ready(failed, "Disconnected XWayland still marked active")
                    self.assertFalse(query()["x11_display"])
                    self.assertEqual([w["id"] for w in query()["windows"]], [native["id"]])
        finally:
            server.terminate()
            server.wait(timeout=4)

    def test_app_and_plugin_session_environment(self):
        runtime = Path.home() / "child-session"
        runtime.mkdir(mode=0o700)
        probe = runtime / "probe"
        probe.write_text("""#!/usr/bin/python3
import json, os, sys
from pathlib import Path
keys = ("WAYLAND_DISPLAY", "WAYLAND_SOCKET", "DISPLAY", "XAUTHORITY", "SWAYSOCK", "I3SOCK",
        "XDG_SESSION_TYPE", "XDG_CURRENT_DESKTOP", "XDG_SESSION_DESKTOP", "DESKTOP_SESSION",
        "XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID", "DBUS_SESSION_BUS_ADDRESS")
path = Path(os.environ["XDG_RUNTIME_DIR"]) / sys.argv[1]
pending = path.with_suffix(".tmp")
pending.write_text(json.dumps({key: os.environ[key] for key in keys if key in os.environ}))
pending.rename(path)
""")
        probe.chmod(0o700)
        profile = runtime / "profile"
        profile.write_text(f"[plugins]\nprobe='{probe} plugin'\n")
        env = dict(os.environ, XDG_RUNTIME_DIR=str(runtime), XDG_CURRENT_DESKTOP="Outer",
                   XDG_SESSION_TYPE="x11", XDG_SESSION_DESKTOP="Outer", DESKTOP_SESSION="Outer",
                   WAYLAND_DISPLAY="outer-0", WAYLAND_SOCKET="99", DISPLAY=":123",
                   XAUTHORITY="outer-auth", SWAYSOCK="outer-sway", I3SOCK="outer-i3",
                   DESKTOP_STARTUP_ID="old-startup", XDG_ACTIVATION_TOKEN="old-activation")
        binary = ROOT / "bin/picklede"
        server = sp.Popen([*WITH_DRIVER, binary, "--serve", "--config", profile], env=env)
        try:
            await_ready(lambda _: (runtime / "picklede-0.ctl").is_socket(), "Missing control socket")
            ctl_env = dict(os.environ, XDG_RUNTIME_DIR=str(runtime), WAYLAND_DISPLAY="picklede-0")
            for action in (["exec"], ["launch", "workspace=2", "--"]):
                sp.run([binary, "--ctl", *action, probe, action[0]], check=True, timeout=4, env=ctl_env)
            for name in ("plugin", "exec", "launch"):
                record = runtime / name
                await_ready(lambda _: record.is_file(), f"Missing environment for {name}")
                self.assertEqual(json.loads(record.read_text()), {
                    "WAYLAND_DISPLAY": "picklede-0", "XDG_CURRENT_DESKTOP": "PickleDE",
                    "XDG_SESSION_TYPE": "wayland", "XDG_SESSION_DESKTOP": "PickleDE",
                    "DESKTOP_SESSION": "PickleDE", "DBUS_SESSION_BUS_ADDRESS": env["DBUS_SESSION_BUS_ADDRESS"],
                }, name)
        finally:
            server.terminate()
            server.wait(timeout=4)

    def test_packaged_plugins_receive_only_the_private_display(self):
        plugins = tomllib.loads((SHARE / "config.toml").read_text())["plugins"]
        fixture = ROOT / "mock-services"
        fixture.mkdir()
        config = ["[plugins]"]
        for name, command in plugins.items():
            program, _, options = command.partition(" ")
            script = fixture / Path(program).name
            script.write_text('#!/bin/sh\necho "$WAYLAND_DISPLAY $*" > "$0.started"\n')
            script.chmod(0o700)
            config.append(f'{name}="{script} {options}"')
        path = Path.home() / "services.toml"
        path.write_text("\n".join(config))
        server = sp.Popen([*WITH_DRIVER, ROOT / "bin/picklede", "--serve", "--config", path])
        try:
            for _ in range(100):
                # Redirection creates the file before the shell writes the ready line.
                logs = {p.name: p.read_text() for p in fixture.glob("*.started")}
                if len(logs) == len(plugins) and all(line.endswith("\n") for line in logs.values()):
                    break
                time.sleep(0.025)
            else:
                self.fail(f"Incomplete plugin startup records: {logs!r}")
            self.assertIn("--border-color #e6b786", logs["mako.started"])
            self.assertIn("polkit-mate-authentication-agent-1.started", logs)
            self.assertTrue(all(line.startswith("picklede-0 ") for line in logs.values()))
            self.assertIsNone(server.poll())
        finally:
            server.terminate()
            server.wait(timeout=4)

    def test_permanent_layout_survives_two_private_sessions(self):
        root = Path.home() / "persistent"
        root.mkdir()
        # Only the staged tools can run. Keep D-Bus activation settings inside the fixture.
        activation = root / "dbus-update-activation-environment"
        activation.write_text("#!/bin/sh\nexit 0\n")
        activation.chmod(0o700)
        config = root / "config.toml"
        config.write_text("[plugins]\nsettings='picklede-settings'\n")
        saved = root / "picklede/outputs.json"
        bus = settings.dbus.SessionBus()
        env = dict(os.environ, XDG_CONFIG_HOME=str(root), XDG_RUNTIME_DIR=str(root),
                   PICKLEDE_SESSION="1", PATH=f"{root}:{ROOT / 'bin'}")
        vertical = [(0, 720*i, 1.0, 0, i == 0, [(f"HEADLESS-{i+1}", "1280x720@60", {})])
                    for i in range(2)]
        for first in (True, False):
            self.assertFalse(has_owner(bus, settings.MUTTER))
            if not first:
                env["PICKLEDE_OUTPUT_SIZE"] = "1920x1080"
            server = sp.Popen([*WITH_DRIVER, ROOT / "bin/picklede", "--serve", "--config", config],
                              env=env, stdout=sp.DEVNULL)
            try:
                def ready(end):
                    self.assertIsNone(server.poll(), "Compositor exited before DisplayConfig startup")
                    return has_owner(bus, settings.MUTTER, end)
                await_ready(ready, "DisplayConfig did not start during layout restore", timeout=6)
                obj = bus.get_object(settings.MUTTER, "/org/gnome/Mutter/DisplayConfig", introspect=False)
                display = settings.dbus.Interface(obj, settings.MUTTER)
                serial, heads, positions, _ = display.GetCurrentState(timeout=4)
                if first:
                    self.assertEqual(len(heads), 1)
                    display.ApplyMonitorsConfig(serial, 2, vertical, {}, signature=APPLY_MONITORS, timeout=4)
                    serial, heads, positions, _ = display.GetCurrentState(timeout=4)
                width, height = (1280, 720) if first else (1920, 1080)
                self.assertEqual([(head[0], head[1]) for head in positions], [(0, 0), (0, height)])
                for monitor in heads:
                    self.assertEqual(tuple(monitor[1][0][:3]), (f"{width}x{height}@60", width, height))
                if first:
                    display.ApplyMonitorsConfig(serial, 1, vertical[:1], {}, signature=APPLY_MONITORS, timeout=4)
                    self.assertEqual(len(display.GetCurrentState(timeout=4)[1]), 1)
                else:
                    with self.assertRaises(settings.dbus.DBusException):
                        display.ApplyMonitorsConfig(serial, 0, vertical, {}, signature=APPLY_MONITORS, timeout=4)
                    row = [(i*width, 0, 1.0, 0, i == 0, [(f"HEADLESS-{i+1}", "1920x1080@60", {})])
                           for i in range(2)]
                    display.ApplyMonitorsConfig(serial, 1, row, {}, signature=APPLY_MONITORS, timeout=4)
                    self.assertEqual(display.GetCurrentState(timeout=4)[2][1][0], width)
                self.assertEqual(json.loads(saved.read_text()), [2, "vertical"])
                self.assertEqual(saved.stat().st_mode & 0o777, 0o600)
            finally:
                server.terminate()
                try:
                    server.wait(timeout=4)
                except sp.TimeoutExpired:
                    server.kill()
                    server.wait(timeout=2)
                await_ready(lambda end: not has_owner(bus, settings.MUTTER, end),
                            "DisplayConfig remained active between sessions", timeout=2)

    def test_headless_cold_build_has_its_own_deadline(self):
        root = Path.home() / "driver-budget"
        root.mkdir()
        # Record each deadline without recursively invoking the test suite.
        timer = root / "timeout"
        timer.write_text('#!/bin/sh\n[ -d "$HOME" ] && [ "$HOME" = "$TMPDIR/home" ] || exit 1\n'
                         'echo "$*" >> "$PROBE_LOG"\nexit "${PROBE_STATUS:-0}"\n')
        timer.chmod(0o700)
        (root / "cargo").symlink_to("/usr/bin/false")
        log = root / "commands"
        env = dict(os.environ, HOME=str(root), PROBE_LOG=str(log), PATH=f"{root}:/usr/bin:/bin",
                   PICKLEDE_CPU=str(min(os.sched_getaffinity(0))))
        env.pop("PICKLEDE_TEST_TIMEOUT", None)
        for overrides, expected, code in [
            ({}, ["600s", "300s"], 0),
            ({"PROBE_STATUS": "124"}, ["600s"], 124),
            ({"PICKLEDE_TEST_TIMEOUT": "35s"}, ["35s"], 0),
        ]:
            with self.subTest(overrides=overrides):
                log.write_text("")
                result = sp.run(["bash", "scripts/headless", "unit", "passive_panels"],
                                env=env | overrides, timeout=5)
                self.assertEqual(result.returncode, code)
                calls = [line.split() for line in log.read_text().splitlines()]
                self.assertEqual([call[1] for call in calls], expected)
                for call in calls:
                    self.assertIn("passive_panels", call)
                    self.assertEqual("--no-run" in call, call[1] == "600s")
                    self.assertEqual("--test-threads=1" in call, call[1] != "600s")

    def test_preferences_save_only_valid_login_resolutions(self):
        root = Path.home() / "saved-mode"
        with patch.object(preferences, "ROOT", root), patch.object(preferences, "OPTIONS", root / "desktop.json"):
            for mode in [*preferences.LOGIN_SIZES, (1001, 653), (800, 600)]:
                preferences.write_options({"login_size": list(mode)})
                self.assertEqual(preferences.read_options()["login_size"], list(mode))
            previous = preferences.preferences_bytes()
            for invalid in ("1280x720", [1024], [True, 900], [1024, 768.0], [1000, 599], [3841, 2160]):
                with self.assertRaises(ValueError):
                    preferences.write_options({"login_size": invalid})
                self.assertEqual(preferences.preferences_bytes(), previous)
            preferences.OPTIONS.write_text('{"login_size":[800,0]}')
            with self.assertRaisesRegex(ValueError, "Invalid login resolution"):
                preferences.read_options()

    def test_login_resolution_precedence_reload_and_fixed_regions(self):
        root = Path.home() / "login-size"
        config = root / "picklede"
        config.mkdir(mode=0o700, parents=True)
        cfg = config / "config.toml"
        cfg.write_text("half_screen_regions=true\n[regions]\nnotes=[300,100,800,500]\n")
        options = config / "desktop.json"
        binary = ROOT / "bin/picklede"
        for i, (session, override, saved, expected) in enumerate([
                ("1", None, [1600, 900], (1600, 900)),
                ("1", None, [1366, 768], (1366, 768)),
                ("1", "1536x864", [1600, 900], (1536, 864)),
                ("0", None, [1600, 900], (1280, 720)),
                ("1", None, [1024, 768], (1280, 720)),
                ("1", None, [9999, 2160], (1280, 720)),
                ("1", None, None, (1280, 720)),
        ]):
            runtime = root / str(i)
            runtime.mkdir(mode=0o700)
            env = dict(os.environ, XDG_RUNTIME_DIR=str(runtime), XDG_CONFIG_HOME=str(root),
                       PICKLEDE_SESSION=session)
            if override:
                env["PICKLEDE_OUTPUT_SIZE"] = override
            if saved:
                options.write_text(json.dumps({"login_size": saved}))
            else:
                options.unlink()
                os.mkfifo(options)
            server = sp.Popen([*WITH_DRIVER, binary, "--serve", "--config", cfg], env=env,
                              stdin=sp.DEVNULL, stdout=sp.DEVNULL)
            env["WAYLAND_DISPLAY"] = "picklede-0"
            def ctl(*args):
                return sp.check_output([binary, "--ctl", *args], env=env, timeout=3)
            try:
                await_ready(lambda _: (runtime / "picklede-0.ctl").is_socket(), "Missing compositor")
                snapshot = json.loads(ctl("query"))
                output, = snapshot["outputs"]
                self.assertEqual((output["width"], output["height"]), expected)
                self.assertEqual(snapshot["region_extent"], [1100, 600])
                self.assertEqual(snapshot["regions"]["left"], [0, 0, expected[0] // 2, expected[1]])
                if i == 0:
                    options.write_text('{"login_size":[1366,768]}')
                    ctl("reload")
                    updated = json.loads(ctl("query"))
                    self.assertEqual(updated["login_size"], [1366, 768])
                    self.assertEqual(updated["outputs"], snapshot["outputs"])
                    for invalid in ([1024, 768], [9999, 2160], ["800", 600], [True, 720]):
                        options.write_text(json.dumps({"login_size": invalid}))
                        with self.assertRaises(sp.CalledProcessError):
                            ctl("reload")
                        self.assertEqual(json.loads(ctl("query"))["login_size"], [1366, 768])
            finally:
                server.terminate()
                server.wait(timeout=3)

    def test_automatic_regions_cover_odd_outputs_and_respect_overrides(self):
        root = Path.home() / "halves"
        root.mkdir(mode=0o700)
        cfg = root / "config.toml"
        cfg.write_text("half_screen_regions=true\n")
        binary = ROOT / "bin/picklede"
        env = dict(os.environ, XDG_RUNTIME_DIR=str(root), PICKLEDE_OUTPUT_SIZE="1001x653")
        server = sp.Popen([*WITH_DRIVER, binary, "--serve", "--config", cfg], env=env, stdout=sp.DEVNULL)
        self.addCleanup(server.wait, timeout=3)
        self.addCleanup(server.terminate)
        env["WAYLAND_DISPLAY"] = "picklede-0"
        await_ready(lambda _: (root / "picklede-0.ctl").is_socket(), "Missing compositor")
        def regions():
            return json.loads(sp.check_output([binary, "--ctl", "query"], env=env, timeout=3))["regions"]
        self.assertEqual(regions(), {"left": [0, 0, 500, 653], "right": [500, 0, 501, 653]})
        cfg.write_text("half_screen_regions=true\n[regions]\nleft=[20,30,400,500]\n")
        sp.check_output([binary, "--ctl", "reload"], env=env, timeout=3)
        self.assertEqual(regions(), {"left": [20, 30, 400, 500], "right": [500, 0, 501, 653]})

    def test_fifo_reload_keeps_controls_responsive(self):
        binary = ROOT / "bin/picklede"
        runtime = Path.home() / "reload-test"
        runtime.mkdir(mode=0o700)
        config = runtime / "config.toml"
        config.write_text("[regions]\nnotes = [0, 0, 640, 720]\n")
        endpoint = runtime / "picklede-0.ctl"
        server = sp.Popen([*WITH_DRIVER, binary, "--serve", "--config", config],
                          env=dict(os.environ, XDG_RUNTIME_DIR=str(runtime)), stdout=sp.DEVNULL)
        try:
            deadline = time.monotonic() + 5
            while not endpoint.is_socket():
                self.assertIsNone(server.poll())
                self.assertLess(time.monotonic(), deadline, "Control socket unavailable")
                time.sleep(0.025)
            with socket.socket(socket.AF_UNIX) as watch:
                watch.settimeout(3)
                watch.connect(str(endpoint))
                watch.sendall(b"watch\n")
                with watch.makefile("rb") as events:
                    before = json.loads(events.readline())
                    self.assertIn("notes", before["regions"])
                    config.unlink()
                    os.mkfifo(config, 0o600)
                    env = dict(os.environ, XDG_RUNTIME_DIR=str(runtime), WAYLAND_DISPLAY="picklede-0")
                    failed = sp.run([binary, "--ctl", "reload"], env=env, timeout=3, capture_output=True)
                    self.assertNotEqual(failed.returncode, 0)
                    self.assertIn(b"expected a regular file", failed.stderr)
                    state = sp.check_output([binary, "--ctl", "query"], env=env, timeout=3)
                    self.assertEqual(json.loads(state)["regions"], before["regions"])
                    config.unlink()
                    config.write_text("")
                    sp.check_call([binary, "--ctl", "reload"], env=env, timeout=3, stdout=sp.DEVNULL)
                    self.assertEqual(json.loads(events.readline())["regions"], {})
        finally:
            if config.is_fifo():
                # Release an older compositor blocked inside open() on a failed regression run.
                os.close(os.open(config, os.O_RDWR | os.O_NONBLOCK))
            server.terminate()
            try:
                server.wait(timeout=3)
            except sp.TimeoutExpired:
                server.kill()
                server.wait(timeout=2)

    def test_session_commands(self):
        data = (STAGE / "usr/share/wayland-sessions/PickleDE.desktop").read_text()
        login = shlex.split(next(line[5:] for line in data.splitlines() if line.startswith("Exec=")))
        self.assertEqual(login[-1], "/opt/PickleDE/bin/picklede-session")
        self.assertIn("picklede-session --desktop", (SHARE / "host.conf").read_text())
        self.assertTrue(os.access(ROOT / "bin/picklede", os.X_OK))
        self.assertTrue((STAGE / "usr/share/xdg-desktop-portal/picklede-portals.conf").is_file())
        panel = json.loads((SHARE / "waybar.json").read_text())
        for module, name in [("network", "network"), ("bluetooth", "bluetooth"), ("pulseaudio", "sound")]:
            self.assertIn(module, panel["modules-right"])
            self.assertEqual(panel[module]["on-click"], "picklede-tools settings " + name)
            with patch.object(sp, "run") as run:
                tools.main("settings", name)
                self.assertEqual(run.call_args.args[0], ["gnome-control-center", name])
                self.assertEqual(run.call_args.kwargs["env"]["GDK_BACKEND"], "wayland")
        self.assertIn("tray", panel["modules-right"])
        self.assertEqual("exec picklede --ctl waybar", panel["custom/workspace"]["exec"])
        for name in ["fuzzel.ini", "style.css", "config.toml"]:
            self.assertIn("e6b786", (SHARE / name).read_text())
        # The session entry can only see stand-ins from the private directory.
        fake = ROOT / "fake"
        fake.mkdir()
        (fake / "timeout").symlink_to("/usr/bin/timeout")
        pause = fake / "sleep"
        pause.write_text('#!/bin/sh\nif [ "$CLOSING" = 1 ]; then /usr/bin/unlink "$SWAYSOCK"; fi\n')
        pause.chmod(0o700)
        for cmd in ["sway", "picklede", "swaymsg"]:
            path = fake / cmd
            flag = "1" if cmd == "picklede" else ""
            path.write_text(f'#!/bin/sh\n[ "$PICKLEDE_AUTOSTART" = "{flag}" ] || exit 2\necho "$0 $*" >> "$HOME/log"\n')
            path.chmod(0o700)
        env = dict(os.environ, PATH=str(fake))
        entry = str(ROOT / "bin/picklede-session")
        display, parent = socket.socketpair()
        with display, parent:
            for key in ("DISPLAY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET", "SWAYSOCK"):
                with self.subTest(existing=key):
                    refused = sp.run([entry], env=dict(env, **{key: str(display.fileno())}),
                                     pass_fds=(display.fileno(),), capture_output=True, timeout=3)
                    self.assertNotEqual(refused.returncode, 0)
                    self.assertIn(b"new session", refused.stderr)
        self.assertFalse((Path.home() / "log").exists())
        # A display manager may inherit stale values from a previous session.
        inherited = dict(env, DISPLAY=":97", WAYLAND_DISPLAY="stale", WAYLAND_SOCKET="99", SWAYSOCK="/stale")
        sway = fake / "sway"
        sway.write_text(sway.read_text().replace("#!/bin/sh\n", "#!/bin/sh\n"
                        'test -z "$DISPLAY$WAYLAND_DISPLAY$WAYLAND_SOCKET$SWAYSOCK" || exit 3\n'))
        sp.run([*login[:-1], entry], env=inherited, timeout=3, check=True)
        sp.run([entry], env=env, timeout=3, check=True)
        ipc = fake / "seat.sock"
        desktop = dict(env, SWAYSOCK=str(ipc))
        with socket.socket(socket.AF_UNIX) as seat:
            seat.bind(str(ipc))
            sp.run([entry, "--desktop"], env=desktop, timeout=3, check=True)
            (fake / "swaymsg").write_text('#!/bin/sh\necho "$0 $*" >> "$HOME/log"\necho "seat still running" >&2\nexit 1\n')
            failure = sp.run([entry, "--desktop"], env=desktop, timeout=3, capture_output=True, text=True)
            self.assertIn("seat still running", failure.stderr)
            closing = sp.run([entry, "--desktop"], env=dict(desktop, CLOSING="1"),
                             timeout=3, capture_output=True, check=True)
            self.assertEqual(closing.stderr, b"")
            self.assertFalse(ipc.exists())
        ended = sp.run([entry, "--desktop"], env=desktop, timeout=3, check=True, capture_output=True)
        self.assertEqual(ended.stderr, b"")
        log = (Path.home() / "log").read_text()
        self.assertIn("sway --config /opt/PickleDE/config/host.conf", log)
        self.assertIn("picklede --serve --nested --config /opt/PickleDE/config/config.toml", log)
        self.assertEqual(log.count("swaymsg "), 3)
        self.assertIn(f"swaymsg -q -s {ipc} exit", log)

    def test_session_shutdown_ignores_a_retained_host_error_descriptor(self):
        fake = ROOT / "retained-error"
        fake.mkdir()
        for name in ("timeout", "sleep"):
            (fake / name).symlink_to("/usr/bin/" + name)
        for name, body in [("picklede", "#!/bin/sh\nexit 7\n"), ("swaymsg", """#!/usr/bin/python3
import os, socket, sys
with socket.socket(socket.AF_UNIX) as peer:
    peer.connect(os.environ["SWAYSOCK"])
    socket.send_fds(peer, [b"e"], [2])
print("seat still running", file=sys.stderr)
sys.exit(1)
""")]:
            command = fake / name
            command.write_text(body)
            command.chmod(0o700)
        ipc = fake / "seat.sock"
        env = dict(os.environ, PATH=str(fake), SWAYSOCK=str(ipc), XDG_RUNTIME_DIR=str(fake))
        with socket.socket(socket.AF_UNIX) as seat:
            seat.bind(str(ipc))
            seat.listen()
            seat.settimeout(3)
            proc = sp.Popen([ROOT / "bin/picklede-session", "--desktop"], env=env, stderr=sp.PIPE)
            try:
                with seat.accept()[0] as peer:
                    peer.settimeout(3)
                    _, fds, _, _ = socket.recv_fds(peer, 1, 1)
                # Keep the command's stderr open even after it finishes.
                with os.fdopen(fds[0], "wb"):
                    _, errors = proc.communicate(timeout=2)
                self.assertEqual(proc.returncode, 7)
                self.assertIn(b"seat still running", errors)
                self.assertFalse(list(fake.glob("picklede-exit.*")))
            finally:
                if proc.poll() is None:
                    proc.kill()
                    proc.communicate(timeout=2)

    def test_session_shutdown_bounds_an_unresponsive_host_request(self):
        fake = ROOT / "stalled-host"
        fake.mkdir()
        (fake / "timeout").symlink_to("/usr/bin/timeout")
        (fake / "sleep").symlink_to("/usr/bin/sleep")
        for cmd, body in [("picklede", "exit 7"),
                          ("swaymsg", "trap '' TERM\nexec /usr/bin/sleep 5")]:
            path = fake / cmd
            path.write_text("#!/bin/sh\n" + body + "\n")
            path.chmod(0o700)
        ipc = fake / "seat.sock"
        with socket.socket(socket.AF_UNIX) as seat:
            seat.bind(str(ipc))
            result = sp.run([ROOT / "bin/picklede-session", "--desktop"],
                            env=dict(os.environ, PATH=str(fake), SWAYSOCK=str(ipc)),
                            capture_output=True, text=True, timeout=6)
        self.assertEqual(result.returncode, 7)
        self.assertIn("Host exit request timed out", result.stderr)

    def test_package_resolves_the_panel_inventory(self):
        package = PACKAGE or Path.home() / "picklede.deb"
        if not PACKAGE:
            sp.run(["scripts/package-session", str(package)], check=True, timeout=10)
        fields = sp.check_output(["dpkg-deb", "-f", package], text=True, timeout=3)
        panels = json.loads((SHARE / "panels.json").read_text())
        self.assertEqual(len(panels), 27)
        for info in panels.values():
            for provider in info["providers"]:
                self.assertRegex(fields, r"(?<![a-z0-9-])" + provider + r"(?![a-z0-9-])")
        self.assertIn("Depends: libc6", fields)
        self.assertIn("Recommends: accountsservice", fields)
        self.assertRegex(fields, r"Recommends: [^\n]*\bplayerctl\b")
        self.assertRegex(fields, r"Suggests: [^\n]*\bgnome-shell\b")
        self.assertRegex(fields, r"Suggests: [^\n]*\bfcitx5-table-cangjie3\b")
        self.assertRegex(fields, r"Recommends: [^\n]*\bnetwork-manager-gnome\b")

    def test_nested_accepts_absolute_parent_path_and_inherited_socket(self):
        binary = ROOT / "bin/picklede"

        controls = []

        def start(name, display=None, fds=()):
            runtime = Path.home() / name
            runtime.mkdir(mode=0o700)
            env = dict(os.environ, XDG_RUNTIME_DIR=str(runtime))
            args = [*WITH_DRIVER, binary, "--serve"]
            if display:
                env["WAYLAND_DISPLAY"] = display
                args.append("--nested")
            if fds:
                env["WAYLAND_SOCKET"] = str(fds[0])
            child = sp.Popen(args, env=env, pass_fds=fds, stdout=sp.DEVNULL)

            def stop():
                child.terminate()
                try:
                    child.wait(timeout=3)
                except sp.TimeoutExpired:
                    child.kill()
                    child.wait(timeout=2)
            self.addCleanup(stop)

            def ready(_):
                self.assertIsNone(child.poll(), name)
                return (runtime / "picklede-0.ctl").is_socket()
            await_ready(ready, f"No control socket for {name}")
            ctl = dict(os.environ, XDG_RUNTIME_DIR=str(runtime), WAYLAND_DISPLAY="picklede-0")
            controls.append(ctl)
            return str(runtime / "picklede-0")

        parent = start("nested-parent")
        start("nested-absolute", parent)
        with socket.socket(socket.AF_UNIX) as inherited:
            inherited.settimeout(2)
            inherited.connect(parent)
            inherited.setblocking(True)
            start("nested-inherited", "unused", (inherited.fileno(),))
        # Both clients must survive the configure and buffer events from sharing a parent.
        for ctl in controls:
            reply = sp.check_output([binary, "--ctl", "query"], env=ctl, timeout=3)
            self.assertEqual(json.loads(reply)["active"], 1)

    def test_nested_parent_must_send_the_first_configure(self):
        runtime = Path.home() / "unconfigured-parent"
        runtime.mkdir(mode=0o700)
        parent, child = socket.socketpair()
        with parent, child:
            parent.settimeout(3)
            env = dict(os.environ, XDG_RUNTIME_DIR=str(runtime), WAYLAND_SOCKET=str(child.fileno()))
            proc = sp.Popen([*WITH_DRIVER, ROOT / "bin/picklede", "--serve", "--nested"],
                            pass_fds=(child.fileno(),), env=env, stdout=sp.PIPE, stderr=sp.PIPE)
            child.close()
            try:
                # Announce the required globals and finish wl_display.sync, then stop replying.
                with parent.makefile("rb") as requests:
                    display, header, registry = struct.unpack("=III", requests.read(12))
                    self.assertEqual((display, header), (1, (12 << 16) | 1))
                    display, header, callback = struct.unpack("=III", requests.read(12))
                    self.assertEqual((display, header), (1, 12 << 16))
                globals_ = [(b"wl_compositor", 4), (b"wl_shm", 1), (b"xdg_wm_base", 3),
                            (b"wl_seat", 5), (b"wp_viewporter", 1)]
                for index, (name, version) in enumerate(globals_, 1):
                    length = len(name) + 1
                    padded = (length + 3) & ~3
                    parent.sendall(struct.pack(f"=IIII{padded}sI", registry, (20 + padded) << 16,
                                               index, length, name, version))
                parent.sendall(struct.pack("=IIIIII", callback, 12 << 16, 1, 1, (12 << 16) | 1, callback))
                output, error = proc.communicate(timeout=12)
                self.assertNotEqual(proc.returncode, 0)
                self.assertIn(b"WAYLAND_DISPLAY=picklede-0", output)
                self.assertIn(b"parent initial configure timed out", error)
                self.assertFalse(list(runtime.iterdir()))
            finally:
                if proc.poll() is None:
                    proc.kill()
                    proc.communicate(timeout=2)

    @unittest.skipUnless(os.uname().sysname == "Linux", "Linux Unix socket backlog semantics")
    def test_nested_startup_bounds_the_wait_before_registry_discovery(self):
        runtime = Path.home() / "busy-parent"
        runtime.mkdir(mode=0o700)
        path = runtime / "wayland-busy"
        env = dict(os.environ, XDG_RUNTIME_DIR=str(runtime), WAYLAND_DISPLAY=path.name)
        with socket.socket(socket.AF_UNIX) as server, socket.socket(socket.AF_UNIX) as first:
            server.bind(str(path))
            server.listen(0)
            first.settimeout(2)
            first.connect(str(path))
            result = sp.run([ROOT / "bin/picklede", "--serve", "--nested"], env=env,
                            capture_output=True, text=True, timeout=4)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("parent connection timed out", result.stderr)
        self.assertFalse(list(runtime.glob("picklede-*")))

    @unittest.skipUnless(os.uname().sysname == "Linux", "Linux Unix socket backlog semantics")
    def test_cli_bounds_the_wait_for_a_busy_control_socket(self):
        runtime = Path.home() / "busy-control"
        runtime.mkdir(mode=0o700)
        path = str(runtime / "stub.ctl")
        env = dict(os.environ, XDG_RUNTIME_DIR=str(runtime), WAYLAND_DISPLAY="stub")
        with socket.socket(socket.AF_UNIX) as server, socket.socket(socket.AF_UNIX) as first:
            server.bind(path)
            server.listen(0)
            first.settimeout(2)
            first.connect(path)
            result = sp.run([ROOT / "bin/picklede", "--ctl", "query"], env=env,
                            capture_output=True, text=True, timeout=4)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(result.stdout, "")
        self.assertIn("control connection timed out", result.stderr)

    @unittest.skipUnless(hasattr(os, "pidfd_open") and hasattr(signal, "pidfd_send_signal"), "Linux pidfd")
    def test_lost_driver_does_not_orphan_the_layer_compositor(self):
        runtime = Path.home() / "lost-driver"
        runtime.mkdir(mode=0o700)
        endpoint = runtime / "picklede-0.ctl"
        env = dict(os.environ, XDG_RUNTIME_DIR=str(runtime))
        script = """import subprocess as sp, sys
child = sp.Popen(sys.argv[1:], stdin=sp.DEVNULL, stdout=sp.DEVNULL)
print(child.pid, flush=True)
sys.stdin.buffer.read(1)
"""
        command = [*WITH_DRIVER, ROOT / "bin/picklede", "--serve"]
        with sp.Popen(["/usr/bin/python3", "-B", "-c", script, *command], env=env,
                      stdin=sp.PIPE, stdout=sp.PIPE) as driver:
            server_fd = None
            try:
                self.assertTrue(select.select([driver.stdout], [], [], 3)[0])
                server_fd = os.pidfd_open(int(driver.stdout.readline()))
                await_ready(lambda _: endpoint.is_socket(), "Missing private layer compositor")
                with socket.socket(socket.AF_UNIX) as watch:
                    watch.settimeout(3)
                    watch.connect(str(endpoint))
                    watch.sendall(b"watch\n")
                    with watch.makefile("rb") as events:
                        self.assertEqual(json.loads(events.readline())["active"], 1)
                        # Bypass unittest cleanup and leave the test process group intact.
                        driver.kill()
                        driver.wait(timeout=2)
                        self.assertTrue(select.select([server_fd], [], [], 2)[0],
                                        "Compositor survived its private test driver")
                        self.assertEqual(events.readline(), b"")
                self.assertFalse(endpoint.exists())
            finally:
                if driver.poll() is None:
                    driver.kill()
                if server_fd is not None:
                    if not select.select([server_fd], [], [], 0)[0]:
                        signal.pidfd_send_signal(server_fd, signal.SIGTERM)
                        if not select.select([server_fd], [], [], 2)[0]:
                            signal.pidfd_send_signal(server_fd, signal.SIGKILL)
                    os.close(server_fd)

    def test_closed_watches_release_slots_without_another_desktop_event(self):
        runtime = Path.home() / "watch-slots"
        runtime.mkdir(mode=0o700)
        env = dict(os.environ, XDG_RUNTIME_DIR=str(runtime), WAYLAND_DISPLAY="picklede-0")
        binary = ROOT / "bin/picklede"
        endpoint = runtime / "picklede-0.ctl"
        server = sp.Popen([*WITH_DRIVER, binary, "--serve"], env=env, stdout=sp.DEVNULL)
        try:
            await_ready(lambda _: endpoint.is_socket(), "Missing private control socket")
            with socket.socket(socket.AF_UNIX) as live:
                live.settimeout(3)
                live.connect(str(endpoint))
                live.sendall(b"watch\n")
                with live.makefile("rb") as events:
                    self.assertEqual(json.loads(events.readline())["active"], 1)
                    # Exceed the slot limit cumulatively, never concurrently.
                    for index in range(64):
                        with socket.socket(socket.AF_UNIX) as watch:
                            watch.settimeout(3)
                            watch.connect(str(endpoint))
                            watch.sendall(b"watch desktop\n" if index % 2 else b"watch\n")
                            with watch.makefile("rb") as reader:
                                event = json.loads(reader.readline())
                                self.assertEqual(event["active"], 1)
                                self.assertEqual("windows" in event, index % 2 == 0)
                    reply = sp.check_output([binary, "--ctl", "workspace", "2"], env=env, timeout=3)
                    self.assertEqual(reply, b"ok\n")
                    self.assertEqual(json.loads(events.readline())["active"], 2)
        finally:
            server.terminate()
            try:
                server.wait(timeout=3)
            except sp.TimeoutExpired:
                server.kill()
                server.wait(timeout=2)

    def test_panel_can_restart_while_an_older_server_runs(self):
        runtime = Path.home() / "old-watch"
        runtime.mkdir(mode=0o700)
        env = dict(os.environ, XDG_RUNTIME_DIR=str(runtime), WAYLAND_DISPLAY="stub")
        with socket.socket(socket.AF_UNIX) as server:
            server.bind(str(runtime / "stub.ctl"))
            server.listen()
            server.settimeout(3)
            for error in (b"unknown window command or wrong argument count", b"session locked"):
                with self.subTest(error=error):
                    proc = sp.Popen([ROOT / "bin/picklede", "--ctl", "waybar"], env=env, stdout=sp.PIPE)
                    try:
                        for expected, response in [(b"watch desktop\n", b"error " + error + b"\n"),
                                                   (b"watch\n", b'{"locked":true}\n')]:
                            with server.accept()[0] as conn:
                                conn.settimeout(3)
                                with conn.makefile("rb") as request:
                                    self.assertEqual(request.readline(), expected)
                                conn.sendall(response)
                        output, _ = proc.communicate(timeout=3)
                        self.assertEqual(proc.returncode, 0)
                        self.assertEqual(json.loads(output), {"text": "Locked"})
                    finally:
                        if proc.poll() is None:
                            proc.kill()
                            proc.wait(timeout=2)

    def test_idle_watch_exits_when_its_output_pipe_closes(self):
        runtime = Path.home() / "idle-pipe"
        runtime.mkdir(mode=0o700)
        env = dict(os.environ, XDG_RUNTIME_DIR=str(runtime), WAYLAND_DISPLAY="stub",
                   PATH=str(ROOT / "bin"))
        with socket.socket(socket.AF_UNIX) as server:
            server.bind(str(runtime / "stub.ctl"))
            server.listen()
            server.settimeout(3)
            for args, expected in [(["picklede", "--ctl", "watch"], {"locked": True}),
                                   (["picklede", "--ctl", "watch", "desktop"], {"locked": True}),
                                   (["picklede", "--ctl", "waybar"], {"text": "Locked"}),
                                   (["picklede-tools", "status"], {"text": "Locked"})]:
                with self.subTest(args=args):
                    proc = sp.Popen(args, env=env, stdout=sp.PIPE)
                    try:
                        with server.accept()[0] as conn:
                            conn.settimeout(3)
                            with conn.makefile("rb") as request:
                                command = b"watch desktop\n" if args[-1] in ("desktop", "waybar") else b"watch\n"
                                self.assertEqual(request.readline(), command)
                            conn.sendall(b'{"locked":true}\n')
                            self.assertTrue(select.select([proc.stdout], [], [], 3)[0])
                            self.assertEqual(json.loads(os.read(proc.stdout.fileno(), 128)), expected)
                            if args[-1] in ("waybar", "status"):
                                state = {"active": 3, "workspaces": [{"id": 3, "visible": True}],
                                         "title": "x" * 70000}
                                payload = json.dumps(state).encode() + b"\n"
                                if args[-1] == "waybar":
                                    payload += json.dumps(dict(state, title="changed")).encode() + b"\n"
                                conn.sendall(payload + b'{"locked":true}\n')
                                updates = bytearray()
                                def ready(deadline):
                                    if select.select([proc.stdout], [], [], stream_timeout(deadline, 1))[0]:
                                        updates.extend(os.read(proc.stdout.fileno(), 128))
                                    return updates.count(b"\n") == 2
                                await_ready(ready, "Missing split or coalesced status update")
                                self.assertEqual([json.loads(line) for line in updates.splitlines()],
                                                 [{"text": "[3]"}, {"text": "Locked"}])
                            proc.stdout.close()
                            self.assertEqual(proc.wait(timeout=3), 0)
                            self.assertEqual(conn.recv(1), b"", "Watch retained a control connection")
                    finally:
                        proc.stdout.close()
                        if proc.poll() is None:
                            proc.kill()
                            proc.wait(timeout=2)

    def test_cli_rejects_interrupted_control_replies(self):
        import zlib
        def chunk(tag, payload):
            return struct.pack(">I", len(payload)) + tag + payload + struct.pack(">I", zlib.crc32(tag + payload))
        header = struct.pack(">IIBBBBB", 1, 1, 8, 2, 0, 0, 0)
        png = (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header)
               + chunk(b"IDAT", zlib.compress(bytes(4))) + chunk(b"IEND", b""))
        runtime = Path.home() / "interrupted"
        runtime.mkdir(mode=0o700)
        notify = runtime / "notify-send"
        notify.write_text('#!/bin/sh\n: > "$HOME/notified"\n'
                          'if [ -r /proc/$PPID/status ]; then /bin/cat /proc/$PPID/status > "$HOME/usage"; fi\n')
        notify.chmod(0o700)
        env = dict(os.environ, XDG_RUNTIME_DIR=str(runtime), WAYLAND_DISPLAY="stub",
                   HOME=str(runtime), PATH=f"{runtime}:{ROOT / 'bin'}")
        with socket.socket(socket.AF_UNIX) as server:
            server.bind(str(runtime / "stub.ctl"))
            server.settimeout(3)
            server.listen()
            def reply(command, data, helper=False):
                args = ["picklede-tools", "screen"] if helper else ["picklede", "--ctl", command]
                proc = sp.Popen(args, env=env, stdout=sp.PIPE, stderr=sp.PIPE)
                try:
                    with server.accept()[0] as conn:
                        conn.settimeout(3)
                        with conn.makefile("rb") as request:
                            self.assertEqual(request.readline(), command.encode() + b"\n")
                        conn.sendall(data)
                    stdout, stderr = proc.communicate(timeout=4)
                    return sp.CompletedProcess(args, proc.returncode, stdout, stderr)
                finally:
                    if proc.poll() is None:
                        proc.kill()
                        proc.communicate(timeout=2)
            complete = reply("screenshot", b"png\n" + png)
            complete.check_returncode()
            self.assertEqual(complete.stdout, png)
            for command, data in [("screenshot", b"png\n" + png[:-12]),
                                  ("screenshot", b"png\n" + png[:-1]),
                                  ("query", b'{"active":'), ("watch", b'{"locked":')]:
                with self.subTest(command=command, length=len(data)):
                    result = reply(command, data)
                    self.assertNotEqual(result.returncode, 0)
                    self.assertEqual(result.stdout, b"")
            result = reply("screenshot", b"png\n" + png[:-12], helper=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertFalse((runtime / "Pictures").exists())
            self.assertFalse((runtime / "notified").exists())
            # Uncompressed DEFLATE blocks exercise a large transfer with predictable content.
            header = struct.pack(">IIBBBBB", 1920, 1080, 8, 2, 0, 0, 0)
            image = (png[:8] + chunk(b"IHDR", header)
                     + chunk(b"IDAT", zlib.compress(bytes((1920 * 3 + 1) * 1080), level=0))
                     + chunk(b"IEND", b""))
            result = reply("screenshot", b"png\n" + image, helper=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            saved, = (runtime / "Pictures/Screenshots").iterdir()
            self.assertEqual(saved.suffix, ".png")
            self.assertTrue(saved.read_bytes() == image)
            self.assertTrue((runtime / "notified").exists())
            if (runtime / "usage").exists():
                for line in (runtime / "usage").read_text().splitlines():
                    if line.startswith("VmHWM:"):
                        print(f"headless screenshot saver: {len(image)} bytes, peak {line.split()[1]} KiB", flush=True)

    def test_screenshot_tools_on_two_private_outputs(self):
        fixture = Path.home() / "capture-tools"
        fixture.mkdir()
        selection = fixture / "slurp"
        selection.write_text('#!/bin/sh\n[ -n "$SELECTION" ] || exit 1\nprintf "%s\\n" "$SELECTION"\n')
        selection.chmod(0o700)
        notify = fixture / "notify-send"
        notify.write_text('#!/bin/sh\nprintf "%s\\n" "$2" >> "$HOME/saved"\n')
        notify.chmod(0o700)
        binary = ROOT / "bin/picklede"
        server = sp.Popen([*WITH_DRIVER, binary, "--serve"], stdout=sp.DEVNULL)
        env = dict(os.environ, WAYLAND_DISPLAY="picklede-0", PATH=f"{fixture}:{ROOT / 'bin'}")
        folder = Path.home() / "Pictures/Screenshots"
        saved = Path.home() / "saved"
        def capture(action, choice=""):
            return sp.run([ROOT / "bin/picklede-tools", action], env=dict(env, SELECTION=choice),
                          timeout=12, capture_output=True, text=True)
        try:
            for _ in range(120):
                self.assertIsNone(server.poll())
                if (Path.home() / "picklede-0.ctl").is_socket():
                    break
                time.sleep(0.025)
            sp.run([binary, "--ctl", "outputs", "2", "horizontal"], env=env, check=True, timeout=4)
            capture("region").check_returncode()
            for invalid in ("1 2 invalid 4", "0 0 0 8", "2559 0 2 1"):
                self.assertNotEqual(capture("region", invalid).returncode, 0)
            self.assertFalse(folder.exists())
            self.assertFalse(saved.exists())
            capture("screen").check_returncode()
            capture("region", "1278 719 4 1").check_returncode()
            files = [Path(name) for name in saved.read_text().splitlines()]
            self.assertEqual(len(files), 2)
            self.assertNotEqual(*files)
            self.assertCountEqual(folder.iterdir(), files)
            self.assertEqual(folder.stat().st_mode & 0o777, 0o700)
            for image, size in zip(files, [(2560, 720), (4, 1)]):
                self.assertEqual(image.stat().st_mode & 0o777, 0o600)
                with image.open("rb") as png:
                    self.assertEqual(png.read(8), b"\x89PNG\r\n\x1a\n")
                    png.seek(16)
                    self.assertEqual(struct.unpack(">II", png.read(8)), size)
        finally:
            server.terminate()
            try:
                server.wait(timeout=4)
            except sp.TimeoutExpired:
                server.kill()
                server.wait(timeout=2)

    @unittest.skipUnless(all(Path("/usr/bin", app).is_file() for app in ("slurp", "swaybg")),
                         "Slurp or swaybg unavailable")
    def check_screenshot_shortcuts(self):
        root = Path.home()
        host = os.environ["PICKLEDE_TEST_HOST"]
        self.assertRegex(host, r"^wayland-[0-7]$")
        self.assertEqual(root, Path(os.environ["XDG_RUNTIME_DIR"]))
        self.assertTrue((root / host).is_socket())
        env = dict(os.environ, WAYLAND_DISPLAY=host, PATH=f"{ROOT / 'bin'}:/usr/bin:/bin")
        notify = ROOT / "bin/notify-send"
        notify.write_text('#!/bin/sh\nprintf "%s\\n" "$2" >> "$HOME/saved"\n')
        notify.chmod(0o700)
        # Use only the two packaged bindings, without plugins or device access.
        bindings = tomllib.loads((SHARE / "config.toml").read_text())["bindings"]
        path = root / "shortcuts.toml"
        path.write_text("[bindings]\n" + "".join(
            f'"{key}"={json.dumps(bindings[key])}\n' for key in ("Print", "Shift+Print")))
        binary = ROOT / "bin/picklede"

        def spawn(*args):
            child = sp.Popen([*WITH_DRIVER, *args], env=env, stdin=sp.DEVNULL, stdout=sp.DEVNULL)
            def stop():
                child.terminate()
                try:
                    child.wait(timeout=3)
                except sp.TimeoutExpired:
                    child.kill()
                    child.wait(timeout=2)
            self.addCleanup(stop)
            return child

        def wait_for(condition, description):
            await_ready(condition, description, timeout=5)

        server = spawn(binary, "--serve", "--nested", "--config", path)
        env["WAYLAND_DISPLAY"] = "picklede-0"
        def ready(_):
            self.assertIsNone(server.poll(), "Private screenshot compositor exited during startup")
            return (root / "picklede-0.ctl").is_socket()
        wait_for(ready, "Missing compositor")
        def ctl(*args, deadline=None):
            return sp.check_output([binary, "--ctl", *args], env=env, timeout=stream_timeout(deadline))
        ctl("outputs", "2", "horizontal")
        def strips(deadline=None):
            return output_strips(ctl("screenshot", "0", "90", "2560", "1", deadline=deadline))
        blank = strips()
        spawn("/usr/bin/swaybg", "-o", "HEADLESS-1", "-c", "#ff0000", "-o", "HEADLESS-2", "-c", "#0000ff")
        wait_for(lambda end: len(set(strips(end)) - set(blank)) == 2, "Missing output backgrounds")
        original = strips()
        folder = root / "Pictures/Screenshots"
        saved = root / "saved"
        for action in (b"e", b"d"):
            os.write(0, b"r")
            wait_for(lambda end: all(a != b for a, b in zip(original, strips(end))), "Shift+Print did not open slurp")
            os.write(0, action)
            wait_for(lambda end: strips(end) == original, "Slurp did not dismiss both overlays")
            if action == b"e":
                self.assertFalse(saved.exists())
                self.assertFalse(folder.exists())
        wait_for(lambda _: saved.exists() and saved.read_bytes().endswith(b"\n"), "Missing region screenshot")
        region, = saved.read_text().splitlines()
        # Both endpoints count. Host x=600..700 maps to desktop x=1200..1400.
        self.assertTrue(Path(region).read_bytes() == ctl("screenshot", "1200", "100", "201", "81"))
        os.write(0, b"p")
        wait_for(lambda _: saved.read_bytes().count(b"\n") == 2, "Missing full screenshot")
        whole = Path(saved.read_text().splitlines()[1])
        self.assertTrue(whole.read_bytes() == ctl("screenshot"))
        self.assertCountEqual(folder.iterdir(), [Path(region), whole])

    def test_failed_screenshot_write_removes_only_the_partial_file(self):
        home = Path.home() / "capture-failure"
        folder = home / "Pictures/Screenshots"
        folder.mkdir(parents=True)
        existing = folder / "previous.png"
        existing.write_bytes(b"previous screenshot")
        partial = tools.tempfile.NamedTemporaryFile(suffix=".png", dir=folder, delete=False)
        partial.write(b"partial")
        partial.write = Mock(side_effect=OSError("disk full"))
        def blocks(_):
            yield b"\x89PNG"
            yield b"\r\n\x1a\n"
        with patch.dict(os.environ, HOME=str(home)), patch.object(tools, "screenshot_blocks", blocks), \
             patch.object(tools.tempfile, "NamedTemporaryFile", return_value=partial), patch.object(sp, "run") as notify:
            with self.assertRaisesRegex(OSError, "disk full"):
                tools.screenshot(False)
            notify.assert_not_called()
        self.assertEqual(list(folder.iterdir()), [existing])
        self.assertEqual(existing.read_bytes(), b"previous screenshot")

    def test_screenshot_writer_discards_interrupted_output_and_reaps_the_reader(self):
        home = Path.home() / "capture-interrupted"
        home.mkdir()
        # A helper can die after the CLI has validated an image but before the pipe drains.
        binary = home / "picklede"
        binary.write_text('#!/bin/sh\nprintf "\\211PNG\\r\\n\\032\\npartial"\nexit 8\n')
        binary.chmod(0o700)
        with patch.dict(os.environ, HOME=str(home), PATH=str(home)), patch.object(sp, "run") as notify:
            with self.assertRaises(sp.CalledProcessError):
                tools.screenshot(False)
            self.assertEqual(list((home / "Pictures/Screenshots").iterdir()), [])
            binary.write_text('#!/bin/sh\nexec /bin/sleep 15\n')
            with patch.object(tools.select, "poll") as poll:
                poll.return_value.poll.return_value = []
                with self.assertRaises(sp.TimeoutExpired):
                    tools.screenshot(False)
            notify.assert_not_called()

    def test_late_menu_frame_cannot_trigger_the_next_input(self):
        clock, sent = 0, []
        def pixels(deadline=None):
            nonlocal clock
            if sent == [b"l"]:
                clock = 5.1
                return b"menu"
            return b"blank"
        with patch.object(time, "monotonic", side_effect=lambda: clock), \
             patch.object(os, "write", side_effect=lambda _, action: sent.append(action)):
            with self.assertRaisesRegex(AssertionError, "Menu did not respond"):
                self.cancel_menu_shortcut(b"l", pixels)
        self.assertEqual(sent, [b"l"])

    def cancel_menu_shortcut(self, key, pixels):
        baseline = pixels()
        for action, visible in ((key, True), (b"e", False)):
            os.write(0, action)
            await_ready(lambda end: (pixels(end) != baseline) == visible,
                        f"Menu did not respond to private input {action!r}")

    @unittest.skipUnless(shutil.which("wl-copy") and shutil.which("wl-paste"), "wl-clipboard unavailable")
    def test_wayland_clipboard_tools(self):
        binary = ROOT / "bin/picklede"
        host = os.getenv("PICKLEDE_TEST_HOST")
        if host and not Path("/usr/bin/fuzzel").is_file():
            self.skipTest("Fuzzel unavailable")
        runtime = Path.home() if host else Path.home() / "clipboard"
        if not host:
            runtime.mkdir(mode=0o700)
        config = runtime / "clipboard-config/picklede"
        config.mkdir(parents=True)
        (config / "config.toml").touch()
        env = dict(os.environ, XDG_RUNTIME_DIR=str(runtime), WAYLAND_DISPLAY="picklede-0",
                   XDG_CONFIG_HOME=str(config.parent), PICKLEDE_SESSION="1")
        if host:
            self.assertRegex(host, r"^wayland-[0-7]$")
            self.assertTrue((runtime / host).is_socket())
            (config / "fuzzel.ini").write_bytes((SHARE / "fuzzel.ini").read_bytes())
            env.update(PATH=f"{ROOT / 'bin'}:/usr/bin:/bin", LANG="C.UTF-8")
            shortcut = tomllib.loads((SHARE / "config.toml").read_text())["bindings"]["Super+c"]
            self.assertEqual(shortcut, "exec picklede-tools clipboard")
            path = config / "config.toml"
            path.write_text(f'[bindings]\n"Super+c"={json.dumps(shortcut)}\n')
            server = sp.Popen([*WITH_DRIVER, binary, "--serve", "--nested", "--config", path],
                              env=dict(env, WAYLAND_DISPLAY=host),
                              stdin=sp.DEVNULL, stdout=sp.DEVNULL)
        else:
            server = sp.Popen([*WITH_DRIVER, binary, "--serve"], env=env, stdout=sp.DEVNULL)
        def stop(proc):
            proc.terminate()
            try:
                proc.wait(timeout=3)
            except sp.TimeoutExpired:
                proc.kill()
                proc.wait(timeout=2)
        self.addCleanup(stop, server)
        def ready(_):
            self.assertIsNone(server.poll())
            return (runtime / "picklede-0.ctl").is_socket()
        await_ready(ready, "Missing clipboard control socket", timeout=3)
        self.assertTrue((runtime / "picklede-0").is_socket())
        def ctl(*args, deadline=None):
            return sp.check_output([binary, "--ctl", *args], env=env, timeout=stream_timeout(deadline))
        def focus_helper(proc):
            # wl-clipboard uses a temporary toplevel when the seat requires focus.
            def focused(deadline):
                if proc.poll() is not None:
                    return True
                windows = json.loads(ctl("query", deadline=deadline))["windows"]
                if not windows:
                    return False
                self.assertEqual(len(windows), 1)
                ctl("workspace", "1", deadline=deadline)
                return True
            await_ready(focused, "Clipboard helper did not map its surface")
        def copy(mime, data, record=True):
            process = sp.Popen(["wl-copy", "--foreground", "--type", mime], env=env, stdin=sp.PIPE)
            self.addCleanup(stop, process)
            process.stdin.write(data)
            process.stdin.close()
            focus_helper(process)
            if not record:
                return
            entry_id = None
            def captured(deadline):
                nonlocal entry_id
                items = json.loads(ctl("clipboard", deadline=deadline))
                if items and items[0]["type"] == mime:
                    entry_id = items[0]["id"]
                    return True
                self.assertIsNone(process.poll())
                return False
            await_ready(captured, f"Missing history entry for {mime}")
            return entry_id
        def paste(mime):
            proc = sp.Popen(["wl-paste", "--no-newline", "--type", mime], env=env, stdout=sp.PIPE)
            self.addCleanup(stop, proc)
            focus_helper(proc)
            data, _ = proc.communicate(timeout=5)
            self.assertEqual(proc.returncode, 0)
            return data
        # NUL separates metadata in dmenu. The restored bytes must still include it.
        text = ("prefix\0" + "Ω" * 130 + "\nneedle\n").encode()
        mime = "text/plain;charset=utf-8"
        entry = copy(mime, text)
        self.assertEqual(paste(mime), text)
        data = ctl("screenshot", "0", "0", "12", "8")
        image = copy("image/png", data)
        self.assertEqual(paste("image/png"), data)
        found = json.loads(ctl("clipboard", "search", "needle"))
        self.assertEqual([item["id"] for item in found], [entry])
        self.assertTrue(found[0]["preview"].startswith("prefix\0"))
        self.assertNotIn("needle", found[0]["preview"])
        if host:
            def menu_pixels(deadline=None):
                return ctl("screenshot", "330", "260", "620", "180", deadline=deadline)
            self.cancel_menu_shortcut(b"v", menu_pixels)
            self.assertEqual(paste("image/png"), data)
            # A selection highlight can change before the next prompt has even started.
            launches = runtime / "menus"
            launcher = ROOT / "bin/fuzzel"
            launcher.write_text('#!/bin/sh\necho "$$" >> "$HOME/menus"\nexec /usr/bin/fuzzel "$@"\n')
            launcher.chmod(0o700)
            blank = menu_pixels()
            step = 0
            for actions in (b"2e", b"2n0"):
                proc = sp.Popen([ROOT / "bin/picklede-tools", "clipboard"], env=env, stdin=sp.DEVNULL)
                self.addCleanup(stop, proc)
                last = blank
                for index, action in enumerate(actions):
                    step += 1
                    def menu_ready(deadline):
                        nonlocal last
                        self.assertIsNone(proc.poll(), f"Clipboard menu exited before step {index}")
                        if not launches.exists() or len(launches.read_text().splitlines()) != step:
                            return False
                        current = menu_pixels(deadline)
                        if current in (blank, last):
                            return False
                        last = current
                        return True
                    await_ready(menu_ready, f"Missing clipboard menu at step {index}")
                    os.write(0, bytes([action]))
                self.assertEqual(proc.wait(timeout=5), 0)
                if actions == b"2e":
                    self.assertEqual(paste("image/png"), data)
        else:
            ctl("clipboard", "restore", str(entry))
        self.assertEqual(paste(mime), text)
        self.assertEqual(paste("text/plain"), text)
        self.assertEqual(paste("UTF8_STRING"), text)
        ctl("clipboard", "restore", str(image))
        self.assertEqual(paste("image/png"), data)
        def usage():
            return json.loads(ctl("clipboard", "usage"))
        self.assertEqual(usage(), {"count": 2, "bytes": len(data) + len(text),
                                   "limit_bytes": 16 * 1024**2, "text_only": False})
        options = config / "desktop.json"
        options.write_text('{"clipboard_mib":17}')
        bad = sp.run([binary, "--ctl", "reload"], capture_output=True, env=env, timeout=5)
        self.assertNotEqual(bad.returncode, 0)
        self.assertIn(b"invalid clipboard history limit", bad.stderr)
        self.assertEqual(usage()["count"], 2)
        options.write_text('{"clipboard_mib":1,"clipboard_text_only":true}')
        ctl("reload")
        self.assertEqual(usage(), {"count": 1, "bytes": len(text),
                                   "limit_bytes": 1024**2, "text_only": True})
        self.assertEqual(paste("image/png"), data)
        copy("image/png", data, record=False)
        self.assertEqual(paste("image/png"), data)
        self.assertEqual(usage()["count"], 1)
        ctl("clipboard", "restore", str(entry))
        ctl("clipboard", "clear")
        self.assertEqual(json.loads(ctl("clipboard")), [])
        self.assertEqual(paste(mime), text)
        options.write_text('{"clipboard_mib":0}')
        ctl("reload")
        copy(mime, b"not recorded", record=False)
        self.assertEqual(paste(mime), b"not recorded")
        self.assertEqual(usage()["bytes"], 0)
        self.assertEqual(usage()["limit_bytes"], 0)
        options.write_text("{}")
        ctl("reload")
        self.assertGreater(copy(mime, b"back on"), image)
        self.assertEqual(usage()["count"], 1)

    @unittest.skipUnless(Path("/usr/bin/Xwayland").is_file(), "XWayland unavailable")
    def check_workspace_input(self):
        """Check what the visible client receives, even without motion after switching."""
        root = Path.home()
        host = os.environ["PICKLEDE_TEST_HOST"]
        self.assertRegex(host, r"^wayland-[0-7]$")
        self.assertEqual(root, Path(os.environ["XDG_RUNTIME_DIR"]))
        self.assertTrue((root / host).is_socket())
        shim = ROOT / "bin/Xwayland"
        shim.write_text('#!/bin/sh\nexec /usr/bin/Xwayland "$@" -shm -extension GLX\n')
        shim.chmod(0o700)
        cfg = root / "config.toml"
        cfg.write_text('xwayland=true\nfocus_on_map=true\ndefault_layout="tabbed"\n')
        binary = ROOT / "bin/picklede"
        env = dict(os.environ, WAYLAND_DISPLAY=host, PATH=f"{ROOT / 'bin'}:/usr/bin:/bin",
                   PICKLEDE_PREVIEW_DIR=str(root), GSK_RENDERER="cairo", GTK_A11Y="none",
                   GDK_DEBUG="no-portals", LANG="C.UTF-8")

        def start(*args, **changes):
            proc = sp.Popen([*WITH_DRIVER, *args], env=env | changes, stdin=sp.DEVNULL)
            self.addCleanup(proc.wait, timeout=4)
            self.addCleanup(proc.terminate)
            return proc

        server = start(binary, "--serve", "--nested", "--config", cfg)
        env["WAYLAND_DISPLAY"] = "picklede-0"

        def ctl(*args):
            self.assertIsNone(server.poll())
            return sp.check_output([binary, "--ctl", *args], env=env, timeout=3)

        def query():
            return json.loads(ctl("query"))

        await_ready(lambda _: (root / "picklede-0.ctl").is_socket(), "Missing nested display")
        await_ready(lambda _: query().get("x11_display"), "Missing private XWayland", timeout=10)
        env["DISPLAY"] = query()["x11_display"]
        self.assertRegex(env["DISPLAY"], r"^:[1-9][0-9]{3,4}$")
        client = """
import gi, sys
gi.require_version("Gtk", "4.0")
from gi.repository import GLib, Gtk, Gdk
log = open(sys.argv[1], "a", buffering=1)
window = Gtk.Window(title=sys.argv[1], decorated=False)
area = Gtk.DrawingArea(focusable=True)
window.set_child(area)
drag = Gtk.GestureDrag.new()
drag.connect("drag-begin", lambda *_: area.grab_focus())
drag.connect("drag-end", lambda _, x, y: print("drag" if x > 40 and y > 40 else "click", file=log))
area.add_controller(drag)
keys = Gtk.EventControllerKey.new()
keys.connect("key-pressed", lambda _, key, *_args: print(Gdk.keyval_name(key), file=log))
area.add_controller(keys)
window.present()
GLib.MainLoop().run()
"""
        logs = {}
        for number, backend in enumerate(("x11", "x11", "wayland"), 1):
            ctl("workspace", str(number))
            log = root / f"events-{number}"
            logs[number] = log
            start("/usr/bin/python3", "-B", "-c", client, str(log), GDK_BACKEND=backend)
            await_ready(lambda _: any(w["title"] == str(log) and w["rect"]
                                      and bool(w.get("x11")) == (backend == "x11")
                                      for w in query()["windows"]), f"Missing {backend} window")

        expected = {n: [] for n in logs}

        def send(number, action, event):
            expected[number].append(event)
            os.write(0, action)
            await_ready(lambda _: logs[number].read_text().splitlines() == expected[number],
                        f"Workspace {number} missed {event}")
            self.assertEqual({n: log.read_text().splitlines() for n, log in logs.items()}, expected)

        send(3, b"=", "click")
        for number in (1, 2, 3, 2, 1, 3):
            ctl("workspace", str(number))
            await_ready(lambda _: query()["active"] == number)
            send(number, b"%", "click")
            send(number, b"N", "a")
            send(number, b"d", "drag")

    @unittest.skipUnless(all(shutil.which(app) for app in ("Xwayland", "xev", "waybar")),
                         "XWayland click test applications unavailable")
    def check_fullscreen_clicks(self):
        """Observe X11 client events, including clicks without motion after a resize."""
        import re
        root = Path.home()
        host = os.environ["PICKLEDE_TEST_HOST"]
        self.assertRegex(host, r"^wayland-[0-7]$")
        self.assertEqual(root, Path(os.environ["XDG_RUNTIME_DIR"]))
        self.assertTrue((root / host).is_socket())
        profile = root / "config/picklede"
        profile.mkdir(parents=True, exist_ok=True)
        bar = profile / "bar.json"
        bar.write_text('{"layer":"top","height":30,"exclusive":true,"modules-left":["custom/test"],'
                       '"custom/test":{"format":"Menu"}}')
        style = profile / "bar.css"
        style.write_text("* { min-height: 0; font-size: 12px; }")
        cfg = profile / "config.toml"
        cfg.write_text('xwayland=true\nfocus_on_map=true\ndefault_layout="tabbed"\ntab_height=28\n'
                       f'[plugins]\nbar="waybar -c {bar} -s {style}"\n')
        opts = profile / "desktop.json"
        prefs = {"effects": {"border": 2, "outer_gap": 16}}
        opts.write_text(json.dumps(prefs))
        shim = ROOT / "bin/Xwayland"
        shim.write_text('#!/bin/sh\nexec /usr/bin/Xwayland "$@" -shm -extension GLX\n')
        shim.chmod(0o700)
        env = dict(os.environ, WAYLAND_DISPLAY=host, PATH=f"{ROOT / 'bin'}:/usr/bin:/bin",
                   XDG_CONFIG_HOME=str(profile.parent), PICKLEDE_PREVIEW_DIR=str(root),
                   PICKLEDE_OUTPUT_SIZE="1920x1080", LANG="C")
        binary = ROOT / "bin/picklede"

        def start(*args, stdout=sp.DEVNULL):
            proc = sp.Popen([*WITH_DRIVER, *args], env=env, stdout=stdout)
            self.addCleanup(proc.wait, timeout=4)
            self.addCleanup(proc.terminate)
            return proc

        server = start(binary, "--serve", "--nested", "--config", cfg)
        env["WAYLAND_DISPLAY"] = "picklede-0"

        def ctl(action):
            self.assertIsNone(server.poll())
            return sp.check_output([binary, "--ctl", action], env=env, timeout=3)

        def query():
            return json.loads(ctl("query"))

        await_ready(lambda _: (root / "picklede-0.ctl").is_socket(), "Missing nested display")
        await_ready(lambda _: query().get("x11_display"), "Missing private XWayland", timeout=10)
        display = query()["x11_display"]
        self.assertRegex(display, r"^:[1-9][0-9]{3,4}$")
        log = root / "client-events"
        with log.open("wb") as output:
            client = start("xev", "-display", display, "-1", "-bw", "0", "-event", "structure",
                           "-event", "button", "-geometry", "480x360", stdout=output)

        def events(name):
            self.assertIsNone(client.poll())
            return [line for line in log.read_text().splitlines() if line.startswith(name)]

        for phase in range(5):
            full = phase % 2 == 1
            changes = len(events("ConfigureNotify"))
            if phase == 3:
                opts.write_text(json.dumps(prefs | {"gaming_mode": True}))
                ctl("reload")
            if phase:
                ctl("fullscreen")
            rect = [0, 0, 1920, 1080] if full else [18, 76, 1884, 986]

            def resized(_):
                windows = query()["windows"]
                notifications = events("ConfigureNotify")
                return (len(windows) == 1 and windows[0].get("x11") and windows[0]["rect"] == rect
                        and windows[0]["fullscreen"] == full and len(notifications) > (changes if phase else 0)
                        and f"width {rect[2]}, height {rect[3]}" in notifications[-1])

            try:
                await_ready(resized, f"Missing configure during phase {phase}", timeout=7)
            except AssertionError:
                self.fail(f"Expected {rect}, got {query()['windows']}, events {events('ConfigureNotify')[-3:]}")
            self.assertEqual(query()["gaming_outputs"], [1] if phase == 3 else [])
            points = [(b"(", 960, 120), (b"a", 480, 540), (b"b", 1440, 540),
                      (b")", 960, 960), (b"=", 960, 540)]
            if phase:
                points.insert(0, (b"%", 960, 540))
            for key, x, y in points:
                count = len(events("ButtonRelease"))
                os.write(0, key)
                await_ready(lambda _: len(events("ButtonRelease")) > count, f"Missed {key} in phase {phase}")
                for event in ("ButtonPress", "ButtonRelease"):
                    line = events(event)[-1]
                    coords = re.search(r"\((\d+),\s*(\d+)\),\s*root:\((\d+),\s*(\d+)\)", line)
                    self.assertIsNotNone(coords, line)
                    self.assertEqual(tuple(map(int, coords.groups())), (x-rect[0], y-rect[1], x, y), line)
            if phase == 3:
                # An idle fullscreen client should not need to redraw for this change to take effect.
                for enabled in (False, True):
                    opts.write_text(json.dumps(prefs | {"gaming_mode": enabled}))
                    ctl("reload")
                    expected = [1] if enabled else []
                    await_ready(lambda _: query()["gaming_outputs"] == expected, "Stale fullscreen state after reload")
                    self.assertEqual(query()["windows"][0]["rect"], rect)

    @unittest.skipUnless(all(Path("/usr/bin", app).is_file() for app in ("Xwayland", "xterm", "xclip", "fuzzel")),
                         "XWayland clipboard test applications unavailable")
    def check_x11_clipboard_menu(self):
        """Use the private seat to restore text while an X11 image owns CLIPBOARD."""
        root = Path.home()
        host = os.environ["PICKLEDE_TEST_HOST"]
        self.assertRegex(host, r"^wayland-[0-7]$")
        self.assertEqual(root, Path(os.environ["XDG_RUNTIME_DIR"]))
        self.assertTrue((root / host).is_socket())
        config = root / "config/picklede"
        config.mkdir(parents=True, exist_ok=True)
        profile = tomllib.loads((SHARE / "config.toml").read_text())
        shortcut = profile["bindings"]["Super+c"]
        keys = ("xwayland", "focus_on_map", "default_layout", "tab_height")
        defaults = "".join(f"{key}={json.dumps(profile[key])}\n" for key in keys)
        (config / "config.toml").write_text(f'{defaults}[bindings]\n"Super+c"={json.dumps(shortcut)}\n')
        (config / "fuzzel.ini").write_bytes((SHARE / "fuzzel.ini").read_bytes())
        shim = ROOT / "bin/Xwayland"
        shim.write_text('#!/bin/sh\nexec /usr/bin/Xwayland "$@" -shm -extension GLX\n')
        shim.chmod(0o700)
        env = dict(os.environ, WAYLAND_DISPLAY=host, LANG="C.UTF-8", XDG_CONFIG_HOME=str(config.parent),
                   PATH=f"{ROOT / 'bin'}:/usr/bin:/bin")
        binary = ROOT / "bin/picklede"

        def stop(proc):
            proc.terminate()
            try:
                proc.wait(timeout=3)
            except sp.TimeoutExpired:
                proc.kill()
                proc.wait(timeout=2)

        def start(*args, stdin=sp.DEVNULL):
            proc = sp.Popen([*WITH_DRIVER, *args], env=env, stdin=stdin, stdout=sp.DEVNULL)
            self.addCleanup(stop, proc)
            return proc

        def ctl(*args, deadline=None):
            return sp.check_output([binary, "--ctl", *args], env=env, timeout=stream_timeout(deadline))

        server = start(binary, "--serve", "--nested")
        env["WAYLAND_DISPLAY"] = "picklede-0"
        await_ready(lambda _: (root / "picklede-0.ctl").is_socket(), "Missing private compositor")
        await_ready(lambda end: json.loads(ctl("query", deadline=end)).get("x11_display"),
                    "Missing private XWayland", timeout=10)
        display = json.loads(ctl("query"))["x11_display"]
        self.assertRegex(display, r"^:[1-9][0-9]{3,4}$")
        env["DISPLAY"] = display
        terminal = start("xterm", "-class", "PickleX11", "-e", "/usr/bin/cat")

        def mapped(end):
            self.assertIsNone(terminal.poll(), "Private XTerm exited before mapping")
            state = json.loads(ctl("query", deadline=end))
            focused = state["workspaces"][0]["focus"]
            return any(w["app_id"] == "PickleX11" and w["rect"] and w["id"] == focused for w in state["windows"])

        await_ready(mapped, "XTerm did not receive initial focus", timeout=10)

        def copy(target, data, count):
            proc = start("xclip", "-selection", "clipboard", "-i", "-quiet", "-target", target, stdin=sp.PIPE)
            proc.stdin.write(data)
            proc.stdin.close()
            await_ready(lambda end: len(json.loads(ctl("clipboard", deadline=end))) == count,
                        "Missing X11 history entry")
            return proc

        text = "PickleDE 剪貼簿 🍐".encode()
        copy("UTF8_STRING", text, 1)
        owner = copy("image/png", ctl("screenshot", "0", "0", "12", "8"), 2)
        region = ("screenshot", "330", "260", "620", "180")
        before = ctl(*region)
        os.write(0, b"v")
        await_ready(lambda end: ctl(*region, deadline=end) != before, "Super+C did not open the X11 history")
        os.write(0, b"1")
        await_ready(lambda _: owner.poll() is not None, "X11 selection was not restored")
        self.assertEqual(sp.check_output(["xclip", "-selection", "clipboard", "-o"], env=env, timeout=4), text)
        if Path("/usr/bin/wl-paste").is_file():
            # Let the Wayland helper acquire focus without an IPC override.
            paste = ["wl-paste", "-n", "--type", "text/plain;charset=utf-8"]
            self.assertEqual(sp.check_output(paste, env=env, timeout=4), text)
        self.assertIsNone(terminal.poll())
        self.assertIsNone(server.poll())

    @unittest.skipUnless(all(Path("/usr/bin", app).is_file() for app in ("fuzzel", "weston-simple-shm")),
                         "Fuzzel or weston-simple-shm unavailable")
    def check_detached_launcher(self):
        """Only the private input harness invokes this case."""
        import ctypes
        root = Path.home()
        host = os.environ["PICKLEDE_TEST_HOST"]
        self.assertRegex(host, r"^wayland-[0-7]$")
        self.assertEqual(root, Path(os.environ["XDG_RUNTIME_DIR"]))
        self.assertTrue((root / host).is_socket())
        # Reap the detached client in this dedicated test process after the launcher exits.
        pr_set_child_subreaper = 36
        self.assertEqual(ctypes.CDLL(None).prctl(pr_set_child_subreaper, 1, 0, 0, 0), 0)
        env = dict(os.environ, XDG_CURRENT_DESKTOP="PickleDE", LANG="C.UTF-8",
                   WAYLAND_DISPLAY=host, PATH=f"{ROOT / 'bin'}:/usr/bin:/bin",
                   XDG_DATA_HOME=str(root / "xdg"), XDG_DATA_DIRS=str(root / "empty"),
                   XDG_CACHE_HOME=str(root / "cache"))
        data = root / "xdg/applications"
        data.mkdir(parents=True)
        (root / "cache").mkdir()
        (root / "empty").mkdir()
        script = root / "isolated-app"
        script.write_text("""#!/usr/bin/python3
import json, os, sys, time
from pathlib import Path
assert os.environ["WAYLAND_DISPLAY"] == "picklede-0"
home = Path.home()
parent = os.getpid()
if os.fork():
    os._exit(0)
os.setsid()
(home / "child").write_text(json.dumps([os.getpid(), *sys.argv[1:]]))
for _ in range(200):
    if not Path(f"/proc/{parent}").exists():
        break
    time.sleep(0.02)
else:
    raise RuntimeError("Launcher was not reaped")
os.execl("/usr/bin/timeout", "timeout", "-k", "2s", "12s", "/usr/bin/weston-simple-shm")
""")
        script.chmod(0o700)
        (data / "isolated.desktop").write_text(
            f'[Desktop Entry]\nName=Test App\nType=Application\nExec="{script}" "one two" three\n')
        config = root / "config/picklede"
        config.mkdir(parents=True)
        (config / "fuzzel.ini").write_bytes((SHARE / "fuzzel.ini").read_bytes())
        path = config / "config.toml"
        path.write_text("[regions]\nleft=[0,0,640,720]\n'notes&docs'=[430,75,610,480]\n")
        bindings = tomllib.loads((SHARE / "config.toml").read_text())["bindings"]
        with path.open("a") as shortcuts:
            shortcuts.write("[bindings]\n")
            for key, command in (("Super+d", "launcher"), ("Super+Shift+d", "exec picklede-tools place")):
                self.assertEqual(bindings[key], command)
                shortcuts.write(f'"{key}"={json.dumps(bindings[key])}\n')
        binary = ROOT / "bin/picklede"

        def spawn(*args):
            proc = sp.Popen([*WITH_DRIVER, *args], env=env, stdin=sp.DEVNULL, stdout=sp.DEVNULL)
            def stop():
                proc.terminate()
                try:
                    proc.wait(timeout=3)
                except sp.TimeoutExpired:
                    proc.kill()
                    proc.wait(timeout=2)
            self.addCleanup(stop)
            return proc

        def wait_for(condition, description, seconds=5):
            await_ready(condition, description, timeout=seconds)

        def reap():
            child = root / "child"
            if child.exists():
                pid = json.loads(child.read_text())[0]
                wait_for(lambda _: os.waitpid(pid, os.WNOHANG)[0], "Detached client still alive", 15)
        self.addCleanup(reap)
        spawn(binary, "--serve", "--nested", "--config", path)
        env["WAYLAND_DISPLAY"] = "picklede-0"
        wait_for(lambda _: (root / "picklede-0.ctl").is_socket(), "No private compositor")

        def ctl(*args, deadline=None):
            return sp.check_output([binary, "--ctl", *args], env=env, timeout=stream_timeout(deadline))
        def windows(deadline=None):
            return json.loads(ctl("query", deadline=deadline))["windows"]
        def image(deadline=None):
            return ctl("screenshot", "330", "260", "620", "180", deadline=deadline)
        self.cancel_menu_shortcut(b"l", image)
        self.cancel_menu_shortcut(b"L", image)
        self.assertFalse((root / "child").exists())
        blank = image()
        # A highlight repaint in the previous menu must not trigger the next key.
        menus = root / "menus"
        fuzzel = ROOT / "bin/fuzzel"
        fuzzel.write_text('#!/bin/sh\necho "$$" >> "$HOME/menus"\nexec /usr/bin/fuzzel "$@"\n')
        fuzzel.chmod(0o700)
        step = 0
        # Cancel once, then choose workspace 3, output 1, the custom region, a lock and the sole app.
        for actions in (b"e", b"21200"):
            launcher = spawn(ROOT / "bin/picklede-tools", "place")
            last = blank
            for action in actions:
                step += 1
                def ready(deadline):
                    nonlocal last
                    self.assertIsNone(launcher.poll(), f"Launcher exited before menu {step}")
                    if not menus.exists() or len(menus.read_text().splitlines()) != step:
                        return False
                    current = image(deadline)
                    if current in (blank, last):
                        return False
                    last = current
                    return True
                wait_for(ready, f"Missing Fuzzel menu {step}")
                os.write(0, bytes([action]))
            self.assertEqual(launcher.wait(timeout=6), 0)
            if actions == b"e":
                self.assertFalse((root / "child").exists())
                wait_for(lambda end: image(end) == blank, "Fuzzel stayed open after Escape")
        wait_for(windows, "No detached client")
        self.assertEqual(json.loads((root / "child").read_text())[1:], ["one two", "three"])
        window, = windows()
        self.assertEqual(window["workspace"], 3)
        self.assertTrue(window["locked"])
        ctl("workspace", "3")
        ctl("fullscreen")
        self.assertEqual(windows()[0]["rect"], [430, 75, 610, 480])
        ctl("unlock")
        window, = windows()
        self.assertFalse(window["locked"])
        self.assertEqual(window["rect"], [0, 0, 1280, 720])

    def test_window_switcher_keeps_choices_unique_and_titles_inert(self):
        win = {"app_id": "org.demo.Editor", "title": "報告\n一\0二\t<b> & \u202etitle",
               "workspace": 1, "scratchpad": False}
        state = {"active": 1, "workspaces": [{"id": 1, "focus": 81}],
                 "windows": [dict(win, id=81), dict(win, id=3), dict(win, id=2),
                             dict(win, id=6, workspace=3, scratchpad=True, app_id="", title=""),
                             dict(win, id=7, workspace=3, title="", app_id="Terminal", x11=True)]}
        with patch.object(tools, "ctl", return_value=json.dumps(state)) as ctl, \
                patch.object(sp, "run") as run:
            def choose(args, **kwargs):
                self.assertIn("--dmenu", args)
                rows = kwargs["input"].splitlines()
                self.assertEqual([r.split("#")[-1] for r in rows], ["2", "3", "6", "7", "81"])
                self.assertIn("報告 一 二 <b> & title", rows[0])
                self.assertIn("org.demo.Editor", rows[0])
                self.assertNotIn("\0", kwargs["input"])
                self.assertIn("[3]  Scratchpad", rows[2])
                self.assertIn("Untitled", rows[2])
                self.assertEqual(rows[3].count("Terminal"), 1)
                return Mock(returncode=0, stdout=rows[1] + "\n")
            run.side_effect = choose
            tools.main("windows")
            self.assertEqual([c.args for c in ctl.call_args_list], [("query",), ("focus", "window", "3")])
            for result in [Mock(returncode=1, stdout=""), Mock(returncode=0, stdout="focus window 81\n")]:
                ctl.reset_mock()
                run.side_effect = None
                run.return_value = result
                with self.assertRaises(SystemExit):
                    tools.main("windows")
                ctl.assert_called_once_with("query")
            ctl.reset_mock()
            ctl.return_value = json.dumps(dict(state, windows=[]))
            run.return_value = Mock(returncode=0, stdout="No open windows\n")
            tools.main("windows")
            ctl.assert_called_once_with("query")
            ctl.return_value = '{"locked":true}'
            run.reset_mock()
            tools.main("windows")
            run.assert_not_called()

    def test_launcher_and_clipboard(self):
        with patch.object(tools, "ctl", return_value='{"outputs":[{"id":1}],"regions":{"right":[640,0,640,720]}}'), \
             patch.object(sp, "run") as run:
            run.side_effect = [Mock(returncode=0, stdout=x) for x in
                               ["3", "Output 1", "Right half", "Keep together", ""]]
            tools.main("place")
            self.assertEqual(run.call_args.args[0][-1],
                             "--launch-prefix=picklede --ctl launch workspace=3 output=1 region=right lock --")
        with patch.object(tools, "ctl", return_value='[{"id":7,"preview":"word\\nother"}]') as ctl, \
             patch.object(sp, "run", return_value=Mock(returncode=0, stdout="7  word other\n")):
            tools.main("clipboard")
            ctl.assert_called_with("clipboard", "restore", "7")
        with patch.object(tools, "ctl", return_value=json.dumps([{"id": 8, "preview": "a\0b"}])) as ctl, \
             patch.object(sp, "run", return_value=Mock(returncode=0, stdout="8  a␀b\n")) as run:
            tools.main("clipboard")
            self.assertEqual(run.call_args.kwargs["input"], "8  a␀b\nSearch full text\n")
            ctl.assert_called_with("clipboard", "restore", "8")
        with patch.object(tools, "ctl") as ctl, \
             patch.object(sp, "run", return_value=Mock(returncode=1)):
            tools.main("region")
            ctl.assert_not_called()

    def test_clipboard_full_search_retries_without_restoring_unmatched_items(self):
        preview = '[{"id":8,"preview":"short"}]'
        replies = [Mock(returncode=0, stdout=line + "\n") for line in
                   ("Search full text", "a" * 8192, "nothing", "late words", "8  short")]
        with patch.object(tools, "ctl", side_effect=[preview, "[]", preview, b"ok"]) as ctl, \
             patch.object(sp, "run", side_effect=replies) as run:
            tools.main("clipboard")
            self.assertEqual([call.args for call in ctl.call_args_list], [
                ("clipboard",), ("clipboard", "search", "nothing"),
                ("clipboard", "search", "late words"), ("clipboard", "restore", "8")])
            self.assertIn("Invalid search", run.call_args_list[2].args[0][-1])
            self.assertIn("No matches", run.call_args_list[3].args[0][-1])
        for result in (Mock(returncode=1), Mock(returncode=0, stdout=" \n")):
            with patch.object(tools, "ctl", return_value=preview) as ctl, \
                 patch.object(sp, "run", side_effect=[Mock(returncode=0, stdout="Search full text\n"), result]):
                tools.main("clipboard")
                ctl.assert_called_once_with("clipboard")

    def test_native_launcher_keeps_config_and_launch_prefix_as_separate_arguments(self):
        root = Path.home() / "launcher-options"
        profile = root / "My 桌面 & apps" / "picklede"
        profile.mkdir(parents=True)
        config = profile / "config.toml"
        config.write_text('[bindings]\n"Super+d"="launcher"\n')
        ini = profile / "fuzzel.ini"
        ini.write_text("[main]\nterminal=private-terminal -e\n")
        log = root / "arguments"
        client = root / "fuzzel"
        client.write_text("""#!/usr/bin/python3
import json, os, sys
from pathlib import Path
with (Path(os.environ["XDG_RUNTIME_DIR"]) / "arguments").open("a") as output:
    print(json.dumps([os.environ["WAYLAND_DISPLAY"], *sys.argv[1:]]), file=output)
""")
        client.chmod(0o700)
        binary = ROOT / "bin/picklede"
        env = dict(os.environ, XDG_RUNTIME_DIR=str(root), XDG_CONFIG_HOME=str(profile.parent),
                   PATH=str(root), PICKLEDE_PREVIEW_DIR=str(root))
        server = sp.Popen([*WITH_DRIVER, binary, "--serve", "--config", config], env=env,
                          stdin=sp.DEVNULL, stdout=sp.DEVNULL)
        self.addCleanup(server.wait, timeout=3)
        self.addCleanup(server.terminate)
        env["WAYLAND_DISPLAY"] = "picklede-0"
        await_ready(lambda _: (root / "picklede-0.ctl").is_socket(), "No launcher endpoint")
        def check(count, expected):
            sp.run([binary, "--ctl", "launcher"], env=env, check=True, timeout=3)
            await_ready(lambda _: log.exists() and len(log.read_text().splitlines()) >= count,
                        "Missing Fuzzel invocation")
            self.assertEqual(json.loads(log.read_text().splitlines()[count - 1]),
                             ["picklede-0", f"--config={expected}", "--launch-prefix=picklede --ctl exec"])
        check(1, ini)
        with patch.object(preferences, "ROOT", profile), patch.object(preferences, "OPTIONS", profile / "desktop.json"):
            preferences.write_options({"theme": "Paper"})
        sp.run([binary, "--ctl", "reload"], env=env, check=True, timeout=3)
        generated = profile / "generated/Paper/fuzzel.ini"
        self.assertIn("terminal=private-terminal -e", generated.read_text())
        check(2, generated)
        generated.unlink()
        check(3, ini)

    def test_launcher_uses_current_named_regions(self):
        preview = {"outputs": [{"id": 1, "width": 1920, "height": 1080}],
                   "regions": {"left": [0, 0, 960, 1080], "right": [960, 0, 960, 1080]}}
        with patch.object(tools, "ctl", return_value=json.dumps(preview)), patch.object(sp, "run") as run:
            run.side_effect = [Mock(returncode=0, stdout=x) for x in
                               ["2", "Keep assignment", "Left half", "Keep together", ""]]
            tools.main("place")
            self.assertIn("Right half", run.call_args_list[2].kwargs["input"])
            self.assertIn("region=left", run.call_args.args[0][-1])
        state = {"outputs": [{"id": 1}], "regions": {"left": [30, 0, 240, 720], "notes&docs": [270, 0, 480, 720]}}
        with patch.object(tools, "ctl", side_effect=[json.dumps(state), '{"outputs":[],"regions":{}}']), \
             patch.object(sp, "run") as run:
            run.side_effect = [Mock(returncode=0, stdout=x) for x in
                               ["6", "Keep assignment", "Region notes&docs", "Allow moves", "",
                                "4", "Keep assignment", "Floating", "Keep together", ""]]
            tools.main("place")
            self.assertEqual(run.call_args_list[2].kwargs["input"].splitlines(),
                             ["Workspace", "Region left", "Region notes&docs", "Floating", "Fullscreen"])
            prefix = run.call_args.args[0][-1].removeprefix("--launch-prefix=")
            self.assertEqual(shlex.split(prefix),
                             ["picklede", "--ctl", "launch", "workspace=6", "region=notes&docs", "--"])
            tools.main("place")
            self.assertEqual(run.call_args_list[7].kwargs["input"].splitlines(),
                             ["Workspace", "Floating", "Fullscreen"])

    def settings_fixture(self):
        prefs = settings.Settings()
        # These tests drive apply() directly. Keep delayed callbacks out of later GLib loops.
        self.enterContext(patch.object(settings.GLib, "timeout_add"))
        for item in prefs.items.values():
            self.addCleanup(item.disconnect_by_func, prefs.changed)
        return prefs

    def test_custom_shortcuts_update_and_clear_without_deprecated_gsettings_calls(self):
        prefs = self.settings_fixture()
        media = prefs.items["media-keys"]
        path = "/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/picklede-test/"
        entry = settings.Gio.Settings.new_full(prefs.custom_schema, None, path)
        self.addCleanup(media.reset, "custom-keybindings")
        entry.set_string("binding", "<Control><Alt>t")
        entry.set_string("command", "alacritty")
        with warnings.catch_warnings(record=True) as seen, patch.object(settings, "ctl") as ctl, \
             patch.object(settings, "host"):
            warnings.simplefilter("always", DeprecationWarning)
            media.set_strv("custom-keybindings", [path])
            prefs.apply()
            self.assertEqual(json.loads(ctl.call_args.args[1])["shortcuts"], {"Ctrl+Alt+t": "alacritty"})
            entry.set_string("command", "alacritty --title example")
            self.assertTrue(prefs.pending)
            prefs.apply()
            self.assertEqual(json.loads(ctl.call_args.args[1])["shortcuts"]["Ctrl+Alt+t"], "alacritty --title example")
            media.set_strv("custom-keybindings", [])
            prefs.apply()
            self.assertEqual(json.loads(ctl.call_args.args[1])["shortcuts"], {})
            self.assertFalse(prefs.custom)
            deprecated = {str(w.message) for w in seen if issubclass(w.category, DeprecationWarning)}
            self.assertFalse(deprecated, deprecated)

    def test_partial_pointer_schemas_keep_supported_settings(self):
        mouse = {"left-handed": True}
        pad = {"tap-to-click": True, "left-handed": "mouse", "send-events": "unknown"}
        self.assertEqual(list(settings.pointer_commands(mouse, pad)), [
            "input type:pointer left_handed enabled",
            "input type:touchpad tap enabled",
            "input type:touchpad left_handed enabled",
        ])
        self.assertEqual(list(settings.pointer_commands({}, {"send-events": "disabled-on-external-mouse"})),
                         ["input type:touchpad events disabled_on_external_mouse"])
        self.assertEqual(list(settings.pointer_commands({"natural-scroll": False}, {})),
                         ["input type:pointer natural_scroll disabled"])
        self.assertEqual(list(settings.pointer_commands(None, {"left-handed": "mouse"})),
                         ["input type:touchpad left_handed disabled"])

    def test_doctor_reports_the_healthy_bus_during_a_stalled_handshake(self):
        runtime = Path.home() / "doctor"
        panels = runtime / "picklede"
        panels.mkdir(parents=True)
        names = {"system": "org.picklede.MockSystem", "session": "org.picklede.MockSession"}
        (panels / "panels.json").write_text(json.dumps({"demo": {
            "system": [names["system"]], "session": [names["session"]], "providers": []}}))
        bus = settings.dbus.SessionBus()
        owners = [settings.dbus.service.BusName(name, bus, do_not_queue=True) for name in names.values()]
        self.addCleanup(owners.clear)
        self.assertTrue(all(has_owner(bus, name) for name in names.values()))
        for stalled in names:
            with self.subTest(stalled=stalled), socket.socket(socket.AF_UNIX) as silent:
                endpoint = runtime / stalled
                silent.bind(str(endpoint))
                silent.listen()
                silent.settimeout(2)
                env = dict(os.environ, XDG_CONFIG_HOME=str(runtime),
                           DBUS_SYSTEM_BUS_ADDRESS=os.environ["DBUS_SESSION_BUS_ADDRESS"])
                env[f"DBUS_{stalled.upper()}_BUS_ADDRESS"] = "unix:path=" + str(endpoint)
                proc = sp.Popen([ROOT / "bin/picklede-tools", "doctor", "demo"], env=env,
                                stdout=sp.PIPE, stderr=sp.PIPE)
                try:
                    with silent.accept()[0] as peer:
                        peer.settimeout(2)
                        self.assertTrue(peer.recv(128))
                        output, errors = proc.communicate(timeout=4)
                    self.assertEqual(proc.returncode, 0, errors)
                    self.assertEqual(json.loads(output)["missing"], [names[stalled]])
                    self.assertEqual(errors.decode().strip(), f"picklede-tools: {stalled} bus check timed out")
                finally:
                    if proc.poll() is None:
                        proc.kill()
                        proc.communicate(timeout=2)

    def test_gsettings_changes_and_missing_helpers(self):
        with patch.object(tools,"theme",return_value=SHARE / "panels.json"), patch("builtins.print") as output:
            tools.main("doctor","network")
            self.assertIn("org.freedesktop.NetworkManager", json.loads(output.call_args.args[0])["missing"])
        prefs = self.settings_fixture()
        with patch.object(settings, "ctl") as ctl, patch.object(settings, "host") as host:
            prefs.apply()
            prefs.items["keyboard"].set_boolean("repeat", False)
            prefs.items["session"].set_uint("idle-delay", 200)
            prefs.items["screensaver"].set_boolean("lock-enabled", True)
            prefs.items["screensaver"].set_uint("lock-delay", 5)
            prefs.items["mouse"].set_double("speed", 0.75)
            prefs.items["touchpad"].set_boolean("tap-to-click", True)
            prefs.items["interface"].set_string("color-scheme", "prefer-dark")
            self.assertTrue(prefs.pending)
            settings.GLib.timeout_add.assert_called_once_with(120, prefs.apply)
            prefs.apply()
            message = json.loads(ctl.call_args.args[1])
            self.assertEqual(message["rate"], 0)
            self.assertEqual(message["idle_lock"], 205)
            self.assertFalse(message["light"])
            self.assertIn("input type:pointer pointer_accel 0.750", host.call_args.args[0])
            self.assertIn("input type:touchpad tap enabled", host.call_args.args[0])
            previous = prefs.applied
            ctl.side_effect = FileNotFoundError("missing compositor")
            host.side_effect = FileNotFoundError("missing seat")
            prefs.items["keyboard"].set_boolean("repeat", True)
            prefs.items["mouse"].set_double("speed", 0.15)
            prefs.apply()
            self.assertEqual(prefs.applied, previous)
        with patch.object(settings.Gio.SettingsSchemaSource, "get_default", return_value=None):
            self.assertEqual(settings.Settings().items, {})
        values = settings.preferences({"input-sources":{"sources":[("xkb","us+intl")]}},
                                      [{"command":"alacritty","binding":"<Control><Alt>t"}])
        self.assertEqual(values["shortcuts"], {"Ctrl+Alt+t":"alacritty"})
        self.assertEqual(values["variant"], "intl")

    def test_display_name_timeout_closes_the_private_connection(self):
        bus = Mock()
        bus.call_blocking.side_effect = settings.dbus.DBusException(
            "No reply", name="org.freedesktop.DBus.Error.NoReply")
        with self.assertRaisesRegex(settings.dbus.DBusException, "No reply"):
            settings.Displays(bus)
        bus.set_exit_on_disconnect.assert_called_once_with(False)
        bus.call_blocking.assert_called_once_with(
            "org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus",
            "RequestName", "su", (settings.MUTTER, settings.dbus.bus.NAME_FLAG_DO_NOT_QUEUE), timeout=2)
        bus.close.assert_called_once_with()

    def test_display_name_conflict_keeps_the_existing_service(self):
        bus = settings.dbus.SessionBus(private=True)
        self.addCleanup(bus.close)
        first = settings.Displays(bus)
        second = settings.dbus.SessionBus(private=True)
        with self.assertRaises(settings.dbus.exceptions.NameExistsException):
            settings.Displays(second)
        self.assertFalse(second.get_is_connected())
        # libdbus delivers the disconnect when the main loop next dispatches events.
        settings.GLib.MainContext.default().iteration(False)
        owner = bus.call_blocking("org.freedesktop.DBus", "/org/freedesktop/DBus",
                                  "org.freedesktop.DBus", "GetNameOwner", "s",
                                  (settings.MUTTER,), timeout=2)
        self.assertEqual(owner, first.connection.get_unique_name())

    def test_silent_session_bus_does_not_block_power_updates(self):
        runtime = Path.home() / "silent-display"
        runtime.mkdir(mode=0o700)
        for name, body in [
            ("dbus-update-activation-environment", "exit 0"),
            ("picklede", """if [ "$2" = watch ]; then
    echo '{"locked":true,"blank":true}'
    exec /usr/bin/sleep 8
fi"""),
            ("swaymsg", """if [ "$2" = 'output * power off' ]; then
    : > "$XDG_RUNTIME_DIR/power-off"
fi""")]:
            program = runtime / name
            program.write_text("#!/bin/sh\n" + body + "\n")
            program.chmod(0o700)
        endpoint = runtime / "stub.ctl"
        endpoint.touch()
        address = runtime / "silent"
        env = dict(os.environ, XDG_CONFIG_HOME=str(runtime), XDG_RUNTIME_DIR=str(runtime),
                   PICKLEDE_SESSION="1", PATH=str(runtime), WAYLAND_DISPLAY="stub",
                   SWAYSOCK=str(runtime / "seat"), DBUS_SESSION_BUS_ADDRESS=f"unix:path={address}")
        with socket.socket(socket.AF_UNIX) as silent:
            silent.bind(str(address))
            silent.listen()
            silent.settimeout(4)
            proc = sp.Popen([*WITH_DRIVER, ROOT / "bin/picklede-settings"], env=env, stderr=sp.PIPE)
            try:
                with silent.accept()[0] as peer:
                    peer.settimeout(2)
                    self.assertTrue(peer.recv(128))
                    await_ready(lambda _: (runtime / "power-off").exists(),
                                "Session bus handshake blocked the power watch")
                    endpoint.unlink()
                    _, errors = proc.communicate(timeout=3)
                    self.assertEqual(proc.returncode, 0, errors)
                    self.assertIn(b"Session bus", errors)
                    self.assertIn(b"timed out", errors)
            finally:
                if proc.poll() is None:
                    proc.kill()
                    proc.communicate(timeout=2)

    def test_silent_system_bus_does_not_block_display_startup(self):
        runtime = Path.home() / "silent-login"
        runtime.mkdir(mode=0o700)
        activation = runtime / "dbus-update-activation-environment"
        activation.write_text("#!/bin/sh\nexit 0\n")
        activation.chmod(0o700)
        config = runtime / "config.toml"
        config.write_text("[plugins]\nsettings='picklede-settings'\n")
        bus = settings.dbus.SessionBus()
        self.assertFalse(has_owner(bus, settings.MUTTER))
        address = runtime / "silent"
        env = dict(os.environ, XDG_CONFIG_HOME=str(runtime), XDG_RUNTIME_DIR=str(runtime),
                   PATH=f"{runtime}:{ROOT / 'bin'}", PICKLEDE_SESSION="1",
                   DBUS_SYSTEM_BUS_ADDRESS=f"unix:path={address}")
        log = runtime / "settings.log"
        with socket.socket(socket.AF_UNIX) as silent, log.open("wb") as errors:
            silent.bind(str(address))
            silent.listen()
            silent.settimeout(4)
            server = sp.Popen([*WITH_DRIVER, ROOT / "bin/picklede", "--serve", "--config", config],
                              env=env, stdout=sp.DEVNULL, stderr=errors)
            try:
                with silent.accept()[0] as peer:
                    # Never finish the handshake. The private session bus must still work.
                    # Read the initial NUL separately so AUTH always arrives in a later read.
                    deadline = time.monotonic() + 2
                    peer.settimeout(2)
                    self.assertEqual(peer.recv(1), b"\0")
                    auth = bytearray()
                    while not auth.endswith(b"\r\n"):
                        self.assertLess(len(auth), 127, "Oversized authentication line")
                        peer.settimeout(stream_timeout(deadline))
                        part = peer.recv(127 - len(auth))
                        self.assertTrue(part, "Incomplete authentication line")
                        auth.extend(part)
                    self.assertTrue(auth.startswith(b"AUTH"))
                    await_ready(lambda end: has_owner(bus, settings.MUTTER, end),
                                "System bus handshake blocked DisplayConfig", timeout=4)
                    obj = bus.get_object(settings.MUTTER, "/org/gnome/Mutter/DisplayConfig", introspect=False)
                    display = settings.dbus.Interface(obj, settings.MUTTER)
                    self.assertEqual(len(display.GetCurrentState(timeout=3)[1]), 1)
                    self.assertIn("timed out", log.read_text())
                    peer.settimeout(2)
                    self.assertEqual(peer.recv(1), b"", "Cancelled handshake still connected")
            finally:
                server.terminate()
                try:
                    server.wait(timeout=3)
                except sp.TimeoutExpired:
                    server.kill()
                    server.wait(timeout=2)
                await_ready(lambda end: not has_owner(bus, settings.MUTTER, end),
                            "DisplayConfig remained active", timeout=2)

    def test_inhibitor_does_not_wait_for_implicit_introspection(self):
        # Run a login manager double on the private test bus. Never connect to the system bus.
        bus = settings.dbus.SessionBus()
        name = "org.freedesktop.login1"
        self.assertFalse(has_owner(bus, name))
        service = Path.home() / "private-login.py"
        service.write_text("""import dbus, dbus.service
from dbus.mainloop.glib import DBusGMainLoop
from gi.repository import GLib
from pathlib import Path
DBusGMainLoop(set_as_default=True)

class Manager(dbus.service.Object):
    @dbus.service.method("org.freedesktop.DBus.Introspectable", in_signature="", out_signature="s",
                         path_keyword="object_path", connection_keyword="connection")
    def Introspect(self, object_path, connection):
        (Path.home() / "login-introspected").touch()
        return super().Introspect(object_path, connection)

    @dbus.service.method("org.freedesktop.login1.Manager", in_signature="ssss", out_signature="h")
    def Inhibit(self, what, who, why, mode):
        assert (what, who, mode) == ("sleep", "PickleDE", "delay")
        with open(__file__, "rb") as file:
            return dbus.types.UnixFd(file.fileno())

    @dbus.service.signal("org.freedesktop.login1.Manager", signature="b")
    def PrepareForSleep(self, preparing):
        pass

    @dbus.service.method("org.freedesktop.login1.Manager", in_signature="b", out_signature="")
    def TestSleep(self, preparing):
        self.PrepareForSleep(preparing)

bus = dbus.SessionBus()
manager = Manager(bus, "/org/freedesktop/login1")
name = dbus.service.BusName("org.freedesktop.login1", bus, do_not_queue=True)
GLib.MainLoop().run()
""")
        child = sp.Popen([*WITH_DRIVER, "/usr/bin/python3", "-B", service])
        try:
            def ready(end):
                self.assertIsNone(child.poll())
                return has_owner(bus, name, end)
            await_ready(ready, "Missing private login manager")
            proxy = settings.login_proxy(settings.Gio.BusType.SESSION)
            self.assertFalse(proxy.get_connection().get_exit_on_close())
            with patch.object(settings, "login_proxy", return_value=proxy), \
                 patch.dict(os.environ, PICKLEDE_SESSION="1"), patch.object(settings, "Settings"), \
                 patch.object(settings, "Displays"), patch.object(settings, "restore_outputs"), \
                 patch.object(settings, "watch") as watch, patch.object(sp, "run"):
                settings.main()
            power = watch.call_args.args[1]
            self.assertIsNotNone(power.fd)
            def signal(preparing):
                proxy.call_sync("TestSleep", settings.GLib.Variant("(b)", (preparing,)),
                                settings.Gio.DBusCallFlags.NONE, 2000, None)
                def handled(_):
                    settings.GLib.MainContext.default().iteration(False)
                    return (power.fd is None) == preparing
                await_ready(handled, f"Missed PrepareForSleep({preparing})")
            with patch.object(settings, "ctl", return_value='{"locked":true,"lock_confirmed":true}') as ctl:
                signal(True)
                ctl.assert_called_once()
                self.assertTrue(power.locked)
                signal(False)
            with os.fdopen(power.fd, "rb") as inhibitor:
                self.assertEqual(inhibitor.read(), service.read_bytes())
            self.assertFalse((Path.home() / "login-introspected").exists())
        finally:
            child.terminate()
            try:
                child.wait(timeout=3)
            except sp.TimeoutExpired:
                child.kill()
                child.wait(timeout=2)

    def test_invalid_inhibitor_descriptors_are_not_used(self):
        login = Mock()
        reply = settings.GLib.Variant("(h)", (1,))
        for fds in (None, settings.Gio.UnixFDList.new()):
            login.call_with_unix_fd_list_sync.return_value = reply, fds
            with patch.object(settings, "warn") as warn:
                power = settings.Power(Mock(), login)
            self.assertIsNone(power.fd)
            warn.assert_called_once()

    def test_power_order_and_resume(self):
        events = []
        login = Mock()
        fd = os.open(os.devnull, os.O_RDONLY)
        return_inhibitor(login, fd)
        bridge = Mock()
        unavailable = Mock()
        unavailable.connect.side_effect = settings.dbus.DBusException("missing login service")
        self.assertIsNone(settings.Power(bridge, unavailable).login)
        power = settings.Power(bridge, login)
        def request(*args, timeout):
            events.append(args)
            self.assertTrue(0 < timeout <= 2)
            os.fstat(fd)
            if len(events) == 3:
                return '{"locked":true,"lock_confirmed":false}'
            return '{"locked":true,"lock_confirmed":true}' if len(events) >= 4 else '{}'
        with patch.object(settings, "ctl", side_effect=request), patch.object(settings, "host") as host:
            power.sleep(True)
            self.assertEqual(events, [("query",), ("lock-session",), ("query",), ("query",)])
            self.assertIsNone(power.fd)
            self.assertTrue(power.locked)
            with self.assertRaises(OSError):
                os.fstat(fd)
            power.update({"locked":True,"blank":True})
            host.assert_called_with("output * power off")
            login.call_with_unix_fd_list_sync.side_effect = FileNotFoundError("logind unavailable")
            power.sleep(False)
            host.assert_called_with("output * power on")
            power.update({})
            bridge.apply.assert_called_once()
            self.assertEqual(login.call_with_unix_fd_list_sync.call_count, 2)

    def test_sleep_deadline_includes_the_initial_query_and_lock_request(self):
        clock = 0
        timeouts = []
        def slow_request(*args, timeout=2):
            nonlocal clock
            timeouts.append(timeout)
            clock += 1.25 if len(timeouts) <= 2 else 0.6
            return '{"locked":true,"lock_confirmed":true}' if len(timeouts) == 3 else '{}'

        login = Mock()
        return_inhibitor(login, os.open(os.devnull, os.O_RDONLY))
        power = settings.Power(Mock(), login)
        try:
            with patch.object(settings, "ctl", side_effect=slow_request), \
                 patch.object(settings.time, "monotonic", side_effect=lambda: clock), \
                 patch.object(settings, "warn") as warn:
                power.sleep(True)
            self.assertIsNotNone(power.fd, "A late reply released the sleep inhibitor")
            os.fstat(power.fd)
            self.assertEqual(timeouts, [2, 1.75, 0.5])
            warn.assert_called_once()
        finally:
            if power.fd is not None:
                os.close(power.fd)

    def test_pending_lock_keeps_sleep_inhibitor_on_timeout(self):
        login = Mock()
        with open(os.devnull, "rb") as inhibitor:
            return_inhibitor(login, inhibitor.fileno())
            power = settings.Power(Mock(), login)
            with patch.object(settings, "ctl", return_value='{"locked":true,"lock_confirmed":false}') as ctl, \
                 patch.object(settings.time, "monotonic", side_effect=[0, 0, 3]), patch.object(settings, "warn") as warn:
                power.sleep(True)
                ctl.assert_called_once_with("query", timeout=2)
                warn.assert_called_once()
                self.assertEqual(power.fd, inhibitor.fileno())
                os.fstat(power.fd)

    def test_wallpaper_uses_only_local_files(self):
        prefs = self.settings_fixture()
        picture = Path.home() / "wallpaper with spaces.png"
        picture.touch()
        wallpaper = ["/usr/bin/setpriv", "--pdeathsig", "TERM", "--", "swaybg", "-i", str(picture), "-m", "fill"]
        prefs.items["interface"].set_string("color-scheme", "prefer-light")
        prefs.items["background"].set_string("picture-options", "zoom")
        prefs.items["background"].set_string("picture-uri", picture.as_uri())
        with patch.dict(os.environ, PICKLEDE_SESSION="1"), patch.object(settings, "ctl"), \
             patch.object(settings, "host"), patch.object(sp, "Popen") as spawn:
            with patch.dict(os.environ, PICKLEDE_WALLPAPER="nightfall"):
                initial = settings.Settings()
                initial.apply()
                self.assertEqual(initial.desktop_wallpaper, "nightfall")
                spawn.assert_not_called()
            prefs.apply()
            spawn.assert_called_once_with(wallpaper)
            prefs.items["background"].set_string("picture-uri", "https://example.invalid/wallpaper.png")
            prefs.apply()
            spawn.return_value.terminate.assert_called_once()
            background = prefs.items["background"]
            background.set_string("picture-uri", picture.as_uri().replace("file://", "file://example.invalid"))
            prefs.apply()
            self.assertEqual(spawn.call_count, 1)
            background.set_string("picture-uri", "file://missing-path")
            with patch.object(settings, "warn") as warn:
                prefs.apply()
            warn.assert_called_once()
            self.assertEqual(spawn.call_count, 1)
            background.set_string("picture-uri", picture.as_uri().replace("file://", "file://localhost"))
            prefs.apply()
            self.assertEqual(spawn.call_count, 2)
            spawn.assert_called_with(wallpaper)
            power = settings.Power(prefs, None)
            power.update({"wallpaper": "nightfall"})
            prefs.apply()
            self.assertIsNone(prefs.wallpaper)
            self.assertEqual(spawn.call_count, 2)
            power.update({"wallpaper": None})
            prefs.apply()
            spawn.assert_called_with(wallpaper)

    def test_bundled_wallpapers_switch_on_a_private_output(self):
        import gi
        gi.require_version("GdkPixbuf", "2.0")
        from gi.repository import GdkPixbuf
        root = Path.home() / "wallpapers"
        root.mkdir(mode=0o700)
        profile = root / "picklede"
        profile.mkdir()
        cfg = profile / "config.toml"
        cfg.write_text('[plugins]\nwallpaper="picklede-preferences --wallpaper"\n')
        env = dict(os.environ, PATH=f"{ROOT / 'bin'}:/usr/bin:/bin", XDG_CONFIG_HOME=str(root),
                   XDG_RUNTIME_DIR=str(root), PICKLEDE_PREVIEW_DIR=str(root), PICKLEDE_OUTPUT_SIZE="480x270")
        binary = ROOT / "bin/picklede"
        server = sp.Popen([*WITH_DRIVER, binary, "--serve", "--config", cfg], env=env, stdout=sp.DEVNULL)
        self.addCleanup(server.wait, timeout=3)
        self.addCleanup(server.terminate)
        env["WAYLAND_DISPLAY"] = "picklede-0"
        await_ready(lambda _: (root / "picklede-0.ctl").is_socket(), "Missing wallpaper test seat")
        def ctl(*args, end=None):
            return sp.check_output([binary, "--ctl", *args], env=env, timeout=stream_timeout(end))
        def painted(name, end):
            row = ctl("screenshot", "4", "18", "1", "1", end=end)
            loader = GdkPixbuf.PixbufLoader.new_with_type("png")
            loader.write(row)
            loader.close()
            r, g, b = loader.get_pixbuf().get_pixels()[:3]
            if name == "nightfall":
                return 8 < r < 100 and b < 100
            return r > 190 and g > 140 and b < r
        for prefs, name in [({}, "nightfall"), ({"theme": "Paper"}, "daybreak"),
                            ({"theme": "Paper", "wallpaper": "nightfall"}, "nightfall")]:
            (profile / "desktop.json").write_text(json.dumps(prefs))
            ctl("reload")
            snapshot = json.loads(ctl("query"))
            self.assertEqual(snapshot["wallpaper"], name)
            self.assertNotIn("wallpaper", snapshot["plugins"])
            await_ready(lambda end: painted(name, end), f"Missing {name} wallpaper", timeout=8)
        for orientation, x, y in (("horizontal", 480, 0), ("vertical", 0, 270)):
            ctl("outputs", "2", orientation)
            def copies_match(end):
                def line(dx, dy):
                    return ctl("screenshot", str(dx), str(dy + 48), "480", "1", end=end)
                return line(0, 0) == line(x, y) and painted("nightfall", end)
            await_ready(copies_match, f"Wallpaper moved after {orientation} output change")
        ctl("outputs", "1")
        for name in ["daybreak", "nightfall"] * 4 + ["daybreak"]:
            (profile / "desktop.json").write_text(json.dumps({"wallpaper": name}))
            ctl("reload")
        await_ready(lambda end: painted("daybreak", end), "Stale wallpaper after rapid switching", timeout=8)
        (profile / "desktop.json").write_text('{"wallpaper":"../bad"}')
        with self.assertRaises(sp.CalledProcessError):
            ctl("reload")
        self.assertEqual(json.loads(ctl("query"))["wallpaper"], "daybreak")
        for theme in ("Cinder", "Paper"):
            (profile / "desktop.json").write_text(json.dumps({"theme": theme, "wallpaper": "solid"}))
            ctl("reload")
            self.assertEqual(json.loads(ctl("query"))["wallpaper"], "solid")
            loader = GdkPixbuf.PixbufLoader.new_with_type("png")
            loader.write(ctl("screenshot", "0", "0", "480", "270"))
            loader.close()
            pixels = loader.get_pixbuf().get_pixels()
            expected = bytes.fromhex(preferences.THEMES[theme][0])
            self.assertEqual(pixels[:3], expected)
            self.assertTrue(pixels == expected * (480 * 270))
        (profile / "desktop.json").write_text("{}")
        ctl("reload")
        await_ready(lambda end: painted("nightfall", end), "Could not restore wallpaper after solid mode")

    def test_invalid_output_layout_never_reaches_the_compositor(self):
        path = Path.home() / "bad-outputs.json"
        with patch.object(settings, "display_file", return_value=path), patch.object(settings, "ctl") as ctl:
            for data in ("null", "{}", "{", '[true, "vertical"]', '[1.0, "horizontal"]',
                         '[5, "vertical"]', '[2, "invalid"]', "[" * 2000):
                with self.subTest(data=data[:30]):
                    path.write_text(data)
                    with self.assertRaises(ValueError):
                        settings.restore_outputs()
                    ctl.assert_not_called()

    def test_virtual_display_ignores_delayed_monitor_events(self):
        displays = settings.Displays(settings.dbus.SessionBus(private=True))
        self.addCleanup(displays.connection.close)
        self.addCleanup(displays.remove_from_connection)
        single = [{"x": 0, "y": 0}]
        row = single + [{"x": 1280, "y": 0}]
        column = single + [{"x": 0, "y": 720}]
        config = [(i*1280, 0, 1.0, 0, i == 0, [(f"HEADLESS-{i+1}", "1280x720@60", {})])
                  for i in range(2)]
        with patch.object(settings, "ctl", return_value=json.dumps({"outputs": row})) as ctl, \
             patch.object(displays, "MonitorsChanged") as changed:
            serial = displays.GetCurrentState()[0]
            changed.reset_mock()
            ctl.reset_mock()
            displays.update(row)
            ctl.assert_not_called()
            # A delayed single-output watch event arrives after the newer two-output query.
            displays.update(single)
            self.assertEqual(displays.serial, serial)
            self.assertEqual(displays.heads, [(0, 0), (1280, 0)])
            changed.assert_not_called()
            displays.ApplyMonitorsConfig(serial, 0, config, {})
            ctl.return_value = '{"locked":true}'
            displays.update(single)
            self.assertEqual(displays.serial, serial)
            with self.assertRaises(settings.dbus.DBusException) as locked:
                displays.GetCurrentState()
            self.assertEqual(locked.exception.get_dbus_name(), "org.freedesktop.DBus.Error.AccessDenied")
            with self.assertRaises(settings.dbus.DBusException):
                displays.ApplyMonitorsConfig(serial, 1, config, {})
            self.assertEqual(displays.serial, serial)
            ctl.return_value = json.dumps({"outputs": column})
            displays.update(column)
            displays.update(column)
            self.assertEqual(displays.serial, serial + 1)
            self.assertEqual(displays.heads, [(0, 0), (0, 720)])
            changed.assert_called_once_with()

    def test_virtual_display_api(self):
        bus = settings.dbus.SessionBus(private=True)
        self.addCleanup(bus.close)
        displays = settings.Displays(bus)
        heads = [{"x":0,"y":0},{"x":1280,"y":0}]
        def query(*args):
            if args[0] == "outputs":
                heads[1] = {"x":0,"y":720}
            return json.dumps({"outputs":heads})
        with patch.object(settings, "ctl", side_effect=query) as ctl:
            serial, monitors, logical, _ = displays.GetCurrentState()
            self.assertEqual(len(monitors), 2)
            self.assertEqual(logical[1][0], 1280)
            message = settings.dbus.lowlevel.MethodCallMessage(None, "/test", None, "Test")
            message.append(*displays.GetCurrentState(), signature=displays.GetCurrentState._dbus_out_signature)
            config = [(0,i*720,1.0,0,i==0,[(f"HEADLESS-{i+1}","1280x720@60",{})]) for i in range(2)]
            displays.ApplyMonitorsConfig(serial, 0, config, {})
            self.assertFalse(settings.display_file().exists())
            displays.ApplyMonitorsConfig(serial, 2, config, {})
            ctl.assert_any_call("outputs", "2", "vertical")
            settings.restore_outputs()
            ctl.assert_called_with("outputs", "2", "vertical")
            with self.assertRaises(settings.dbus.DBusException):
                displays.ApplyMonitorsConfig(serial, 1, config, {})
            with self.assertRaises(ValueError):
                settings.arrangement(config[::-1][:1])
        displays.remove_from_connection()

    def test_virtual_display_storage_failures_preserve_saved_layout(self):
        displays = settings.Displays(settings.dbus.SessionBus(private=True))
        self.addCleanup(displays.connection.close)
        self.addCleanup(displays.remove_from_connection)
        path = Path.home() / "saved-outputs/outputs.json"
        path.parent.mkdir()
        saved = '[1, "horizontal"]'
        path.write_text(saved)
        state = '{"outputs":[{"x":0,"y":0}]}'
        config = [(0,i*720,1.0,0,i==0,[(f"HEADLESS-{i+1}","1280x720@60",{})]) for i in range(2)]
        with patch.object(settings, "display_file", return_value=path):
            for stage in ("write", "compositor", "replace"):
                with self.subTest(stage=stage), patch.object(settings, "ctl", return_value=state) as ctl:
                    serial = displays.GetCurrentState()[0]
                    ctl.reset_mock()
                    if stage == "compositor":
                        ctl.side_effect = [state, sp.CalledProcessError(1, "outputs")]
                        with self.assertRaises(sp.CalledProcessError):
                            displays.ApplyMonitorsConfig(serial, 2, config, {})
                    else:
                        target = "json.dump" if stage == "write" else "os.replace"
                        with patch(target, side_effect=OSError("disk full")), self.assertRaises(OSError):
                            displays.ApplyMonitorsConfig(serial, 2, config, {})
                    self.assertEqual(path.read_text(), saved)
                    self.assertEqual(list(path.parent.iterdir()), [path])
                    if stage == "write":
                        ctl.assert_called_once_with("query")


if __name__ == "__main__":
    unittest.main()
