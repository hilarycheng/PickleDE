"""Disposable Wayland source document and clipboard target for the application harness."""
import os
from pathlib import Path
import sys

import gi

gi.require_version("Gtk", "4.0")
from gi.repository import Gtk, Gdk, GLib

if (Path.home() != Path("/tmp/seat") or Path("/proc/1/exe").readlink().name != "bwrap"
        or os.environ.get("WAYLAND_DISPLAY") != "picklede-0"):
    raise RuntimeError("Requires the disposable PickleDE seat")

Gtk.init()
window = Gtk.Window(title="Paste into chat")
loop = GLib.MainLoop()


def draw(area, cr, width, height):
    # Stable reference pixels across independent launches and both resolutions.
    cr.scale(width / 1920, height / 1080)
    cr.set_source_rgb(.94, .96, .98)
    cr.paint()
    cr.set_source_rgb(.07, .24, .38)
    cr.rectangle(0, 0, 1920, 160)
    cr.fill()
    cr.set_source_rgb(1, 1, 1)
    cr.set_font_size(56)
    cr.move_to(108, 100)
    cr.show_text("PickleDE      /      Capture and paste")
    cr.set_source_rgb(19 / 255, 89 / 255, 135 / 255)
    cr.rectangle(480, 240, 960, 630)
    cr.fill()
    cr.set_source_rgb(.78, .91, 1)
    cr.arc(858, 452, 36, 0, 6.29)
    cr.fill()
    cr.set_line_width(4)
    cr.move_to(180, 930)
    cr.line_to(1740, 930)
    cr.stroke()


def pasted(clipboard, result):
    texture = clipboard.read_texture_finish(result)
    assert texture and texture.save_to_png(str(Path.home() / "paste.png"))
    loop.quit()


def handle_key(controller, key, code, state):
    if key == Gdk.KEY_v and state & Gdk.ModifierType.CONTROL_MASK:
        window.get_display().get_clipboard().read_texture_async(None, pasted)
        return True
    return False


if sys.argv[1] == "source":
    area = Gtk.DrawingArea()
    area.set_draw_func(draw)
    window.set_child(area)
    window.set_title("Example document")
    window.fullscreen()
else:
    handler = Gtk.EventControllerKey()
    handler.connect("key-pressed", handle_key)
    window.add_controller(handler)
window.connect("close-request", lambda *_: loop.quit())
window.present()
loop.run()
