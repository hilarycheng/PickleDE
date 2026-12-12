"""Exercise the installed GTK controls on the private PickleDE seat."""
import json
import os
from pathlib import Path
import runpy
import sys

if (os.getenv("WAYLAND_DISPLAY") != "picklede-0" or os.getenv("GSETTINGS_BACKEND") != "memory"
        or not all(os.getenv(key) == str(Path.home()) for key in (
            "DESTDIR", "PICKLEDE_PREVIEW_DIR", "XDG_RUNTIME_DIR"))):
    raise RuntimeError("Use the isolated interactive harness")

import gi

gi.require_version("Gtk", "4.0")
gi.require_version("Gdk", "4.0")
from gi.repository import Gdk, GLib, Gtk

app = runpy.run_path(str(Path.home() / "usr/bin/picklede-preferences"))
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

        if action == "quick":
            previous = app["read_options"]()
            assert previous["applications"] == ["Demo.desktop"]
            area = page("Layout")
            mode = next(w for w in widgets(area, Gtk.DropDown) if w.get_name() == "login-resolution")
            assert mode.get_selected() == 0
            before = json.loads(app["ctl"]("query"))["outputs"]
            for size, amount in [((3840, 2160), "94.9"), ((1920, 1080), "23.7"), ((1280, 720), "10.5")]:
                mode.set_selected(app["LOGIN_SIZES"].index(size))
                assert any(amount + " MiB per output" in label.get_text() for label in widgets(area, Gtk.Label))
                click("Apply")
                live = json.loads(app["ctl"]("query"))
                assert live["outputs"] == before
                assert live["login_size"] == (None if size == (1280, 720) else list(size))
                assert app["read_options"]().get("login_size") == live["login_size"]
            click("Apply")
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
            if action == "panel":
                assert fields["height"].get_value_as_int() == 30
                for key in app["PANEL_METERS"]:
                    assert not fields[key].get_active()
                    fields[key].set_active(True)
                assert any(l.get_text() == "CPU 12%   RAM 38%   Disk 52%" for l in widgets(panel, Gtk.Label))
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
                    assert all(fields[key].get_active() for key in app["PANEL_METERS"])
                    fields["cpu"].set_active(False)
                    fields["disk"].set_active(False)
                    assert any(l.get_text() == "RAM 38%" for l in widgets(panel, Gtk.Label))
                    assert fields["shortcuts"].get_selected() == 1
                    fields["shortcuts"].set_selected(2)
                    assert fields["height"].get_value_as_int() == 46
                    fields["height"].set_value(20)
                    fields["icon_size"].set_value(36)
                    fields["icons"].set_selected(2)
                    fields["border"].set_selected(4)
                    assert any("57 px to fit" in l.get_text() for l in widgets(panel, Gtk.Label))
                    fields["height"].set_value(60)
                else:
                    assert fields["height"].get_value_as_int() == 60
                    assert fields["shortcuts"].get_selected() == 2
                    assert fields["memory"].get_active() and not fields["cpu"].get_active()
                    click("Reset appearance")
                    assert not any(fields[key].get_active() for key in app["PANEL_METERS"])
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
        assert len(app["THEMES"]) >= 24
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
