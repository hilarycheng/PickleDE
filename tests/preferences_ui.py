"""Exercise the installed GTK controls on the private PickleDE seat."""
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
from gi.repository import GLib, Gtk

app = runpy.run_path(str(Path.home() / "usr/bin/picklede-preferences"))
restore = sys.argv[1] == "restore"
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
    try:
        stack = next(widgets(win, Gtk.Stack))

        def page(name):
            stack.set_visible_child_name(name)
            assert stack.get_visible_child_name() == name
            return stack.get_visible_child()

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
        startup = page("Startup apps")
        search = next(widgets(startup, Gtk.SearchEntry))
        entries = {check.get_label(): check for check in widgets(startup, Gtk.CheckButton)}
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
