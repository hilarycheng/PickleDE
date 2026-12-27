"""On-demand service snapshots for Settings and the session doctor."""
import json
import os
import shutil
import subprocess as sp

SERVICES = {
    "bar": "Panel",
    "notifications": "Notifications",
    "settings": "Settings bridge",
    "xwayland": "XWayland",
    "authentication": "Authentication",
    "rfkill": "Airplane mode",
    "screencast": "Screen sharing backend",
    "input-method": "Input method",
}
HELPERS = {
    "gsd-rfkill": "/usr/libexec/gsd-rfkill",
    "xdg-desktop-portal-wlr": "/usr/libexec/xdg-desktop-portal-wlr",
    "polkit-mate-authentication-agent-1": "/usr/libexec/polkit-mate-authentication-agent-1",
    "polkit-gnome-authentication-agent-1": "/usr/lib/policykit-1-gnome/polkit-gnome-authentication-agent-1",
}
TOOLS = {
    "swaylock": "Screen lock", "fuzzel": "Launcher", "alacritty": "Terminal",
    "slurp": "Region capture", "notify-send": "Notification sender",
    "wpctl": "Audio controls", "gnome-control-center": "System settings",
    "picklede-task-manager": "Task Manager",
}
OPTIONAL = {"playerctld": "Media controls, playerctl package"}
ERRORS = (OSError, ValueError, sp.SubprocessError)


def snapshot(ctl):
    state = {}
    if os.environ.get("WAYLAND_DISPLAY", "").startswith("picklede-"):
        try:
            state = json.loads(ctl("health"))
        except ERRORS:
            pass
    services = state.get("services", {})
    required = dict(TOOLS)
    if not services:
        # Outside a running session, check the packaged profile without connecting to another desktop.
        required.update({"waybar": "Panel", "mako": "Notifications", "Xwayland": "X11 compatibility",
                         "picklede-settings": "Settings bridge", "gsd-rfkill": "Airplane mode",
                         "polkit-mate-authentication-agent-1": "Authentication",
                         "xdg-desktop-portal-wlr": "Screen sharing backend"})
    for key, item in services.items():
        binary = item.get("binary")
        if key in SERVICES and binary and item["status"] not in ("disabled", "running"):
            required[binary] = SERVICES[key]
    missing = {name: purpose for name, purpose in required.items()
               if not shutil.which(HELPERS.get(name, name))}
    optional = {name: purpose for name, purpose in OPTIONAL.items() if not shutil.which(name)}
    return dict(state, services=services, missing=missing, optional=optional)


def build(area, ctl):
    import threading
    from gi.repository import GLib, Gtk, Pango

    def label(text="", style=None, **props):
        widget = Gtk.Label(label=text, xalign=0, wrap=True, wrap_mode=Pango.WrapMode.WORD_CHAR, **props)
        if style:
            widget.add_css_class(style)
        return widget

    header = Gtk.Box(spacing=8)
    summary = label("Checking services…", "heading", hexpand=True)
    summary.set_name("health-summary")
    header.append(summary)
    refresh = Gtk.Button(label="Refresh")
    refresh.set_name("health-refresh")
    refresh.add_css_class("editor-link")
    header.append(refresh)
    area.append(header)
    notice = label(style="notice", visible=False)
    area.append(notice)
    rows = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, visible=False)
    rows.add_css_class("monitor-list")
    rows.add_css_class("rows")
    area.append(rows)
    area.append(label("Desktop tools", "heading", margin_top=7))
    tools = label(style="dim-label")
    tools.set_name("health-tools")
    area.append(tools)
    busy = False
    timer = None

    def service_row(key, title, item, limit, missing):
        status = item["status"]
        running = status == "running"
        unavailable = item.get("binary") in missing
        detail = ""
        if unavailable:
            detail = ("Install mako-notifier, then refresh." if item["binary"] == "mako"
                      else "Install mate-polkit, then refresh." if item["binary"] == "polkit-mate-authentication-agent-1"
                      else f"Restore {item['binary']}, then refresh.")
        elif status == "waiting":
            detail = f"Automatic retry {item['attempts'] + 1} of {limit} pending"
        elif key == "xwayland" and status == "failed":
            detail = "Retry restores X11. Reopen disconnected apps."
        elif status == "failed":
            reason = item.get("reason")
            detail = "Could not start" if reason == "launch" else reason or "Service exited"
            detail = detail.replace("exit status: ", "Exited with code ").replace("signal: ", "Signal ")
            if item.get("attempts") == limit:
                detail += f" · {limit} retries used"
            if key == "bar" and "SIGSEGV" in detail:
                detail += "\nCheck the system bus or turn off Panel → Bluetooth."
        line = Gtk.Box(spacing=12, height_request=44)
        icon = ("emblem-ok-symbolic" if running else "content-loading-symbolic" if status in ("starting", "waiting")
                else "dialog-warning-symbolic" if status == "failed" else "media-playback-stop-symbolic")
        mark = Gtk.Image(icon_name=icon, pixel_size=16)
        mark.add_css_class("health-active" if running else "dim-label")
        line.append(mark)
        text = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2, hexpand=True, valign=Gtk.Align.CENTER)
        text.append(label(title, "heading"))
        if detail:
            text.append(label(detail, "dim-label"))
        line.append(text)
        tag = label("Missing" if unavailable else status.capitalize(), "health-active" if running else "dim-label")
        tag.set_wrap(False)
        tag.set_name("health-" + key)
        line.append(tag)
        if item.get("can_restart") and not unavailable:
            restart = Gtk.Button(label="Restart", valign=Gtk.Align.CENTER, tooltip_text="Restart " + title)
            restart.set_name("health-restart-" + key)
            restart.add_css_class("editor-link")
            restart.connect("clicked", lambda _: request(key, restart=True))
            line.append(restart)
        if item["can_retry"] and not unavailable:
            retry = Gtk.Button(label="Retry", valign=Gtk.Align.CENTER, tooltip_text="Retry " + title)
            retry.set_name("health-retry-" + key)
            retry.update_property([Gtk.AccessibleProperty.LABEL], ["Retry " + title])
            retry.add_css_class("editor-link")
            retry.connect("clicked", lambda _: request(key))
            line.append(retry)
        rows.append(line)

    def display(data, error, retry, remaining):
        nonlocal busy, timer
        busy = False
        refresh.set_sensitive(True)
        rows.set_sensitive(True)
        if not area.get_root():
            return False
        while child := rows.get_first_child():
            rows.remove(child)
        services = data["services"]
        enabled = [entry["status"] for entry in services.values() if entry["status"] != "disabled"]
        if services:
            summary.set_text(f"{enabled.count('running')} of {len(enabled)} services running")
        else:
            summary.set_text("Session unavailable. Refresh after unlocking PickleDE.")
        notice.set_text(error)
        notice.set_visible(bool(error))
        for key, title in SERVICES.items():
            if key in services:
                service_row(key, title, services[key], data["max_retries"], data["missing"])
        rows.set_visible(bool(services))
        details = []
        for kind, title in (("missing", "Missing"), ("optional", "Optional tools missing")):
            entries = [f"{tool} ({purpose})" for tool, purpose in data[kind].items()]
            if entries:
                details.append(title + "  ·  " + ", ".join(entries))
        tools.set_text("\n".join(details) or "All checked tools are available.")
        # Only follow a pending launch while this page is visible. Never poll a healthy desktop.
        if remaining and area.get_mapped() and (retry or {"waiting", "starting"}.intersection(enabled)):
            timer = GLib.timeout_add(650 if retry else 1800, follow_up, remaining - 1)
        return False

    def follow_up(remaining):
        nonlocal timer
        timer = None
        if area.get_mapped():
            request(remaining=remaining)
        return False

    def request(key=None, remaining=9, restart=False):
        nonlocal busy, timer
        if busy:
            return
        if timer is not None:
            GLib.source_remove(timer)
            timer = None
        busy = True
        refresh.set_sensitive(False)
        rows.set_sensitive(False)

        def read():
            error = ""
            if key:
                try:
                    ctl("restart" if restart else "retry", key)
                except ERRORS:
                    error = f"Could not start {SERVICES[key]}. Check its current status."
            GLib.idle_add(display, snapshot(ctl), error, bool(key and not error), remaining)

        threading.Thread(target=read, daemon=True).start()

    refresh.connect("clicked", lambda _: request())
    return request
