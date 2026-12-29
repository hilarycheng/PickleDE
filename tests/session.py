"""Control, startup, package and recovery tests against the Rust session."""
from private_session import *
import tomllib


class Session(unittest.TestCase):
    @unittest.skipUnless(FULL, "Requires the packaged Rust session")
    def test_display_manager_discards_old_session_hints(self):
        # The stub records the handoff without asking libseat for any devices.
        root = Path.home() / "login-probe"
        directory = root / "bin"
        directory.mkdir(parents=True)
        login = directory / "picklede-session"
        shutil.copy2(ROOT / "bin/picklede-session", login)
        stub = directory / "picklede"
        stub.write_text("""#!/usr/bin/python3
import os, sys, json
keys = ['SWAYSOCK', 'I3SOCK', 'WAYLAND_DISPLAY', 'DISPLAY', 'WAYLAND_SOCKET', 'XAUTHORITY',
        'PICKLEDE_SESSION', 'PICKLEDE_AUTOSTART', 'XDG_CURRENT_DESKTOP']
print(json.dumps([sys.argv[1:], {key: os.environ[key] for key in keys if key in os.environ}]))
""")
        stub.chmod(0o700)
        env = dict(os.environ, SWAYSOCK="/missing/old-sway", I3SOCK="/missing/old-ipc",
                   DISPLAY=":41", WAYLAND_DISPLAY="picklede-0", XAUTHORITY="/old-cookie",
                   PICKLEDE_SESSION="1", PATH=str(directory))
        args, received = json.loads(sp.check_output([login, "--login"], env=env, timeout=4))
        self.assertEqual(args[:3], ["--serve", "--direct", "--config"])
        self.assertEqual(received, {"PICKLEDE_SESSION": "1", "PICKLEDE_AUTOSTART": "1",
                                    "XDG_CURRENT_DESKTOP": "PickleDE"})
        for args, extra in [([], {}), (["--login"], {"PICKLEDE_PREVIEW_DIR": str(root)}),
                            (["--login"], {"WAYLAND_SOCKET": "99"})]:
            result = sp.run([login, *args], env=env | extra, capture_output=True, timeout=3)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn(b"new login", result.stderr)

        # The same disposable handoff checks only child environment overrides.
        settings = root / "config/picklede"
        settings.mkdir(parents=True)
        prefs = settings / "desktop.json"
        stub.write_text("""#!/usr/bin/python3
import json, os
keys = ['LANG', 'LANGUAGE', 'LC_CTYPE', 'LC_MESSAGES', 'LC_TIME', 'LC_NUMERIC',
        'LC_MONETARY', 'LC_MEASUREMENT', 'LC_ALL']
print(json.dumps({key:os.environ.get(key) for key in keys}))
""")
        isolated = dict(env, XDG_CONFIG_HOME=str(settings.parent), LANG="C.UTF-8", LANGUAGE="original",
                        LC_TIME="C", LC_MESSAGES="C")
        isolated.pop("LC_ALL", None)

        def handoff(values):
            prefs.write_text(json.dumps(values))
            return json.loads(sp.check_output([login, "--login"], env=isolated, timeout=4))

        original = handoff({})
        formats = handoff({"formats_locale":"C.UTF-8"})
        self.assertEqual(formats["LANGUAGE"], "original")
        for category in ("LC_TIME", "LC_NUMERIC", "LC_MONETARY", "LC_MEASUREMENT"):
            self.assertEqual(formats[category], "C.UTF-8")
        language = handoff({"language_locale":"C.UTF-8"})
        self.assertEqual(language["LC_MESSAGES"], "C.UTF-8")
        self.assertEqual(language["LANGUAGE"], "C")
        self.assertEqual(language["LC_TIME"], "C")
        self.assertEqual(handoff({"language_locale":"missing_XY.UTF-8", "formats_locale":"../other"}), original)
        self.assertEqual(handoff({}), original)

    @unittest.skipUnless(FULL, "Requires the packaged Rust settings bridge")
    def test_login_after_an_abrupt_compositor_exit(self):
        root = Path.home() / "crashed-login"
        root.mkdir(mode=0o700)
        cfg = root / "config.toml"
        cfg.write_text("xwayland=false\n")
        env = dict(os.environ, XDG_CONFIG_HOME=str(root), XDG_RUNTIME_DIR=str(root),
                   PICKLEDE_PREVIEW_DIR=str(root), PICKLEDE_SESSION="0")
        client = dict(env, WAYLAND_DISPLAY="picklede-0")
        binary = ROOT / "bin/picklede"
        ctl = root / "picklede-0.ctl"

        def start():
            p = sp.Popen([*WITH_DRIVER, binary, "--serve", "--config", cfg], env=env,
                         stdout=sp.DEVNULL)
            self.addCleanup(p.wait, timeout=3)
            self.addCleanup(p.terminate)

            def listening(_):
                self.assertIsNone(p.poll())
                return ctl.is_socket() and sp.run(
                    [binary, "--ctl", "query"], env=client, capture_output=True, timeout=2
                ).returncode == 0

            await_ready(listening, "Could not open a working control socket")
            return p

        first = start()
        bridge = sp.Popen([*WITH_DRIVER, ROOT / "bin/picklede-settings"], env=client)
        self.addCleanup(bridge.wait, timeout=3)
        self.addCleanup(bridge.terminate)
        time.sleep(0.25)
        self.assertIsNone(bridge.poll())
        first.kill()
        first.wait(timeout=2)
        self.assertTrue(ctl.is_socket())
        self.assertEqual(bridge.wait(timeout=5), 0)
        self.assertTrue(ctl.is_socket())
        start()
        self.assertEqual(ctl.stat().st_mode & 0o777, 0o600)

    def test_session_health_limits_retries_and_removes_old_services(self):
        root = Path.home() / "health"
        root.mkdir(mode=0o700)
        profile = root / "config.toml"
        helper = root / "picklede-panel"
        helper.write_text('#!/bin/sh\nprintf x >> "$XDG_RUNTIME_DIR/starts"\n'
                          'if [ -f "$XDG_RUNTIME_DIR/fixed" ]; then exec /bin/sleep 60; fi\nexit 7\n')
        helper.chmod(0o700)
        missing = root / "missing" / "picklede-notifications"
        profile.write_text(f"[plugins]\nbar='{helper} private-argument'\nnotifications='{missing}'\n"
                           "settings='/bin/false'\nrfkill='/bin/true'\nother='/bin/false'\n")
        env = dict(os.environ, XDG_CONFIG_HOME=str(root), XDG_RUNTIME_DIR=str(root),
                   PICKLEDE_SESSION="1", PATH=f"{ROOT / 'bin'}:/usr/bin:/bin")
        binary = ROOT / "bin/picklede"
        server = sp.Popen([*WITH_DRIVER, binary, "--serve", "--config", profile], env=env, stdout=sp.DEVNULL)
        env["WAYLAND_DISPLAY"] = "picklede-0"

        def ctl(*args, ok=True):
            self.assertIsNone(server.poll())
            reply = sp.run([binary, "--ctl", *args], timeout=3, env=env, capture_output=True)
            self.assertEqual(reply.returncode == 0, ok, reply)
            return reply.stdout

        def services():
            raw = ctl("health")
            self.assertNotIn(b"private-argument", raw)
            self.assertNotIn(bytes(root), raw)
            return json.loads(raw)["services"]

        try:
            await_ready(lambda _: (root / "picklede-0.ctl").is_socket())
            await_ready(lambda _: services()["bar"]["status"] == "waiting")
            state = services()
            self.assertNotIn("other", state)
            self.assertFalse(state["bar"]["can_retry"])
            self.assertEqual(state["notifications"]["reason"], "launch")
            self.assertEqual(state["xwayland"]["status"], "disabled")
            for name in ("other", "bar", "xwayland", "unknown"):
                ctl("retry", name, ok=False)
            await_ready(lambda _: services()["bar"]["status"] == "failed", timeout=17)
            state = services()
            self.assertEqual(state["bar"]["attempts"], 3)
            self.assertTrue(state["bar"]["can_retry"])
            self.assertEqual((root / "starts").read_text(), "xxxx")
            self.assertEqual(state["settings"]["status"], "failed")
            self.assertEqual(state["settings"]["attempts"], 0)
            self.assertEqual(state["rfkill"]["status"], "stopped")
            if FULL:
                report = json.loads(sp.check_output([ROOT / "bin/picklede-tools", "doctor", "session"],
                                                     env=env, timeout=5))
                self.assertEqual(report["services"], state)
            (root / "fixed").touch()
            ctl("retry", "bar")
            ctl("retry", "bar", ok=False)
            self.assertEqual(services()["bar"]["status"], "running")
            self.assertEqual(services()["bar"]["attempts"], 0)
            await_ready(lambda _: (root / "starts").read_text() == "xxxxx")
            profile.write_text("[plugins]\n")
            ctl("reload")
            self.assertEqual(set(services()), {"xwayland"})
            ctl("retry", "bar", ok=False)
            (root / "fixed").unlink()
            profile.write_text(f"[plugins]\nbar='{helper}'\n")
            ctl("reload")
            await_ready(lambda _: services()["bar"]["status"] == "waiting")
            profile.write_text("[plugins]\n")
            ctl("reload")
            time.sleep(2.1)
            self.assertEqual((root / "starts").read_text(), "xxxxxx")
            self.assertNotIn("bar", services())
        finally:
            server.terminate()
            server.wait(timeout=4)

    @unittest.skipUnless(all(shutil.which(name) for name in ("Xwayland", "xev", "weston-terminal"))
                         and hasattr(os, "pidfd_open") and hasattr(signal, "pidfd_send_signal"),
                         "Private XWayland recovery requires Xwayland, xev, weston-terminal and Linux pidfd")
    def test_session_health_restores_xwayland_and_keeps_native_windows(self):
        root = Path.home() / "health-x11"
        root.mkdir(mode=0o700)
        profile = root / "config.toml"
        profile.write_text("xwayland=true\nfocus_on_map=true\n")
        shim = root / "Xwayland"
        # A failed child can close its readiness pipe before releasing the Wayland socket.
        shim.write_text('#!/usr/bin/python3 -B\nimport os, sys, time\n'
                        'os.close(int(sys.argv[sys.argv.index("-displayfd") + 1]))\ntime.sleep(0.65)\n')
        shim.chmod(0o700)
        binary = ROOT / "bin/picklede"
        env = dict(os.environ, XDG_CONFIG_HOME=str(root), XDG_RUNTIME_DIR=str(root),
                   PICKLEDE_SESSION="1", LIBGL_ALWAYS_SOFTWARE="1", PATH=f"{root}:/usr/bin:/bin")
        server = sp.Popen([*WITH_DRIVER, binary, "--serve", "--config", profile], env=env, stdout=sp.DEVNULL)
        env["WAYLAND_DISPLAY"] = "picklede-0"

        def ctl(*args):
            self.assertIsNone(server.poll())
            return sp.check_output([binary, "--ctl", *args], timeout=3, env=env)

        def query():
            return json.loads(ctl("query"))

        def failed(_):
            return json.loads(ctl("health"))["services"]["xwayland"]["can_retry"]

        def cpu_time():
            fields = Path(f"/proc/{server.pid}/stat").read_text().split()
            return (int(fields[13]) + int(fields[14])) / os.sysconf("SC_CLK_TCK")

        def wait_for_x11_focus(display):
            # A managed window can exist before its first buffer allows keyboard and clipboard focus.
            import ctypes as c
            self.assertRegex(display, r"^:[1-9][0-9]{3,4}$")
            x = c.CDLL("libX11.so.6")
            x.XOpenDisplay.argtypes = [c.c_char_p]
            x.XOpenDisplay.restype = c.c_void_p
            x.XDefaultRootWindow.argtypes = [c.c_void_p]
            x.XDefaultRootWindow.restype = c.c_ulong
            x.XGetInputFocus.argtypes = [c.c_void_p, c.POINTER(c.c_ulong), c.POINTER(c.c_int)]
            x.XCloseDisplay.argtypes = [c.c_void_p]
            connection = x.XOpenDisplay(display.encode("ascii"))
            self.assertTrue(connection, "Failed to connect to the private XWayland display")
            try:
                # xev is the only X11 application. Exclude None, PointerRoot and the root window.
                unfocused = {0, 1, x.XDefaultRootWindow(connection)}
                focused, revert = c.c_ulong(), c.c_int()

                def ready(_):
                    x.XGetInputFocus(connection, c.byref(focused), c.byref(revert))
                    return focused.value not in unfocused

                await_ready(ready, "Private X11 window never received keyboard focus")
            finally:
                x.XCloseDisplay(connection)

        try:
            await_ready(lambda _: (root / "picklede-0.ctl").is_socket())
            initial = cpu_time()
            await_ready(failed, "An early XWayland exit left the session busy")
            self.assertLess(cpu_time() - initial, 0.25, "Busy polling a closed XWayland readiness pipe")
            ctl("exec", "weston-terminal", "--shell=/bin/cat")
            await_ready(lambda _: len(query()["windows"]) == 1)
            native = query()["windows"][0]
            self.assertFalse(native.get("x11"))
            shim.write_text(f'#!/bin/sh\nprintf "%s" "$$" > {shlex.quote(str(root / "pid"))}\n'
                            'exec /usr/bin/Xwayland "$@" -shm -extension GLX\n')
            for attempt in range(2):
                ctl("retry", "xwayland")
                duplicate = sp.run([binary, "--ctl", "retry", "xwayland"], env=env, timeout=4, capture_output=True)
                self.assertNotEqual(duplicate.returncode, 0)
                await_ready(lambda _: query()["x11_display"], timeout=8)
                ctl("exec", "xev", "-event", "structure")
                await_ready(lambda _: any(w.get("x11") for w in query()["windows"]),
                            "New X11 window failed to map after recovery", timeout=8)
                self.assertIn(native["id"], [w["id"] for w in query()["windows"]])
                if shutil.which("xclip"):
                    display = query()["x11_display"]
                    window = next(w for w in query()["windows"] if w.get("x11"))
                    ctl("focus", "window", str(window["id"]))
                    wait_for_x11_focus(display)
                    xenv = dict(env, DISPLAY=display)
                    command = ["xclip", "-selection", "clipboard", "-target", "UTF8_STRING"]
                    payload = b"Private selection before disconnect"
                    if attempt == 0:
                        owner = sp.Popen([*WITH_DRIVER, *command, "-i", "-quiet"], env=xenv,
                                         stdin=sp.PIPE, stdout=sp.DEVNULL, stderr=sp.DEVNULL)
                        self.addCleanup(owner.wait, timeout=3)
                        self.addCleanup(owner.terminate)
                        owner.stdin.write(payload)
                        owner.stdin.close()
                        await_ready(lambda _: json.loads(ctl("clipboard", "usage"))["count"] == 1,
                                    "Missing imported X11 selection")
                        self.assertIsNone(owner.poll())
                    else:
                        self.assertEqual(sp.check_output([*command, "-o"], env=xenv, timeout=4), payload)
                if attempt == 0:
                    pid = int((root / "pid").read_text())
                    fd = os.pidfd_open(pid)
                    try:
                        children = Path(f"/proc/{server.pid}/task/{server.pid}/children").read_text().split()
                        self.assertIn(str(pid), children)
                        self.assertTrue(Path(f"/proc/{pid}/exe").samefile("/usr/bin/Xwayland"))
                        signal.pidfd_send_signal(fd, signal.SIGKILL)
                    finally:
                        os.close(fd)
                    await_ready(failed, "Disconnected XWayland still marked active")
                    self.assertFalse(query()["x11_display"])
                    self.assertEqual([w["id"] for w in query()["windows"]], [native["id"]])
        finally:
            server.terminate()
            server.wait(timeout=4)

    def test_app_and_plugin_session_environment(self):
        runtime = Path.home() / "child-session"
        runtime.mkdir(mode=0o700)
        probe = runtime / "probe"
        probe.write_text("""#!/usr/bin/python3
import json, os, sys
from pathlib import Path
keys = ("WAYLAND_DISPLAY", "WAYLAND_SOCKET", "DISPLAY", "XAUTHORITY", "SWAYSOCK", "I3SOCK",
        "XDG_SESSION_TYPE", "XDG_CURRENT_DESKTOP", "XDG_SESSION_DESKTOP", "DESKTOP_SESSION",
        "XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID", "DBUS_SESSION_BUS_ADDRESS")
path = Path(os.environ["XDG_RUNTIME_DIR"]) / sys.argv[1]
pending = path.with_suffix(".tmp")
pending.write_text(json.dumps({key: os.environ[key] for key in keys if key in os.environ}))
pending.rename(path)
""")
        probe.chmod(0o700)
        profile = runtime / "profile"
        profile.write_text(f"[plugins]\nprobe='{probe} plugin'\n")
        env = dict(os.environ, XDG_RUNTIME_DIR=str(runtime), XDG_CURRENT_DESKTOP="Outer",
                   XDG_SESSION_TYPE="x11", XDG_SESSION_DESKTOP="Outer", DESKTOP_SESSION="Outer",
                   WAYLAND_DISPLAY="outer-0", WAYLAND_SOCKET="99", DISPLAY=":123",
                   XAUTHORITY="outer-auth", SWAYSOCK="outer-sway", I3SOCK="outer-i3",
                   DESKTOP_STARTUP_ID="old-startup", XDG_ACTIVATION_TOKEN="old-activation")
        binary = ROOT / "bin/picklede"
        server = sp.Popen([*WITH_DRIVER, binary, "--serve", "--config", profile], env=env)
        try:
            await_ready(lambda _: (runtime / "picklede-0.ctl").is_socket(), "Missing control socket")
            ctl_env = dict(os.environ, XDG_RUNTIME_DIR=str(runtime), WAYLAND_DISPLAY="picklede-0")
            for action in (["exec"], ["launch", "workspace=2", "--"]):
                sp.run([binary, "--ctl", *action, probe, action[0]], check=True, timeout=4, env=ctl_env)
            for name in ("plugin", "exec", "launch"):
                record = runtime / name
                await_ready(lambda _: record.is_file(), f"Missing environment for {name}")
                self.assertEqual(json.loads(record.read_text()), {
                    "WAYLAND_DISPLAY": "picklede-0", "XDG_CURRENT_DESKTOP": "PickleDE",
                    "XDG_SESSION_TYPE": "wayland", "XDG_SESSION_DESKTOP": "PickleDE",
                    "DESKTOP_SESSION": "PickleDE", "DBUS_SESSION_BUS_ADDRESS": env["DBUS_SESSION_BUS_ADDRESS"],
                }, name)
        finally:
            server.terminate()
            server.wait(timeout=4)

    def test_headless_cold_build_has_its_own_deadline(self):
        root = Path.home() / "driver-budget"
        root.mkdir()
        # Record each deadline without recursively invoking the test suite.
        timer = root / "timeout"
        timer.write_text('#!/bin/sh\n[ -d "$HOME" ] && [ "$HOME" = "$TMPDIR/home" ] || exit 1\n'
                         'echo "$*" >> "$PROBE_LOG"\nexit "${PROBE_STATUS:-0}"\n')
        timer.chmod(0o700)
        (root / "cargo").symlink_to("/usr/bin/false")
        log = root / "commands"
        env = dict(os.environ, HOME=str(root), PROBE_LOG=str(log), PATH=f"{root}:/usr/bin:/bin",
                   PICKLEDE_CPU=str(min(os.sched_getaffinity(0))))
        env.pop("PICKLEDE_TEST_TIMEOUT", None)
        for overrides, expected, code in [
            ({}, ["600s", "300s"], 0),
            ({"PROBE_STATUS": "124"}, ["600s"], 124),
            ({"PICKLEDE_TEST_TIMEOUT": "35s"}, ["35s"], 0),
        ]:
            with self.subTest(overrides=overrides):
                log.write_text("")
                result = sp.run(["bash", "scripts/headless", "unit", "passive_panels"],
                                env=env | overrides, timeout=5)
                self.assertEqual(result.returncode, code)
                calls = [line.split() for line in log.read_text().splitlines()]
                self.assertEqual([call[1] for call in calls], expected)
                for call in calls:
                    self.assertIn("passive_panels", call)
                    self.assertEqual("--no-run" in call, call[1] == "600s")
                    self.assertEqual("--test-threads=1" in call, call[1] != "600s")

    def test_login_resolution_precedence_reload_and_fixed_regions(self):
        root = Path.home() / "login-size"
        config = root / "picklede"
        config.mkdir(mode=0o700, parents=True)
        cfg = config / "config.toml"
        cfg.write_text("half_screen_regions=true\n[regions]\nnotes=[300,100,800,500]\n")
        options = config / "desktop.json"
        binary = ROOT / "bin/picklede"
        for i, (session, override, saved, expected) in enumerate([
                ("1", None, [1600, 900], (1600, 900)),
                ("1", None, [1366, 768], (1366, 768)),
                ("1", "1536x864", [1600, 900], (1536, 864)),
                ("0", None, [1600, 900], (1280, 720)),
                ("1", None, [1024, 768], (1280, 720)),
                ("1", None, [9999, 2160], (1280, 720)),
                ("1", None, None, (1280, 720)),
        ]):
            runtime = root / str(i)
            runtime.mkdir(mode=0o700)
            env = dict(os.environ, XDG_RUNTIME_DIR=str(runtime), XDG_CONFIG_HOME=str(root),
                       PICKLEDE_SESSION=session)
            if override:
                env["PICKLEDE_OUTPUT_SIZE"] = override
            if saved:
                options.write_text(json.dumps({"login_size": saved}))
            else:
                options.unlink()
                os.mkfifo(options)
            server = sp.Popen([*WITH_DRIVER, binary, "--serve", "--config", cfg], env=env,
                              stdin=sp.DEVNULL, stdout=sp.DEVNULL)
            env["WAYLAND_DISPLAY"] = "picklede-0"
            def ctl(*args):
                return sp.check_output([binary, "--ctl", *args], env=env, timeout=3)
            try:
                await_ready(lambda _: (runtime / "picklede-0.ctl").is_socket(), "Missing compositor")
                snapshot = json.loads(ctl("query"))
                output, = snapshot["outputs"]
                self.assertEqual((output["width"], output["height"]), expected)
                self.assertEqual(snapshot["region_extent"], [1100, 600])
                self.assertEqual(snapshot["regions"]["left"], [0, 0, expected[0] // 2, expected[1]])
                if i == 0:
                    options.write_text('{"login_size":[1366,768]}')
                    ctl("reload")
                    updated = json.loads(ctl("query"))
                    self.assertEqual(updated["login_size"], [1366, 768])
                    self.assertEqual(updated["outputs"], snapshot["outputs"])
                    for invalid in ([1024, 768], [9999, 2160], ["800", 600], [True, 720]):
                        options.write_text(json.dumps({"login_size": invalid}))
                        with self.assertRaises(sp.CalledProcessError):
                            ctl("reload")
                        self.assertEqual(json.loads(ctl("query"))["login_size"], [1366, 768])
            finally:
                server.terminate()
                server.wait(timeout=3)

    def test_automatic_regions_cover_odd_outputs_and_respect_overrides(self):
        root = Path.home() / "halves"
        root.mkdir(mode=0o700)
        cfg = root / "config.toml"
        cfg.write_text("half_screen_regions=true\n")
        binary = ROOT / "bin/picklede"
        env = dict(os.environ, XDG_RUNTIME_DIR=str(root), PICKLEDE_OUTPUT_SIZE="1001x653")
        server = sp.Popen([*WITH_DRIVER, binary, "--serve", "--config", cfg], env=env, stdout=sp.DEVNULL)
        self.addCleanup(server.wait, timeout=3)
        self.addCleanup(server.terminate)
        env["WAYLAND_DISPLAY"] = "picklede-0"
        await_ready(lambda _: (root / "picklede-0.ctl").is_socket(), "Missing compositor")
        def regions():
            return json.loads(sp.check_output([binary, "--ctl", "query"], env=env, timeout=3))["regions"]
        self.assertEqual(regions(), {"left": [0, 0, 500, 653], "right": [500, 0, 501, 653]})
        cfg.write_text("half_screen_regions=true\n[regions]\nleft=[20,30,400,500]\n")
        sp.check_output([binary, "--ctl", "reload"], env=env, timeout=3)
        self.assertEqual(regions(), {"left": [20, 30, 400, 500], "right": [500, 0, 501, 653]})

    def test_fifo_reload_keeps_controls_responsive(self):
        binary = ROOT / "bin/picklede"
        runtime = Path.home() / "reload-test"
        runtime.mkdir(mode=0o700)
        config = runtime / "config.toml"
        config.write_text("[regions]\nnotes = [0, 0, 640, 720]\n")
        endpoint = runtime / "picklede-0.ctl"
        server = sp.Popen([*WITH_DRIVER, binary, "--serve", "--config", config],
                          env=dict(os.environ, XDG_RUNTIME_DIR=str(runtime)), stdout=sp.DEVNULL)
        try:
            deadline = time.monotonic() + 5
            while not endpoint.is_socket():
                self.assertIsNone(server.poll())
                self.assertLess(time.monotonic(), deadline, "Control socket unavailable")
                time.sleep(0.025)
            with socket.socket(socket.AF_UNIX) as watch:
                watch.settimeout(3)
                watch.connect(str(endpoint))
                watch.sendall(b"watch\n")
                with watch.makefile("rb") as events:
                    before = json.loads(events.readline())
                    self.assertIn("notes", before["regions"])
                    config.unlink()
                    os.mkfifo(config, 0o600)
                    env = dict(os.environ, XDG_RUNTIME_DIR=str(runtime), WAYLAND_DISPLAY="picklede-0")
                    failed = sp.run([binary, "--ctl", "reload"], env=env, timeout=3, capture_output=True)
                    self.assertNotEqual(failed.returncode, 0)
                    self.assertIn(b"expected a regular file", failed.stderr)
                    state = sp.check_output([binary, "--ctl", "query"], env=env, timeout=3)
                    self.assertEqual(json.loads(state)["regions"], before["regions"])
                    config.unlink()
                    config.write_text("")
                    sp.check_call([binary, "--ctl", "reload"], env=env, timeout=3, stdout=sp.DEVNULL)
                    self.assertEqual(json.loads(events.readline())["regions"], {})
        finally:
            if config.is_fifo():
                # Release an older compositor blocked inside open() on a failed regression run.
                os.close(os.open(config, os.O_RDWR | os.O_NONBLOCK))
            server.terminate()
            try:
                server.wait(timeout=3)
            except sp.TimeoutExpired:
                server.kill()
                server.wait(timeout=2)

    def test_nested_accepts_absolute_parent_path_and_inherited_socket(self):
        binary = ROOT / "bin/picklede"

        controls = []

        def start(name, display=None, fds=()):
            runtime = Path.home() / name
            runtime.mkdir(mode=0o700)
            env = dict(os.environ, XDG_RUNTIME_DIR=str(runtime))
            args = [*WITH_DRIVER, binary, "--serve"]
            if display:
                env["WAYLAND_DISPLAY"] = display
                args.append("--nested")
            if fds:
                env["WAYLAND_SOCKET"] = str(fds[0])
            child = sp.Popen(args, env=env, pass_fds=fds, stdout=sp.DEVNULL)

            def stop():
                child.terminate()
                try:
                    child.wait(timeout=3)
                except sp.TimeoutExpired:
                    child.kill()
                    child.wait(timeout=2)
            self.addCleanup(stop)

            def ready(_):
                self.assertIsNone(child.poll(), name)
                return (runtime / "picklede-0.ctl").is_socket()
            await_ready(ready, f"No control socket for {name}")
            ctl = dict(os.environ, XDG_RUNTIME_DIR=str(runtime), WAYLAND_DISPLAY="picklede-0")
            controls.append(ctl)
            return str(runtime / "picklede-0")

        parent = start("nested-parent")
        start("nested-absolute", parent)
        with socket.socket(socket.AF_UNIX) as inherited:
            inherited.settimeout(2)
            inherited.connect(parent)
            inherited.setblocking(True)
            start("nested-inherited", "unused", (inherited.fileno(),))
        # Both clients must survive the configure and buffer events from sharing a parent.
        for ctl in controls:
            reply = sp.check_output([binary, "--ctl", "query"], env=ctl, timeout=3)
            self.assertEqual(json.loads(reply)["active"], 1)

    def test_nested_parent_must_send_the_first_configure(self):
        runtime = Path.home() / "unconfigured-parent"
        runtime.mkdir(mode=0o700)
        parent, child = socket.socketpair()
        with parent, child:
            parent.settimeout(3)
            env = dict(os.environ, XDG_RUNTIME_DIR=str(runtime), WAYLAND_SOCKET=str(child.fileno()))
            proc = sp.Popen([*WITH_DRIVER, ROOT / "bin/picklede", "--serve", "--nested"],
                            pass_fds=(child.fileno(),), env=env, stdout=sp.PIPE, stderr=sp.PIPE)
            child.close()
            try:
                # Announce the required globals and finish wl_display.sync, then stop replying.
                with parent.makefile("rb") as requests:
                    display, header, registry = struct.unpack("=III", requests.read(12))
                    self.assertEqual((display, header), (1, (12 << 16) | 1))
                    display, header, callback = struct.unpack("=III", requests.read(12))
                    self.assertEqual((display, header), (1, 12 << 16))
                globals_ = [(b"wl_compositor", 4), (b"wl_shm", 1), (b"xdg_wm_base", 3),
                            (b"wl_seat", 5), (b"wp_viewporter", 1)]
                for index, (name, version) in enumerate(globals_, 1):
                    length = len(name) + 1
                    padded = (length + 3) & ~3
                    parent.sendall(struct.pack(f"=IIII{padded}sI", registry, (20 + padded) << 16,
                                               index, length, name, version))
                parent.sendall(struct.pack("=IIIIII", callback, 12 << 16, 1, 1, (12 << 16) | 1, callback))
                output, error = proc.communicate(timeout=12)
                self.assertNotEqual(proc.returncode, 0)
                self.assertIn(b"WAYLAND_DISPLAY=picklede-0", output)
                self.assertIn(b"parent initial configure timed out", error)
                self.assertFalse(list(runtime.iterdir()))
            finally:
                if proc.poll() is None:
                    proc.kill()
                    proc.communicate(timeout=2)

    @unittest.skipUnless(os.uname().sysname == "Linux", "Linux Unix socket backlog semantics")
    def test_nested_startup_bounds_the_wait_before_registry_discovery(self):
        runtime = Path.home() / "busy-parent"
        runtime.mkdir(mode=0o700)
        path = runtime / "wayland-busy"
        env = dict(os.environ, XDG_RUNTIME_DIR=str(runtime), WAYLAND_DISPLAY=path.name)
        with socket.socket(socket.AF_UNIX) as server, socket.socket(socket.AF_UNIX) as first:
            server.bind(str(path))
            server.listen(0)
            first.settimeout(2)
            first.connect(str(path))
            result = sp.run([ROOT / "bin/picklede", "--serve", "--nested"], env=env,
                            capture_output=True, text=True, timeout=4)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("parent connection timed out", result.stderr)
        self.assertFalse(list(runtime.glob("picklede-*")))

    @unittest.skipUnless(os.uname().sysname == "Linux", "Linux Unix socket backlog semantics")
    def test_cli_bounds_the_wait_for_a_busy_control_socket(self):
        runtime = Path.home() / "busy-control"
        runtime.mkdir(mode=0o700)
        path = str(runtime / "stub.ctl")
        env = dict(os.environ, XDG_RUNTIME_DIR=str(runtime), WAYLAND_DISPLAY="stub")
        with socket.socket(socket.AF_UNIX) as server, socket.socket(socket.AF_UNIX) as first:
            server.bind(path)
            server.listen(0)
            first.settimeout(2)
            first.connect(path)
            result = sp.run([ROOT / "bin/picklede", "--ctl", "query"], env=env,
                            capture_output=True, text=True, timeout=4)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(result.stdout, "")
        self.assertIn("control connection timed out", result.stderr)

    @unittest.skipUnless(hasattr(os, "pidfd_open") and hasattr(signal, "pidfd_send_signal"), "Linux pidfd")
    def test_lost_driver_does_not_orphan_the_layer_compositor(self):
        runtime = Path.home() / "lost-driver"
        runtime.mkdir(mode=0o700)
        endpoint = runtime / "picklede-0.ctl"
        env = dict(os.environ, XDG_RUNTIME_DIR=str(runtime))
        script = """import subprocess as sp, sys
child = sp.Popen(sys.argv[1:], stdin=sp.DEVNULL, stdout=sp.DEVNULL)
print(child.pid, flush=True)
sys.stdin.buffer.read(1)
"""
        command = [*WITH_DRIVER, ROOT / "bin/picklede", "--serve"]
        with sp.Popen(["/usr/bin/python3", "-B", "-c", script, *command], env=env,
                      stdin=sp.PIPE, stdout=sp.PIPE) as driver:
            server_fd = None
            try:
                self.assertTrue(select.select([driver.stdout], [], [], 3)[0])
                server_fd = os.pidfd_open(int(driver.stdout.readline()))
                await_ready(lambda _: endpoint.is_socket(), "Missing private layer compositor")
                with socket.socket(socket.AF_UNIX) as watch:
                    watch.settimeout(3)
                    watch.connect(str(endpoint))
                    watch.sendall(b"watch\n")
                    with watch.makefile("rb") as events:
                        self.assertEqual(json.loads(events.readline())["active"], 1)
                        # Bypass unittest cleanup and leave the test process group intact.
                        driver.kill()
                        driver.wait(timeout=2)
                        self.assertTrue(select.select([server_fd], [], [], 2)[0],
                                        "Compositor survived its private test driver")
                        self.assertEqual(events.readline(), b"")
                self.assertFalse(endpoint.exists())
            finally:
                if driver.poll() is None:
                    driver.kill()
                if server_fd is not None:
                    if not select.select([server_fd], [], [], 0)[0]:
                        signal.pidfd_send_signal(server_fd, signal.SIGTERM)
                        if not select.select([server_fd], [], [], 2)[0]:
                            signal.pidfd_send_signal(server_fd, signal.SIGKILL)
                    os.close(server_fd)

    def test_closed_watches_release_slots_without_another_desktop_event(self):
        runtime = Path.home() / "watch-slots"
        runtime.mkdir(mode=0o700)
        env = dict(os.environ, XDG_RUNTIME_DIR=str(runtime), WAYLAND_DISPLAY="picklede-0")
        binary = ROOT / "bin/picklede"
        endpoint = runtime / "picklede-0.ctl"
        server = sp.Popen([*WITH_DRIVER, binary, "--serve"], env=env, stdout=sp.DEVNULL)
        try:
            await_ready(lambda _: endpoint.is_socket(), "Missing private control socket")
            with socket.socket(socket.AF_UNIX) as live:
                live.settimeout(3)
                live.connect(str(endpoint))
                live.sendall(b"watch\n")
                with live.makefile("rb") as events:
                    self.assertEqual(json.loads(events.readline())["active"], 1)
                    # Exceed the slot limit cumulatively, never concurrently.
                    for index in range(64):
                        with socket.socket(socket.AF_UNIX) as watch:
                            watch.settimeout(3)
                            watch.connect(str(endpoint))
                            watch.sendall(b"watch desktop\n" if index % 2 else b"watch\n")
                            with watch.makefile("rb") as reader:
                                event = json.loads(reader.readline())
                                self.assertEqual(event["active"], 1)
                                self.assertEqual("windows" in event, index % 2 == 0)
                    reply = sp.check_output([binary, "--ctl", "workspace", "2"], env=env, timeout=3)
                    self.assertEqual(reply, b"ok\n")
                    self.assertEqual(json.loads(events.readline())["active"], 2)
        finally:
            server.terminate()
            try:
                server.wait(timeout=3)
            except sp.TimeoutExpired:
                server.kill()
                server.wait(timeout=2)

    def test_cli_rejects_interrupted_control_replies(self):
        import zlib
        def chunk(tag, payload):
            return struct.pack(">I", len(payload)) + tag + payload + struct.pack(">I", zlib.crc32(tag + payload))
        header = struct.pack(">IIBBBBB", 1, 1, 8, 2, 0, 0, 0)
        png = (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header)
               + chunk(b"IDAT", zlib.compress(bytes(4))) + chunk(b"IEND", b""))
        runtime = Path.home() / "interrupted"
        runtime.mkdir(mode=0o700)
        notify = runtime / "notify-send"
        notify.write_text('#!/bin/sh\n: > "$HOME/notified"\n'
                          'if [ -r /proc/$PPID/status ]; then /bin/cat /proc/$PPID/status > "$HOME/usage"; fi\n')
        notify.chmod(0o700)
        env = dict(os.environ, XDG_RUNTIME_DIR=str(runtime), WAYLAND_DISPLAY="stub",
                   HOME=str(runtime), PATH=f"{runtime}:{ROOT / 'bin'}")
        with socket.socket(socket.AF_UNIX) as server:
            server.bind(str(runtime / "stub.ctl"))
            server.settimeout(3)
            server.listen()
            def reply(command, data, helper=False):
                args = ["picklede-tools", "screen"] if helper else ["picklede", "--ctl", command]
                proc = sp.Popen(args, env=env, stdout=sp.PIPE, stderr=sp.PIPE)
                try:
                    with server.accept()[0] as conn:
                        conn.settimeout(3)
                        with conn.makefile("rb") as request:
                            self.assertEqual(request.readline(), command.encode() + b"\n")
                        conn.sendall(data)
                    stdout, stderr = proc.communicate(timeout=4)
                    return sp.CompletedProcess(args, proc.returncode, stdout, stderr)
                finally:
                    if proc.poll() is None:
                        proc.kill()
                        proc.communicate(timeout=2)
            complete = reply("screenshot", b"png\n" + png)
            complete.check_returncode()
            self.assertEqual(complete.stdout, png)
            for command, data in [("screenshot", b"png\n" + png[:-12]),
                                  ("screenshot", b"png\n" + png[:-1]),
                                  ("query", b'{"active":'), ("watch", b'{"locked":')]:
                with self.subTest(command=command, length=len(data)):
                    result = reply(command, data)
                    self.assertNotEqual(result.returncode, 0)
                    self.assertEqual(result.stdout, b"")
            if not FULL:
                return
            result = reply("screenshot", b"png\n" + png[:-12], helper=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertFalse(list((runtime / "Pictures").rglob("*.png")))
            self.assertFalse((runtime / "notified").exists())
            # Uncompressed DEFLATE blocks exercise a large transfer with predictable content.
            header = struct.pack(">IIBBBBB", 1920, 1080, 8, 2, 0, 0, 0)
            image = (png[:8] + chunk(b"IHDR", header)
                     + chunk(b"IDAT", zlib.compress(bytes((1920 * 3 + 1) * 1080), level=0))
                     + chunk(b"IEND", b""))
            result = reply("screenshot", b"png\n" + image, helper=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            saved, = (runtime / "Pictures/Screenshots").iterdir()
            self.assertEqual(saved.suffix, ".png")
            self.assertTrue(saved.read_bytes() == image)

    def test_rust_session_inventory(self):
        defaults = tomllib.loads((ROOT / "config/config.toml").read_text())
        self.assertEqual(defaults["default_layout"], "tabbed")
        self.assertEqual(defaults["tab_height"], 20)
        self.assertEqual(defaults["plugins"]["bar"], "picklede-panel")
        self.assertEqual(defaults["plugins"]["notifications"], "picklede-notifications")
        self.assertEqual(defaults["plugins"]["authentication"], "picklede-auth")
        self.assertEqual(defaults["bindings"]["Super+Ctrl+space"], "preferences")
        self.assertTrue(defaults["xwayland"])
        if not FULL:
            return
        apps = {"picklede" + ("-" + name if name else "") for name in (
            "", "session", "settings", "preferences", "tools", "terminal", "panel",
            "notifications", "task-manager", "auth", "lock", "launcher", "pic", "fm")}
        self.assertSetEqual({p.name for p in (ROOT / "bin").iterdir()}, apps)
        entries = ROOT / "share/picklede/applications"
        cache = (entries / "mimeinfo.cache").read_text().splitlines()
        for name, command, types in (
            ("Files", "picklede-fm -- %u", ["inode/directory"]),
            ("Pic", "picklede-pic -- %f", ["image/png", "image/jpeg", "image/webp", "image/bmp", "image/gif"]),
        ):
            filename = f"org.picklede.{name}.desktop"
            entry = (entries / filename).read_text().splitlines()
            self.assertIn("Exec=" + command, entry)
            self.assertIn("TryExec=" + command.split()[0], entry)
            for mime in types:
                self.assertIn(f"{mime}={filename};", cache)
        for path in (ROOT / "bin").iterdir():
            with path.open("rb") as f:
                self.assertEqual(f.read(4), b"\x7fELF", path)
            self.assertTrue(os.access(path, os.X_OK))
            self.assertNotIn("not found", sp.check_output(["ldd", path], text=True))
        login = STAGE / "usr/share/wayland-sessions/PickleDE.desktop"
        self.assertIn("Exec=/opt/PickleDE/bin/picklede-session --login", login.read_text())
        for key in ("DISPLAY", "WAYLAND_DISPLAY", "SWAYSOCK", "PICKLEDE_SESSION", "WAYLAND_SOCKET"):
            result = sp.run([ROOT / "bin/picklede-session"], env=dict(os.environ, **{key: "1"}),
                            capture_output=True, text=True, timeout=2)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("new login", result.stderr)
        if PACKAGE:
            deps = sp.check_output(["dpkg-deb", "-f", PACKAGE, "Depends", "Recommends"], text=True)
            for entry in ("sway", "waybar", "mako", "fuzzel", "gnome-shell", "plasma", "python", "swaylock"):
                self.assertNotIn(entry, deps.lower())

if __name__ == "__main__":
    unittest.main()
