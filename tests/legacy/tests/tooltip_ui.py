"""Check popup reuse, accessibility and dense monitor labels on the private Waybar display."""
import os
from pathlib import Path
import time

if (os.environ.get("WAYLAND_DISPLAY") != "picklede-0" or os.environ.get("GDK_BACKEND") != "wayland"
        or not all(os.getenv(key) == str(Path.home()) for key in (
            "XDG_RUNTIME_DIR", "PICKLEDE_PREVIEW_DIR", "DESTDIR"))):
    raise RuntimeError("Use the private interactive harness")

import gi

try:
    gi.require_version("Gtk", "3.0")
except ValueError:
    print("Skipping popup introspection without the GTK 3 bindings")
    raise SystemExit(0)
gi.require_version("Gdk", "3.0")
gi.require_version("Atk", "1.0")
from gi.repository import Atk, Gdk, GLib, Gtk, Pango


def wait_for(condition):
    deadline = time.monotonic() + 2
    while not condition():
        assert time.monotonic() < deadline, "Missing tooltip state transition"
        if not GLib.MainContext.default().iteration(False):
            time.sleep(0.005)


def crossing(kind):
    event = Gdk.Event.new(kind)
    event.window = box.get_window()
    event.detail = Gdk.NotifyType.ANCESTOR
    box.emit("event", event)


def popups():
    return [w for w in Gtk.Window.list_toplevels() if w.get_name() == "picklede-tooltip" and w.get_visible()]


bar = Gtk.Window(name="waybar")
box = Gtk.EventBox()
box.add(Gtk.Label(name="custom-settings", label="Settings"))
bar.add(box)
bar.show_all()
wait_for(box.get_mapped)
first = None
for _ in range(3):
    crossing(Gdk.EventType.ENTER_NOTIFY)
    wait_for(popups)
    popup, = popups()
    assert popup.get_accessible().get_role() == Atk.Role.TOOL_TIP
    assert first is None or first == popup
    first = popup
    crossing(Gdk.EventType.LEAVE_NOTIFY)
    wait_for(lambda: not popups())
bar.destroy()

# Use Waybar's event box hierarchy and update each mapped label like a monitor stream.
bar = Gtk.Window(name="waybar")
bar.get_style_context().add_class("picklede-studio")
row = Gtk.Box()
bar.add(row)
details = "<b>Full reading</b>\nKeep all monitor details"


def monitor(name, reading):
    owner = Gtk.EventBox()
    label = Gtk.Label(name=name)
    label.set_markup(reading)
    label.set_tooltip_markup(details)
    owner.add(label)
    row.add(owner)
    return label


def check(label, expected):
    assert label.get_text() == expected, (label.get_name(), label.get_text(), expected)
    assert label.get_tooltip_markup() == details


tibo = monitor("custom-tibo", "Tibo ● hello")
codex = monitor("custom-codex", "Codex (<b>73%</b>), N: 03-Jan 07:33")
cpu = monitor("custom-cpu_stats", "CPU 12% 0% 1%")
bar.show_all()
wait_for(lambda: all(label.get_mapped() for label in (tibo, codex, cpu)))
check(tibo, "Tibo ●")
check(codex, "Codex 73%")
check(cpu, "CPU 12%")

tibo.set_markup("Tibo ○ text ⚠")
check(tibo, "Tibo ○ ⚠")
tibo.set_markup("Tibo ?")
check(tibo, "Tibo ?")
codex.set_markup("Codex (50% / 80%), N: 03-Jan 07:33")
check(codex, "Codex 50% / 80%")
cpu.set_markup("<span> <span foreground='#69dcc3'> 24.0%</span> ◉ <span foreground='#ffffff'> 1.0%</span>"
               " ◉ <span foreground='#ffffff'> 2.0%</span></span>")
check(cpu, " 24.0%")
# Pango uses UTF-8 byte offsets. Check the percentage even when the icon has a separate style.
attrs = cpu.get_layout().get_attributes()
iterator = attrs.get_iterator()
while iterator.range()[1] <= len(" ".encode()) and iterator.next():
    pass
foreground = iterator.get(Pango.AttrType.FOREGROUND)
assert foreground and foreground.as_color().color.to_string() == "#6969dcdcc3c3"
bar.destroy()
