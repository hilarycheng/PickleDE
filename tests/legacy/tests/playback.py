"""Test a packaged picklede-settings binary and its compositor using only virtual audio."""
from contextlib import contextmanager, ExitStack
import json
import os
from pathlib import Path
import subprocess as sp
import sys
import tempfile
import time


def control(*args):
    return sp.check_output(["pactl", *args], text=True, timeout=2).strip()


def streams():
    return {s["properties"]["media.name"]: s for s in json.loads(control("-f", "json", "list", "sink-inputs"))}


def stop(proc):
    proc.terminate()
    proc.wait(timeout=3)


@contextmanager
def server(socket):
    with ExitStack() as stack:
        daemon = sp.Popen(["pulseaudio", "-n", "--daemonize=no", "--exit-idle-time=-1",
                           "--use-pid-file=no", "--realtime=no", "--high-priority=no",
                           "-L", f"module-native-protocol-unix socket={socket} auth-anonymous=1",
                           "-L", "module-null-sink sink_name=hdmi", "-L", "module-null-sink sink_name=analog",
                           "-L", "module-null-source source_name=mic"],
                          stderr=sp.DEVNULL)
        stack.callback(stop, daemon)
        for _ in range(100):
            if socket.is_socket():
                break
            assert daemon.poll() is None, "Private audio server failed to start"
            time.sleep(.02)
        assert socket.is_socket()
        control("set-default-sink", "hdmi")
        control("set-default-source", "mic")

        def play(name, output="analog", *props):
            source = stack.enter_context(open("/dev/zero", "rb"))
            app = sp.Popen(["pacat", "--playback", "--raw", "--volume=29000", f"--device={output}",
                            f"--stream-name={name}", *props], stdin=source)
            stack.callback(stop, app)

        yield play


def run(binary, compositor, home):
    socket = home / "pulse-test"
    os.environ.clear()
    os.environ.update(HOME=str(home), PATH="/usr/bin:/bin", LANG="C.UTF-8", XDG_RUNTIME_DIR=str(home),
                      PULSE_SERVER=f"unix:{socket}", DBUS_SESSION_BUS_ADDRESS=f"unix:path={home}/missing",
                      DBUS_SYSTEM_BUS_ADDRESS=f"unix:path={home}/missing", G_DEBUG="fatal-warnings")
    os.environ.update(GSETTINGS_BACKEND="memory", XDG_CONFIG_HOME=str(home / "config"),
                      WAYLAND_DISPLAY="picklede-0", LIBGL_ALWAYS_SOFTWARE="1")
    profile = home / "config/picklede"
    profile.mkdir(parents=True)
    config = profile / "config.toml"
    config.write_text("xwayland=false\n")
    endpoint = home / "picklede-0.ctl"

    def follow(enabled):
        # Exercise the same atomic replacement as the settings UI.
        pending = profile / "pending"
        pending.write_text(json.dumps({"follow_output": bool(enabled)}))
        pending.replace(profile / "desktop.json")

    def expect(**destinations):
        ids = {s["name"]: s["index"] for s in json.loads(control("-f", "json", "list", "sinks"))}
        deadline = time.monotonic() + 5
        while time.monotonic() < deadline:
            time.sleep(.05)
            assert bridge.poll() is None, "Settings bridge exited"
            actual = streams()
            if all(name in actual and actual[name]["sink"] == ids[dest] for name, dest in destinations.items()):
                return actual
        raise AssertionError((destinations, {name: s["sink"] for name, s in actual.items()}))

    with ExitStack() as seat:
        desktop = sp.Popen([compositor, "--serve", "--config", config], stdout=sp.DEVNULL)
        seat.callback(stop, desktop)
        for _ in range(100):
            if endpoint.is_socket():
                break
            assert desktop.poll() is None, "Compositor exited"
            time.sleep(.02)
        assert endpoint.is_socket()
        bridge = sp.Popen([binary], env=dict(os.environ, PICKLEDE_SESSION="1"))
        seat.callback(stop, bridge)
        with server(socket) as play:
            play("existing")
            app = expect(existing="analog")["existing"]
            control("set-sink-input-mute", str(app["index"]), "1")
            control("set-sink-volume", "hdmi", "39%")
            volume = control("get-sink-volume", "hdmi")
            follow(1)
            follow(1)
            moved = expect(existing="hdmi")["existing"]
            assert moved["mute"] and moved["volume"] == app["volume"]
            play("new")
            play("filter", "analog", "--property=media.role=filter")
            play("virtual", "analog", "--property=node.virtual=true")
            play("pinned", "analog", "--property=node.dont-move=true")
            expect(new="hdmi", filter="analog", virtual="analog", pinned="analog")
            control("set-default-sink", "analog")
            expect(existing="analog", new="analog")
            assert control("get-default-source") == "mic"
            assert control("get-sink-volume", "hdmi") == volume
            follow(0)
            time.sleep(.5)
            control("set-default-sink", "hdmi")
            # PulseAudio itself can reroute old streams when its default changes.
            play("disabled")
            time.sleep(.35)
            expect(disabled="analog")
            follow(1)
            expect(disabled="hdmi", existing="hdmi", new="hdmi")
        time.sleep(.25)
        with server(socket) as play:
            play("reconnected")
            expect(reconnected="hdmi")
        follow(0)
    print("Playback routing, volume, mute, filters, disable and server recovery passed")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="picklede-playback-", dir="/tmp") as directory:
        binary = Path(sys.argv[1]).resolve(strict=True)
        compositor = Path(sys.argv[2]).resolve(strict=True) if len(sys.argv) > 2 else binary.with_name("picklede")
        run(binary, compositor, Path(directory))
