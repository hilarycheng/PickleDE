"""Run native panel and notification tests on a private PickleDE display.

From the repository root run
bash scripts/low-priority /usr/bin/python3 -B rust/panel/tests/headless.py /path/to/picklede
Append --measure for release CPU and PSS samples. All readings are simulated.
"""

import argparse
import contextlib
import json
import os
from pathlib import Path
import shutil
import subprocess as sp
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[3]
LIMIT = 25


def build(component, test, release, target):
    name = "picklede-" + component
    manifest = ROOT / "rust" / component / "Cargo.toml"
    args = ["cargo", "test" if test else "build", "--offline", "--locked",
            "--manifest-path", manifest, "--message-format=json", "--bin", name]
    if test:
        args.append("--no-run")
    if release:
        args.append("--release")
    env = dict(os.environ, CARGO_TARGET_DIR=str(target), CARGO_INCREMENTAL="0",
               CARGO_PROFILE_TEST_DEBUG="0", CARGO_PROFILE_DEV_DEBUG="0")
    result = sp.run(args, env=env, cwd=ROOT, stdout=sp.PIPE, text=True, timeout=1200)
    executable = None
    for line in result.stdout.splitlines():
        record = json.loads(line)
        if record["reason"] == "compiler-message":
            print(record["message"]["rendered"], file=sys.stderr)
        if record.get("executable") and record["target"]["name"] == name:
            executable = record["executable"]
    result.check_returncode()
    if not executable:
        raise RuntimeError(f"Missing Cargo artifact for {name}")
    return executable


@contextlib.contextmanager
def launch(args, env):
    child = sp.Popen(["/usr/bin/setpriv", "--pdeathsig", "TERM", "--", *args],
                     env=env, stdin=sp.DEVNULL, stdout=sp.DEVNULL)
    try:
        yield child
    finally:
        child.terminate()
        try:
            child.wait(timeout=3)
        except sp.TimeoutExpired:
            child.kill()
            child.wait(timeout=3)


def wait_for_socket(child, path):
    deadline = time.monotonic() + 10
    while time.monotonic() < deadline and child.poll() is None:
        if path.is_socket():
            return
        time.sleep(0.02)
    raise RuntimeError(f"Missing test socket {path.name}")


def test(binary, case, env):
    result = sp.run([binary, "--ignored", "--exact", case, "--nocapture"], env=env, timeout=LIMIT,
                    stdout=sp.PIPE, text=True)
    print(result.stdout, end="", flush=True)
    result.check_returncode()
    if "1 passed;" not in result.stdout:
        raise RuntimeError(f"Missing integration test {case}")


def virtual_audio(binary, env, home):
    if not (shutil.which("pulseaudio") and shutil.which("pactl")):
        print("SKIP virtual audio. PulseAudio test tools unavailable.")
        return
    socket = home / "audio.sock"
    server_env = dict(env, PULSE_RUNTIME_PATH=str(home / "pulse-runtime"),
                      PULSE_STATE_PATH=str(home / "pulse-state"))
    server_env.pop("PULSE_SERVER")
    args = ["pulseaudio", "-n", "--exit-idle-time=-1", "--daemonize=no", "--disable-shm=yes",
            "--use-pid-file=no", f"--log-target=file:{home}/null-sink.log", "--log-level=0",
            f"--load=module-native-protocol-unix socket={socket} auth-anonymous=1",
            "--load=module-null-sink sink_name=panel_test_hdmi",
            "--load=module-null-sink sink_name=panel_test_lineout"]
    with launch(args, server_env) as server:
        wait_for_socket(server, socket)
        test(binary, "pulse::tests::virtual_audio", dict(env, PULSE_SERVER=f"unix:{socket}"))


def usage(pid):
    proc = Path("/proc", str(pid))
    ticks = (proc / "stat").read_text().rsplit(")", 1)[1].split()
    pss = next(int(row.split()[1]) for row in (proc / "smaps_rollup").read_text().splitlines()
               if row.startswith("Pss:"))
    runtime = int((proc / "schedstat").read_text().split()[0])
    waits = next(int(row.split()[1]) for row in (proc / "status").read_text().splitlines()
                 if row.startswith("voluntary_ctxt_switches:"))
    return int(ticks[11]) + int(ticks[12]), pss, runtime, waits


def measure(binary, env, home):
    options = home / "config/picklede/desktop.json"
    profile = {"workspace_only": True, "style": "studio", "clock_format": "long",
               "monitors": ["tibo", "codex", "network", "disk", "gpu", "cpu", "temperature",
                            "memory", "ping", "volume", "weather"]}
    options.write_text(json.dumps({"panel": profile}))
    with launch([binary], env) as process:
        for clock in ("long", "short"):
            profile["clock_format"] = clock
            temp = options.with_suffix(".tmp")
            temp.write_text(json.dumps({"panel": profile}))
            temp.replace(options)
            time.sleep(1)
            start = time.monotonic()
            t0, first, ns0, waits0 = usage(process.pid)
            time.sleep(10)
            t1, last, ns1, waits1 = usage(process.pid)
            elapsed = time.monotonic() - start
            if process.poll() is not None:
                raise RuntimeError("The panel exited during the sample")
            print(json.dumps({"clock": clock, "sample_seconds": round(elapsed, 2),
                              "cpu_ticks": t1-t0, "clock_ticks_per_second": os.sysconf("SC_CLK_TCK"),
                              "main_cpu_ms": round((ns1-ns0)/1_000_000, 3), "voluntary_switches": waits1-waits0,
                              "pss_start_kib": first, "pss_end_kib": last}), flush=True)


def bus_shutdown(panel, notices, env, home):
    # Use a second private bus so its shutdown cannot affect the test runner.
    socket = home / "teardown.sock"
    address = f"unix:path={socket}"
    args = ["dbus-daemon", "--nofork", f"--address={address}",
            f"--config-file={ROOT / 'tests/session-bus.conf'}"]
    settings = home / "config/picklede/desktop.json"
    profile = dict.fromkeys(("cpu", "memory", "network", "bluetooth", "pulseaudio"), False)
    settings.write_text(json.dumps({"panel": dict(profile, tray=True, monitors=[])}))
    private = dict(env, DBUS_SESSION_BUS_ADDRESS=address, PICKLEDE_SESSION="1")
    private.pop("PICKLEDE_PREVIEW_DIR")
    with launch(args, env) as bus:
        wait_for_socket(bus, socket)
        with launch([panel], private) as bar, launch([notices], private) as service:
            names = ["org.kde.StatusNotifierWatcher", "org.freedesktop.Notifications"]
            deadline = time.monotonic() + 5
            while time.monotonic() < deadline:
                result = sp.check_output(["gdbus", "call", "--session", "--dest", "org.freedesktop.DBus",
                                          "--object-path", "/org/freedesktop/DBus", "--method",
                                          "org.freedesktop.DBus.ListNames"], env=private, timeout=3, text=True)
                if all(name in result for name in names):
                    break
                time.sleep(0.04)
            else:
                raise RuntimeError("Missing private tray or notification service")
            bus.terminate()
            bus.wait(timeout=3)
            if service.wait(timeout=3) != 0:
                raise RuntimeError("The notification service failed on private bus loss")
            time.sleep(0.2)
            if bar.poll() is not None:
                raise RuntimeError("The desktop panel exited on private bus loss")
            bar.terminate()
            if bar.wait(timeout=3) != 0:
                raise RuntimeError("The panel did not shut down cleanly")
    settings.unlink()
    print("Private bus shutdown preserved the panel and stopped notifications cleanly.", flush=True)


def isolated(compositor, panel, notices, panel_app, notices_app, release=None):
    env = dict(os.environ)
    home = Path.home()
    if not (home.parent == Path("/tmp") and home.name.startswith("picklede-panel-test.")
            and all(env.get(k) == str(home) for k in ("XDG_RUNTIME_DIR", "PICKLEDE_PREVIEW_DIR", "TMPDIR"))
            and env.get("DBUS_SESSION_BUS_ADDRESS", "").startswith("unix:path=/tmp/")
            and not env.get("WAYLAND_DISPLAY") and not env.get("DISPLAY")):
        raise RuntimeError("A private display and session bus are required")
    profile = home / "isolated.toml"
    profile.write_text('default_layout="tabbed"\nfocus_on_map=true\n')
    with launch([compositor, "--serve", "--config", profile], env) as server:
        wait_for_socket(server, home / "picklede-0.ctl")
        env["WAYLAND_DISPLAY"] = "picklede-0"
        test(panel, "display::tests::headless", env)
        test(notices, "display::tests::headless", env)
        test(panel, "tray::private_bus::status_and_menu", env)
        bus_shutdown(panel_app, notices_app, env, home)
        virtual_audio(panel, env, home)
        # The only programs visible here are disposable, deterministic test fixtures.
        isolated_feeds = dict(env, PATH=str(home / ".local/bin"), PICKLEDE_SESSION="1")
        test(panel, "feed::providers::private_feeds", isolated_feeds)
        isolated_feeds.pop("PICKLEDE_PREVIEW_DIR")
        test(panel, "feed::providers::private_feeds", isolated_feeds)
        if release:
            test(panel, "paint::tests::profile", env)
            measure(panel_app, env, home)


def main():
    if sys.argv[1:2] == ["--private"]:
        isolated(*sys.argv[2:])
        return
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("compositor", type=Path)
    parser.add_argument("--measure", action="store_true")
    args = parser.parse_args()
    compositor = args.compositor.resolve(strict=True)
    if not compositor.is_file() or not os.access(compositor, os.X_OK):
        parser.error("Expected an executable PickleDE compositor")
    with tempfile.TemporaryDirectory(dir="/tmp", prefix="picklede-panel-test.") as tmp:
        home = Path(tmp)
        target = Path(os.environ.get("CARGO_TARGET_DIR", home / "target")).resolve()
        artifacts = [build(c, test, args.measure, target)
                     for test in (True, False) for c in ("panel", "notifications")]
        if args.measure:
            artifacts.append("--measure")
        for path in ("config/picklede", "data", "cache"):
            (home / path).mkdir(parents=True)
        env = dict(PATH="/usr/bin:/bin", HOME=tmp, TMPDIR=tmp, XDG_RUNTIME_DIR=tmp,
                   XDG_CONFIG_HOME=str(home / "config"), XDG_DATA_HOME=str(home / "data"),
                   XDG_CACHE_HOME=str(home / "cache"), GSETTINGS_BACKEND="memory",
                   DBUS_SYSTEM_BUS_ADDRESS=f"unix:path={tmp}/absent", PULSE_SERVER=f"unix:{tmp}/absent",
                   PICKLEDE_PREVIEW_DIR=tmp, PICKLEDE_SESSION="0", PICKLEDE_OUTPUT_SIZE="1920x1080",
                   GDK_BACKEND="wayland", GTK_A11Y="none", GIO_USE_VFS="local",
                   LIBGL_ALWAYS_SOFTWARE="1", LANG="C.UTF-8")
        cmd = ["dbus-run-session", f"--config-file={ROOT / 'tests/session-bus.conf'}", "--",
               sys.executable, "-I", "-B", str(Path(__file__).resolve()), "--private", compositor,
               *artifacts]
        sp.run(cmd, env=env, check=True, timeout=155)


if __name__ == "__main__":
    main()
