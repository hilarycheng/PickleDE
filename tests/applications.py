"""Application workflows on a software Wayland seat in a private PID and network namespace."""
import json
import os
from pathlib import Path
import subprocess as sp
import sys
import time
import threading
import unittest

import dbus
import gi

gi.require_version("GdkPixbuf", "2.0")
from gi.repository import GdkPixbuf

if (Path.home() != Path("/tmp/seat") or Path("/proc/1/exe").readlink().name != "bwrap"
        or os.environ.get("DBUS_SYSTEM_BUS_ADDRESS") != "unix:path=/tmp/seat/no-system"
        or any(k in os.environ for k in ("DISPLAY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET"))):
    raise RuntimeError("Run scripts/headless applications in the private test sandbox")

from interactive import Desktop
from private_session import ROOT, SHARE, WITH_DRIVER, await_ready, has_owner


def processes(only=None):
    # /proc is mounted in a new PID namespace by the test wrapper.
    result = {}
    for process in Path("/proc").iterdir():
        if not process.name.isdigit():
            continue
        try:
            name = (process / "exe").readlink().name
            if only and name != only:
                continue
            stat = (process / "stat").read_text().rsplit(")", 1)[1].split()
            lines = (process / "smaps_rollup").read_text().splitlines()
            pss = int(next(line.split()[1] for line in lines if line.startswith("Pss:")))
            result[(process.name, name, stat[19])] = (pss, int(stat[11]) + int(stat[12]))
        except (FileNotFoundError, ProcessLookupError, StopIteration):
            pass
    return result


class Apps(Desktop):
    seat_size = "1920x1080"

    def setUp(self):
        super().setUp()
        folder = self.root / "config/picklede"
        folder.mkdir(parents=True)
        self.preferences = folder / "desktop.json"
        options = {"theme": "Cinder"}
        if sys.argv[1] == "fans":
            (self.root / "test-hwmon").mkdir()
            options["panel"] = {"monitors": ["temperature"]}
        self.preferences.write_text(json.dumps(options))
        self.profile = folder / "config.toml"
        defaults = (ROOT / "config/config.toml").read_text()
        self.profile.write_text(defaults.split("[plugins]")[0].replace("xwayland = true", "xwayland = false")
                                + '[plugins]\nbar="picklede-panel"\nnotifications="picklede-notifications"\n'
                                  'settings="picklede-settings"\n')
        self.env = dict(os.environ, WAYLAND_DISPLAY=os.environ["PICKLEDE_TEST_HOST"],
                        PATH=f"{ROOT / 'bin'}:/usr/bin:/bin", XDG_CURRENT_DESKTOP="PickleDE",
                        XDG_DATA_DIRS=f"{SHARE}:/usr/share", XDG_SESSION_TYPE="wayland",
                        GSETTINGS_BACKEND="keyfile", PICKLEDE_SESSION="1", PICKLEDE_OUTPUT_SIZE=self.seat_size)
        self.server = sp.Popen([*WITH_DRIVER, ROOT / "bin/picklede", "--serve", "--nested",
                                "--config", self.profile], env=self.env, stdin=sp.DEVNULL, stdout=sp.DEVNULL)
        self.addCleanup(self.server.wait, timeout=4)
        self.addCleanup(self.server.terminate)
        self.env["WAYLAND_DISPLAY"] = "picklede-0"
        await_ready(lambda _: (self.root / "picklede-0.ctl").is_socket(), timeout=8)
        bus = dbus.SessionBus()
        await_ready(lambda end: has_owner(bus, "org.freedesktop.Notifications", end), timeout=8)
        await_ready(lambda _: {key[1] for key in processes()} >= {
            "picklede-settings", "picklede-panel", "picklede-notifications"}, timeout=8)
        self.assertFalse(self.state()["xwayland"])
        self.assertFalse(self.state()["windows"])
        self.click(600, 300)
        time.sleep(.4)
        self.idle = processes()
        self.assertEqual({key[1] for key in self.idle if key[1].startswith("picklede")},
                         {"picklede-panel", "picklede-notifications", "picklede", "picklede-settings"})
        self.assertFalse(any("gnome-" in key[1] or key[1] in ("mutter", "Xwayland") for key in self.idle))

    def ctl(self, *args):
        self.assertIsNone(self.server.poll())
        return sp.check_output(["picklede", "--ctl", *args], env=self.env, timeout=4)

    def state(self):
        return json.loads(self.ctl("query"))

    def window(self, app_id):
        def focused(_):
            state = self.state()
            focus = state["workspaces"][state["active"] - 1]["focus"]
            for window in state["windows"]:
                if window["id"] == focus and window["app_id"] == app_id and window["rect"]:
                    self.assertFalse(window.get("x11"))
                    self.active = window
                    return True
            return False
        await_ready(focused, f"Missing native foreground window {app_id}", timeout=10)
        return self.active

    def closed(self):
        await_ready(lambda _: not self.state()["windows"], "Window did not close")
        await_ready(lambda _: self.idle.keys() == processes().keys(), "Temporary workers still running", timeout=6)

    def type_text(self, text, interval=0):
        keys = {"*": (42, 9), "+": (42, 13), "-": (12,), "/": (53,), ".": (52,),
                "(": (42, 10), ")": (42, 11), "%": (42, 6), " ": (57,)}
        for row, idx in [("1234567890", 2), ("qwertyuiop", 16), ("asdfghjkl", 30), ("zxcvbnm", 44)]:
            keys.update({ch: (i,) for i, ch in enumerate(row, idx)})
        for ch in text:
            self.key(*keys[ch])
            if interval:
                time.sleep(interval)

    def pick(self, text):
        self.key(125, 32)
        self.window("org.picklede.Launcher")
        self.type_text(text)
        time.sleep(.2)
        start = time.monotonic()
        self.key(28)
        return start

    def capture(self, x, y, width, height):
        loader = GdkPixbuf.PixbufLoader.new_with_type("png")
        loader.write(self.ctl("screenshot", *map(str, (x, y, width, height))))
        loader.close()
        image = loader.get_pixbuf()
        self.assertEqual((image.get_width(), image.get_height()), (width, height))
        return image.add_alpha(False, 0, 0, 0).get_pixels()

    def clipboard(self):
        data = json.loads(self.ctl("clipboard"))
        return data[0]["preview"] if data else ""

    def palette(self):
        # Use the real Settings Apply action with a fresh keyfile backend for this disposable login.
        config = json.loads(self.preferences.read_text())
        config.update(gtk_palette=True, theme="Cinder")
        self.preferences.write_text(json.dumps(config))
        self.ctl("exec", "picklede-preferences", "--theme")
        self.window("org.picklede.Preferences")
        self.key(29, 28)
        keyfile = self.root / "config/glib-2.0/settings/keyfile"
        await_ready(lambda _: keyfile.is_file() and "PickleDE-" in keyfile.read_text(),
                    "GTK palette was not saved", timeout=6)
        self.ctl("close")
        self.closed()

    def monitor(self, executable):
        samples = []
        stop = threading.Event()

        def collect():
            while not stop.wait(.04):
                samples.extend(value[0] for value in processes(executable).values())

        observer = threading.Thread(target=collect)
        self.addCleanup(observer.join, 2)
        self.addCleanup(stop.set)
        observer.start()
        return samples, stop

    def calculate(self, expression):
        if self.provider == "galculator":
            # The default Basic layout has no Select All operation.
            self.key(1)
        else:
            self.key(29, 30)
        # The GTK 3 button animation debounces closely repeated digits.
        self.type_text(expression, interval=.17 if expression in ("200*15%", "1+1") else 0)
        self.key(28)
        return self.copy_result()

    def copy_result(self):
        # Give asynchronously evaluated expressions a turn before replacing the selection.
        time.sleep(.14)
        self.ctl("clipboard", "clear")
        if self.provider != "galculator":
            self.key(29, 30)
        self.key(29, 46)
        await_ready(lambda _: self.clipboard(), "No calculator result on the clipboard")
        return self.clipboard()

    def tasks(self):
        task = "org.picklede.TaskManager"
        self.key(29, 42, 1)
        first = self.window(task)
        self.assertFalse(first["floating"])
        ident, = processes("picklede-task-manager")
        self.pick("task manager")
        self.assertEqual(self.window(task)["id"], first["id"])
        self.assertEqual(list(processes("picklede-task-manager")), [ident])
        self.assertEqual(len(self.state()["windows"]), 1)

        # On this 1080p seat the Performance tab shows a numbered sample caption.
        self.click(217, 75)
        time.sleep(.3)
        def sample():
            return self.capture(9, 1050, 100, 25)

        def pause():
            return self.capture(1746, 58, 70, 32)

        original = pause()
        self.click(1780, 75)
        self.input("move 640 360")
        await_ready(lambda _: pause() != original, "Pause did not change to Resume")
        time.sleep(.25)
        held = sample()
        time.sleep(2.3)
        self.assertEqual(sample(), held, "Sampling continued while paused")
        self.key(63)
        await_ready(lambda _: sample() != held, "F5 did not refresh while paused")
        held = sample()
        time.sleep(2.3)
        self.assertEqual(sample(), held, "Manual refresh restarted the timer")
        self.click(1780, 75)
        self.input("move 640 360")
        await_ready(lambda _: sample() != held, "Resume did not take a sample")
        held = sample()
        await_ready(lambda _: sample() != held, "The regular timer did not restart", timeout=4)
        self.key(29, 17)
        self.closed()
        for open_manager in (lambda: self.click(1436, 15), lambda: self.pick("task manager")):
            open_manager()
            self.window(task)
            self.assertEqual(len(processes("picklede-task-manager")), 1)
            self.key(29, 17)
            self.closed()

    def fans(self):
        # Only this test's Bubblewrap root provides the synthetic /sys/class/hwmon link.
        root = self.root / "test-hwmon"
        self.assertTrue(Path("/sys/class/hwmon").samefile(root))
        board = root / "hwmon7"
        chip = root / "hwmon3"
        for path in (board, chip):
            (path / "device/power").mkdir(parents=True)
            (path / "device/power/runtime_status").write_text("active" if path == board else "suspended")
            (path / "name").write_text("board" if path == board else "amdgpu")
            (path / "fan1_input").write_text("745\n" if path == board else "9876\n")
        (board / "fan1_label").write_text("Pump\n")
        (board / "fan2_input").write_text("0\n")
        (board / "fan11_input").write_text("invalid")
        (board / "fan3_target").write_text("555")
        cpu = root / "hwmon2"
        cpu.mkdir()
        (cpu / "name").write_text("coretemp")
        (cpu / "temp1_input").write_text("46000")

        def selected(x, y):
            self.ctl("clipboard", "clear")
            self.click(x, y)
            self.key(29, 30)
            self.key(29, 46)
            await_ready(lambda _: self.clipboard(), "Fan speed label not selectable")
            return " ".join(self.clipboard().split())

        self.ctl("exec", "picklede-preferences", "--system")
        self.window("org.picklede.Preferences")
        time.sleep(.4)
        text = selected(319, 375)
        self.assertIn("hwmon3 fan1 device asleep", text)
        self.assertIn("board fan1 (Pump) 745 RPM", text)
        self.assertIn("board fan2 0 RPM", text)
        self.assertIn("board fan11 invalid reading", text)
        self.assertNotIn("9876", text)
        self.assertNotIn("555", text)
        self.ctl("close")
        self.closed()

        self.key(29, 42, 1)
        self.window("org.picklede.TaskManager")
        self.click(217, 75)
        time.sleep(.4)
        def performance():
            return selected(58, 1034)
        original = performance()
        self.assertIn("board fan1 (Pump) 745 RPM", original)
        self.assertIn("board fan2 0 RPM", original)
        self.click(1780, 75)  # Pause
        (board / "fan1_input").write_text("911")
        time.sleep(6.5)
        self.assertEqual(performance(), original)
        self.key(63)  # F5 while paused
        time.sleep(.25)
        self.assertIn("911 RPM", performance())
        (board / "fan1_input").write_text("1002")
        self.click(1780, 75)  # Resume
        time.sleep(6.5)
        self.assertIn("1002 RPM", performance())
        self.click(1780, 75)
        # Hover over the explicit Temperature monitor. Its lower fan rows extend past 140px.
        def lower_tip():
            return self.capture(1240, 140, 146, 38)
        background = lower_tip()
        self.input("move 1320 15")
        await_ready(lambda _: lower_tip() != background, "Missing temperature and fan tooltip")
        self.input("move 650 420")
        await_ready(lambda _: lower_tip() == background, "Fan tooltip did not close")
        for path in root.glob("hwmon*/fan*_input"):
            path.unlink()
        self.key(63)
        time.sleep(.25)
        missing = performance()
        self.assertIn("No fan speed sensors detected", missing)
        self.assertNotIn("RPM", missing)
        self.key(29, 17)
        self.closed()

    def calculator(self):
        executable, count = sys.argv[1:]
        self.provider = executable
        app_id, search = {"galculator": ("galculator", "galculator"),
                          "gnome-calculator": ("org.gnome.Calculator", "calculator"),
                          "mate-calc": ("mate-calc", "mate calculator")}[executable]
        for run in range(1, int(count) + 1):
            memory, stop = self.monitor(executable)
            start = self.pick(search)
            window = self.window(app_id)
            mapped = time.monotonic()
            x, y, w, h = window["rect"]
            def content(_):
                colors = self.capture(x + 8, y + 8, min(w - 16, 250), min(h - 16, 180))
                return len(set(colors[::4])) > 5
            await_ready(content, "No visible calculator content")
            visible = time.monotonic()
            self.assertEqual(self.calculate("2+3*4"), "14")
            ready = time.monotonic()
            samples = []
            for _ in range(6):
                time.sleep(.1)
                tasks = processes()
                extra = set(tasks).difference(self.idle)
                self.assertEqual([p[1] for p in extra], [executable])
                samples.append((*tasks[extra.pop()], time.monotonic()))
            x, y, w, h = window["rect"]
            colors = self.capture(x + 8, y + 8, min(w - 16, 250), min(h - 16, 180))
            self.assertGreater(len(set(colors[::4])), 5)
            report = dict(provider=executable, run=run, mapped_ms=round(1000 * (mapped - start)),
                          result_ms=round(1000 * (ready - start)), visible_ms=round(1000 * (visible - start)),
                          idle_kib=samples[-1][0],
                          idle_cpu_percent=round(100 * (samples[-1][1] - samples[0][1])
                                                 / (os.sysconf("SC_CLK_TCK") * (samples[-1][2] - samples[0][2])), 2))
            self.assertEqual(self.calculate("(2+3)*4"), "20")
            for expression, expected in [("200*15%", "30"), ("sin(30)", "0.5")]:
                value = self.calculate(expression)
                if executable != "galculator":
                    self.assertEqual(value, expected)
                report[expression] = value
            self.assertNotEqual(self.calculate("1/0"), "0")
            self.assertEqual(self.calculate("1+1"), "2")
            if executable != "galculator":
                self.key(29, 30)
                self.type_text("9")
                self.key(29, 30)
                self.key(29, 47)
                time.sleep(.15)
                self.type_text("*6")
                self.key(28)
                self.assertEqual(self.copy_result(), "12")
                self.key(29, 30)
                if run == 1:
                    self.key(69)
                for code in (79, 80, 78, 81, 96):
                    self.key(code)
                self.assertEqual(self.copy_result(), "15")
            if executable == "mate-calc":
                self.key(56, 103)
                self.assertEqual(self.copy_result(), "12+3")
                self.key(56, 103)
                self.assertIn(self.copy_result(), ("2x6", "2×6"))
            stop.set()
            report["sampled_peak_kib"] = max(memory + [item[0] for item in samples])
            self.ctl("close")
            self.closed()
            after = processes()
            report["closed_delta_kib"] = sum(after[p][0] - self.idle[p][0] for p in self.idle
                                             if p[1].startswith("picklede"))
            print(json.dumps(report), flush=True)
        if executable == "mate-calc":
            # The distribution desktop entry stays available alongside the saved PickleDE shortcut.
            self.key(140)
            calc = self.window(app_id)
            self.assertTrue(calc["floating"])
            x, y, w, h = calc["rect"]
            self.assertGreaterEqual(w, 805)
            self.assertGreaterEqual(h, 370)
            self.assertEqual(self.calculate("6*7"), "42")
            # MATE 1.26 resizes its fixed window when switching to Advanced mode.
            def submenu():
                return self.capture(x + 90, y + 100, 95, 18)
            before = submenu()
            self.click(x + 113, y + 52)
            await_ready(lambda _: submenu() != before and len(set(submenu()[::4])) > 6,
                        "Advanced mode menu did not open")
            # Allow GTK's menu opening guard to finish before the second press.
            time.sleep(.5)
            self.click(x + 140, y + 110)
            await_ready(lambda _: len(set(self.capture(x + 732, y + 325, 60, 35)[::4])) > 4,
                        "The lower right scientific buttons were clipped")
            self.assertEqual(self.calculate("sin(30)"), "0.5")
            self.ctl("close")
            self.closed()
            self.palette()
            self.pick(search)
            x, y, w, h = self.window(app_id)["rect"]
            time.sleep(.3)
            dark = self.capture(x + 8, y + 8, min(w - 16, 250), min(h - 16, 180))
            accent = bytes.fromhex("1c1a19ff")
            self.assertLess(colors.count(accent), 50)
            self.assertGreater(dark.count(accent), 1000)
            self.assertEqual(self.calculate("6*7"), "42")
            self.ctl("close")
            self.closed()


if __name__ == "__main__":
    case = sys.argv[1] if sys.argv[1] in ("tasks", "fans") else "calculator"
    if not unittest.TextTestRunner(verbosity=2).run(Apps(case)).wasSuccessful():
        sys.exit(1)
