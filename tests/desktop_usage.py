"""Measure isolated native Rust components on a disposable 1080p PickleDE display."""
from contextlib import contextmanager, ExitStack
import json
import os
from pathlib import Path
import resource
import runpy
import shutil
import signal
import struct
import subprocess as sp
import sys
import time
from threading import Event, Thread

from desktop_metrics import CORE, settled, totals

import gi
gi.require_version("GdkPixbuf", "2.0")
from gi.repository import GdkPixbuf

home = Path.home()
if (home.parent != Path("/tmp") or not home.name.startswith("picklede-headless.")
        or home.resolve() != home or home.stat().st_uid != os.getuid() or home.stat().st_mode & 0o077
        or os.getenv("GSETTINGS_BACKEND") != "memory"
        or any(os.getenv(k) for k in ("WAYLAND_DISPLAY", "WAYLAND_SOCKET", "DISPLAY"))
        or os.getenv("DBUS_SYSTEM_BUS_ADDRESS") != f"unix:path={home}/no-system-bus"
        or not os.getenv("DBUS_SESSION_BUS_ADDRESS", "").startswith("unix:path=/tmp/")
        or not all(os.getenv(k) == str(home) for k in ("DESTDIR", "XDG_RUNTIME_DIR", "TMPDIR"))
        or os.getenv("XDG_CONFIG_HOME") != str(home / "config")):
    raise RuntimeError("Run through scripts/headless desktop in a private session")

mode, = sys.argv[1:]
functional = mode == "desktop-launcher-functional"
final = mode == "desktop-launcher-final"
if functional or final:
    mode = "desktop-launcher"
if mode not in {"desktop", "desktop-nested", "desktop-capture", "desktop-x11",
                "desktop-settings", "desktop-launcher"}:
    raise RuntimeError("Unknown desktop measurement")
compatibility = mode == "desktop-x11"
nested = compatibility or mode == "desktop-nested"
root = home / "opt/PickleDE"
share = root / "share/picklede"
bin_dir = root / "bin"
config = home / "config/picklede"
config.mkdir(parents=True)
sp.run(["sh", "scripts/install-session"], check=True, timeout=12)
# Permit a separately selected compositor while retaining the matching release tools.
binary = Path(os.environ["PICKLEDE_BIN"])
if not binary.samefile(Path(os.environ["PICKLEDE_RELEASE_DIR"]) / "picklede"):
    shutil.copy2(binary, bin_dir / "picklede")

profile = config / "config.toml"
settings = {"theme": "Cinder", "wallpaper": "nightfall", "panel": {"workspace_buttons": True}}
(config / "desktop.json").write_text(json.dumps(settings))
profile.write_text(f"""default_layout="tabbed"
tab_height=20
focus_on_map=true
xwayland={str(compatibility).lower()}
[[rules]]
app_id="org.picklede.Preferences"
floating=true
floating_size=[980,680]
[[rules]]
app_id="org.picklede.Launcher"
floating=true
floating_size=[660,470]
[plugins]
bar="picklede-panel"
notifications="picklede-notifications"
settings="picklede-settings"
""")
env = dict(os.environ, PATH=f"{bin_dir}:/usr/bin:/bin", XDG_CURRENT_DESKTOP="PickleDE",
           XDG_SESSION_TYPE="wayland", XDG_DATA_DIRS=f"{share}:/usr/share",
           PICKLEDE_OUTPUT_SIZE="1920x1080", PICKLEDE_SESSION="0", PICKLEDE_PREVIEW_DIR=str(home),
           GDK_BACKEND="wayland", GDK_DEBUG="no-portals", GTK_A11Y="none", NO_AT_BRIDGE="1",
           GIO_USE_VFS="local", GIO_USE_VOLUME_MONITOR="unix",
           PULSE_SERVER=f"unix:{home}/no-sound", LIBGL_ALWAYS_SOFTWARE="1", LP_NUM_THREADS="2")
if compatibility:
    shim = home / "bin/Xwayland"
    if not shim.is_file():
        raise RuntimeError("The X11 measurement needs the private software XWayland wrapper")
    env["PATH"] = str(shim.parent) + ":" + env["PATH"]


def ctl(*args, target=env):
    return sp.check_output(["picklede", "--ctl", *args], env=target, timeout=5)


def state():
    return json.loads(ctl("query"))


def pixels(x, y, width=1, height=1, *, target=env):
    loader = GdkPixbuf.PixbufLoader.new_with_type("png")
    loader.write(ctl("screenshot", *map(str, (x, y, width, height)), target=target))
    loader.close()
    image = loader.get_pixbuf()
    if (image.get_width(), image.get_height()) != (width, height):
        raise RuntimeError("Unexpected frame dimensions")
    return image.add_alpha(False, 0, 0, 0).get_pixels()


def pixel(x, y):
    return pixels(x, y)[:3]


benchmark_cpu = runpy.run_path(str(Path(__file__).parent / "hard_rules/single_cpu.py"))["lock_cpu"]()


def sample(pid, seen, *, memory_only=False):
    if pid in seen:
        return
    proc = Path("/proc", str(pid))
    try:
        memory = (proc / "smaps_rollup").read_text()
        pss = int(next(l.split()[1] for l in memory.splitlines() if l.startswith("Pss:")))
        if memory_only:
            seen[pid] = dict(pss_kib=pss)
        else:
            name = (proc / "exe").readlink().name
            shmem = next((int(l.split()[1]) for l in memory.splitlines() if l.startswith("Pss_Shmem:")), None)
            anon = next((int(l.split()[1]) for l in memory.splitlines() if l.startswith("Pss_Anon:")), None)
            stat = (proc / "stat").read_text().rsplit(")", 1)[1].split()
            seen[pid] = dict(name=name, pss_kib=pss, shmem_kib=shmem, anon_kib=anon,
                             ticks=int(stat[11]) + int(stat[12]), start_ticks=int(stat[19]),
                             threads=int(stat[17]), fds=len(list((proc / "fd").iterdir())))
        for task in (proc / "task").iterdir():
            if not memory_only and os.sched_getaffinity(int(task.name)) != benchmark_cpu:
                thread = (task / "comm").read_text().strip()
                raise RuntimeError(f"SP12: {thread} has CPUs {os.sched_getaffinity(int(task.name))}, expected {benchmark_cpu}")
            for child in (task / "children").read_text().split():
                sample(int(child), seen, memory_only=memory_only)
    except (FileNotFoundError, ProcessLookupError):
        return


def report(stage, server, start=None):
    processes = {}
    sample(server.pid, processes)
    record = dict(stage=stage, **totals(processes), processes=list(processes.values()))
    if start is not None:
        record.update(start)
    print(json.dumps(record), flush=True)
    return processes


running = []


def wait(test, description):
    deadline = time.monotonic() + 10
    while time.monotonic() < deadline:
        for proc in running:
            if proc.poll() is not None:
                raise RuntimeError(f"Private compositor exited with status {proc.returncode}")
        if test():
            return
        time.sleep(0.03)
    raise RuntimeError("Timed out waiting for " + description)


@contextmanager
def compositor(environment, *options):
    driver = ["/usr/bin/setpriv", "--pdeathsig", "TERM", "--"]
    proc = sp.Popen([*driver, bin_dir / "picklede", "--serve", *options], env=environment,
                    stdin=sp.DEVNULL, stdout=sp.DEVNULL)
    running.append(proc)
    try:
        yield proc
    finally:
        running.remove(proc)
        proc.terminate()
        try:
            proc.wait(timeout=3)
        except sp.TimeoutExpired:
            proc.kill()
            proc.wait(timeout=2)
            raise


def interrupted(*_):
    raise SystemExit(143)


signal.signal(signal.SIGTERM, interrupted)
with ExitStack() as instances:
    args = []
    if nested:
        parent = home / "parent"
        parent.mkdir(mode=0o700)
        host_env = dict(env, XDG_RUNTIME_DIR=str(parent), XDG_CONFIG_HOME=str(parent / "config"),
                        PICKLEDE_PREVIEW_DIR=str(parent))
        host = instances.enter_context(compositor(host_env))
        wait(lambda: (parent / "picklede-0.ctl").is_socket(), "private headless PickleDE")
        host_env["WAYLAND_DISPLAY"] = "picklede-0"
        env["WAYLAND_DISPLAY"] = str(parent / "picklede-0")
        env["PICKLEDE_PREVIEW_FULLSCREEN"] = "1"
        args.append("--nested")
    started = time.monotonic()
    server = instances.enter_context(compositor(env, *args, "--config", profile))
    env["WAYLAND_DISPLAY"] = "picklede-0"
    wait(lambda: (home / "picklede-0.ctl").is_socket(), "compositor")
    ready = time.monotonic()

    def painted_desktop():
        # Bright labels on the dark first workspace and a decoded wallpaper behind the bar.
        rgb = pixel(100, 130)
        return (8 < rgb[0] < 100 and rgb != bytes.fromhex("1c1a19")
                and max(pixels(0, 0, 192, 36)[0::4]) > 175)

    wait(painted_desktop, "native panel and wallpaper")
    painted = time.monotonic()
    if compatibility:
        wait(lambda: state().get("x11_display"), "private software XWayland")
    desktop = state()
    expected = "nested" if nested else "headless"
    output, = desktop["outputs"]
    if (desktop["backend"] != expected or (output["width"], output["height"]) != (1920, 1080)
            or set(desktop["plugins"]) != {"bar", "settings", "notifications"}
            or desktop.get("wallpaper") != "nightfall"):
        raise RuntimeError("Unexpected measurement profile")
    time.sleep(1.0)
    before = report("desktop", server, dict(socket_ms=round(1000 * (ready - started)),
                                             visible_ms=round(1000 * (painted - started)),
                                             backend=desktop["backend"], renderer=desktop["renderer"],
                                             x11=compatibility, mode=mode, wallpaper=desktop["wallpaper"],
                                             output=[output["width"], output["height"]],
                                             graphics_driver=desktop.get("graphics_driver")))
    names = [entry["name"] for entry in before.values()]
    if any(names.count(name) != 1 for name in CORE):
        raise RuntimeError(f"Missing or duplicate native helper: {names}")
    if sorted(name for name in names if name not in CORE) != (["Xwayland"] if compatibility else []):
        raise RuntimeError(f"Unexpected resident processes: {names}")
    start = time.monotonic()
    if not functional:
        time.sleep(3.0)
    after = report("idle", server)
    if not settled(before, after):
        raise RuntimeError("Processes changed during the idle sample")
    ticks = sum(after[pid]["ticks"] - p["ticks"] for pid, p in before.items())
    if not functional:
        print(json.dumps(dict(stage="idle_cpu", ticks=ticks, hz=os.sysconf("SC_CLK_TCK"),
                          seconds=round(time.monotonic() - start, 3))), flush=True)
    if nested:
        report("idle_parent", host)

    def check_closed(tool, run):
        def returned_to_idle():
            if state()["windows"]:
                return False
            remaining = {}
            sample(server.pid, remaining)
            return settled(after, remaining)

        wait(returned_to_idle, f"{tool} window and helper exit")
        closed = report("tool_closed", server, dict(tool=tool, run=run))
        if not settled(after, closed):
            raise RuntimeError(f"Resident processes changed after closing {tool}")

    if mode == "desktop-launcher":
        def launcher_ready():
            windows = state()["windows"]
            return (len(windows) == 1 and windows[0]["app_id"] == "org.picklede.Launcher"
                    and windows[0]["rect"] and windows[0]["floating"])

        # Sample the complete process tree, including short-lived helpers between checkpoints.
        stop = Event()
        peaks = []
        finished = Event()

        def observe():
            while not stop.is_set():
                processes = {}
                sample(server.pid, processes, memory_only=True)
                if server.pid not in processes:
                    return
                peaks.append(sum(p["pss_kib"] for p in processes.values()))
                stop.wait(.01)
            finished.set()

        observer = Thread(target=observe, daemon=True)
        if not functional:
            observer.start()
        methods = ("tools", "direct", "direct", "tools", "tools", "direct")
        if final:
            methods = ("tools",) + ("direct", "tools") * 10
        for n, method in enumerate(methods):
            start = time.monotonic()
            if method == "direct":
                ctl("launcher")
            else:
                ctl("exec", "picklede-tools", "launch")
            wait(launcher_ready, "native app picker")
            elapsed = round(1000 * (time.monotonic() - start), 1)
            processes = report("launcher", server, dict(run=n + 1, method=method, mapped_ms=elapsed))
            names = [entry["name"] for entry in processes.values()]
            if names.count("picklede-launcher") != 1 or "picklede-tools" in names:
                raise RuntimeError("Unexpected launcher helper count")
            ctl("close")
            check_closed("launcher", n + 1)
        if functional:
            sys.exit(0)
        stop.set()
        observer.join(timeout=2)
        if not finished.is_set() or observer.is_alive() or len(peaks) < 6:
            raise RuntimeError("Missing peak samples")
        report("closed", server, dict(peak_pss_kib=max(peaks), samples=len(peaks)))
        sys.exit(0)

    for n in range(2):
        start = time.monotonic()
        reuse = n == 0 and mode == "desktop-settings"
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
            if not state()["windows"][0]["maximized"]:
                raise RuntimeError("A second Settings window changed the first window's maximize state")
            # Resizing must not leave a fresh shared-memory pool mapped after every change.
            # Count GDK pools separately from Mesa's allocator and shader caches.
            proc = Path("/proc", str(server.pid))
            baseline = None
            for change in range(1, 17):
                style = "all" if change % 2 else "none"
                effects = dict(border_style=style, border=2)
                (config / "desktop.json").write_text(json.dumps(dict(settings, effects=effects)))
                ctl("reload")
                expected = 1916 if style == "all" else 1920
                wait(lambda: state()["windows"][0]["rect"][2] == expected, "border resize")
                time.sleep(0.2)
                if change in (4, 16):
                    pools = (proc / "maps").read_text().count("/memfd:gdk-wayland")
                    counts = dict(gdk_pools=pools, compositor_fds=len(list((proc / "fd").iterdir())))
                    report("border_resize", server, dict(changes=change, **counts))
                    if baseline is None:
                        baseline = counts
                    else:
                        for key, value in counts.items():
                            if value > baseline[key] + 3:
                                raise RuntimeError(f"Resizes increased {key} from {baseline[key]} to {value}")
            (config / "desktop.json").write_text(json.dumps(settings))
            ctl("reload")
        ctl("close")
        check_closed("settings", n + 1)
    time.sleep(0.5)
    report("closed", server)
    if mode == "desktop-capture":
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
        # Include the panel's follow-up updates. Give the virtual display time to recycle its buffers.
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
            (config / "desktop.json").write_text(json.dumps(dict(settings, wallpaper=name)))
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
    if nested:
        # Reuse both buffer slots and compare the panel with the actual parent presentation.
        def panel_pixels(target):
            return pixels(0, 0, 480, 48, target=target)

        def matches_parent():
            image = panel_pixels(env)
            return image != previous and image == panel_pixels(host_env)

        for number in ("2", "3", "1"):
            previous = panel_pixels(env)
            ctl("workspace", number)
            wait(matches_parent, f"matching native panel on workspace {number}")
        print(json.dumps(dict(stage="presented", matched=3)), flush=True)
