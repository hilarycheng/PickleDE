"""Headless session tests. The Rust harness supplies an empty home and a private bus."""
import dbus
import faulthandler
import json
import os
import select
import shlex
import shutil
import signal
import socket
import struct
from pathlib import Path
import subprocess as sp
import time
import tomllib
import types
import unittest

if os.environ.get("GSETTINGS_BACKEND") != "memory" or os.getenv("HOME") != os.environ["DESTDIR"]:
    raise RuntimeError("Run through the isolated Rust harness")

# Preserve the blocked call site when either private harness reaches its deadline.
faulthandler.register(signal.SIGTERM, all_threads=True, chain=True)

STAGE = Path(os.environ["DESTDIR"])
ROOT = STAGE / "opt/PickleDE"
SHARE = ROOT / "share/picklede"
PACKAGE = os.getenv("PICKLEDE_TEST_PACKAGE")
if PACKAGE:
    # Extract below the private runtime so archive permissions cannot change its mode.
    payload = Path.home() / "payload"
    sp.run(["dpkg-deb", "--extract", PACKAGE, payload], check=True, timeout=10)
    external = {str(p.relative_to(payload)) for p in payload.rglob("*")
                if (p.is_file() or p.is_symlink()) and not p.is_relative_to(payload / "opt/PickleDE")}
    if external != {"usr/share/wayland-sessions/PickleDE.desktop",
                    "usr/share/xdg-desktop-portal/picklede-portals.conf"}:
        raise RuntimeError(f"Unexpected package layout: {external}")
    for link in payload.rglob("*"):
        if link.is_symlink() and not link.resolve(strict=True).is_relative_to(payload / "opt/PickleDE"):
            raise RuntimeError(f"Package link escapes the application directory: {link}")
    for tree in ("usr", "opt"):
        (payload / tree).rename(STAGE / tree)
elif os.getenv("PICKLEDE_RELEASE_DIR"):
    sp.run(["sh", "scripts/install-session"], check=True, timeout=15)
else:
    # Core compositor suites run without building the optional desktop tools.
    (ROOT / "bin").mkdir(parents=True)
    (ROOT / "bin/picklede").symlink_to(Path(os.environ["PICKLEDE_BIN"]).resolve(strict=True))
    shutil.copytree("session", ROOT / "config")
FULL = bool(PACKAGE or os.getenv("PICKLEDE_RELEASE_DIR"))
if not STAGE.resolve().is_relative_to("/tmp") or not STAGE.samefile(os.environ["XDG_RUNTIME_DIR"]):
    raise RuntimeError("A private test root is required")

APPLY_MONITORS = "uua(iiduba(ssa{sv}))a{sv}"
# A killed Python driver cannot run addCleanup. Tie its long-lived children to its lifetime.
WITH_DRIVER = ("/usr/bin/setpriv", "--pdeathsig", "TERM", "--")


def stream_timeout(deadline, limit=4):
    if deadline is None:
        return limit
    remaining = deadline - time.monotonic()
    if remaining <= 0:
        raise AssertionError("Private session deadline expired before the next probe")
    return min(remaining, limit)


def has_owner(bus, name, deadline=None):
    # dbus-python's name_has_owner() uses the default bus timeout for every probe.
    return bus.call_blocking("org.freedesktop.DBus", "/org/freedesktop/DBus",
                             "org.freedesktop.DBus", "NameHasOwner", "s", (name,),
                             timeout=stream_timeout(deadline, 2))


def await_ready(condition, message=None, timeout=4):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        ready = condition(deadline)
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            break
        if ready:
            return
        time.sleep(min(0.04, remaining))
    reason = message or f"Private stream did not converge at {condition.__name__}"
    raise AssertionError(f"{reason} (session.py line {condition.__code__.co_firstlineno})")


