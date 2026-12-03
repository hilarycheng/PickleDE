# PickleDE

A Rust Wayland compositor foundation.
See [DESIGN.md](DESIGN.md) for goals and [TASKS.md](TASKS.md) for progress.

## Headless tests

Run this single shell command from the repository root on Linux.
CPU 2 is the assigned logical CPU on this host.
The command uses nice 19, one build job, and one test thread.

The Rust toolchain, native build dependencies, and locked Cargo dependencies must already be available locally.
Rendering requires the native Pixman library; this host provides Pixman 0.42.2.
Keyboard initialization requires local XKB data for the evdev rules, pc105 model, and US layout.
The shell needs Bash, `taskset`, `nice`, `mktemp`, and `timeout`.
The environment must permit CPU 2 affinity and local Unix socket creation.
If a sandbox blocks socket binding, use a permitted local shell.

```bash
taskset -c 2 nice -n 19 bash <<'HEADLESS'
set -eu
umask 077
picklede_test_dir=$(mktemp -d /tmp/picklede-headless.XXXXXX)
trap 'rm -rf -- "$picklede_test_dir"' EXIT
unset DISPLAY WAYLAND_DISPLAY WAYLAND_SOCKET XDG_RUNTIME_DIR DBUS_SESSION_BUS_ADDRESS
unset XKB_DEFAULT_RULES XKB_DEFAULT_MODEL XKB_DEFAULT_LAYOUT XKB_DEFAULT_VARIANT XKB_DEFAULT_OPTIONS
export TMPDIR="$picklede_test_dir"
export CARGO_TARGET_DIR="$picklede_test_dir/target"
export CARGO_INCREMENTAL=0 CARGO_NET_OFFLINE=true
timeout --kill-after=5s 300s cargo test --locked --offline --jobs 1 -- --test-threads=1
HEADLESS
```

The command clears desktop connection variables and uses a temporary build directory.
Each socket test creates its own private runtime directory inside the temporary directory.
Temporary files are removed when the command exits.
The command returns the test result and limits the run to five minutes, plus five seconds for termination.

The suite covers CLI startup, virtual output, xdg-shell configure timing, ACK handling, and lifecycle cleanup.
It also renders a real client's shared-memory buffer with Pixman and checks every framebuffer pixel.
The checks cover window colors, clear background, unmap, remap, and destruction.
They also verify that buffers submitted before configure ACK never appear in the framebuffer.
The `--serve` test verifies SHM submission, frame callbacks, buffer release, and clean socket shutdown.
It also checks the virtual seat, keymap, and pointer focus announcement.
Two real clients verify keyboard and pointer routing with simulated events, including implicit grabs and unmap cleanup.
It does not verify physical displays, input devices, or GPU buffers.

## Headless rendering

`picklede --serve` keeps one 1280×720 CPU framebuffer with an opaque black background.
Toplevels render at the origin, with newer windows above older windows.
Rendering runs after surface changes, without a continuous refresh loop.
This foundation has no window placement controls, GPU rendering, or physical display output.
Framebuffer readback runs inside the headless tests; the server does not expose a capture interface.

## Headless input

The virtual seat provides keyboard and pointer capabilities.
Pointer hit-testing follows mapped surface input regions in the existing stacking order.
A pointer press sets keyboard focus; unmapping or destroying the focused window clears it.
An implicit pointer grab keeps motion and release on the pressed window until release.
Only tests supply simulated raw input through internal methods.
There is no public input injection interface or native device capture.
