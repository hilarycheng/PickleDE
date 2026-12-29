"""Use real installed applications on the isolated Wayland seat from applications.py."""
import json
import os
from pathlib import Path
import subprocess as sp
import sys
import time
import unittest
import zipfile

from applications import Apps, GdkPixbuf, await_ready, processes


def ms(start):
    return round((time.monotonic() - start) * 1000)


def png_pixels(path):
    pixbuf = GdkPixbuf.Pixbuf.new_from_file(str(path))
    image = pixbuf.add_alpha(False, 0, 0, 0)
    return (image.get_width(), image.get_height()), image.get_pixels()


class Workload(Apps):
    provider = sys.argv[1]
    runs = int(sys.argv[2])
    seat_size = os.environ.get("PICKLEDE_APP_SIZE", "1920x1080")
    width, height = map(int, seat_size.split("x"))

    def spawn(self, *args, **env):
        child = sp.Popen(args, env=dict(self.env, **env))
        self.addCleanup(child.wait, timeout=3)
        self.addCleanup(child.terminate)
        return child

    def fixture(self, mode):
        child = self.spawn("python3", "-B", "tests/paste.py", mode)
        title = "Example document" if mode == "source" else "Paste into chat"
        await_ready(lambda _: any(w["title"] == title for w in self.state()["windows"]), timeout=6)
        return child

    def rendered(self):
        # A mapped window with an empty canvas is not usable yet.
        middle = self.capture(self.width // 2, self.height // 2, 12, 12)
        return middle.count(bytes.fromhex("135987ff")) >= 100

    def frame(self):
        self.ctl("clipboard", "clear")
        source = self.fixture("source")
        await_ready(lambda _: self.rendered(), "Source not painted")
        path = self.root / "screenshot.png"
        start = time.monotonic()
        data = self.ctl("screenshot", "0", "0", str(self.width), str(self.height))
        path.write_bytes(data)
        capture_ms = ms(start)
        self.ctl("close")
        self.assertEqual(source.wait(4), 0)
        self.closed()
        self.assertEqual(png_pixels(path)[0], (self.width, self.height))
        return path, data, capture_ms

    def paste(self, original):
        pasted = self.root / "paste.png"
        pasted.unlink(missing_ok=True)
        chat = self.fixture("chat")
        time.sleep(.1)
        self.key(29, 47)
        self.assertEqual(chat.wait(6), 0)
        finished = time.monotonic()
        size, actual = png_pixels(pasted)
        self.assertEqual(size, (self.width, self.height))
        _, expected = png_pixels(original)
        # Preserve the original colors both inside and outside the circle.
        for x, y in [(960, 540), (858, 452), (40, 40), (1500, 980)]:
            i = (y * self.width + x) * (self.width // 1920) * 4
            self.assertEqual(actual[i:i + 4], expected[i:i + 4])
        orange = actual.count(bytes.fromhex("f0932bff"))
        self.assertGreater(orange, 500, "Missing opaque orange stroke")
        return orange, finished

    def steady(self, name):
        start = time.monotonic()
        time.sleep(.75)
        before = processes(name)
        self.assertEqual(len(before), 1, before)
        identity, (_, ticks) = next(iter(before.items()))
        for _ in range(30 if name == "file-roller" else 6):
            window = time.monotonic()
            time.sleep(1)
            after, total = processes(name)[identity]
            cpu = (total - ticks) * 100 / os.sysconf("SC_CLK_TCK") / (time.monotonic() - window)
            if cpu < 3:
                break
            ticks = total
        self.assertLess(cpu, 3, f"{name} did not settle within the observation period")
        return {"idle_kib": after, "idle_cpu_pct": round(cpu, 2), "settle_ms": ms(start)}

    def finish(self, name, child, samples, stop, stats):
        start = time.monotonic()
        if child.poll() is None:
            self.ctl("close")
        self.assertEqual(child.wait(25 if name == "file-roller" else 6), 0)
        stats["exit_ms"] = ms(start)
        self.closed()
        stop.set()
        time.sleep(.35)
        remaining = processes()
        self.assertEqual(remaining.keys(), self.idle.keys())
        delta = sum(remaining[k][0] - v[0] for k, v in self.idle.items() if k[1].startswith("picklede"))
        print(json.dumps(dict(stats, app=name, peak_kib=max(samples), closed_delta_kib=delta)), flush=True)

    def images(self):
        name = self.provider
        for index in range(self.runs):
            path, data, capture_ms = self.frame()
            args = [name, str(path)]
            if name == "picklede-pic":
                args = [name, "--markup", "--", str(path)]
            if name == "satty":
                copy = self.root / "copy"
                copy.write_text("#!/bin/sh\nexec picklede --ctl clipboard png\n")
                copy.chmod(0o700)
                args = [name, "--filename", str(path), "--initial-tool", "ellipse",
                        "--copy-command", str(copy), "--disable-notifications",
                        "--actions-on-enter", "save-to-clipboard"]
            samples, stop = self.monitor(name)
            start = time.monotonic()
            child = self.spawn(*args)
            await_ready(lambda _: child.poll() is not None or self.state()["windows"],
                        "Application did not map", timeout=15)
            self.assertIsNone(child.poll(), f"{name} exited before mapping on Wayland")
            self.assertFalse(self.state()["windows"][0].get("x11"))
            await_ready(lambda _: self.rendered(), "Image not painted", timeout=12)
            stats = dict(size=self.seat_size, run=index + 1, capture_ms=capture_ms, usable_ms=ms(start))
            stats.update(self.steady(name))
            if name in ("satty", "picklede-pic"):
                start = time.monotonic()
                scale = self.width // 1920
                self.input(f"move {740 * scale} {310 * scale}", "button 272 1",
                           f"move {1050 * scale} {550 * scale}")
                time.sleep(.15)
                self.input("button 272 0")
                time.sleep(.12)
                if name == "satty":
                    self.key(28)
                else:
                    self.key(29, 46)
                await_ready(lambda _: self.clipboard() == "image/png", "Copy failed", timeout=9)
                stats["copy_ms"] = ms(start)
                stats["stroke_pixels"], finished = self.paste(path)
                stats["workflow_ms"] = (stats["capture_ms"] + stats["usable_ms"]
                                        + round(1000 * (finished - start)))
                self.assertEqual(path.read_bytes(), data)
            self.finish(name, child, samples, stop, stats)

    def folders(self):
        name = self.provider
        count = int(os.environ.get("PICKLEDE_FOLDER_COUNT", "50"))
        directory = self.root / "Documents"
        directory.mkdir()
        for n in range(count):
            (directory / f"Report {n:05}.txt").write_text(f"Document {n}\n")
        if name == "file-roller":
            archive = self.root / "Reports.zip"
            with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED) as out:
                for entry in directory.iterdir():
                    out.write(entry, entry.name)
        for index in range(self.runs):
            args = [name]
            if name == "caja":
                args.append("--no-desktop")
            args.append(archive if name == "file-roller" else directory)
            samples, stop = self.monitor(name)
            start = time.monotonic()
            child = self.spawn(*args)
            await_ready(lambda _: child.poll() is not None or self.state()["windows"],
                        "Application did not map", timeout=12)
            self.assertIsNone(child.poll(), f"{name} exited before mapping on Wayland")
            win = self.state()["windows"][0]
            self.assertFalse(win.get("x11"))
            def visible():
                # The name column starts at the left edge in File Roller.
                x = {"file-roller": 35, "picklede-fm": 232}.get(name, 370)
                region = self.capture(x, 310, 260, 190)
                return len(set(region[::4])) > 45
            await_ready(lambda _: visible(), "No populated file rows", timeout=12)
            stats = dict(files=count, run=index + 1, usable_ms=ms(start))
            stats.update(self.steady(name))
            self.finish(name, child, samples, stop, stats)


if __name__ == "__main__":
    case = "folders" if Workload.provider in ("caja", "pcmanfm", "file-roller", "picklede-fm") else "images"
    if not unittest.TextTestRunner(verbosity=2).run(Workload(case)).wasSuccessful():
        sys.exit(1)
