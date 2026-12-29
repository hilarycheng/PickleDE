"""Nested clients receive real Wayland seat events from a disposable PickleDE test process."""
from datetime import date

from private_session import *


class Desktop(unittest.TestCase):
    def setUp(self):
        self.root = Path.home()
        host = self.root / "parent"
        host.mkdir(mode=0o700)
        env = dict(os.environ, HOME=str(host), TMPDIR=str(host), XDG_RUNTIME_DIR=str(host),
                   XDG_CONFIG_HOME=str(host / "config"), PICKLEDE_TEST_SEAT=str(host),
                   PICKLEDE_OUTPUT_SIZE=getattr(self, "seat_size", "1280x720"), LIBGL_ALWAYS_SOFTWARE="1")
        binary = os.environ["PICKLEDE_PRIVATE_SEAT_DRIVER"]
        self.seat = sp.Popen([*WITH_DRIVER, binary, "--ignored", "--exact", "seat_driver::private_seat",
                              "--test-threads=1", "--nocapture"], env=env, stdin=sp.PIPE)
        self.addCleanup(self.seat.wait, timeout=4)
        self.addCleanup(self.seat.stdin.close)
        def ready(_):
            self.assertIsNone(self.seat.poll())
            return (host / "picklede-0").is_socket()
        await_ready(ready, "Missing test-only PickleDE seat", timeout=10)
        parent = self.root / "wayland-0"
        parent.symlink_to(host / "picklede-0")
        os.environ.update(PICKLEDE_TEST_HOST=parent.name, GDK_DEBUG="no-portals",
                          GTK_A11Y="none", GSK_RENDERER="cairo")
        self.input("move 640 360")

    def input(self, *commands):
        self.assertIsNone(self.seat.poll())
        self.seat.stdin.write(("\n".join(commands) + "\n").encode("ascii"))
        self.seat.stdin.flush()

    def key(self, *codes):
        self.input(*[f"key {code} 1" for code in codes],
                   *[f"key {code} 0" for code in reversed(codes)])

    def click(self, x=None, y=None, button=272):
        if x is not None:
            self.input(f"move {x} {y}")
        self.input(f"button {button} 1", f"button {button} 0")

    def send(self, actions):
        keys = {"K": (45,), "I": (29, 57), "N": (30,), "O": (57,)}
        points = {"a": (320, 360), "b": (960, 360), "(": (640, 80), ")": (640, 640),
                  "=": (640, 360), "%": ()}
        for char in actions.decode("ascii"):
            if char in keys:
                self.key(*keys[char])
            elif char == "d":
                self.input("move 600 100", "button 272 1", "move 700 180", "button 272 0")
            elif char == "g":
                self.input("move 300 200", "wheel", "finger", "stop")
            else:
                self.click(*points[char])

    @unittest.skipUnless(FULL, "Requires the packaged Rust desktop")
    def test_native_desktop(self):
        """Drive the real shortcuts and a native region selector through the parent seat."""
        root = self.root
        directory = root / "config/picklede"
        directory.mkdir(parents=True)
        config = directory / "config.toml"
        defaults = (ROOT / "config/config.toml").read_text()
        config.write_text(defaults.split("[plugins]")[0].replace("xwayland = true", "xwayland = false")
                          + '[plugins]\nbar="picklede-panel"\nnotifications="picklede-notifications"\n'
                            'settings="picklede-settings"\n')
        binary = ROOT / "bin/picklede"
        env = dict(os.environ, WAYLAND_DISPLAY=os.environ["PICKLEDE_TEST_HOST"],
                   PATH=f"{ROOT / 'bin'}:/usr/bin:/bin", PICKLEDE_PREVIEW_DIR=str(root),
                   PICKLEDE_SESSION="1", GDK_BACKEND="wayland", PICKLEDE_OUTPUT_SIZE="1280x720")
        server = sp.Popen([*WITH_DRIVER, binary, "--serve", "--nested", "--config", config],
                          env=env, stdin=sp.DEVNULL, stdout=sp.DEVNULL)
        self.addCleanup(server.wait, timeout=5)
        self.addCleanup(server.terminate)
        env["WAYLAND_DISPLAY"] = "picklede-0"
        bus = dbus.SessionBus()

        def ctl(*args):
            self.assertIsNone(server.poll())
            return sp.check_output([binary, "--ctl", *args], env=env, timeout=3)

        def query():
            return json.loads(ctl("query"))

        def active(name, floating):
            def ready(_):
                state = query()
                windows = [w for w in state["windows"] if w["app_id"] == "org.picklede." + name]
                if not windows or not windows[0]["rect"]:
                    return False
                self.assertEqual(len(windows), 1)
                self.assertFalse(windows[0].get("x11"))
                if windows[0]["floating"] != floating:
                    return False
                return state["workspaces"][state["active"] - 1]["focus"] == windows[0]["id"]
            await_ready(ready, f"Missing native foreground window {name}", timeout=9)

        def close(name):
            ctl("close")
            await_ready(lambda _: all(w["app_id"] != "org.picklede." + name
                                      for w in query()["windows"]), f"Could not close {name}")

        await_ready(lambda _: (root / "picklede-0.ctl").is_socket(), "Missing private compositor")
        await_ready(lambda end: has_owner(bus, "org.freedesktop.Notifications", end),
                    "Missing private notification server", timeout=7)
        self.assertFalse(query()["xwayland"])
        self.assertEqual(query()["default_layout"], "tabbed")
        self.click(600, 300)
        self.key(29, 125, 57)
        active("Preferences", False)
        self.key(125, 42, 57)
        active("Preferences", True)
        self.key(125, 42, 57)
        active("Preferences", False)
        self.key(29, 42, 1)
        active("TaskManager", False)
        self.key(29, 125, 57)
        active("Preferences", False)
        for page in (
            "network", "sound", "bluetooth", "input-method", "mouse", "touchpad", "layouts",
            "key-repeat", "display", "power-settings", "system", "date-time", "defaults",
            "wireless", "ip", "proxy", "vpn", "pairing", "microphone", "audio-profiles",
            "printers", "region", "users", "permissions", "privacy", "accessibility", "sharing",
            "online-accounts", "search", "color", "panel", "health",
        ):
            sp.run(["picklede-tools", "settings", page], env=env, check=True, timeout=4)
            active("Preferences", False)
        close("Preferences")
        active("TaskManager", False)
        close("TaskManager")
        self.key(125, 32)
        active("Launcher", True)
        self.key(1)
        await_ready(lambda _: not query()["windows"], "Launcher did not dismiss")

        screenshots = root / "Pictures/Screenshots"
        def sizes():
            result = []
            for file in screenshots.glob("*.png"):
                data = file.read_bytes()
                if data.endswith(b"IEND\xaeB`\x82"):
                    self.assertEqual(data[:8], b"\x89PNG\r\n\x1a\n")
                    result.append(struct.unpack(">II", data[16:24]))
            return sorted(result)

        def pixel():
            return ctl("screenshot", "64", "512", "1", "1")

        def thumbnail():
            # Include the gutter. A thumbnail of a solid wallpaper can match the background exactly.
            return ctl("screenshot", "906", "219", "252", "12")

        def dismiss_preview():
            await_ready(lambda _: thumbnail() != background, "Missing screenshot notification image")
            self.click(1252, 58)
            await_ready(lambda _: thumbnail() == background, "Close button left a preview behind")

        # Check the actual overlay pixels before sending a click or Escape.
        initial = pixel()
        background = thumbnail()
        self.key(42, 99)
        await_ready(lambda _: pixel() != initial, "Selector did not open")
        self.key(1)
        await_ready(lambda _: pixel() == initial, "Escape left the selector visible")
        self.assertEqual(sizes(), [])
        self.key(42, 99)
        await_ready(lambda _: pixel() != initial, "Selector did not reopen")
        self.input("move 180 130", "button 272 1", "move 530 350", "button 272 0")
        await_ready(lambda _: sizes() == [(350, 220)], "Wrong or missing cropped screenshot")
        dismiss_preview()
        self.key(99)
        active("Launcher", True)
        self.assertEqual(query()["windows"][0]["title"], "Screenshot")
        self.assertEqual(sizes(), [(350, 220)])
        self.key(1)
        await_ready(lambda _: not query()["windows"], "Screenshot picker did not cancel")
        self.assertEqual(sizes(), [(350, 220)])
        self.key(99)
        active("Launcher", True)
        self.key(28)
        await_ready(lambda _: sizes() == [(350, 220), (1280, 720)], "Missing full screenshot")
        await_ready(lambda _: thumbnail() != background, "Missing full screenshot preview")
        saved = max(screenshots.glob("*.png"), key=lambda p: p.stat().st_mtime_ns)
        self.click(1100, 200)
        def copied(_):
            entries = json.loads(ctl("clipboard"))
            return entries and entries[0]["type"] == "image/png" and entries[0]["size"] == saved.stat().st_size
        await_ready(copied, "Clicking the preview did not copy the original PNG")
        self.assertEqual(set(query()["plugins"]), {"notifications", "settings", "bar"})

    def test_cangjie_input(self):
        host = os.environ["PICKLEDE_TEST_HOST"]
        self.assertRegex(host, r"^wayland-[0-7]$")
        if (not shutil.which("fcitx5") or not shutil.which("fcitx5-remote")
                or not Path("/usr/share/fcitx5/table/cangjie3.main.dict").is_file()):
            self.skipTest("Fcitx5 and Cangjie 3 are optional")
        root = Path.home()
        profile = root / "config/fcitx5"
        profile.mkdir(parents=True)
        (profile / "profile").write_text(
            "[Groups/0]\nName=Default\nDefault Layout=us\nDefaultIM=cangjie3\n"
            "[Groups/0/Items/0]\nName=keyboard-us\nLayout=\n"
            "[Groups/0/Items/1]\nName=cangjie3\nLayout=\n[GroupOrder]\n0=Default\n")
        (profile / "config").write_text("[Hotkey/TriggerKeys]\n0=Control+space\n")
        config = root / "input.toml"
        config.write_text("focus_on_map=true\n[plugins]\ninput-method='auto'\n")
        binary = ROOT / "bin/picklede"
        env = dict(os.environ, WAYLAND_DISPLAY=host, PICKLEDE_SESSION="1", PICKLEDE_FCITX5="1",
                   PATH=str(ROOT / "bin") + ":/usr/bin:/bin", LANG="C.UTF-8", GDK_BACKEND="wayland",
                   GTK_IM_MODULE="wayland", GDK_DEBUG="no-portals", GSK_RENDERER="cairo", GTK_A11Y="none")

        def spawn(*args):
            child = sp.Popen([*WITH_DRIVER, *args], env=env, stdin=sp.DEVNULL, stdout=sp.DEVNULL)
            self.addCleanup(child.wait, timeout=3)
            self.addCleanup(child.terminate)
            return child

        server = spawn(binary, "--serve", "--nested", "--config", config)
        env["WAYLAND_DISPLAY"] = "picklede-0"
        bus = dbus.SessionBus()

        def ready(end):
            self.assertIsNone(server.poll())
            return has_owner(bus, "org.fcitx.Fcitx5", end)
        await_ready(ready, "Missing the private Fcitx5 service", timeout=6)
        field = spawn("/usr/bin/python3", "-B", "-c", """
import gi
from pathlib import Path
gi.require_version("Gtk", "4.0")
from gi.repository import GLib, Gtk
window = Gtk.Window(title="Private input")
entry = Gtk.Entry()
entry.connect("changed", lambda e: (Path.home() / "typed").write_text(e.get_text()))
focus = Gtk.EventControllerFocus.new()
entry.add_controller(focus)
press = Gtk.GestureClick.new()
press.set_propagation_phase(Gtk.PropagationPhase.CAPTURE)
def received(*_):
    def ready():
        if not window.is_active() or not focus.contains_focus():
            return GLib.SOURCE_CONTINUE
        window.get_display().sync()
        (Path.home() / "entry-ready").touch()
        return GLib.SOURCE_REMOVE
    GLib.timeout_add(10, ready)
press.connect("released", received)
entry.add_controller(press)
window.set_child(entry)
window.present()
entry.grab_focus()
GLib.MainLoop().run()
""")
        def method(name):
            def check(end):
                self.assertIsNone(field.poll())
                active = sp.run(["fcitx5-remote", "-n"], env=env, capture_output=True, text=True,
                                timeout=stream_timeout(end, 2))
                return active.stdout.strip() == name
            await_ready(check, f"Fcitx5 did not select {name}", timeout=6)

        def text(value):
            path = root / "typed"
            await_ready(lambda _: path.exists() and path.read_text() == value, "Missing text in GTK entry")

        def field_ready(_):
            self.assertIsNone(field.poll())
            state = json.loads(sp.check_output([binary, "--ctl", "query"], env=env, timeout=3))
            return any(w["title"] == "Private input" and w["rect"] for w in state["windows"])
        await_ready(field_ready, "Missing mapped GTK text input", timeout=8)
        self.click(640, 360)
        # The D-Bus service can already report the default engine before the field gets focus.
        await_ready(lambda _: (root / "entry-ready").exists(), "GTK missed the initial click or focus")
        method("keyboard-us")
        self.send(b"K")
        text("x")
        self.send(b"I")
        method("cangjie3")
        self.send(b"NO")
        text("x\u65e5")
        self.send(b"I")
        method("keyboard-us")
        self.send(b"K")
        text("x\u65e5x")
        options = (root / "config/picklede") / "desktop.json"
        options.parent.mkdir(exist_ok=True)
        options.write_text('{"input_method":"off"}')
        sp.run([binary, "--ctl", "reload"], env=env, check=True, timeout=3)
        await_ready(lambda end: not has_owner(bus, "org.fcitx.Fcitx5", end))
        self.assertIsNone(field.poll())

    @unittest.skipUnless(shutil.which("weston-eventdemo"), "Weston event client unavailable")
    def test_pointer_scroll(self):
        host = os.environ["PICKLEDE_TEST_HOST"]
        self.assertRegex(host, r"^wayland-[0-7]$")
        root = Path.home()
        self.assertTrue((root / host).is_socket())
        binary = ROOT / "bin/picklede"
        env = dict(os.environ, WAYLAND_DISPLAY=host)
        server = sp.Popen([*WITH_DRIVER, binary, "--serve", "--nested"], env=env)
        self.addCleanup(server.wait, timeout=4)
        self.addCleanup(server.terminate)
        await_ready(lambda _: (root / "picklede-0.ctl").is_socket(), "Missing nested compositor")
        trace = root / "scroll.log"
        with trace.open("wb") as log:
            client = sp.Popen([*WITH_DRIVER, "weston-eventdemo"], stderr=log, stdout=sp.DEVNULL,
                              env=dict(env, WAYLAND_DISPLAY="picklede-0", WAYLAND_DEBUG="client"))
        self.addCleanup(client.wait, timeout=4)
        self.addCleanup(client.terminate)

        def events():
            self.assertIsNone(server.poll())
            self.assertIsNone(client.poll())
            return [line for line in trace.read_text().splitlines() if "wl_pointer@" in line]

        await_ready(lambda _: any(".enter(" in line for line in events()), "Client never received pointer focus")
        self.send(b"g")
        await_ready(lambda _: sum(".axis(" in line for line in events()) >= 2, "Missing scroll events")
        data = "\n".join(events())
        self.assertIn(".axis_source(0)", data)
        self.assertTrue(".axis_discrete(0, 1)" in data or ".axis_value120(0, 120)" in data, data)
        self.assertIn(".axis_source(1)", data)
        await_ready(lambda _: any(".axis_stop(" in line and ", 1)" in line for line in events()),
                    "Missing touchpad stop")

    @unittest.skipUnless(FULL, "Requires the packaged Rust desktop")
    def test_panel_calendar(self):
        """Use real pointer serials. The calendar must leave the current application usable."""
        directory = self.root / "config/picklede"
        directory.mkdir(parents=True)
        profile = directory / "config.toml"
        profile.write_text('xwayland=false\nfocus_on_map=true\n[plugins]\nbar="picklede-panel"\n')
        options = directory / "desktop.json"
        options.write_text(json.dumps({"theme": "Midnight", "panel": {
            "style": "studio", "height": 32, "font_size": 14, "clock_format": "date",
            "positions": {"modules-left": ["cpu"],
                          "modules-right": ["memory", "tray", "network", "bluetooth",
                                             "pulseaudio", "custom/settings", "custom/power", "radio"]},
            "workspace_only": True, "tooltip_delay": 0}}))
        binary = ROOT / "bin/picklede"
        env = dict(os.environ, WAYLAND_DISPLAY=os.environ["PICKLEDE_TEST_HOST"],
                   PATH=f"{ROOT / 'bin'}:/usr/bin:/bin", PICKLEDE_PREVIEW_DIR=str(self.root),
                   PICKLEDE_SESSION="0", GDK_BACKEND="wayland", PICKLEDE_OUTPUT_SIZE="1280x720")

        def start(*args, **extra):
            child = sp.Popen([*WITH_DRIVER, *args], env=env | extra, stdin=sp.DEVNULL)
            self.addCleanup(child.wait, timeout=4)
            self.addCleanup(child.terminate)
            return child

        server = start(binary, "--serve", "--nested", "--config", profile)
        env["WAYLAND_DISPLAY"] = "picklede-0"

        def ctl(*args):
            self.assertIsNone(server.poll())
            return sp.check_output([binary, "--ctl", *args], env=env, timeout=3)

        def query():
            return json.loads(ctl("query"))

        def grid():
            # Exclude the clock, navigation hover and live seconds. Compare the actual day cells.
            return ctl("screenshot", "466", "115", "348", "230")

        await_ready(lambda _: (self.root / "picklede-0.ctl").is_socket(), "Missing calendar display")
        log = self.root / "calendar-input"
        self.input_client(start, query, "wayland", log, "204670")
        await_ready(lambda _: query()["windows"][0]["rect"][1] == 32, "No panel reserve")
        self.click(870, 410)
        await_ready(lambda _: log.read_text().strip() == "click", "No initial input")
        empty = grid()

        def open_calendar():
            self.click(640, 16)
            await_ready(lambda _: grid() != empty, "Clock did not show the month")
            self.assertEqual(len(query()["windows"]), 1)
            return grid()

        # Keep the pointer near the far-right radio button past the tray timeout.
        def volume():
            return ctl("screenshot", "930", "46", "225", "24")

        blank_volume = volume()
        self.click(1257, 16)
        await_ready(lambda _: volume() != blank_volume, "Radio menu did not open")
        self.input("move 1250 18")
        time.sleep(0.65)
        self.assertNotEqual(volume(), blank_volume)
        # Compare the same hover background before and after both adjustments.
        idle_volume = volume()
        self.input("move 1248 59")
        await_ready(lambda _: volume() not in (idle_volume, blank_volume), "No volume hover")
        initial_volume = volume()
        self.click()
        await_ready(lambda _: volume() not in (blank_volume, initial_volume),
                    "Radio volume did not change in place")
        self.click(837, 59)
        await_ready(lambda _: volume() == initial_volume, "Radio volume did not return to its default")
        self.key(1)
        await_ready(lambda _: volume() == blank_volume, "Escape did not close the radio menu")
        self.click(1257, 16)
        await_ready(lambda _: volume() != blank_volume, "Radio menu did not reopen")
        self.click(400, 400)
        await_ready(lambda _: volume() == blank_volume, "Outside click did not close the radio menu")

        original = open_calendar()
        self.click(774, 71)
        await_ready(lambda _: grid() not in (empty, original), "Next month did not change the grid")
        self.click(670, 71)
        await_ready(lambda _: grid() == original, "Previous month did not restore the grid")
        self.click(670, 71)
        await_ready(lambda _: grid() not in (empty, original), "Previous month did not change the grid")
        self.click(720, 71)
        await_ready(lambda _: grid() == original, "Today did not restore the current month")
        self.key(46)
        await_ready(lambda _: log.read_text().endswith("c\n"), "Calendar took the application's focus")
        self.key(1)
        await_ready(lambda _: grid() == empty, "Escape did not dismiss the calendar")
        self.key(30)
        await_ready(lambda _: log.read_text().endswith("a\n"), "Calendar lost the application's focus")
        for x, y in [(640, 16), (870, 410)]:
            self.assertEqual(open_calendar(), original)
            self.click(x, y)
            await_ready(lambda _: grid() == empty, "Outside click did not dismiss the calendar")

        # Two local all-day events exercise the real panel without contacting 1823.
        cache = self.root / "cache/picklede/1823"
        cache.mkdir(parents=True, exist_ok=True)
        first = date.today().replace(day=1)
        events = ["BEGIN:VCALENDAR", "VERSION:2.0"]
        for day in (9, 16):
            events += ["BEGIN:VEVENT", f"DTSTART;VALUE=DATE:{first:%Y%m}{day:02}",
                       f"DTEND;VALUE=DATE:{first:%Y%m}{day + 1:02}", f"SUMMARY:Holiday {day}", "END:VEVENT"]
        (cache / "en.ics").write_text("\r\n".join(events + ["END:VCALENDAR", ""]))

        def enable_holidays(enabled):
            opts = json.loads(options.read_text())
            opts["hk_holidays"] = enabled
            options.write_text(json.dumps(opts))
            ctl("reload")
            await_ready(lambda _: grid() == empty, "Panel retained the old calendar after reload")

        def caption():
            return ctl("screenshot", "500", "348", "280", "50")

        self.assertEqual(open_calendar(), original)
        enable_holidays(True)
        blank = caption()
        open_calendar()
        await_ready(lambda _: grid() not in (empty, original), "No holiday markers in the grid")
        details = caption()
        self.assertNotEqual(details, blank)
        day = 9 if date.today().day == 16 else 16
        row, col = divmod(first.weekday() + day - 1, 7)
        self.click(506 + 44 * col, 141 + 35 * row)
        await_ready(lambda _: caption() not in (blank, details), "Holiday click did not update the caption")
        self.click(720, 71)
        await_ready(lambda _: caption() == details, "Today did not restore the holiday caption")
        self.assertFalse((cache / "last-check").exists(), "The preview tried to update the holiday feed")
        enable_holidays(False)
        self.assertEqual(caption(), blank)
        self.assertEqual(open_calendar(), original)
        ctl("workspace", "2")
        await_ready(lambda _: query()["active"] == 2, "Workspace did not change")
        ctl("workspace", "1")
        await_ready(lambda _: grid() == empty, "Calendar survived a workspace change")
        self.click(870, 410)
        self.key(48)
        await_ready(lambda _: log.read_text().endswith("b\n"), "Input failed after outside dismissal")
        self.assertEqual(log.read_text().splitlines(), ["click", "c", "a", "click", "b"])
        self.click(640, 16, 273)
        await_ready(lambda _: any(w["app_id"] == "org.picklede.Preferences" for w in query()["windows"]),
                    "Clock right-click did not open Settings", timeout=9)
        ctl("close")
        await_ready(lambda _: len(query()["windows"]) == 1, "Settings remained open")

    def nested_x11(self):
        root = Path.home()
        host = os.environ["PICKLEDE_TEST_HOST"]
        self.assertRegex(host, r"^wayland-[0-7]$")
        self.assertEqual(root, Path(os.environ["XDG_RUNTIME_DIR"]))
        self.assertTrue((root / host).is_socket())
        shim = ROOT / "bin/Xwayland"
        shim.write_text('#!/bin/sh\nexec /usr/bin/Xwayland "$@" -shm -extension GLX\n')
        shim.chmod(0o700)
        cfg = root / "config.toml"
        cfg.write_text('xwayland=true\nfocus_on_map=true\ndefault_layout="tabbed"\n')
        binary = ROOT / "bin/picklede"
        env = dict(os.environ, WAYLAND_DISPLAY=host, PATH=f"{ROOT / 'bin'}:/usr/bin:/bin",
                   PICKLEDE_PREVIEW_DIR=str(root), GSK_RENDERER="cairo", GTK_A11Y="none",
                   GDK_DEBUG="no-portals", LANG="C.UTF-8")

        def start(*args, **changes):
            proc = sp.Popen([*WITH_DRIVER, *args], env=env | changes, stdin=sp.DEVNULL)
            self.addCleanup(proc.wait, timeout=4)
            self.addCleanup(proc.terminate)
            return proc

        server = start(binary, "--serve", "--nested", "--config", cfg)
        env["WAYLAND_DISPLAY"] = "picklede-0"

        def ctl(*args):
            self.assertIsNone(server.poll())
            return sp.check_output([binary, "--ctl", *args], env=env, timeout=3)

        def query():
            return json.loads(ctl("query"))

        await_ready(lambda _: (root / "picklede-0.ctl").is_socket(), "Missing nested display")
        await_ready(lambda _: query().get("x11_display"), "Missing private XWayland", timeout=10)
        env["DISPLAY"] = query()["x11_display"]
        self.assertRegex(env["DISPLAY"], r"^:[1-9][0-9]{3,4}$")
        return root, start, ctl, query

    @unittest.skipUnless(Path("/usr/bin/Xwayland").is_file(), "XWayland unavailable")
    def test_x11_popup(self):
        """A menu keeps keys on its owner. A focusable dialog gets keys until closed."""
        import gi
        gi.require_version("GdkPixbuf", "2.0")
        from gi.repository import GdkPixbuf
        root, start, ctl, query = self.nested_x11()
        client = start(os.environ["PICKLEDE_TEST_CLIENT"], "--ignored", "--exact", "popup_client",
                       "--test-threads=1", "--nocapture")
        state = root / "popup-state"

        def pixel():
            self.assertIsNone(client.poll())
            loader = GdkPixbuf.PixbufLoader.new_with_type("png")
            loader.write(ctl("screenshot", "512", "288", "1", "1"))
            loader.close()
            return loader.get_pixbuf().get_pixels()[:3].hex()

        def click_and_type(stage):
            self.click(560, 320)
            def clicked(_):
                self.assertIsNone(client.poll())
                return state.exists() and state.read_text() == stage
            await_ready(clicked, f"Missing click on {stage}", timeout=2)
            self.key(30)

        await_ready(lambda _: pixel() == "294561", "Missing managed X11 owner")
        click_and_type("owner")
        await_ready(lambda _: pixel() == "1fb883", "Missing popup menu")
        self.assertEqual(len(query()["windows"]), 1)
        ctl("workspace", "2")
        await_ready(lambda _: query()["active"] == 2 and pixel() != "1fb883",
                    "Owned menu was visible without its parent")
        ctl("workspace", "1")
        await_ready(lambda _: pixel() == "1fb883", "Owned menu did not return")
        click_and_type("POPUP_MENU")
        await_ready(lambda _: pixel() == "c95387", "Missing focusable X11 dialog")
        click_and_type("DIALOG")
        await_ready(lambda _: pixel() == "294561" and state.read_text() == "restored",
                    "Closing the dialog did not restore its owner")
        self.key(30)
        self.assertEqual(client.wait(timeout=2), 0)

    def input_client(self, start, query, backend, log, color=""):
        client = """
import gi, sys
gi.require_version("Gtk", "4.0")
from gi.repository import GLib, Gtk, Gdk
log = open(sys.argv[1], "a", buffering=1)
window = Gtk.Window(title=sys.argv[1], decorated=False)
area = Gtk.DrawingArea(focusable=True)
window.set_child(area)
if sys.argv[2]:
    area.add_css_class("probe")
    css = Gtk.CssProvider()
    css.load_from_data((".probe { background: #" + sys.argv[2] + "; }").encode())
    Gtk.StyleContext.add_provider_for_display(window.get_display(), css, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION)
    area.grab_focus()
drag = Gtk.GestureDrag.new()
drag.connect("drag-begin", lambda *_: area.grab_focus())
drag.connect("drag-end", lambda _, x, y: print("drag" if x > 40 and y > 40 else "click", file=log))
area.add_controller(drag)
keys = Gtk.EventControllerKey.new()
keys.connect("key-pressed", lambda _, key, *_args: print(Gdk.keyval_name(key), file=log))
area.add_controller(keys)
window.present()
GLib.MainLoop().run()
"""
        start("/usr/bin/python3", "-B", "-c", client, str(log), color, GDK_BACKEND=backend)
        await_ready(lambda _: any(w["title"] == str(log) and w["rect"]
                                  and bool(w.get("x11")) == (backend == "x11")
                                  for w in query()["windows"]), f"Missing {backend} window")

    @unittest.skipUnless(Path("/usr/bin/Xwayland").is_file(), "XWayland unavailable")
    def test_workspace_input(self):
        """Check what the visible client receives, even without motion after switching."""
        root, start, ctl, query = self.nested_x11()
        logs = {}
        for number, backend in enumerate(("x11", "x11", "wayland"), 1):
            ctl("workspace", str(number))
            log = root / f"events-{number}"
            logs[number] = log
            self.input_client(start, query, backend, log)

        expected = {n: [] for n in logs}

        def send(number, action, event):
            expected[number].append(event)
            self.send(action)
            await_ready(lambda _: logs[number].read_text().splitlines() == expected[number],
                        f"Workspace {number} missed {event}")
            self.assertEqual({n: log.read_text().splitlines() for n, log in logs.items()}, expected)

        send(3, b"=", "click")
        for number in (1, 2, 3, 2, 1, 3):
            ctl("workspace", str(number))
            await_ready(lambda _: query()["active"] == number)
            send(number, b"%", "click")
            send(number, b"N", "a")
            send(number, b"d", "drag")

    @unittest.skipUnless(Path("/usr/bin/Xwayland").is_file(), "XWayland unavailable")
    def test_window_borders(self):
        """Reload the same split under each border style, then test a floating X11 frame."""
        import gi
        gi.require_version("GdkPixbuf", "2.0")
        from gi.repository import GdkPixbuf
        opts = Path(os.environ["XDG_CONFIG_HOME"]) / "picklede/desktop.json"
        opts.parent.mkdir(parents=True, exist_ok=True)
        prefs = {"theme": "Cinder", "title_bar": "standard", "default_layout": "horizontal"}
        opts.write_text(json.dumps(prefs))
        root, start, ctl, query = self.nested_x11()
        colors = {"wayland": "294561", "x11": "1fb883"}
        for name, color in colors.items():
            self.input_client(start, query, name, root / name, color)

        # Cinder accent and 35% text over base. The bevel lightens by 25% and darkens by 35%.
        flat = ("686562", "e6b786")
        bevel = (("8e8c89", "444240"), ("ecc9a4", "967757"))
        border_colors = set(flat + bevel[0] + bevel[1])
        split = {"wayland": [12, 12, 622, 696], "x11": [646, 12, 622, 696]}
        floating = {"wayland": [12, 12, 1256, 696], "x11": [322, 182, 636, 356]}

        def check(style, focus, rects=split):
            observed = {}

            def ready(_):
                state = query()
                windows = {"x11" if w.get("x11") else "wayland": w for w in state["windows"]}
                observed.update(focus=state["workspaces"][0]["focus"], windows=state["windows"])
                if state["workspaces"][0]["focus"] != windows[focus]["id"]:
                    return False
                if any(windows[k]["rect"] != rect for k, rect in rects.items()):
                    return False
                if windows[focus]["fullscreen"] != (len(rects) == 1):
                    return False
                loader = GdkPixbuf.PixbufLoader.new_with_type("png")
                loader.write(ctl("screenshot", "0", "0", "1280", "720"))
                loader.close()
                image = loader.get_pixbuf()
                pixels = image.get_pixels()

                def pixel(x, y):
                    i = y * image.get_rowstride() + x * image.get_n_channels()
                    return pixels[i:i+3].hex()

                for name, (x, y, w, h) in rects.items():
                    def edges(d):
                        return (pixel(x-d, y+h//2), pixel(x+w//2, y-d),
                                pixel(x+w-1+d, y+h//2), pixel(x+w//2, y+h-1+d))

                    observed[name] = edges(0)
                    if observed[name] != (colors[name],) * 4:
                        return False
                    if windows[name]["fullscreen"]:
                        continue
                    observed[name] = [edges(d) for d in (1, 2, 3)]
                    inner, outer, gap = observed[name]
                    active = name == focus
                    if style == "none" or (style == "focused" and not active):
                        if border_colors.intersection(inner + outer):
                            return False
                        continue
                    light, dark = bevel[active] if style == "thin_3d" else (flat[active],) * 2
                    if not inner == outer == (light, light, dark, dark):
                        return False
                    if border_colors.intersection(gap):
                        return False
                return True

            try:
                await_ready(ready, f"Incorrect {style} border with {focus} focused")
            except AssertionError as error:
                self.fail(f"{error}, expected {rects}, got {observed}")

        def reload_style(style):
            effects = dict(border=2, border_style=style, inner_gap=8, outer_gap=10)
            opts.write_text(json.dumps(prefs | {"effects": effects}))
            ctl("reload")

        reload_style("focused")
        check("focused", "x11")
        self.click(120, 340)
        check("focused", "wayland")
        reload_style("all")
        check("all", "wayland")
        ctl("fullscreen")
        check("all", "wayland", {"wayland": [0, 0, 1280, 720]})
        ctl("fullscreen")
        check("all", "wayland")
        self.click(1100, 340)
        check("all", "x11")
        reload_style("none")
        check("none", "x11", {"wayland": [10, 10, 626, 700], "x11": [644, 10, 626, 700]})
        reload_style("thin_3d")
        check("thin_3d", "x11")
        ctl("fullscreen")
        check("thin_3d", "x11", {"x11": [0, 0, 1280, 720]})
        ctl("fullscreen")
        check("thin_3d", "x11")
        ctl("floating")
        check("thin_3d", "x11", floating)
        self.click(120, 340)
        check("thin_3d", "wayland", floating)
        # An inactive border activates its owner. Neither edge should deliver a click to a client.
        self.click(320, 340)
        check("thin_3d", "x11", floating)
        self.click(959, 340)
        self.key(30)
        for name, count in (("x11", 1), ("wayland", 3)):
            if name == "wayland":
                self.click(120, 340)
                self.key(30)
            log = root / name
            await_ready(lambda _: log.read_text().endswith("a\n"), f"Missing {name} key after border clicks")
            self.assertEqual(log.read_text().splitlines(), ["click"] * count + ["a"])

    @unittest.skipUnless(all(shutil.which(app) for app in ("Xwayland", "xev")),
                         "XWayland click test applications unavailable")
    def test_fullscreen_clicks(self):
        """Observe X11 client events, including clicks without motion after a resize."""
        import re
        root = Path.home()
        host = os.environ["PICKLEDE_TEST_HOST"]
        self.assertRegex(host, r"^wayland-[0-7]$")
        self.assertEqual(root, Path(os.environ["XDG_RUNTIME_DIR"]))
        self.assertTrue((root / host).is_socket())
        profile = root / "config/picklede"
        profile.mkdir(parents=True, exist_ok=True)
        cfg = profile / "config.toml"
        cfg.write_text('xwayland=true\nfocus_on_map=true\ndefault_layout="tabbed"\ntab_height=28\n' +
                       ('[plugins]\nbar="picklede-panel"\n' if FULL else ''))
        opts = profile / "desktop.json"
        prefs = {"effects": {"border": 2, "outer_gap": 16}}
        opts.write_text(json.dumps(prefs))
        shim = ROOT / "bin/Xwayland"
        shim.write_text('#!/bin/sh\nexec /usr/bin/Xwayland "$@" -shm -extension GLX\n')
        shim.chmod(0o700)
        env = dict(os.environ, WAYLAND_DISPLAY=host, PATH=f"{ROOT / 'bin'}:/usr/bin:/bin",
                   XDG_CONFIG_HOME=str(profile.parent), PICKLEDE_PREVIEW_DIR=str(root),
                   PICKLEDE_OUTPUT_SIZE="1920x1080", LANG="C")
        binary = ROOT / "bin/picklede"

        def start(*args, stdout=sp.DEVNULL):
            proc = sp.Popen([*WITH_DRIVER, *args], env=env, stdout=stdout)
            self.addCleanup(proc.wait, timeout=4)
            self.addCleanup(proc.terminate)
            return proc

        server = start(binary, "--serve", "--nested", "--config", cfg)
        env["WAYLAND_DISPLAY"] = "picklede-0"

        def ctl(action):
            self.assertIsNone(server.poll())
            return sp.check_output([binary, "--ctl", action], env=env, timeout=3)

        def query():
            return json.loads(ctl("query"))

        await_ready(lambda _: (root / "picklede-0.ctl").is_socket(), "Missing nested display")
        await_ready(lambda _: query().get("x11_display"), "Missing private XWayland", timeout=10)
        display = query()["x11_display"]
        self.assertRegex(display, r"^:[1-9][0-9]{3,4}$")
        log = root / "client-events"
        with log.open("wb") as output:
            client = start("xev", "-display", display, "-1", "-bw", "0", "-event", "structure",
                           "-event", "button", "-geometry", "480x360", stdout=output)

        def events(name):
            self.assertIsNone(client.poll())
            return [line for line in log.read_text().splitlines() if line.startswith(name)]

        for phase in range(5):
            full = phase % 2 == 1
            changes = len(events("ConfigureNotify"))
            if phase == 3:
                opts.write_text(json.dumps(prefs | {"gaming_mode": True}))
                ctl("reload")
            if phase:
                ctl("fullscreen")
            rect = [0, 0, 1920, 1080] if full else ([18, 76, 1884, 986] if FULL else [18, 46, 1884, 1016])

            def resized(_):
                windows = query()["windows"]
                notifications = events("ConfigureNotify")
                return (len(windows) == 1 and windows[0].get("x11") and windows[0]["rect"] == rect
                        and windows[0]["fullscreen"] == full and len(notifications) > (changes if phase else 0)
                        and f"width {rect[2]}, height {rect[3]}" in notifications[-1])

            try:
                await_ready(resized, f"Missing configure during phase {phase}", timeout=7)
            except AssertionError:
                self.fail(f"Expected {rect}, got {query()['windows']}, events {events('ConfigureNotify')[-3:]}")
            self.assertEqual(query()["gaming_outputs"], [1] if phase == 3 else [])
            points = [(b"(", 960, 120), (b"a", 480, 540), (b"b", 1440, 540),
                      (b")", 960, 960), (b"=", 960, 540)]
            if phase:
                points.insert(0, (b"%", 960, 540))
            for key, x, y in points:
                count = len(events("ButtonRelease"))
                self.send(key)
                await_ready(lambda _: len(events("ButtonRelease")) > count, f"Missed {key} in phase {phase}")
                for event in ("ButtonPress", "ButtonRelease"):
                    line = events(event)[-1]
                    coords = re.search(r"\((\d+),\s*(\d+)\),\s*root:\((\d+),\s*(\d+)\)", line)
                    self.assertIsNotNone(coords, line)
                    self.assertEqual(tuple(map(int, coords.groups())), (x-rect[0], y-rect[1], x, y), line)
            if phase == 3:
                # An idle fullscreen client should not need to redraw for this change to take effect.
                for enabled in (False, True):
                    opts.write_text(json.dumps(prefs | {"gaming_mode": enabled}))
                    ctl("reload")
                    expected = [1] if enabled else []
                    await_ready(lambda _: query()["gaming_outputs"] == expected, "Stale fullscreen state after reload")
                    self.assertEqual(query()["windows"][0]["rect"], rect)



if __name__ == "__main__":
    unittest.main()
