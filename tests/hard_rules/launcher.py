"""Drive real Super+P, search and Escape via the parent seat. Fail on missing samples."""
import json
import os
from pathlib import Path
import socket
import runpy
import subprocess as sp
import sys
import time

ROOT = Path.home()
TRACE = ROOT / "trace"
ROUNDS = 100
WARMUP = 5
metrics = runpy.run_path(str(Path(__file__).with_name("performance.py")))


def wait(check):
    end = time.monotonic() + 10
    while time.monotonic() < end:
        if value := check():
            return value
        time.sleep(.001)
    raise RuntimeError(f"Timed out waiting for {check}: {TRACE.read_text()[-1500:]}")


def windows():
    with socket.socket(socket.AF_UNIX) as client:
        client.settimeout(2)
        client.connect(str(ROOT / "picklede-0.ctl"))
        client.sendall(b"query\n")
        return json.loads(client.makefile().readline())["windows"]


def now():
    return time.monotonic_ns() // 1000


def single_cpu(pid):
    expected = os.sched_getaffinity(0)
    if len(expected) != 1:
        raise AssertionError(f"SP12: expected one CPU, got {expected}")
    for task in Path(f"/proc/{pid}/task").iterdir():
        try:
            if os.sched_getaffinity(int(task.name)) != expected:
                raise AssertionError(f"SP12: {task} left CPU {expected}")
        except ProcessLookupError:
            continue


def sample(send):
    offset = TRACE.stat().st_size
    stamps = {"key": now()}
    send("key 125 1\nkey 25 1\nkey 25 0\nkey 125 0\n")
    window, = wait(windows)
    stamps["mapped"] = now()
    if window["app_id"] != "org.picklede.Launcher" or not window["rect"]:
        raise ValueError(window)
    # Never send the next input before the preceding focused frame exists.
    # Keep the actual probe timestamps, including frames slower than the input cadence.
    def frame(event):
        with TRACE.open("rb") as log:
            log.seek(offset)
            return any(line.startswith(b"probe ") and line.split()[2:3] == [event] for line in log)

    time.sleep(.1)
    wait(lambda: frame(b"paint"))
    pid, = [int(line.split()[3]) for line in TRACE.read_bytes()[offset:].splitlines()
            if line.startswith(b"probe ") and line.split()[2] == b"paint"]
    single_cpu(pid)
    stamps["search"] = now()
    send("key 44 1\nkey 44 0\n")
    time.sleep(.1)
    wait(lambda: frame(b"updated"))
    stamps["escape"] = now()
    send("key 1 1\nkey 1 0\n")
    wait(lambda: not windows())
    stamps["closed"] = now()
    pids = set()
    for line in TRACE.read_bytes()[offset:].decode().splitlines():
        if line.startswith("exec "):
            if "exec" in stamps:
                raise ValueError("SP11: duplicate exec")
            stamps["exec"] = int(line.split()[1])
        if line.startswith("probe "):
            _, stamp, event, pid = line.split()
            if event in stamps:
                raise ValueError(f"Duplicate event {event}\n{TRACE.read_text()[-1200:]}")
            stamps[event] = int(stamp)
            pids.add(int(pid))
    pid, = pids
    wait(lambda: not Path(f"/proc/{pid}").exists())
    unexpected = {"offscreen", "early_icon", "catalog", "loaded"}.intersection(stamps)
    if unexpected:
        raise AssertionError(f"SP02/SP04: unexpected work in the launcher: {unexpected}")
    order = "key exec loader run style results present shown paint search filter updated escape closed"
    times = [stamps[k] for k in order.split()]
    if times != sorted(times) or not stamps["shown"] <= stamps["mapped"] < stamps["search"]:
        raise ValueError(stamps)

    def ms(a, b):
        return (stamps[b] - stamps[a]) / 1000

    # Include process launch, IPC, settings, app enumeration, sorting and result preparation.
    # Exclude GTK startup and everything after handing the complete rows to the list model.
    return dict(non_gtk=ms("key", "run") + ms("style", "results"),
                startup=ms("key", "loader"), input_fork=ms("key", "exec"),
                binary_load=ms("exec", "loader"), ipc_setup=ms("loader", "run"),
                gtk_start=ms("run", "style"),
                prepare=ms("style", "results"), paint=ms("key", "paint"),
                mapped=ms("key", "mapped"), filter=ms("search", "filter"),
                updated=ms("search", "updated"), escape=ms("escape", "closed"))


def catalog():
    try:
        with socket.socket(socket.AF_UNIX) as client:
            client.settimeout(1)
            client.connect(str(ROOT / "picklede-0.apps"))
            data = client.makefile("rb").read(2 * 1024 * 1024 + 1)
            if len(data) > 2 * 1024 * 1024:
                raise AssertionError("SP09: desktop catalog exceeds 2 MiB")
            return [row[0] for row in json.loads(data)[1]]
    except (FileNotFoundError, ConnectionRefusedError, json.JSONDecodeError):
        return []


def changes(apps, size):
    # Drive successive real GIO notifications. No restart or polling in the service.
    path = apps / "recent.desktop"
    path.write_text("[Desktop Entry]\nType=Application\nName=Recently Added\nExec=/usr/bin/true\n")
    wait(lambda: "recent.desktop" in catalog())
    path.unlink()
    wait(lambda: len(catalog()) == size and "recent.desktop" not in catalog())


def launch_without_icon(send, size):
    shortcut = "key 125 1\nkey 25 1\nkey 25 0\nkey 125 0\n"
    marker = ROOT / "launched"
    for z in (True, False):
        offset = TRACE.stat().st_size
        send(shortcut)
        window, = wait(windows)
        if z:
            wait(lambda: b" icon " in TRACE.read_bytes()[offset:])
            send("key 44 1\nkey 44 0\n")
            wait(lambda: b" updated " in TRACE.read_bytes()[offset:])
        else:
            wait(lambda: b" recent " in TRACE.read_bytes()[offset:])
        send("key 28 1\nkey 28 0\n")
        wait(marker.exists)
        wait(lambda: not windows())
        marker.unlink()
        history = ROOT / ".local/state/picklede/launcher-mru.json"
        wait(history.exists)
        if json.loads(history.read_text()) != [f"app{size-1}.desktop"]:
            raise AssertionError("SP06: expected a single successful desktop ID")
        time.sleep(.1)

    # Search for Example and select the first row beyond the initial page.
    # A new picker or a lost query/selection would launch a different executable.
    offset = TRACE.stat().st_size
    send(shortcut)
    window, = wait(windows)
    wait(lambda: b" recent " in TRACE.read_bytes()[offset:])
    send("key 45 1\nkey 45 0\nkey 109 1\nkey 109 0\n")
    wait(lambda: b" filter " in TRACE.read_bytes()[offset:])
    offset = TRACE.stat().st_size
    send(shortcut * 3)

    # A direct command bypasses the compositor shortcut guard and tests the
    # per-display lock. Any new GTK picker would stay open or steal focus.
    for action in ("launch", "clipboard"):
        sp.run(["picklede-launcher", action], timeout=3, check=True,
               env=dict(os.environ, WAYLAND_DISPLAY="picklede-0", PICKLEDE_SESSION="1"))
    if b" loader " in TRACE.read_bytes()[offset:]:
        raise AssertionError("SP11: repeated shortcut started a second process")
    if windows() != [window]:
        raise AssertionError("SP11: duplicate launch replaced the original window")
    send("key 28 1\nkey 28 0\n")
    wait((ROOT / "selected").exists)
    if b" loader " in TRACE.read_bytes()[offset:]:
        raise AssertionError("SP11: repeated shortcut started a second process")
    wait(lambda: not windows())


def run(size, *, functional=False):
    host = ROOT / "parent"
    host.mkdir(mode=0o700)
    share = ROOT / "share"
    share.mkdir()
    for name in ("icons", "glib-2.0", "mime", "themes"):
        (share / name).symlink_to(Path("/usr/share") / name)
    apps = share / "applications"
    apps.mkdir()
    for i in range(size):
        label = "Zebra" if i == size - 1 else f"Example {i:04}"
        command = f"/usr/bin/touch {ROOT}/launched" if i == size - 1 else "/usr/bin/true"
        if i == 7:
            command = f"/usr/bin/touch {ROOT}/selected"
        icon = "/nonexistent/missing.png" if i == size - 1 else "system-run"
        (apps / f"app{i}.desktop").write_text(
            f"[Desktop Entry]\nType=Application\nName={label}\nExec={command}\n"
            f"Comment=Application {i}\nKeywords=sample;desktop;\nIcon={icon}\n")
    config = ROOT / "config/picklede/config.toml"
    config.parent.mkdir(parents=True)
    profile = Path("session/config.toml").read_text().split("[plugins]")[0]
    config.write_text(profile.replace("xwayland = true", "xwayland = false") + '[plugins]\nsettings="picklede-settings"\n')
    env = dict(os.environ, HOME=str(host), XDG_RUNTIME_DIR=str(host), TMPDIR=str(host),
               XDG_CONFIG_HOME=str(host / "config"), PICKLEDE_TEST_SEAT=str(host))
    seat = sp.Popen([sys.argv[1], "--ignored", "--exact", "seat_driver::private_seat", "--nocapture"],
                    env=env, stdin=sp.PIPE)
    server = None

    def send(keys):
        seat.stdin.write(keys.encode())
        seat.stdin.flush()

    try:
        TRACE.touch()
        wait(lambda: (host / "picklede-0").is_socket())
        (ROOT / "wayland-0").symlink_to(host / "picklede-0")
        env = dict(os.environ, WAYLAND_DISPLAY="wayland-0", PICKLEDE_SESSION="1",
                   LD_PRELOAD=str(ROOT / "probe.so"))
        with TRACE.open("ab") as log:
            server = sp.Popen(["picklede", "--serve", "--nested", "--config", config],
                              env=env, stdin=sp.DEVNULL, stderr=log)
        wait(lambda: (ROOT / "picklede-0.ctl").is_socket())
        wait(lambda: len(catalog()) == size)
        single_cpu(seat.pid)
        single_cpu(server.pid)
        changes(apps, size)
        time.sleep(.5)
        send("move 600 300\nbutton 272 1\nbutton 272 0\n")
        time.sleep(.15)
        rows = []
        for _ in range(1 if functional else ROUNDS + WARMUP):
            rows.append(sample(send))
            time.sleep(.1)
        launch_without_icon(send, size)
        if size == 100:
            runpy.run_path("tests/hard_rules/selection.py")["exercise"](ROOT, TRACE, send, wait, windows)
        return rows
    finally:
        if server:
            server.terminate()
            server.wait(timeout=5)
        seat.stdin.close()
        if seat.wait(timeout=5):
            raise RuntimeError("Private seat failed")


def check(rows):
    if len(rows) != ROUNDS + WARMUP:
        raise ValueError("Incomplete workload")
    summary = {name: metrics["distribution"](row[name] for row in rows[WARMUP:])
               for name in rows[0]}
    failures = []
    for key, limit in (("non_gtk", 50), ("filter", 16), ("escape", 16)):
        if summary[key]["p95"] > limit:
            critical = key
            if key == "non_gtk":
                parts = ("input_fork", "binary_load", "ipc_setup", "prepare")
                if all(part in summary for part in parts):
                    slow = [row for row in rows[WARMUP:] if row[key] > limit]
                    critical = max(parts, key=lambda part: sum(row[part] for row in slow))
            failures.append(metrics["failure"](key, summary[key], limit, critical))
    if failures:
        raise AssertionError("\n".join(failures))
    return summary


if __name__ == "__main__":
    runpy.run_path(str(Path(__file__).with_name("single_cpu.py")))["lock_cpu"]()
    if sys.argv[3:] == ["--functional"]:
        run(int(sys.argv[2]), functional=True)
        print("Functional checks only. No launcher timing verdict.")
    elif len(sys.argv) == 3:
        rows = run(int(sys.argv[2]))
        try:
            print(json.dumps(dict(apps=int(sys.argv[2]), metrics=check(rows))))
        except AssertionError as error:
            for line in str(error).splitlines():
                print(f"{line} apps={sys.argv[2]}", file=sys.stderr)
            sys.exit(76)
    else:
        raise ValueError("Unexpected launcher arguments")
