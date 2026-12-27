"""Exercise the installed GTK controls on the private PickleDE seat."""
import json
import os
from pathlib import Path
import runpy
import struct
import sys
import time

if (os.getenv("WAYLAND_DISPLAY") != "picklede-0" or os.getenv("GSETTINGS_BACKEND") != "memory"
        or not all(os.getenv(key) == str(Path.home()) for key in (
            "DESTDIR", "PICKLEDE_PREVIEW_DIR", "XDG_RUNTIME_DIR"))):
    raise RuntimeError("Use the isolated interactive harness")

import gi

gi.require_version("Gtk", "4.0")
gi.require_version("Gdk", "4.0")
from gi.repository import Gdk, GLib, Gtk

app = runpy.run_path(str(Path.home() / "opt/PickleDE/bin/picklede-preferences"))
action = sys.argv[1]
restore = action == "restore"
completed = []


def widgets(parent, kind):
    if isinstance(parent, kind):
        yield parent
    child = parent.get_first_child()
    while child:
        yield from widgets(child, kind)
        child = child.get_next_sibling()


def exercise():
    win = next((window for window in Gtk.Window.get_toplevels()
                if window.get_title() == "PickleDE Settings" and window.get_mapped()), None)
    if not win:
        return True
    if action == "clipboard":
        def usage():
            return json.loads(app["ctl"]("clipboard", "usage"))
        if not win.is_active():
            return True
        if not getattr(win, "seeded", False):
            data = Gdk.ContentProvider.new_for_value("temporary selection")
            assert win.get_display().get_clipboard().set_content(data)
            win.seeded = True
            return True
        if not usage()["count"]:
            return True
    try:
        stack = next(widgets(win, Gtk.Stack))
        assert not list(widgets(stack.get_child_by_name("Clipboard"), Gtk.SpinButton))
        assert not list(widgets(stack.get_child_by_name("Startup apps"), Gtk.CheckButton))
        assert not any(c.get_tooltip_text() for c in widgets(stack.get_child_by_name("Themes"), Gtk.CheckButton))
        assert not any(w.get_name() in app["INTERFACE_KEYS"]
                       for w in widgets(stack.get_child_by_name("GTK & GNOME"), Gtk.Widget))

        def page(name):
            stack.set_visible_child_name(name)
            assert stack.get_visible_child_name() == name
            return stack.get_visible_child()

        def click(label):
            next(b for b in widgets(win, Gtk.Button) if b.get_label() == label).emit("clicked")

        if action == "arrange":
            previous = app["read_options"]()
            area = page("Desktop")
            click("Arrange")
            context = GLib.MainContext.default()

            def wait_for(condition):
                deadline = time.monotonic() + 3
                while not condition():
                    for _ in range(32):
                        if not context.iteration(False):
                            break
                    assert time.monotonic() < deadline, "The Waybar editor did not receive the drag"
                    time.sleep(0.01)

            def named(name):
                return next(w for w in widgets(area, Gtk.Widget) if w.get_name() == name)

            def contents(section):
                return [w.get_name()[9:] for w in widgets(named("zone-modules-" + section), Gtk.Widget)
                        if w.get_name().startswith("position-")]

            def drag(key, destination):
                source = named("position-" + key)
                target = named(destination)
                wait_for(lambda: source.get_mapped() and target.get_mapped() and min(source.get_width(), target.get_width()) > 0)
                snapshot = json.loads(app["ctl"]("query"))
                rect = next(w["rect"] for w in snapshot["windows"] if w["app_id"] == "org.picklede.Preferences")

                def position(widget, fraction):
                    x, y = widget.translate_coordinates(win, widget.get_width() * fraction, widget.get_height() * .5)
                    return round(x + rect[0]), round(y + rect[1])

                os.write(0, b"@" + struct.pack("<4H", *position(source, .5), *position(target, .2)))
                wait_for(lambda: not source.get_mapped())
                assert app["read_options"]() == previous

            drag("clock", "position-custom/settings")
            assert contents("left") == ["clock", "custom/settings"]
            drag("tray", "zone-modules-center")
            assert contents("center") == ["tray"] and contents("right") == ["cpu", "memory"]
            drag("custom/settings", "position-clock")
            assert contents("left") == ["custom/settings", "clock"]
            # Each move should put keyboard focus back on the same widget in its new position.
            for key, section, expected in ((b"}", "left", ["clock", "custom/settings"]),
                                           (b"{", "left", ["custom/settings", "clock"]),
                                           (b"_", "center", ["tray", "custom/settings"]),
                                           (b"^", "left", ["clock", "custom/settings"]),
                                           (b"{", "left", ["custom/settings", "clock"])):
                assert named("position-custom/settings").has_focus()
                os.write(0, key)
                wait_for(lambda: contents(section) == expected)
                assert app["read_options"]() == previous
            click("Apply")
            saved = app["read_options"]()
            assert saved["panel"]["positions"] == {"modules-left": ["custom/settings", "clock"],
                                                    "modules-center": ["tray"], "modules-right": ["cpu", "memory"]}
            assert json.loads(app["ctl"]("query"))["panel"]["positions"] == saved["panel"]["positions"]
            click("Reset positions")
            click("Apply")
            assert app["read_options"]() == previous
            completed.append(True)
            return False

        if action == "quick":
            previous = app["read_options"]()
            assert previous["applications"] == ["Demo.desktop"]
            notices = page("Notifications")
            motion = next(w for w in widgets(notices, Gtk.DropDown) if w.get_name() == "notice-motion")
            assert motion.get_selected() == 0
            assert any(w.get_name() == "settings-size" for w in widgets(win, Gtk.Button))
            network = page("Network")
            assert not next(w for w in widgets(network, Gtk.Button) if w.get_name() == "network-refresh").get_sensitive()
            method = page("Input Method")
            field = next(w for w in widgets(method, Gtk.Entry) if w.get_name() == "input-method-test")
            field.set_text("Temporary input")
            assert "Temporary input" not in json.dumps(app["read_options"]())
            page("Layout")
            assert not list(widgets(stack.get_child_by_name("Shortcuts"), Gtk.SearchEntry))
            assert any(w.get_name() == "welcome-guide" for w in widgets(win, Gtk.Button))
            original = stack.get_visible_child_name()
            assert not list(widgets(stack.get_child_by_name("Session health"), Gtk.Button))
            health = page("Session health")
            context = GLib.MainContext.default()
            for attempt in range(2):
                deadline = time.monotonic() + 3
                while True:
                    controls = {w.get_name(): w for w in widgets(health, Gtk.Widget)}
                    if controls["health-refresh"].get_sensitive():
                        break
                    context.iteration(False)
                    assert time.monotonic() < deadline, "Session health did not finish"
                    time.sleep(.005)
                assert controls["health-xwayland"].get_text() == "Disabled"
                assert "health-retry-xwayland" not in controls
                assert "fuzzel" in controls["health-tools"].get_text()
                assert app["read_options"]() == previous
                if not attempt:
                    controls["health-refresh"].emit("clicked")
            page(original)
            click("Edit shortcuts")
            assert stack.get_visible_child_name() == "Shortcuts"
            keys = {w.get_name(): w for w in widgets(stack.get_visible_child(), Gtk.Widget)}
            keys["binding-Super+e"].emit("clicked")
            key = keys["shortcut-key"]
            use = keys["shortcut-use"]
            key.set_selected(ord("w") - ord("a"))
            assert not use.get_sensitive() and "Tabbed layout" in keys["shortcut-feedback"].get_text()
            key.set_selected(0)
            assert use.get_sensitive()
            keys["shortcut-super"].set_active(False)
            assert not use.get_sensitive()
            keys["shortcut-super"].set_active(True)
            use.emit("clicked")
            assert keys["binding-Super+e"].get_label() == "Super + A"
            assert app["read_options"]() == previous
            click("Apply")
            assert app["read_options"]() == previous | {"keyboard_shortcuts": {"Super+e": "Super+a"}}
            active = json.loads(app["ctl"]("shortcuts"))["actions"]
            assert any(w["key"] == "Super+e" and w["current"] == "Super+a" for w in active)
            keys["shortcut-reset-all"].emit("clicked")
            assert not keys["shortcut-reset-all"].get_sensitive()
            click("Apply")
            assert app["read_options"]() == previous
            overview = page("Desktop")
            fields = {w.get_name()[8:]: w for w in widgets(overview, Gtk.Widget)
                      if w.get_name().startswith("desktop-")}
            assert fields["startup"].get_label() == "Startup apps  ·  1"
            fields["startup"].emit("clicked")
            assert stack.get_visible_child_name() == "Startup apps"
            demo = next(w for w in widgets(stack.get_visible_child(), Gtk.CheckButton) if w.get_active())
            demo.set_active(False)
            assert fields["startup"].get_label() == "Startup apps  ·  0"
            demo.set_active(True)
            panel = page("Panel")
            next(w for w in widgets(panel, Gtk.Button) if w.get_name() == "panel-monitors").emit("clicked")
            assert stack.get_visible_child_name() == "Desktop" and fields["monitors"].get_visible()
            monitors = {w.get_name()[8:]: w for w in widgets(overview, Gtk.CheckButton)
                        if w.get_name().startswith("monitor-")}
            assert list(monitors) == list(app["MONITORS"])
            variant = next(w for w in widgets(panel, Gtk.DropDown) if w.get_name() == "panel-style")
            assert variant.get_selected_item().get_string() == "Studio"
            variant.set_selected(2)
            assert variant.get_selected_item().get_string() == "Classic"
            click("Waybar preset")
            assert variant.get_selected_item().get_string() == "Compact"
            assert all(w.get_active() for w in monitors.values())
            assert not fields["cpu"].get_sensitive()
            colors = next(w for w in widgets(overview, Gtk.DropDown) if w.get_name() == "desktop-monitor_style")
            assert colors.get_selected() == 0
            colors.set_selected(1)
            click("Local only")
            assert [key for key, w in monitors.items() if w.get_active()] == list(app["LOCAL_MONITORS"])
            click("Clear monitors")
            assert fields["cpu"].get_sensitive()
            monitors["volume"].set_active(True)
            monitors["cpu"].set_active(True)
            next(b for b in widgets(overview, Gtk.Button) if b.get_tooltip_text() == "Move CPU details up").emit("clicked")
            assert [w.get_name() for w in widgets(overview, Gtk.CheckButton)
                    if w.get_name().startswith("monitor-") and w.get_active()] == ["monitor-cpu", "monitor-volume"]
            changes = {"border": 3, "inner_gap": 9, "outer_gap": 16, "smart_gaps": True,
                       "animation": "slide_up", "duration_ms": 180}
            title = fields["title-bar"]
            assert title.get_selected_item().get_string() == "Standard"
            title.set_selected(1)
            layout_title = next(w for w in widgets(page("Layout"), Gtk.DropDown) if w.get_name() == "title-bar-style")
            assert layout_title.get_selected_item().get_string() == "Compact"
            layout_title.set_selected(2)
            assert title.get_selected_item().get_string() == "Thin 3D"
            page("Desktop")
            assert not fields["gaming_mode"].get_active()
            fields["gaming_mode"].set_active(True)
            assert not fields["duration_ms"].get_sensitive()
            fields["animation"].set_selected(1)
            assert fields["duration_ms"].get_sensitive()
            for key, value in changes.items():
                if key in app["EFFECT_CHOICES"]:
                    fields[key].set_selected(list(app["EFFECT_CHOICES"][key]).index(value))
                elif type(value) is bool:
                    fields[key].set_active(value)
                else:
                    fields[key].set_value(value)
            click("One window")
            click("Preview opening")
            fields["battery"].set_active(True)
            fields["mpris"].set_active(True)
            notices = [label for label in widgets(overview, Gtk.Label) if "playerctld" in label.get_text()]
            # The private test PATH only includes the staged PickleDE tools and test doubles.
            assert len(notices) == 1 and notices[0].get_visible()
            fields["mpris"].set_active(False)
            assert not notices[0].get_visible()
            fields["clock"].set_active(True)
            assert app["read_options"]() == previous
            panel = page("Panel")
            assert next(widgets(panel, Gtk.Switch)).get_active()
            assert next(w for w in widgets(panel, Gtk.CheckButton) if w.get_name() == "panel-battery").get_active()
            page("Desktop")
            click("Apply")
            live = json.loads(app["ctl"]("query"))
            assert live["effects"] == changes and live["panel"]["battery"]
            assert live["panel"]["style"] == "compact"
            assert live["gaming_mode"] and live["gaming_outputs"] == []
            assert app["read_options"]()["gaming_mode"] is True
            assert live["title_bar"] == "thin_3d" and live["tab_height"] == 24
            assert app["read_options"]()["title_bar"] == "thin_3d"
            assert live["panel"]["monitors"] == ["cpu", "volume"] and live["panel"]["monitor_style"] == "compact"
            assert app["read_options"]()["panel"]["tray_spacing"] == 10
            assert app["read_options"]()["effects"] == changes
            click("Reset windows")
            assert not fields["gaming_mode"].get_active()
            assert title.get_selected() == layout_title.get_selected() == 0
            page("Panel")
            click("Reset appearance")
            assert variant.get_selected_item().get_string() == "Studio"
            page("Desktop")
            assert not any(w.get_active() for w in monitors.values())
            fields["battery"].set_active(False)
            fields["clock"].set_active(False)
            click("Apply")
            assert json.loads(app["ctl"]("query"))["effects"] == app["EFFECT_DEFAULTS"]
            assert app["read_options"]() == previous
            area = page("Layout")
            mode = next(w for w in widgets(area, Gtk.DropDown) if w.get_name() == "login-resolution")
            assert mode.get_selected() == 0
            before = json.loads(app["ctl"]("query"))["outputs"]
            for size, amount in [((3840, 2160), "94.9"), ((1920, 1080), "23.7"), ((1280, 720), "10.5")]:
                mode.set_selected(1 + app["LOGIN_SIZES"].index(size))
                assert any(amount + " MiB per output" in label.get_text() for label in widgets(area, Gtk.Label))
                click("Apply")
                live = json.loads(app["ctl"]("query"))
                assert live["outputs"] == before
                assert live["login_size"] == list(size)
                assert app["read_options"]().get("login_size") == live["login_size"]
            mode.set_selected(0)
            click("Apply")
            assert "login_size" not in app["read_options"]()
            assert any(label.get_text() == "Applied to this preview." for label in widgets(win, Gtk.Label))
            assert app["read_options"]() == previous
            completed.append(True)
            return False

        if action == "clipboard":
            previous = app["read_options"]()
            area = page("Clipboard")
            limit = next(widgets(area, Gtk.SpinButton))
            images = next(widgets(area, Gtk.Switch))
            assert images.get_active() and limit.get_value_as_int() == 16
            click("Refresh")
            assert any("1 entry" in label.get_text() for label in widgets(area, Gtk.Label))
            click("Clear history…")
            cancel = next(b for b in widgets(area, Gtk.Button) if b.get_label() == "Cancel")
            assert cancel.get_visible()
            cancel.emit("clicked")
            assert not cancel.get_visible() and usage()["count"] == 1
            click("Clear history…")
            click("Clear now")
            assert not usage()["count"] and win.get_display().get_clipboard().is_local()
            assert not next(b for b in widgets(area, Gtk.Button) if b.get_label() == "Clear history…").get_sensitive()
            limit.set_value(2)
            images.set_active(False)
            assert app["read_options"]() == previous
            click("Apply")
            assert usage() == {"bytes": 0, "count": 0, "text_only": True, "limit_bytes": 2 * 1024**2}
            assert app["read_options"]() == previous | {"clipboard_mib": 2, "clipboard_text_only": True}
            limit.set_value(0)
            assert not images.get_sensitive()
            click("Apply")
            assert usage()["limit_bytes"] == 0
            assert any(label.get_text() == "History is off." for label in widgets(area, Gtk.Label))
            page("Layout")
            page("Clipboard")
            assert len(list(widgets(area, Gtk.SpinButton))) == 1
            limit.set_value(16)
            images.set_active(True)
            click("Apply")
            assert usage()["limit_bytes"] == 16 * 1024**2
            assert app["read_options"]() == previous
            completed.append(True)
            return False

        if action in ("panel", "panel-edit", "panel-reset"):
            panel = page("Panel")
            fields = {w.get_name()[6:]: w for w in widgets(panel, Gtk.Widget) if w.get_name().startswith("panel-")}
            assert fields.keys() == app["PANEL_DEFAULTS"].keys(), fields.keys()
            before = app["preferences_bytes"]()
            preview = next(w for w in widgets(panel, Gtk.Box) if w.has_css_class("panel-preview"))

            def readings():
                return [box.get_first_child().get_text() for box in widgets(preview, Gtk.Box)
                        if box.has_css_class("usage-sample") and box.get_visible()]

            if action == "panel":
                assert fields["height"].get_value_as_int() == 30
                assert fields["style"].get_selected_item().get_string() == "Studio"
                assert readings() == ["CPU 12%", "RAM 38%"]
                for index, name in ((1, "Compact"), (2, "Classic"), (0, "Studio")):
                    fields["style"].set_selected(index)
                    assert fields["style"].get_selected_item().get_string() == name
                    charts = [w for w in widgets(preview, Gtk.Picture) if w.get_parent().get_visible()]
                    assert len(charts) == 2 and all(w.get_visible() and w.get_paintable() for w in charts)
                    assert all(w.get_paintable().get_intrinsic_width() == (36 if index == 0 else 26) for w in charts)
                fields["charts"].set_active(False)
                assert all(not w.get_visible() for w in charts)
                fields["charts"].set_active(True)
                assert app["preferences_bytes"]() == before
                assert fields["icons"].get_selected_item().get_string() == "Action icons"
                assert fields["tooltip_delay"].get_selected_item().get_string() == "200 ms"
                fields["tooltip_delay"].set_selected(list(app["PANEL_CHOICES"]["tooltip_delay"]).index(400))
                for key in app["PANEL_METERS"]:
                    assert fields[key].get_active() == (key != "disk")
                    fields[key].set_active(True)
                assert readings() == ["CPU 12%", "RAM 38%", "Disk 52%"]
                assert fields["shortcuts"].get_selected() == 0
                fields["shortcuts"].set_selected(1)
                assert not fields["launcher_icon"].get_sensitive()
                for key, value in (("height", 46), ("font_size", 16), ("icon_size", 20),
                                   ("tray_spacing", 11), ("radius", 12), ("border_width", 2)):
                    fields[key].set_value(value)
                for key, value in (("icons", "both"), ("launcher_icon", "diamond"), ("border", "solid")):
                    fields[key].set_selected(list(app["PANEL_CHOICES"][key]).index(value))
                themes = fields["theme"].get_model()
                fields["theme"].set_selected(next(i for i in range(themes.get_n_items())
                                                  if themes.get_string(i) == "Paper"))
                assert fields["launcher_icon"].get_sensitive()
                assert any("Paper  ·  46 px" == l.get_text() for l in widgets(panel, Gtk.Label))
                next(w for w in widgets(panel, Gtk.Switch)).set_active(False)
            else:
                assert fields["theme"].get_selected_item().get_string() == "Paper"
                if action == "panel-edit":
                    assert fields["tooltip_delay"].get_selected_item().get_string() == "400 ms"
                    fields["tooltip_delay"].set_selected(list(app["PANEL_CHOICES"]["tooltip_delay"]).index(0))
                    assert all(fields[key].get_active() for key in app["PANEL_METERS"])
                    fields["cpu"].set_active(False)
                    fields["disk"].set_active(False)
                    assert readings() == ["RAM 38%"]
                    assert fields["shortcuts"].get_selected() == 1
                    fields["shortcuts"].set_selected(2)
                    assert fields["height"].get_value_as_int() == 46
                    fields["height"].set_value(20)
                    fields["icon_size"].set_value(36)
                    fields["icons"].set_selected(list(app["PANEL_CHOICES"]["icons"]).index("icons"))
                    fields["border"].set_selected(4)
                    assert any("57 px to fit" in l.get_text() for l in widgets(panel, Gtk.Label))
                    fields["height"].set_value(60)
                else:
                    assert fields["height"].get_value_as_int() == 60
                    assert fields["tooltip_delay"].get_selected_item().get_string() == "Off"
                    assert fields["shortcuts"].get_selected() == 2
                    assert fields["memory"].get_active() and not fields["cpu"].get_active()
                    click("Reset appearance")
                    assert fields["tooltip_delay"].get_selected_item().get_string() == "200 ms"
                    assert all(fields[key].get_active() == (key != "disk") for key in app["PANEL_METERS"])
                    assert fields["shortcuts"].get_selected() == 0
                    assert fields["height"].get_value_as_int() == 30
                    clock = next(widgets(panel, Gtk.Switch))
                    assert not clock.get_active()
                    clock.set_active(True)
            assert app["preferences_bytes"]() == before
            click("Apply")
            assert any(label.get_text() == "Applied to this preview." for label in widgets(win, Gtk.Label))
            completed.append(True)
            return False

        if action == "gtk":
            wallpaper = page("Wallpaper")
            follow = next(c for c in widgets(wallpaper, Gtk.CheckButton) if c.get_label() == "Follow desktop")
            assert follow.get_active()
            posters = list(widgets(wallpaper, Gtk.Picture))
            assert len(posters) == 2 and all(p.get_paintable() for p in posters)
            next(c for c in widgets(wallpaper, Gtk.CheckButton) if c.get_name() == "solid").set_active(True)
            assert not follow.get_active()
            next(c for c in widgets(wallpaper, Gtk.CheckButton) if c.get_name() == "daybreak").set_active(True)
            gtk = page("GTK & GNOME")
            interface = app["interface_settings"]()
            fields = {w.get_name(): w for w in widgets(gtk, Gtk.Widget) if w.get_name() in app["INTERFACE_KEYS"]}
            assert ("accent-color" in fields) == interface.props.settings_schema.has_key("accent-color")
            original = {k: interface.get_value(k).unpack() for k in fields}

            def select(key, label):
                dropdown = fields[key]
                model = dropdown.get_model()
                dropdown.set_selected(next(i for i in range(model.get_n_items()) if model.get_string(i) == label))

            def choose_theme(name):
                next(c for c in widgets(page("Themes"), Gtk.CheckButton) if c.get_tooltip_text() == name).set_active(True)

            select("color-scheme", "Follow desktop")
            select("gtk-theme", "Adwaita-dark")
            fields["cursor-size"].set_value(36)
            assert fields["font-name"].get_child().get_text() == original["font-name"]
            fields["font-name"].emit("clicked")
            dialog = next(w for w in Gtk.Window.get_toplevels() if isinstance(w, Gtk.FontChooserDialog))
            # The font chooser loads available faces asynchronously.
            loaded = GLib.MainLoop()
            context = win.get_pango_context()
            family = context.load_font(context.get_font_description()).describe().get_family()
            dialog.set_font(family + " 13")
            def ready():
                if (dialog.get_font() or "").endswith(" 13"):
                    loaded.quit()
                    return False
                return True
            GLib.timeout_add(20, ready)
            limit = GLib.timeout_add(2000, loaded.quit)
            loaded.run()
            chosen = dialog.get_font()
            assert chosen and chosen.endswith(" 13"), (family, chosen)
            GLib.source_remove(limit)
            dialog.response(Gtk.ResponseType.OK)
            fields["text-scaling-factor"].set_value(1.25)
            fields["enable-animations"].set_active(not original["enable-animations"])
            choose_theme("Denim")
            assert all(interface.get_value(k).unpack() == v for k, v in original.items())
            click("Apply")
            assert app["read_options"]()["gtk_follow"]
            assert app["read_options"]()["wallpaper"] == "daybreak"
            assert interface.get_string("color-scheme") == "prefer-dark"
            assert interface.get_string("gtk-theme") == "Adwaita-dark"
            assert interface.get_int("cursor-size") == 36
            assert interface.get_string("font-name") == chosen
            assert interface.get_double("text-scaling-factor") == 1.25
            assert interface.get_boolean("enable-animations") != original["enable-animations"]
            assert interface.get_user_value("icon-theme") is None
            choose_theme("Paper")
            click("Apply")
            assert interface.get_string("color-scheme") == "prefer-light"
            page("GTK & GNOME")
            select("color-scheme", "Dark")
            click("Apply")
            assert "gtk_follow" not in app["read_options"]()
            assert interface.get_string("color-scheme") == "prefer-dark"
            click("Restore defaults")
            follow.set_active(True)
            assert interface.get_int("cursor-size") == 36
            next(c for c in widgets(page("Themes"), Gtk.CheckButton) if c.get_label() == app["PROFILE"]).set_active(True)
            click("Apply")
            assert all(interface.get_user_value(k) is None for k in fields), fields
            assert all(interface.get_value(k).unpack() == v for k, v in original.items())
            completed.append(True)
            return False

        if action in ("custom", "edit", "delete"):
            themes = page("Themes")
            before = app["preferences_bytes"]()
            name = "海港 Blue"
            if action != "custom":
                assert next(c for c in widgets(themes, Gtk.CheckButton) if c.get_tooltip_text() == name).get_active()
            if action == "delete":
                click("Delete theme")
            else:
                click("Customize")
                entries = list(widgets(themes, Gtk.Entry))
                title, base, text, accent, surface = entries
                assert title.get_text() == ("Cinder copy" if action == "custom" else name)
                title.set_text("Paper")
                click("Use theme")
                assert any(l.get_text() == "Choose a unique theme name" for l in widgets(win, Gtk.Label))
                title.set_text(name)
                base.set_text("bad")
                click("Apply")
                assert any("six-digit RGB" in l.get_text() for l in widgets(win, Gtk.Label))
                base.set_text("113355" if action == "custom" else "#0a2E56")
                text.set_text("#fff9ff")
                surface.set_text("224466")
                picker = list(widgets(themes, Gtk.ColorButton))[2]
                color = Gdk.RGBA()
                assert color.parse("#99dda9")
                picker.set_rgba(color)
                picker.emit("color-set")
                assert accent.get_text() == "#99dda9"
                click("Use theme")
                assert next(widgets(themes, Gtk.DropDown)).get_selected() == 3
                assert [c.get_tooltip_text() for c in widgets(themes, Gtk.CheckButton)
                        if c.get_tooltip_text() and c.get_parent().get_visible()] == [name]
                click("Customize")
                base.set_text("000000")
                click("Cancel")
            assert app["preferences_bytes"]() == before
            click("Apply")
            assert any(label.get_text() == "Applied to this preview." for label in widgets(win, Gtk.Label))
            completed.append(True)
            return False

        layout = next(widgets(page("Layout"), Gtk.DropDown))
        assert layout.get_selected_item().get_string() == ("Stacked" if restore else "Tabbed")
        layout.set_selected(app["LAYOUTS"].index("tabbed" if restore else "stacked"))
        height = next(widgets(page("Layout"), Gtk.SpinButton))
        assert height.get_value_as_int() == (36 if restore else 28)
        height.set_value(28 if restore else 36)
        themes = page("Themes")
        colors = list(widgets(themes, Gtk.CheckButton))
        paper = next(c for c in colors if any(label.get_text() == "Paper" for label in widgets(c, Gtk.Label)))
        default = next(c for c in colors if c.get_label() == "Profile default")
        assert paper.get_active() == restore and default.get_active() != restore
        tone = next(widgets(themes, Gtk.DropDown))
        theme_search = next(widgets(themes, Gtk.SearchEntry))
        assert len(app["THEMES"]) >= 48
        tone.set_selected(1)
        assert not paper.get_parent().get_visible()
        tone.set_selected(2)
        assert paper.get_parent().get_visible()
        theme_search.set_text("sEaFoAm")
        theme_search.emit("search-changed")
        assert not paper.get_parent().get_visible()
        assert sum(c.get_parent().get_visible() for c in colors if c != default) == 1
        theme_search.set_text("")
        tone.set_selected(0)
        before = app["preferences_bytes"]()
        for name, (_, expected_ink, _, _) in app["THEMES"].items():
            swatch = next(c for c in colors if any(label.get_text() == name for label in widgets(c, Gtk.Label)))
            swatch.set_active(True)
            ink = win.get_style_context().get_color()
            assert bytes(round(v * 255) for v in (ink.red, ink.green, ink.blue)).hex() == expected_ink, name
        assert app["preferences_bytes"]() == before, "Previewing a color changed the saved desktop"
        (default if restore else paper).set_active(True)
        clock, tray_switch = widgets(page("Panel"), Gtk.Switch)
        assert clock.get_active() != restore
        clock.set_active(restore)
        assert tray_switch.get_active()
        tray_switch.set_active(False)
        tray = page("Applets")
        show = next(b for b in widgets(tray, Gtk.Button) if b.get_label() == "Show tray")
        assert show.get_parent().get_visible()
        show.emit("clicked")
        assert tray_switch.get_active() and not show.get_parent().get_visible()
        assert any("Ubuntu package blueman" in label.get_text() for label in widgets(tray, Gtk.Label))
        label = next(label for label in widgets(tray, Gtk.Label) if label.get_text() == "NetworkManager")
        network = next(widgets(label.get_parent().get_parent(), Gtk.Switch))
        assert network.get_sensitive() and network.get_active() == restore
        assert any(not switch.get_sensitive() for switch in widgets(tray, Gtk.Switch))
        network.set_active(not restore)
        def remove_other():
            next(b for b in widgets(tray, Gtk.Button) if b.get_name() == "remove-Other.desktop").emit("clicked")

        def applet_picker():
            click("Add applet")
            return next(w for w in widgets(tray, Gtk.DropDown) if w.get_name() == "tray-app-picker")

        before = app["preferences_bytes"]()
        if restore:
            remove_other()
        else:
            chooser = applet_picker()
            model = chooser.get_model()
            assert chooser.get_enable_search()
            chooser.set_selected(next(i for i in range(model.get_n_items())
                                      if model.get_string(i).endswith("Other.desktop")))
            click("Add selected")
            assert any(b.get_name() == "remove-Other.desktop" for b in widgets(tray, Gtk.Button))
            model = applet_picker().get_model()
            assert not any(model.get_string(i).endswith("Other.desktop") for i in range(model.get_n_items()))
            next(b for b in widgets(tray, Gtk.Button) if b.get_name() == "cancel-applet").emit("clicked")
        assert app["preferences_bytes"]() == before
        startup = page("Startup apps")
        compatibility = next(w for w in widgets(startup, Gtk.Switch) if w.get_name() == "xwayland-at-login")
        assert compatibility.get_active() == restore
        compatibility.set_active(not restore)
        assert any(label.get_text() == "XWayland stays off for this session." and label.get_visible()
                   for label in widgets(startup, Gtk.Label)) == (not restore)
        search = next(widgets(startup, Gtk.SearchEntry))
        entries = {check.get_label(): check for check in widgets(startup, Gtk.CheckButton)}
        page("Applets")
        page("Startup apps")
        assert len(entries) == len(list(widgets(startup, Gtk.CheckButton)))
        assert "PickleDE Settings" not in entries
        demo = entries["Demo"]
        assert demo.get_active() == restore
        search.set_text("DEMO")
        search.emit("search-changed")
        assert demo.get_visible() and not entries["Other"].get_visible()
        demo.set_active(not restore)
        apply = next(b for b in widgets(win, Gtk.Button) if b.get_label() == "Apply")
        apply.emit("clicked")
        assert any(label.get_text() == "Applied to this preview." for label in widgets(win, Gtk.Label))
        completed.append(True)
    finally:
        win.close()
    return False


GLib.timeout_add(30, exercise)
if app["preferences"]() or not completed:
    raise SystemExit("GTK preferences check did not finish")
