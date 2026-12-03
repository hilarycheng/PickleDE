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
timeout --kill-after=5s 300s cargo test --locked --offline --features native-drm --jobs 1 -- --test-threads=1
HEADLESS
```

The command clears desktop connection variables and uses a temporary build directory.
Each socket test creates its own private runtime directory inside the temporary directory.
Temporary files are removed when the command exits.
The command tests default and native-drm builds serially in the same temporary directory.
Each run has a five-minute deadline, plus five seconds for termination.
Native tests use mocks and an ordinary file descriptor; they do not open DRM devices or modeset displays.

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
This foundation has no window placement controls or GPU rendering.
Framebuffer readback runs inside the headless tests; the server does not expose a capture interface.

## Headless input

The virtual seat provides keyboard and pointer capabilities.
Pointer hit-testing follows mapped surface input regions in the existing stacking order.
A pointer press sets keyboard focus; unmapping or destroying the focused window clears it.
An implicit pointer grab keeps motion and release on the pressed window until release.
Only tests supply simulated raw input through internal methods.
There is no public input injection interface or native device capture.

## Experimental native display output

The optional `native-drm` Cargo feature enables Linux DRM/KMS output through the existing CPU renderer.
`picklede --serve --drm-lease-stdin` requires an externally granted DRM lease descriptor on standard input.
An external lease provider must grant an isolated output and pass that descriptor to the process.
The descriptor must be nonblocking and reserved for this process's event reads.
The default `picklede` and `picklede --serve` behavior stays headless.

The backend duplicates the inherited descriptor; it never opens a DRM device or requests DRM master.
Lease resource queries cannot prove that a descriptor belongs to a lessee rather than a master.
The caller must supply a trusted lease, never a descriptor controlling the active desktop.
The backend rejects active outputs and requires one connector, one compatible CRTC, and a 1280×720@60 mode.
It advertises `LEASE-1`, copies rendered pixels into two dumb buffers, and waits for page flip completion before reuse.
Shutdown disables its activated CRTC and releases its buffers.

The headless command checks both builds, safe startup rejection, row copying, and mocked submission behavior.
Physical scanout, driver compatibility, lease revocation, and recovery after hotplug remain unverified.
There is no seat acquisition, VT switching, native input, or automatic lease provider.
The native display task remains unchecked until isolated physical or virtual KMS acceptance succeeds.
