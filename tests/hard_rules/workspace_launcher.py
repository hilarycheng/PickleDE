"""AW05. Drive Super+P on a private seat. Only the game client is simulated."""
import json
import os
from pathlib import Path
import socket
import subprocess as sp
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[2]


def client(app):
    import gi
    gi.require_version("Gtk", "4.0")
    from gi.repository import GLib, Gtk
    GLib.set_prgname(app)
    win = Gtk.Window(title=app)
    win.present()
    loop = GLib.MainLoop()
    GLib.timeout_add_seconds(25, loop.quit)
    loop.run()


def run(seat, bins):
    with tempfile.TemporaryDirectory(prefix="picklede-aw05.", dir="/tmp") as tmp:
        home = Path(tmp)
        share = home / "share"
        apps = share / "applications"
        apps.mkdir(parents=True)
        for name in ("icons", "glib-2.0", "mime", "themes"):
            (share / name).symlink_to(Path("/usr/share") / name)
        here = Path(__file__).resolve()
        (apps / "brotato.desktop").write_text(
            "[Desktop Entry]\nType=Application\nName=Brotato\nIcon=applications-games\n"
            f'Exec=/usr/bin/python3 -I "{here}" client steam_app_1942280\n')
        cfg = home / "config/picklede"
        cfg.mkdir(parents=True)
        (cfg / "config.toml").write_text('focus_on_map=true\nxwayland=false\n[bindings]\n"Super+p"="launcher"\n')
        (cfg / "desktop.json").write_text(json.dumps({"app_workspaces": {
            "Steam": {"workspace": 2, "children": True}, "steam_app_1942280": 10}}))
        env = dict(PATH=f"{bins}:/usr/bin:/bin", HOME=tmp, TMPDIR=tmp, XDG_RUNTIME_DIR=tmp,
                   XDG_CONFIG_HOME=str(home/"config"), XDG_DATA_DIRS=str(share),
                   XDG_CACHE_HOME=str(home/"cache"), XDG_DATA_HOME=str(home/"data"),
                   DBUS_SYSTEM_BUS_ADDRESS=f"unix:path={home}/absent", LANG="C.UTF-8",
                   PICKLEDE_PREVIEW_DIR=tmp, GDK_BACKEND="wayland", GSK_RENDERER="cairo",
                   GTK_A11Y="none", GDK_DEBUG="no-portals", GSETTINGS_BACKEND="memory",
                   LIBGL_ALWAYS_SOFTWARE="1")
        sp.run(["dbus-run-session", "--config-file=tests/session-bus.conf", "--",
                "/usr/bin/python3", "-I", here, "private", seat], cwd=ROOT, env=env,
               timeout=45, check=True)


def private(seat):
    home = Path.home()
    if home.parent != Path("/tmp") or not home.name.startswith("picklede-aw05.") or home.stat().st_mode & 0o077:
        raise RuntimeError("Private test directory required")
    def ctl(command):
        with socket.socket(socket.AF_UNIX) as c:
            c.settimeout(3)
            c.connect(str(home/"picklede-0.ctl"))
            c.sendall((command+"\n").encode())
            line = c.makefile().readline().strip()
            return line if line == "ok" else json.loads(line)

    def wait(check):
        limit = time.monotonic()+8
        while time.monotonic() < limit:
            if result := check():
                return result
            time.sleep(.03)
        raise RuntimeError(f"AW05 timed out: {ctl('query')['windows']}")

    def window(app):
        return next((w for w in ctl("query")["windows"] if w["app_id"] == app), None)

    host = home / "parent"
    host.mkdir(mode=0o700)
    server = sp.Popen([seat, "--ignored", "--exact", "seat_driver::private_seat", "--nocapture"],
                      env=dict(os.environ, HOME=str(host), XDG_RUNTIME_DIR=str(host), TMPDIR=str(host),
                               XDG_CONFIG_HOME=str(host/"config"), PICKLEDE_TEST_SEAT=str(host)), stdin=sp.PIPE)
    steam = nested = None
    try:
        wait(lambda: (host/"picklede-0").is_socket())
        (home/"wayland-0").symlink_to(host/"picklede-0")
        nested = sp.Popen(["picklede", "--serve", "--nested", "--config", home/"config/picklede/config.toml"],
                          env=dict(os.environ, WAYLAND_DISPLAY="wayland-0", PICKLEDE_SESSION="1"),
                          stdin=sp.DEVNULL)
        wait(lambda: (home/"picklede-0.ctl").is_socket())
        ctl("workspace 2")
        steam = sp.Popen(["/usr/bin/python3", "-I", __file__, "client", "Steam"],
                         env=dict(os.environ, WAYLAND_DISPLAY="picklede-0"))
        wait(lambda: window("Steam"))
        server.stdin.write(b"move 600 300\nbutton 272 1\nbutton 272 0\n")
        server.stdin.write(b"key 125 1\nkey 25 1\nkey 25 0\nkey 125 0\n")
        server.stdin.flush()
        wait(lambda: window("org.picklede.Launcher"))
        # SP22–23. One Escape closes a nonempty search and restores its owner.
        server.stdin.write(b"key 48 1\nkey 48 0\nkey 1 1\nkey 1 0\n")
        server.stdin.flush()
        wait(lambda: not window("org.picklede.Launcher"))
        wait(lambda: ctl("query")["workspaces"][1]["focus"] == window("Steam")["id"])
        server.stdin.write(b"key 125 1\nkey 25 1\nkey 25 0\nkey 125 0\n")
        server.stdin.flush()
        wait(lambda: window("org.picklede.Launcher"))
        server.stdin.write(b"key 28 1\nkey 28 0\n")
        server.stdin.flush()
        game = wait(lambda: window("steam_app_1942280"))
        owner = window("Steam")
        if not owner or owner["workspace"] != 2 or game["workspace"] != 10 or ctl("query")["active"] != 2:
            raise AssertionError(f"AW05 expected Steam on 2, Brotato on 10, no switch: {owner}, {game}")
        print("AW05 Super+P PASS")
    finally:
        if steam:
            steam.terminate()
            steam.wait(timeout=5)
        if nested:
            nested.terminate()
            nested.wait(timeout=5)
        server.stdin.close()
        if server.wait(timeout=5):
            raise RuntimeError("Private seat failed")


if __name__ == "__main__":
    if sys.argv[1] == "private":
        private(sys.argv[2])
    elif sys.argv[1] == "client":
        client(sys.argv[2])
    else:
        run(Path(sys.argv[1]).resolve(strict=True), Path(sys.argv[2]).resolve(strict=True))
