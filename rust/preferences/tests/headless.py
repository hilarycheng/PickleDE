"""Exercise native Settings with a private PickleDE display and simulated devices.

Run bash scripts/low-priority /usr/bin/python3 -B rust/preferences/tests/headless.py /path/to/picklede
Use --only to run one group. Pass --release for optimized tests.
"""

import argparse
import os
from pathlib import Path
import runpy
import shutil
import subprocess as sp
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[3]
helpers = runpy.run_path(str(ROOT / "rust/panel/tests/headless.py"))
build, launch, wait_for_socket, test = (helpers[k] for k in ("build", "launch", "wait_for_socket", "test"))
WORKSPACES = {
    "gr06": "gr06_login_screen_selects_only_visible_users",
    "ux01": "ux01_settings_keep_outer_margins",
    "ux02": "ux02_apply_saves_workspace_without_set_and_supports_batches",
    "aw01": "aw01_desktop_catalog_uses_distinct_shortcut_names",
    "aw02": "aw02_unopened_shortcuts_sharing_an_executable_save_separately",
    "aw03": "aw03_manifest_without_shortcut",
    "aw04": "aw04_running_only_app_can_be_saved",
    "aw18": "aw18_follow_on_launch_defaults_off_and_persists",
}
GROUPS = (*WORKSPACES, "unit", "settings", "devices", "sound", "persistence", "displays", "defaults", "providers", "portal", "sharing", "screenshot-actions")


def prefix(group):
    return "sound-picklede." if group == "sound" else "picklede-devices."


def sound(binary, home, env):
    socket = home / "pulse/native"
    (home / "pulse").mkdir(mode=0o700)
    (home / "client.conf").write_text("autospawn = no\nenable-shm = no\n")
    env.update(PULSE_SERVER=f"unix:{socket}", PULSE_RUNTIME_PATH=str(socket.parent),
               PULSE_STATE_PATH=str(home / "state"), PULSE_CLIENTCONFIG=str(home / "client.conf"))
    (home / "bin/pactl").symlink_to("/usr/bin/pactl")
    # -n omits the system startup script and all hardware discovery modules.
    args = ["/usr/bin/pulseaudio", "-n", "--daemonize=no", "--disable-shm=yes",
            "--high-priority=no", "--realtime=no",
            "--exit-idle-time=-1", "--use-pid-file=no", "--log-target=stderr", "--log-level=error",
            "--load=module-null-source source_name=picklede_sound_mic channels=2",
            "--load=module-null-sink sink_name=picklede_sound_hdmi channels=2 sink_properties=device.description=HDMI",
            "--load=module-null-sink sink_name=picklede_sound_line channels=2 sink_properties=device.description=Line_Out",
            f"--load=module-native-protocol-unix socket={socket} auth-anonymous=1"]
    server_env = dict(env, DBUS_SYSTEM_BUS_ADDRESS=env["DBUS_SESSION_BUS_ADDRESS"])
    server_env.pop("PULSE_SERVER")
    with launch(args, server_env) as server:
        wait_for_socket(server, socket)
        address = f"--server={env['PULSE_SERVER']}"
        with launch(["/usr/bin/pacat", address, "--playback", "--device=picklede_sound_line",
                     "--volume=20000", "/dev/zero"], env) as stream:
            deadline = time.monotonic() + 5
            while stream.poll() is None and time.monotonic() < deadline:
                if sp.check_output(["pactl", address, "list", "short", "sink-inputs"], env=env, timeout=2):
                    test(binary, "sound::tests::private_sound_controls", env)
                    audio = dict(env, DBUS_SYSTEM_BUS_ADDRESS=env["DBUS_SESSION_BUS_ADDRESS"], PICKLEDE_SESSION="1")
                    test(binary, "headless::microphone_service::microphones", audio)
                    return
                time.sleep(0.05)
            raise RuntimeError("The private playback stream failed to start")


def isolated(group, compositor, binary):
    home = Path.home()
    env = dict(os.environ)
    address = env.get("DBUS_SESSION_BUS_ADDRESS", "")
    if not (home.parent == Path("/tmp") and group in GROUPS and home.name.startswith(prefix(group))
            and home.resolve() == home and home.stat().st_uid == os.getuid()
            and not home.stat().st_mode & 0o077
            and all(env.get(key) == str(home) for key in ("TMPDIR", "XDG_RUNTIME_DIR"))
            and address.startswith(f"unix:path={home}/bus,guid=")
            and env.get("DBUS_SYSTEM_BUS_ADDRESS") == f"unix:path={home}/no-system"
            and not any(env.get(key) for key in ("DISPLAY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET"))):
        raise RuntimeError("The tests require a private display and bus")
    if group == "unit":
        sp.run([binary, "--test-threads=1"], env=env, check=True, timeout=45)
        return

    if group == "persistence":
        env.update(PICKLEDE_PREVIEW_DIR=str(home), GSETTINGS_BACKEND="keyfile",
                   XDG_CONFIG_HOME=str(home / "home/config"))
    config = Path(env["XDG_CONFIG_HOME"]) / "picklede"
    config.mkdir(parents=True)
    profile = config / "config.toml"
    if group in WORKSPACES:
        env["PICKLEDE_PREVIEW_DIR"] = str(home)
        profile.write_text("xwayland = false\n")
        (config / "desktop.json").write_text("{}")
        apps = home / "data/applications"
        apps.mkdir()
        for name in ("Personal", "Work", "Notes"):
            (apps / f"aw-{name.lower()}.desktop").write_text(
                f"[Desktop Entry]\nType=Application\nName=AW {name}\nExec=/usr/bin/true\nIcon=system-run\n")
        library = home / ".local/share/Steam/steamapps"
        library.mkdir(parents=True)
        (library / "appmanifest_1942280.acf").write_text(
            '"AppState"\n{\n "appid" "1942280"\n "name" "Brotato"\n "StateFlags" "4"\n "installdir" "Brotato"\n}\n')
        (library / "common/Brotato").mkdir(parents=True)
    elif group in ("settings", "displays"):
        env["PICKLEDE_PREVIEW_DIR"] = str(home)
        (config / "desktop.json").write_text('{"theme":"Cinder"}')
        # Retain the packaged key bindings without launching any login services.
        text = (ROOT / "session/config.toml").read_text().split("[plugins]", 1)[0]
        profile.write_text(text.replace("xwayland = true", "xwayland = false"))
    elif group == "sharing":
        # The test needs a registered backend process, without access to any screen or PipeWire server.
        profile.write_text('xwayland = false\n[plugins]\nscreencast = "/usr/bin/setpriv --pdeathsig TERM -- /usr/bin/sleep 75"\n')
    elif group == "persistence":
        profile.write_text('xwayland = false\n[plugins]\nsettings = "picklede-settings"\n')
        if env["PICKLEDE_SCROLL"] == "enable":
            for schema, key, value in [
                ("peripherals.mouse", "natural-scroll", "false"),
                ("input-sources", "sources", "[('ibus', 'cangjie'), ('xkb', 'gb')]"),
                ("peripherals.keyboard", "repeat", "false"),
                ("peripherals.keyboard", "delay", "300"),
                ("peripherals.keyboard", "repeat-interval", "40"),
            ]:
                sp.run(["/usr/bin/gsettings", "set", f"org.gnome.desktop.{schema}", key, value],
                       env=env, check=True, timeout=3)
    elif group == "screenshot-actions":
        profile.write_text("xwayland = false\nfocus_on_map = true\n")
    else:
        profile.write_text("xwayland = false\n")
    # The device test writes its own nmcli here. No system copy is on PATH.
    (home / "bin").mkdir()
    (home / "bin/picklede").symlink_to(compositor)
    if group == "persistence":
        bridge = Path(compositor).with_name("picklede-settings").resolve(strict=True)
        (home / "bin/picklede-settings").symlink_to(bridge)
    env["PATH"] = str(home / "bin")
    with launch([compositor, "--serve", "--config", profile], env) as seat:
        wait_for_socket(seat, home / "picklede-0.ctl")
        env["WAYLAND_DISPLAY"] = "picklede-0"
        if group in WORKSPACES:
            if group == "gr06":
                env.pop("PICKLEDE_PREVIEW_DIR", None)
                env.update(PICKLEDE_SESSION="1", PICKLEDE_TEST_ACCOUNTS="fixture,second,new")
            test(binary, "headless::app_workspaces::" + WORKSPACES[group], env)
        elif group == "settings":
            test(binary, "headless::isolated_settings_and_welcome", env)
        elif group == "displays":
            test(binary, "headless::display_confirmation", env)
        elif group == "persistence":
            test(binary, "headless::persist_pointer", env)
            env["PICKLEDE_SCROLL"] = "check-" + env["PICKLEDE_SCROLL"]
            test(binary, "headless::persist_pointer", env)
        elif group == "defaults":
            for directory in ("icons", "mime", "glib-2.0"):
                (home / "data" / directory).symlink_to(Path("/usr/share") / directory, target_is_directory=True)
            apps = home / "data/applications"
            apps.mkdir()
            for name in ("mate-calc", "gnome-calculator"):
                (home / "bin" / name).symlink_to("/usr/bin/true")
            types = ["application/pdf", "text/plain", "inode/directory", "image/png", "image/jpeg",
                     "image/gif", "image/bmp", "image/webp", "application/zip", "application/x-tar",
                     "application/x-compressed-tar"]
            for provider in ("Fixture", "wine-extension-fixture"):
                (apps / f"{provider}.desktop").write_text(
                    f"[Desktop Entry]\nType=Application\nName={provider}\nExec=/usr/bin/true %f\nMimeType={';'.join(types)};\n")
            (apps / "mimeinfo.cache").write_text("[MIME Cache]\n" + "".join(
                f"{mime}=Fixture.desktop;wine-extension-fixture.desktop;\n" for mime in types))
            (home / "config/mimeapps.list").write_text("[Default Applications]\n" + "".join(
                f"{mime}=wine-extension-fixture.desktop;\n" for mime in types))
            env.update(PICKLEDE_SESSION="1", XDG_CURRENT_DESKTOP="PickleDE",
                       XDG_DATA_DIRS=str(home / "data"), XDG_CONFIG_DIRS=str(home / "config"))
            test(binary, "headless::associations::reversible_handlers", env)
        elif group == "sharing":
            env["DBUS_SYSTEM_BUS_ADDRESS"] = address
            env["PICKLEDE_SESSION"] = "1"
            test(binary, "headless::sharing_service::scoped_sharing", env)
        elif group == "screenshot-actions":
            env["DBUS_SYSTEM_BUS_ADDRESS"] = address
            env["PICKLEDE_SESSION"] = "1"
            screenshots = home / "Pictures/Screenshots"
            screenshots.mkdir(parents=True)
            capture = sp.check_output([compositor, "--ctl", "screenshot"], env=env, timeout=10)
            assert capture.startswith(b"\x89PNG\r\n\x1a\n")
            (screenshots / "PickleDE-20270101-080000-abcdef.png").write_bytes(capture)
            with launch([Path(binary).with_name("picklede-notifications")], env) as notifications:
                sp.run(["/usr/bin/gdbus", "wait", "--session", "--timeout", "4",
                        "org.freedesktop.Notifications"], env=env, check=True, timeout=6)
                test(binary, "headless::screenshot_actions::persistent_screenshot_actions", env)
                if notifications.poll() is not None:
                    raise RuntimeError("Private notification daemon exited")
        elif group == "portal":
            env["DBUS_SYSTEM_BUS_ADDRESS"] = address
            env["PICKLEDE_SESSION"] = "1"
            store = "/usr/libexec/xdg-permission-store"
            if not os.access(store, os.X_OK):
                raise RuntimeError("Portal tests require xdg-desktop-portal")
            with launch([store], env) as server:
                sp.run(["/usr/bin/gdbus", "wait", "--session", "--timeout", "4",
                        "org.freedesktop.impl.portal.PermissionStore"], env=env, check=True, timeout=6)
                test(binary, "headless::portal_service::permission_store", env)
                if server.poll() is not None:
                    raise RuntimeError("Private permission store exited unexpectedly")
        elif group == "providers":
            env["DBUS_SYSTEM_BUS_ADDRESS"] = address
            env["PICKLEDE_SESSION"] = "1"
            test(binary, "headless::pairing_service::bluetooth_devices", env)
            test(binary, "headless::color_service::display_profiles", env)
            test(binary, "headless::online_service::provider_inventory", env)
            test(binary, "headless::access_service::accessibility", env)
            test(binary, "headless::users_service::local_accounts", env)
            test(binary, "headless::printer_service::printer_queues", env)
            test(binary, "headless::card_service::audio_profiles", env)
        elif group == "devices":
            # The Rust test registers the simulated BlueZ service on this private bus.
            env["DBUS_SYSTEM_BUS_ADDRESS"] = address
            env["PICKLEDE_SESSION"] = "1"
            test(binary, "headless::isolated_device_controls", env)
        elif group == "sound":
            sound(binary, home, env)
        if seat.poll() is not None:
            raise RuntimeError("The private compositor exited during a test")


def main():
    if sys.argv[1:2] == ["--private"]:
        isolated(*sys.argv[2:])
        return
    parser = argparse.ArgumentParser(description=__doc__)
    default = Path(os.environ.get("PICKLEDE_RELEASE_DIR", ROOT / "target/release")) / "picklede"
    parser.add_argument("compositor", type=Path, nargs="?", default=os.environ.get("PICKLEDE_BIN", default))
    parser.add_argument("--only", choices=GROUPS)
    parser.add_argument("--release", action="store_true")
    args = parser.parse_args()
    compositor = args.compositor.resolve(strict=args.only != "unit")
    groups = [args.only] if args.only else GROUPS
    if "sound" in groups:
        for tool in ("pulseaudio", "pacat", "pactl"):
            if not os.access(f"/usr/bin/{tool}", os.X_OK):
                parser.error(f"Missing {tool}. Sound tests require pulseaudio and pulseaudio-utils.")
    with tempfile.TemporaryDirectory(prefix="picklede-pref-build.", dir="/tmp") as work:
        target = Path(os.environ.get("CARGO_TARGET_DIR", Path(work) / "target")).resolve()
        built = build("preferences", True, args.release, target)
        # The gallery resolves wallpaper assets relative to the executable, as in the DEB.
        binary = Path(work) / "bin/picklede-preferences"
        binary.parent.mkdir()
        shutil.copy2(built, binary)
        if "screenshot-actions" in groups:
            daemon = build("notifications", False, args.release, target)
            shutil.copy2(daemon, binary.with_name("picklede-notifications"))
            binary.with_name("picklede").symlink_to(compositor)
        (Path(work) / "wallpapers").symlink_to(ROOT / "session", target_is_directory=True)
        keyfile = None
        for group in list(groups) + (["persistence"] if "persistence" in groups else []):
            with tempfile.TemporaryDirectory(prefix=prefix(group), dir="/tmp") as tmp:
                home = Path(tmp)
                for name in ("config", "data", "cache"):
                    (home / name).mkdir()
                bus = home / "bus.conf"
                template = (ROOT / "tests/session-bus.conf").read_text()
                bus.write_text(template.replace("unix:tmpdir=/tmp", f"unix:path={home}/bus"))
                env = dict(PATH="/usr/bin:/bin", LANG="C.UTF-8", HOME=tmp, TMPDIR=tmp, XDG_RUNTIME_DIR=tmp,
                           XDG_CONFIG_HOME=str(home / "config"), XDG_DATA_HOME=str(home / "data"),
                           XDG_CACHE_HOME=str(home / "cache"), DBUS_SYSTEM_BUS_ADDRESS=f"unix:path={home}/no-system",
                           PULSE_SERVER=f"unix:{home}/no-audio", PICKLEDE_SESSION="0", PICKLEDE_OUTPUT_SIZE="1920x1080",
                           GSETTINGS_BACKEND="memory", GDK_BACKEND="wayland", GDK_DEBUG="no-portals",
                           GSK_RENDERER="cairo", LIBGL_ALWAYS_SOFTWARE="1", GIO_USE_VFS="local",
                           GIO_USE_VOLUME_MONITOR="unix", GTK_A11Y="none", NO_AT_BRIDGE="1")
                cmd = ["dbus-run-session", f"--config-file={bus}", "--", sys.executable, "-I", "-B",
                       Path(__file__).resolve(), "--private", group, compositor, binary]
                if group == "persistence":
                    # Transfer only saved preferences, never a runtime directory, bus or process.
                    saved = home / "home/config/glib-2.0/settings/keyfile"
                    env["PICKLEDE_SCROLL"] = "enable" if keyfile is None else "disable"
                    if keyfile is not None:
                        saved.parent.mkdir(parents=True)
                        saved.write_bytes(keyfile)
                sp.run(cmd, cwd=ROOT, env=env, check=True, timeout=65)
                if group == "persistence":
                    keyfile = saved.read_bytes()
    print("Passed Settings groups " + ", ".join(groups) + ".", flush=True)


if __name__ == "__main__":
    main()
