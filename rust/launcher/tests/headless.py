"""Exercise the launcher using a disposable Wayland seat and a private logind double.

Run bash scripts/low-priority /usr/bin/python3 -B rust/launcher/tests/headless.py /path/to/picklede
Pass --release to test the optimized launcher.
"""

import argparse
import os
from pathlib import Path
import runpy
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[3]
helpers = runpy.run_path(str(ROOT / "rust/panel/tests/headless.py"))
build, launch, wait_for_socket, test = (helpers[k] for k in ("build", "launch", "wait_for_socket", "test"))


def check_preview(launcher, env, home):
    runtime = home / "runtime"
    runtime.mkdir(mode=0o700)
    pipe = runtime / "close-preview"
    os.mkfifo(pipe, mode=0o600)
    reader = os.open(pipe, os.O_NONBLOCK | os.O_RDONLY)
    try:
        subprocess.run([launcher, "--close-preview"], env=dict(env, XDG_RUNTIME_DIR=str(runtime)),
                       check=True, timeout=5)
        assert os.read(reader, 2) == b"\n"
    finally:
        os.close(reader)
    for action in ("suspend", "restart", "shutdown"):
        result = subprocess.run([launcher, "power", action], env=env, capture_output=True, timeout=5)
        assert result.returncode == 1 and b"PickleDE login" in result.stderr, result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("compositor", type=Path)
    parser.add_argument("--release", action="store_true")
    args = parser.parse_args()
    compositor = args.compositor.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="picklede-power.", dir="/tmp") as tmp:
        home = Path(tmp)
        target = Path(os.environ.get("CARGO_TARGET_DIR", home / "target")).resolve()
        launcher = build("launcher", False, args.release, target)
        tests = build("launcher", True, args.release, target)
        for name in ("config", "cache", "data"):
            (home / name).mkdir()
        profile = home / "test.toml"
        profile.write_text('default_layout="tabbed"\nfocus_on_map=true\n')
        address = f"unix:path={tmp}/mock-bus"
        env = dict(PATH=f"{compositor.parent}:/usr/bin:/bin", HOME=tmp, TMPDIR=tmp,
                   XDG_RUNTIME_DIR=tmp, XDG_CONFIG_HOME=str(home / "config"),
                   XDG_DATA_HOME=str(home / "data"), XDG_CACHE_HOME=str(home / "cache"),
                   DBUS_SESSION_BUS_ADDRESS=address, DBUS_SYSTEM_BUS_ADDRESS=address,
                   PICKLEDE_PREVIEW_DIR=tmp, PICKLEDE_SESSION="0", GSETTINGS_BACKEND="memory",
                   LIBGL_ALWAYS_SOFTWARE="1", GSK_RENDERER="cairo", GTK_A11Y="none",
                   GIO_USE_VFS="local", GDK_BACKEND="wayland", LANG="C.UTF-8")
        bus_args = ["/usr/bin/dbus-daemon", "--nofork", f"--address={address}",
                    f"--config-file={ROOT / 'tests/session-bus.conf'}"]
        with launch(bus_args, env) as bus:
            wait_for_socket(bus, home / "mock-bus")
            with launch([compositor, "--serve", "--config", profile], env) as seat:
                wait_for_socket(seat, home / "picklede-0.ctl")
                env["WAYLAND_DISPLAY"] = "picklede-0"
                test(tests, "headless::isolated_picker", env)
                check_preview(launcher, env, home)
                # Keep the test display. Give the mock its own control socket.
                (home / "picklede-power").symlink_to("picklede-0")
                env.pop("PICKLEDE_PREVIEW_DIR")
                env.update(PICKLEDE_SESSION="1", WAYLAND_DISPLAY="picklede-power")
                test(tests, "headless::power_test::isolated_power", env)
                assert seat.poll() is None


if __name__ == "__main__":
    main()
