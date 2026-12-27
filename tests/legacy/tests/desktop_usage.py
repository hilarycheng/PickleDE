"""Measure the isolated 1080p desktop and Settings. Run through scripts/headless desktop."""
import atexit
import json
import os
from pathlib import Path
import resource
import shutil
import signal
import struct
import subprocess as sp
import sys
import time

import gi
gi.require_version("GdkPixbuf", "2.0")
from gi.repository import GdkPixbuf

home = Path.home()
if (os.getenv("GSETTINGS_BACKEND") != "memory" or os.getenv("WAYLAND_DISPLAY") or os.getenv("DISPLAY")
        or not all(os.getenv(k) == str(home) for k in ("DESTDIR", "XDG_RUNTIME_DIR", "TMPDIR"))
        or not home.name.startswith("picklede-headless.")):
    raise RuntimeError("Run through the isolated headless harness")

root = home / "opt/PickleDE"
share = root / "share/picklede"
bin_dir = root / "bin"
config = home / "config/picklede"
config.mkdir(parents=True)
sp.run(["sh", "scripts/install-session"], check=True, timeout=10)
shutil.copy(share / "style.css", config)
if sys.argv[1:] == ["desktop-launcher"]:
    shutil.copy(share / "fuzzel.ini", config)
panel = json.loads((share / "waybar.json").read_text())
panel["modules-right"] = ["tray", "custom/settings", "custom/power"]
panel["custom/start"]["tooltip"] = False
(config / "waybar.json").write_text(json.dumps(panel))
path = config / "config.toml"
path.write_text('default_layout="tabbed"\ntab_height=28\nfocus_on_map=true\n'
                '[[rules]]\napp_id="org.picklede.Preferences"\nfloating=true\nfloating_size=[980,680]\n'
                '[plugins]\nsettings="picklede-settings"\nwallpaper="picklede-preferences --wallpaper"\n'
                f'bar="waybar -c {config}/waybar.json -s {config}/style.css"\n')
env = dict(os.environ, PATH=f"{bin_dir}:/usr/bin:/bin", XDG_CURRENT_DESKTOP="PickleDE",
           XDG_SESSION_TYPE="wayland", XDG_DATA_DIRS=f"{share}:/usr/local/share:/usr/share",
           PICKLEDE_OUTPUT_SIZE="1920x1080", PICKLEDE_SESSION="0", PICKLEDE_PREVIEW_DIR=str(home),
           GDK_BACKEND="wayland", GDK_DEBUG="no-portals", GTK_A11Y="none", NO_AT_BRIDGE="1",
           GIO_USE_VFS="local", GIO_USE_VOLUME_MONITOR="unix", GSK_RENDERER="cairo", LIBGL_ALWAYS_SOFTWARE="1")


def ctl(*args):
    return sp.check_output(["picklede", "--ctl", *args], env=env, timeout=4)


def state():
    return json.loads(ctl("query"))


def pixel(x, y):
    loader = GdkPixbuf.PixbufLoader.new_with_type("png")
    loader.write(ctl("screenshot", str(x), str(y), "1", "1"))
    loader.close()
    return loader.get_pixbuf().get_pixels()[:3]


def sample(pid, seen):
    if pid in seen:
        return
    proc = Path("/proc", str(pid))
    try:
        cmd = (proc / "cmdline").read_bytes().rstrip(b"\0").split(b"\0")
        if not cmd[0]:
            return
        name = Path(os.fsdecode(cmd[0])).name
        if name.startswith("python") and len(cmd) > 1:
            name = Path(os.fsdecode(cmd[1])).name
        if name == "picklede" and len(cmd) > 2 and cmd[1] == b"--ctl":
            name += " " + os.fsdecode(cmd[2])
        memory = (proc / "smaps_rollup").read_text()
        pss = int(next(l.split()[1] for l in memory.splitlines() if l.startswith("Pss:")))
        shmem = next((int(l.split()[1]) for l in memory.splitlines() if l.startswith("Pss_Shmem:")), None)
        anon = next((int(l.split()[1]) for l in memory.splitlines() if l.startswith("Pss_Anon:")), None)
        stat = (proc / "stat").read_text().rsplit(")", 1)[1].split()
        seen[pid] = dict(name=name, pss_kib=pss, shmem_kib=shmem, anon_kib=anon,
                         ticks=int(stat[11]) + int(stat[12]))
        for task in (proc / "task").iterdir():
            for child in (task / "children").read_text().split():
                sample(int(child), seen)
    except (FileNotFoundError, ProcessLookupError):
        return


def report(stage, server, start=None):
    processes = {}
    sample(server.pid, processes)
    record = dict(stage=stage, pss_kib=sum(p["pss_kib"] for p in processes.values()),
                  processes=list(processes.values()))
    if start is not None:
        record.update(start)
    print(json.dumps(record), flush=True)
    return processes


def wait(test, description):
    deadline = time.monotonic() + 15
    while time.monotonic() < deadline:
        if test():
            return
        time.sleep(0.02)
    raise RuntimeError("Timed out waiting for " + description)


driver = ["/usr/bin/setpriv", "--pdeathsig", "TERM", "--"]
compatibility = sys.argv[1:] == ["desktop-x11"]
nested = compatibility or sys.argv[1:] == ["desktop-nested"]
if compatibility:
    shim = home / "bin/Xwayland"
    if not shim.is_file():
        raise RuntimeError("The XWayland benchmark requires Xwayland with the headless test wrapper")
    env["PATH"] = str(shim.parent) + ":" + env["PATH"]
    path.write_text("xwayland=true\n" + path.read_text())
args = []
if nested:
    host_config = home / "private.conf"
    host_config.write_text("xwayland disable\ndefault_border none\noutput HEADLESS-1 mode 1920x1080\n")
    host_env = dict(os.environ, WLR_BACKENDS="headless", WLR_HEADLESS_OUTPUTS="1", WLR_RENDERER="pixman",
                    WLR_LIBINPUT_NO_DEVICES="1", DBUS_SESSION_BUS_ADDRESS=f"unix:path={home}/absent")
    with (home / "host.log").open("wb") as log:
        host = sp.Popen([*driver, "/usr/bin/sway", "--config", host_config], env=host_env, stdin=sp.DEVNULL,
                        stdout=sp.DEVNULL, stderr=log)

    @atexit.register
    def close_private_parent():
        host.terminate()
        host.wait(timeout=4)

    def parent_socket():
        if host.poll() is not None:
            raise RuntimeError((home / "host.log").read_text()[-2000:])
        return next((s.name for s in home.glob("wayland-[0-7]") if s.is_socket()), None)

    wait(parent_socket, "private headless Sway")
    env["WAYLAND_DISPLAY"] = parent_socket()
    args.append("--nested")

started = time.monotonic()
server = sp.Popen([*driver, "picklede", "--serve", *args, "--config", path],
                  env=env, stdin=sp.DEVNULL, stdout=sp.DEVNULL)
try:
    env["WAYLAND_DISPLAY"] = "picklede-0"
    wait(lambda: (home / "picklede-0.ctl").is_socket(), "compositor")
    ready = time.monotonic()
    wait(lambda: pixel(352, 8) == bytes.fromhex("1c1a19") and any(pixel(100, 130)), "bar and wallpaper")
    painted = time.monotonic()
    if compatibility:
        wait(lambda: state().get("x11_display"), "private software XWayland")
    desktop = state()
    if not {"bar", "settings"} <= set(desktop["plugins"]) or desktop.get("wallpaper") != "nightfall":
        raise RuntimeError("Missing desktop plugin")
    time.sleep(1.0)
    before = report("desktop", server, dict(socket_ms=round(1000 * (ready - started)),
                                             visible_ms=round(1000 * (painted - started))))
    start = time.monotonic()
    time.sleep(3.0)
    after = report("idle", server)
    if before.keys() != after.keys():
        raise RuntimeError("Processes changed during the idle sample")
    ticks = sum(after[pid]["ticks"] - p["ticks"] for pid, p in before.items())
    print(json.dumps(dict(stage="idle_cpu", ticks=ticks, hz=os.sysconf("SC_CLK_TCK"),
                          seconds=round(time.monotonic() - start, 3))), flush=True)
    if nested:
        report("idle_parent", host)
    if sys.argv[1:] == ["desktop-launcher"]:
        def menu_visible():
            loader = GdkPixbuf.PixbufLoader.new_with_type("png")
            loader.write(ctl("screenshot", "480", "540", "960", "1"))
            loader.close()
            line = loader.get_pixbuf().get_pixels()
            return bytes.fromhex("1c1a19") * 8 in line and bytes.fromhex("e6b786") in line

        if menu_visible():
            raise RuntimeError("The desktop already matches the launcher")
        for n, method in enumerate(("script", "direct", "direct", "script", "script", "direct")):
            start = time.monotonic()
            if method == "direct":
                ctl("launcher")
            else:
                ctl("exec", "picklede-tools", "launch")
            wait(menu_visible, "Fuzzel background and border")
            elapsed = round(1000 * (time.monotonic() - start), 1)
            processes = report("launcher", server, dict(run=n + 1, method=method, visible_ms=elapsed))
            client, = (pid for pid, info in processes.items() if info["name"] == "fuzzel")
            if any(info["name"] == "picklede-tools" for info in processes.values()) != (method == "script"):
                raise RuntimeError("Unexpected application launcher helper count")
            # Pin the identity before checking that this is our private child.
            fd = os.pidfd_open(client)
            try:
                active = {}
                sample(server.pid, active)
                if active.get(client, {}).get("name") != "fuzzel":
                    raise RuntimeError("Lost private Fuzzel process")
                signal.pidfd_send_signal(fd, signal.SIGTERM)
            finally:
                os.close(fd)
            wait(lambda: not menu_visible(), "launcher dismissal")
            def launcher_exited():
                remaining = {}
                sample(server.pid, remaining)
                return not any(p["name"] in ("fuzzel", "picklede-tools") for p in remaining.values())
            wait(launcher_exited, "launcher exit")
        sys.exit(0)
    for n in range(2):
        start = time.monotonic()
        reuse = n == 0 and sys.argv[1:] == ["desktop-settings"]
        if reuse:
            # A rapid double click must not build two GTK application windows.
            ctl("preferences")
            ctl("preferences")
        else:
            ctl("exec", "picklede-preferences")
        wait(lambda: any(w["rect"] and w["title"] == "PickleDE Settings" for w in state()["windows"]), "Settings")
        shown = time.monotonic()
        time.sleep(0.4)
        report("settings", server, dict(run=n + 1, mapped_ms=round(1000 * (shown - start))))
        if reuse:
            first, = state()["windows"]
            elapsed, cpu, focus, focus_cpu = [], [], [], []
            def child_cpu():
                usage = resource.getrusage(resource.RUSAGE_CHILDREN)
                return usage.ru_utime + usage.ru_stime
            for _ in range(5):
                for command, times, costs in [(["picklede-preferences"], elapsed, cpu),
                                               (["picklede", "--ctl", "preferences"], focus, focus_cpu)]:
                    ctl("workspace", "2")
                    before = child_cpu()
                    start = time.monotonic()
                    sp.run(command, env=env, check=True, timeout=5, capture_output=True)
                    times.append(round(1000 * (time.monotonic() - start), 1))
                    costs.append(round(1000 * (child_cpu() - before), 1))
                    session = state()
                    if (session["active"] != 1 or [w["id"] for w in session["windows"]] != [first["id"]]
                            or session["workspaces"][0]["focus"] != first["id"]):
                        raise RuntimeError("Settings did not recover the original window")
            time.sleep(0.4)
            report("settings_reused", server, dict(elapsed_ms=sorted(elapsed)[2], reopen_ms=elapsed,
                                                    child_cpu_ms=cpu, focus_ms=focus, focus_cpu_ms=focus_cpu))
            ctl("exec", "picklede-preferences", "--new-window")
            wait(lambda: len(state()["windows"]) == 2, "explicit second Settings window")
            time.sleep(0.4)
            report("settings_two", server)
            ctl("close")
            wait(lambda: [w["id"] for w in state()["windows"]] == [first["id"]], "second Settings close")
        ctl("close")
        wait(lambda: not state()["windows"], "Settings close")
    time.sleep(0.5)
    report("closed", server)
    if sys.argv[1:] == ["desktop-capture"]:
        def high_water_kib():
            status = Path("/proc", str(server.pid), "status").read_text()
            return int(next(line.split()[1] for line in status.splitlines() if line.startswith("VmHWM:")))

        peak = high_water_kib()
        for n in range(3):
            start = time.monotonic()
            data = sp.check_output(["picklede", "--ctl", "screenshot"], env=env, timeout=10)
            elapsed = round((time.monotonic() - start) * 1000)
            if (not data.startswith(b"\x89PNG\r\n\x1a\n") or struct.unpack(">II", data[16:24]) != (1920, 1080)
                    or not data.endswith(b"\0\0\0\0IEND\xaeB\x60\x82")):
                raise RuntimeError("Expected a complete 1080p PNG")
            time.sleep(0.15)
            report("capture", server, dict(run=n + 1, elapsed_ms=elapsed, bytes=len(data),
                                           initial_hwm_kib=peak, hwm_kib=high_water_kib()))
        del data
    if nested:
        # Include Waybar's follow-up updates. Give the virtual display time to recycle its buffers.
        def cpu_ns():
            return int(Path("/proc", str(server.pid), "schedstat").read_text().split()[0])
        start_cpu = cpu_ns()
        elapsed = []
        for n in range(48):
            then = time.monotonic_ns()
            ctl("workspace", "1" if n % 2 else "2")
            elapsed.append((time.monotonic_ns() - then) // 1000)
            time.sleep(0.03)
            if n in (0, 47) and state()["active"] != (1 if n else 2):
                raise RuntimeError("Workspace switch did not take effect")
        time.sleep(0.3)
        cpu_us = (cpu_ns() - start_cpu) // 1000
        elapsed.sort()
        report("switches", server, dict(count=len(elapsed), cpu_us=cpu_us, median_us=elapsed[24], p95_us=elapsed[45]))
        report("private_host", host)
    for n in range(3):
        for name in ("daybreak", "nightfall", "solid"):
            (config / "desktop.json").write_text(json.dumps({"wallpaper": name}))
            ctl("reload")
            def visible():
                rgb = pixel(100, 130)
                if name == "solid":
                    return rgb == bytes.fromhex("1c1a19")
                if name == "nightfall":
                    return 8 < rgb[0] < 100 and rgb != bytes.fromhex("1c1a19")
                return rgb[0] > 190
            wait(visible, name)
            time.sleep(0.2)
            if n in (0, 2):
                report(name, server, dict(run=n + 1))
    if nested and shutil.which("grim"):
        # Check the actual pixels on the virtual parent after reusing both slots.
        def rgba(data):
            loader = GdkPixbuf.PixbufLoader.new_with_type("png")
            loader.write(data)
            loader.close()
            return loader.get_pixbuf().add_alpha(False, 0, 0, 0).get_pixels()

        def panel_pixels():
            return rgba(ctl("screenshot", "0", "0", "480", "48"))

        def matches_parent():
            image = panel_pixels()
            if image == previous:
                return False
            parent_frame = sp.check_output(
                ["grim", "-g", "0,0 480x48", "-"], timeout=5,
                env=dict(host_env, WAYLAND_DISPLAY=parent_socket()))
            return image == rgba(parent_frame)

        for number in ("2", "3", "1"):
            previous = panel_pixels()
            ctl("workspace", number)
            wait(matches_parent, f"matching Waybar pixels on private output {number}")
        print(json.dumps(dict(stage="presented", matched=3)), flush=True)
finally:
    server.terminate()
    server.wait(timeout=4)
