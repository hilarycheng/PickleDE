"""Keyboard, pointer, save and discard workflows in an isolated PickleDE application seat."""
import json
import sys
import time
import unittest

from workloads import Workload, await_ready, png_pixels, processes


class Picture(Workload):
    def circle(self):
        self.input("move 740 310", "button 272 1", "move 1050 550")
        time.sleep(.15)
        self.input("button 272 0")
        await_ready(lambda _: self.ink() > 200, "No visible orange ellipse")

    def ink(self):
        return self.capture(690, 280, 440, 335).count(bytes.fromhex("f0932bff"))

    def dialog(self, title):
        def visible(_):
            windows = self.state()["windows"]
            return len(windows) > 1 and any(title in w["title"] for w in windows)
        await_ready(visible, f"Missing {title} dialog", timeout=6)
        time.sleep(.25)

    def back(self):
        await_ready(lambda _: len(self.state()["windows"]) == 1)
        self.window("org.picklede.Pic")
        time.sleep(.1)

    def launch(self, path):
        app = self.spawn("picklede-pic", "--", str(path))
        self.window("org.picklede.Pic")
        await_ready(lambda _: self.rendered(), "Missing rendered image", timeout=8)
        return app

    def test_editor(self):
        self.pick("pickle pic")
        self.window("org.picklede.Pic")

        def body_is(color):
            return self.capture(400, 450, 32, 32).count(bytes.fromhex(color)) >= 1000

        await_ready(lambda _: body_is("1c1a19ff"), "Missing Cinder palette")
        self.preferences.write_text(json.dumps({"theme": "Paper"}))
        await_ready(lambda _: body_is("f6f2e9ff"), "Viewer did not follow theme changes")
        self.preferences.write_text(json.dumps({"theme": "Cinder"}))
        await_ready(lambda _: body_is("1c1a19ff"))
        self.ctl("close")
        self.closed()
        path, data, _ = self.frame()
        # Launch through the registered MIME handler and verify its exact local argument.
        handler = self.spawn(sys.executable, "-B", "-c", """
import sys
from gi.repository import Gio
for mime in ["image/png", "image/jpeg", "image/gif", "image/webp", "image/bmp"]:
    assert any(a.get_id()=="org.picklede.Pic.desktop" for a in Gio.AppInfo.get_all_for_type(mime)), mime
pic = Gio.DesktopAppInfo.new("org.picklede.Pic.desktop")
assert pic.launch([Gio.File.new_for_path(sys.argv[1])], None)
""", str(path))
        self.assertEqual(handler.wait(5),0)
        self.window("org.picklede.Pic")
        await_ready(lambda _: self.rendered(), "MIME launch failed")
        time.sleep(.35)
        self.key(29, 42, 46)
        await_ready(lambda _: self.clipboard() == str(path), "Copy Path failed")
        self.key(87)
        await_ready(lambda _: self.state()["windows"][0]["fullscreen"], "F11 did not enter fullscreen")
        await_ready(lambda _: self.capture(15, 15, 4, 4)[1:4] in (b"=a\xff", b"=`\xff"),
                    "Fullscreen toolbar covered the image")
        self.key(1)
        await_ready(lambda _: not self.state()["windows"][0]["fullscreen"])
        # Exercise drawing and settle after the fullscreen resize before sampling markup.
        self.key(13)
        time.sleep(.25)
        self.key(11)
        time.sleep(.75)
        before, = processes("picklede-pic").values()
        self.key(50)
        time.sleep(.7)
        after, = processes("picklede-pic").values()
        self.assertEqual(self.ink(), 0)
        for n in range(100):
            x, y = 705 + (n % 10) * 41, 290 + (n // 10) * 31
            self.input(f"move {x} {y}", "button 272 1", f"move {x+26} {y+20}", "button 272 0")
            time.sleep(.035)
        await_ready(lambda _: self.ink() > 18000, "Shape grid did not appear", timeout=6)
        time.sleep(.6)
        grid, = processes("picklede-pic").values()
        for _ in range(99):
            self.key(29,44)
            time.sleep(.018)
        await_ready(lambda _: 100 < self.ink() < 600, "Expected one remaining shape", timeout=8)
        self.key(29,44)
        await_ready(lambda _: self.ink() == 0, "Expected the source after 100 undo operations")
        self.circle()
        self.key(29,44)
        await_ready(lambda _: self.ink() == 0, "Undo failed")
        self.key(29,21)
        await_ready(lambda _: self.ink() > 200, "Redo failed")
        self.key(29,17)
        self.dialog("")
        self.key(1)
        self.back()
        self.assertGreater(self.ink(), 200)
        out = path.with_name("screenshot-marked.png")
        for key in (1, 28):
            self.key(29,42,31)
            self.dialog("Save a new PNG")
            self.key(key)
            self.back()
            if key == 1:
                self.assertFalse(out.exists())
                self.assertEqual(path.read_bytes(), data)
        await_ready(lambda _: out.is_file(), "No saved PNG", timeout=8)
        self.assertEqual(png_pixels(out)[0], (1920,1080))
        self.ctl("clipboard", "clear")
        self.key(29,46)
        await_ready(lambda _: self.clipboard() == "image/png", "Copy Image failed", timeout=8)
        self.assertEqual(self.paste(path)[0], png_pixels(out)[1].count(bytes.fromhex("f0932bff")))
        self.assertTrue(png_pixels(out) == png_pixels(self.root / "paste.png"))
        self.assertEqual(path.read_bytes(), data)
        self.ctl("close")
        self.closed()
        # A failed sibling must not expose the previous frame to Copy or Delete.
        album = self.root / "album"
        album.mkdir()
        good, bad = album / "1.png", album / "2.png"
        good.write_bytes(data)
        bad.write_bytes(b"not a PNG")
        self.launch(good)
        self.key(87)
        await_ready(lambda _: self.state()["windows"][0]["fullscreen"])
        self.key(106)
        await_ready(lambda _: self.state()["windows"][0]["title"] == "2.png — Pickle Pic")
        await_ready(lambda _: body_is("1c1a19ff"), "Previous image still visible")
        self.ctl("clipboard", "clear")
        self.key(29, 42, 46)
        self.key(111)
        self.key(105)
        await_ready(lambda _: self.rendered(), "Could not return from damaged image")
        self.assertEqual(len(self.state()["windows"]), 1)
        self.assertEqual(self.clipboard(), "")
        self.assertEqual(good.read_bytes(), data)
        self.ctl("close")
        self.closed()
        print(f"Pic idle {before[0]} KiB, markup {after[0]} KiB, delta {after[0]-before[0]} KiB, "
              f"100 edits {grid[0]} KiB, delta {grid[0]-after[0]} KiB", flush=True)


if __name__ == "__main__":
    if not unittest.TextTestRunner(verbosity=2).run(Picture("test_editor")).wasSuccessful():
        raise SystemExit(1)
