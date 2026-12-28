"""Compare a private nested EGL desktop with its headless Wayland parent."""
import json
import os
from pathlib import Path
import subprocess as sp
import sys
import time

import gi

gi.require_version("GdkPixbuf", "2.0")
from gi.repository import GdkPixbuf

ROOT = Path.home()
if (ROOT != Path(os.environ["XDG_RUNTIME_DIR"]) or ROOT != Path(os.environ["TMPDIR"])
        or os.getenv("WLR_BACKENDS") != "headless" or os.getenv("LIBGL_ALWAYS_SOFTWARE") != "1"
        or os.getenv("WAYLAND_DISPLAY") or os.getenv("DISPLAY")):
    raise RuntimeError("Use scripts/headless gpu with a temporary home")

binary = sys.argv[1]
children = []


def spawn(args, env):
    child = sp.Popen(["/usr/bin/setpriv", "--pdeathsig", "TERM", "--", *args], env=env)
    children.append(child)
    return child


def wait_for(check, what):
    end = time.monotonic() + 12
    while time.monotonic() < end:
        for proc in children:
            if proc.poll() is not None:
                raise RuntimeError(f"Process exited during {what} with status {proc.returncode}")
        if check():
            return
        time.sleep(0.06)
    raise RuntimeError(f"Timed out waiting for {what}")


def stop():
    proc = children.pop()
    proc.terminate()
    try:
        proc.wait(timeout=4)
    except sp.TimeoutExpired:
        proc.kill()
        proc.wait()
        raise


def colors(data, width=800, height=600):
    loader = GdkPixbuf.PixbufLoader.new_with_type("png")
    loader.write(data)
    loader.close()
    image = loader.get_pixbuf()
    assert (image.get_width(), image.get_height()) == (width, height)
    pixels = image.get_pixels()
    x = (width // 2) * image.get_n_channels()
    return [pixels[i:i+3].hex() for i in (y * image.get_rowstride() + x
                                         for y in (height // 4, height * 3 // 4))]


client = """
import gi
gi.require_version("Gtk", "4.0")
from gi.repository import GLib, Gtk
Gtk.init()
window = Gtk.Window(title="Frame test")
area = Gtk.DrawingArea()
def draw(widget, cr, width, height):
    for index, rgb in enumerate(((255, 34, 0), (68, 204, 136))):
        cr.set_source_rgb(*(channel / 255 for channel in rgb))
        cr.rectangle(0, index*height/2, width, height/2)
        cr.fill()
area.set_draw_func(draw)
window.set_child(area)
window.fullscreen()
window.present()
GLib.MainLoop().run()
"""
try:
    spawn([binary, "--serve"], dict(os.environ, PICKLEDE_OUTPUT_SIZE="800x600"))
    wait_for(lambda: (ROOT / "picklede-0.ctl").is_socket(), "headless PickleDE parent")
    parent = dict(os.environ, WAYLAND_DISPLAY="picklede-0")
    profile = ROOT / "test.toml"
    profile.write_text('default_layout = "tabbed"\ntab_height = 20\n')
    for requested in ("gles", "auto", "pixman", "missing-driver"):
        env = dict(parent, PICKLEDE_SESSION="1", PICKLEDE_RENDERER=requested, PICKLEDE_OUTPUT_SIZE="800x600")
        if requested == "missing-driver":
            # Force a real EGL initialization failure on the GLVND stack.
            env.update(PICKLEDE_RENDERER="gles", __EGL_VENDOR_LIBRARY_FILENAMES=str(ROOT / "absent.json"))
        spawn([binary, "--serve", "--nested", "--config", profile], env)
        env["WAYLAND_DISPLAY"] = "picklede-1"
        wait_for(lambda: (ROOT / "picklede-1.ctl").is_socket(), "control socket")

        def ctl(*args):
            return sp.check_output([binary, "--ctl", *args], env=env, timeout=5)

        info = json.loads(ctl("query"))
        assert info["renderer"] == ("gles" if requested == "gles" else "pixman"), info
        spawn([sys.executable, "-c", client], env)
        wait_for(lambda: bool(json.loads(ctl("query"))["windows"]), "test surface")
        expected = ["ff2200", "44cc88"]
        wait_for(lambda: colors(ctl("screenshot", "0", "0", "800", "600")) == expected, "capture colors")
        assert colors(ctl("screenshot", "active")) == expected
        assert ctl("screenshot", "37", "243", "103", "117", "copy").strip() == b"ok"
        entry = json.loads(ctl("clipboard"))[0]
        assert entry["type"] == "image/png" and entry["size"] > 50
        invalid = sp.run([binary, "--ctl", "clipboard", "png"], env=env, input=b"short",
                         capture_output=True, timeout=5)
        assert invalid.returncode and json.loads(ctl("clipboard"))[0] == entry
        assert sp.check_output([binary, "--ctl", "clipboard", "png"], env=env,
                               input=ctl("screenshot", "active"), timeout=5).strip() == b"ok"
        assert json.loads(ctl("clipboard"))[0]["size"] == len(ctl("screenshot", "active"))
        # Off-center, odd-width crops catch inverted Y origins and row-stride mistakes.
        for rect, samples in [((37, 243, 103, 117), expected),
                              ((199, 90, 11, 33), [expected[0]] * 2),
                              ((745, 517, 55, 83), [expected[1]] * 2)]:
            crop = ctl("screenshot", *map(str, rect))
            assert colors(crop, *rect[2:]) == samples, (requested, rect)
        wait_for(lambda: colors(sp.check_output([binary, "--ctl", "screenshot"], env=parent, timeout=4)) == expected,
                 "host presentation")
        stop()
        wait_for(lambda: not json.loads(ctl("query"))["windows"], "client close")
        if requested == "gles":
            # Repaint after the CPU copy is gone, then clear and reload the texture.
            options = Path(os.environ["XDG_CONFIG_HOME"]) / "picklede/desktop.json"
            options.parent.mkdir(parents=True, exist_ok=True)

            def wallpaper(name):
                options.write_text(json.dumps({"wallpaper": name}))
                ctl("reload")

            def sample():
                return colors(ctl("screenshot", "0", "0", "800", "600"))

            # Reload acknowledges the option before the decode and presentation finish.
            def painted(excluded):
                pixels = sample()
                return pixels[0] != pixels[1] and tuple(pixels) not in excluded and sample() == pixels

            wallpaper("solid")
            wait_for(lambda: len(set(sample())) == 1, "solid fill")
            solid = sample()
            assert solid[0] == solid[1]
            wallpaper("daybreak")
            wait_for(lambda: painted(set()), "builtin wallpaper")
            day = sample()
            wallpaper("daybreak")
            assert (repeated := sample()) == day, (repeated, day)
            wallpaper("nightfall")
            wait_for(lambda: painted({tuple(day)}), "replacement wallpaper")
            wallpaper("solid")
            wait_for(lambda: sample() == solid, "solid after nightfall")
            wallpaper("daybreak")
            wait_for(lambda: sample() == day, "restored wallpaper")
            seen = {tuple(day)}
            for name in ("starlight", "milkyway", "aurora", "moonlight", "chillhills", "oceanbreeze"):
                wallpaper(name)
                wait_for(lambda: painted(seen), name)
                seen.add(tuple(sample()))
                assert json.loads(ctl("query"))["wallpaper"] == name
            options.unlink()
        stop()
        print(requested, info["renderer"], info["graphics_driver"], "full, crop and host colors passed")
finally:
    while children:
        stop()
