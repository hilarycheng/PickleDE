# Headless validation

The suite runs without the operator's desktop, display manager, system bus, physical inputs or GPU output.
Use `bash scripts/headless` from the repository root.
Use `bash scripts/headless measure` to print measurements from the default debug build.
The separate virtual seat command and prerequisites are in the [README](../README.md#virtual-native-seat-acceptance).

## Clipboard, IPC and screenshot checks on 2026-12-19

`bash scripts/headless suite` passed 586 Cargo test executions at `b1ad57a`, including repeats across feature sets.
The default build passed 143, `native-drm` passed 148, `native-input` passed 145 and all features passed 150.
Each Python session driver counts once in Cargo. A separate release run with Mako passed all 78 Python session tests.
One earlier Alt+Tab test reached its Wayland roundtrip deadline. Ten consecutive reruns passed with the original timeout.
An earlier stacked title workload also reached its Wayland deadline.
Ten reruns with fresh cache directories passed in 1.17–2.12 seconds and produced the same frame hash.

A private release compositor served both `watch` and `watch desktop` during 800 read-only requests.
Neither subscriber received extra updates. Only the full subscriber received four changes to the default layout.
Both received all 120 workspace and sharing updates. After 80 reconnects, closing both streams restored one thread and 16 descriptors.
The previous and updated CLIs each switched workspaces against both compositor versions. All four combinations returned the expected updates.

The CLI reproduced PNGs of 16,777,215 and 16,777,216 bytes exactly.
A 16,777,217-byte reply failed with empty stdout.
The packaged `e6d7ccb` executable repeated these checks and rejected three oversized captures on a private 3840×2160 output.
After each rejection, a 64×64 crop matched the reference capture byte for byte. The compositor still held 18 descriptors.
The [screenshot measurements](performance.md#oversized-screenshots) also cover concurrent requests and revocation during encoding.

## Cold desktop suite on 2026-12-13

The clean run at `9d96a44` used the default debug profile and an empty temporary target directory.
CPU 2 ran one build job and one test thread at nice 19 with idle CPU and I/O scheduling.

```bash
env -u CARGO_TARGET_DIR -u PICKLEDE_TEST_TIMEOUT -u CARGO_PROFILE_TEST_DEBUG bash scripts/headless suite
```

All 382 Cargo test executions passed across the four configurations. No Cargo tests failed or were ignored.
Counts include repeated tests. The Python session driver counts as one Cargo test per configuration.
The build column measures the initial compilation for each feature set. Test time sums test binary durations.

| Cargo features | Build | Test time | Passed |
| --- | ---: | ---: | ---: |
| Default | 3m 26s | 85.51 s | 93 |
| `native-drm` | 53.09s | 85.88 s | 97 |
| `native-input` | 39.08s | 81.62 s | 94 |
| All features | 1m 11s | 99.23 s | 98 |

Each build finished within 600 seconds. Each test phase finished within its separate 300-second deadline.
The first build and tests together took about 292 seconds, close to the former combined limit.
See [desktop speed and memory](performance.md) for separate release measurements.

## Tabbed desktop validation on 2026-12-12

Builds and tests at `00c745d` used CPU 2, nice 19 and idle CPU and I/O scheduling.
Each build used one job. Each test binary used one test thread.
The command used a fresh temporary target directory and the default debug profile.

```bash
env -u CARGO_TARGET_DIR -u PICKLEDE_TEST_TIMEOUT -u CARGO_PROFILE_TEST_DEBUG bash scripts/headless suite
CARGO_TARGET_DIR="$PWD/target" bash scripts/headless package target/picklede-desktop_0.1.0_amd64.deb
```

All 316 Cargo test executions passed. These counts include repeated tests across configurations.
Each session driver counts as one Cargo test. Test time sums test binary durations and excludes compilation.

| Cargo features | Build | Test time | Passed | Failed | Ignored |
| --- | ---: | ---: | ---: | ---: | ---: |
| Default | 5m 09s | 136.06 s | 77 | 0 | 0 |
| `native-drm` | 1m 15s | 84.26 s | 80 | 0 | 0 |
| `native-input` | 30.91s | 81.71 s | 78 | 0 | 0 |
| All features | 48.24s | 102.27 s | 81 | 0 | 0 |

### Cold build deadlines

Previously the initial compilation and tests shared a 300-second timeout.
Two fresh targets with `CARGO_PROFILE_TEST_DEBUG=0` took about 372 and 290 seconds for the first configuration.
The longer run used 274 seconds for compilation and 98 seconds for tests.
Both runs had an explicit 900-second timeout. The previous default would have cut the longer run short.

The later check with normal debug information spent 309 seconds on its initial build alone.
That already exceeded the previous combined limit.

The default launcher now gives `cargo test --no-run` up to 600 seconds per configuration.
A successful build starts a separate 300-second test deadline. Individual service and client limits remain unchanged.
The regression check verifies that a build timeout returns status 124 without running the tests.
An explicit `PICKLEDE_TEST_TIMEOUT` still selects one combined deadline. The check used a 35-second override.
These measurements identify one timeout risk. They do not establish why every earlier run stalled.

### Package checks

The local amd64 package passed all 11 interactive checks and the session driver.
The standard driver found 61 Python tests. It skipped only the Mako check.
A second isolated run used Ubuntu Mako 1.8.0 from a temporary directory. All 61 tests passed.
The archive SHA-256 was `458bf3be1924a581807f84bb25b5d5aa8fded9752b4358164c8000661b3613bc`.
All 15 payload files matched the staged release by SHA-256 and mode after stripping the executable.
All 52 dependency, recommendation and suggestion names appeared in the local APT index.
The checks installed no packages and made no changes to a live desktop.

### Window and input checks

- Both preview modes used a 1920×1080 virtual desktop. Only `--fullscreen` requested a fullscreen parent surface.
- Delayed editor startup previously stole the terminal's initial focus. The launcher now waits for the Welcome tab.
- The private keyboard created a file in the disposable shell on startup and again after switching tabs.
- **Keep running** restored terminal input. Both **Close this preview** and Super + Shift + Q removed the temporary profile.
- The window moved to (160, 90) and resized to 960×540 on a private 1280×720 Sway output.
- Sway reported the requested rectangle before displaying the resized frame. The check waits for the launcher pixels before clicking.
- Clicking a passive Waybar clock previously redirected the next Return. The terminal now receives it.
- A separate protocol check confirms on-demand panels can still receive and release keyboard focus.
- DisplayConfig, launcher labels and default placement regions track the actual virtual output size.
- Explicit region coordinates take precedence. An odd-width output assigns the extra pixel to the right half.

### Settings and services

- The GTK check opens Settings through Waybar, Fuzzel and the shortcut. It saves changes and reopens the window.
- An early launcher check selected another application inside the private session. The fixture now restricts launches to PickleDE Settings.
- All ten palette previews changed the Settings foreground without writing preferences. Applying and resetting restored the expected colors.
- The chooser check identifies Fuzzel by its border and background. A matching Settings background alone cannot trigger input.
- The Mako check verifies notification replacement, dismissal and colors after switching to Midnight and restoring profile defaults.
- GTK also tested the default layout, tab height, indicator switches, hidden tray shortcut, applet selection and startup search.
- A test applet registered once on a delayed Waybar watcher. The test found its icon on the private display.
- Login tests used stand-ins for optional applets and startup programs. A reload never launched them again.
- Two Settings writers could not overwrite a newer edit. Rejected reloads preserved the previous file and running configuration.

The packaged binary passed the virtual DRM lease, page flip, input and shutdown checks in QEMU with Linux 6.8.0-155-generic.
A private X11 display answered xdpyinfo immediately before the compositor received SIGTERM.
XWayland reported a broken pipe only after that signal. The compositor exited successfully.
The Wayland sockets, X11 socket and display lock disappeared.

Strict all-feature Clippy, rustfmt, script syntax and desktop entry checks passed.
These checks exclude physical GPU drivers, hotplug, real login devices, suspend and resume.
GNOME Shell extensions and hardware-backed applet behavior remain outside this test coverage.

### Idle and input sample on `3e21a80`

The default debug workload ran on CPU 2 at nice 19 with idle CPU and I/O scheduling.
The standalone server stayed at 19,780 KiB RSS and 16 descriptors over two seconds.
It recorded zero CPU ticks at 100 Hz. This excludes Waybar, XWayland, other applications and nested presentation.

The client recorded 256 key pairs. Median elapsed time was 105.9 µs, p95 was 140.3 µs and maximum was 173.5 µs.
Thread CPU time had a median of 104.8 µs and p95 of 139.2 µs.
The slowest 13 pairs spent 0.8% of their elapsed time off CPU.
Listing previews from 16 MiB of clipboard data took 246.3 µs.
These are single-run measurements. They exclude physical input latency and monitor refresh.

## Earlier release checks at `7329dc7`

The headless suite passed at `7329dc7` with idle CPU and I/O scheduling.
All 276 Cargo test executions passed. Counts include repeated tests across configurations.
The suite used a fresh temporary target directory. The first build took 2 minutes and 27 seconds.

```bash
env -u CARGO_TARGET_DIR CARGO_PROFILE_TEST_DEBUG=0 PICKLEDE_TEST_TIMEOUT=900s bash scripts/headless suite
CARGO_TARGET_DIR="$PWD/target" PICKLEDE_TEST_TIMEOUT=900s bash scripts/headless package target/picklede_0.1.0_amd64.deb
bash scripts/low-priority cargo clippy --offline --locked --all-features --all-targets -j 1 -- -D warnings
```

| Cargo features | Passed | Failed | Ignored |
| --- | ---: | ---: | ---: |
| Default | 67 | 0 | 0 |
| native-drm | 70 | 0 | 0 |
| native-input | 68 | 0 | 0 |
| All features | 71 | 0 | 0 |

A separate probe checked the scheduling policy of rustc and a Rust test thread.
Both reported `SCHED_IDLE` and idle I/O priority. The parent shell kept its original policy and CPU affinity.
The launcher restricted the job to CPU 2 at nice 19. One build job and one test thread ran at a time.
Without `chrt` and `ionice`, the launcher reported both missing policies and completed the fallback check.
Actual disk scheduling depends on the device and its scheduler.

Rust 1.97.1 passed strict Clippy and formatting checks. All 21 earlier Clippy warnings were resolved.
The session scripts passed shell syntax checks. The packaged desktop entry passed `desktop-file-validate`.
The extracted package matched the stripped all-features release executable and its eleven accompanying files.
The comparison checked SHA-256 and permission bits for all twelve files.
All 45 dependency names were present in the local APT index. The host received no package installation.
The local amd64 package SHA-256 was `0b5ae9b75c1867a7f27f50cd7f4897063f45c0c8ff0f8473e22c02a41274920d`.

The packaged release passed the virtual KMS lease, page flip, input and shutdown checks in QEMU.
The package command extracted the archive separately for each private session and checked its dependency metadata.
All six interactive checks passed. Five use the packaged programs and configuration.
The sixth verifies cleanup after aborting the private test driver.
Previously a helper retained its socket after the driver stopped.
The harness now stops the private process group.
The tests covered portal selection, detached launches, clipboard search, screenshot shortcuts and Waybar workspace switching.
The portal test also exercised revocation and renewed permission through the packaged shortcuts.
A temporary package missing `picklede-tools` failed before the session tests, as expected.
Each Cargo run counts the Python session harness as one test.
Its system-only PATH lacks Mako on this host. The harness reported one skipped notification check.
A separate archive run included a temporary copy of Mako on its private PATH.
All 53 Python session tests passed without skips in that run.
Python treated deprecation warnings as errors. The shortcut test also checked captured warnings.
Ten fresh archive extractions passed both private login and portal streaming in succession.
Five further archive runs passed interactive portal selection on private Sway seats.
The private Sway test closed the nested desktop before host shutdown and verified socket and bus name cleanup.
The session exit trap previously waited for a stalled host command before starting its cleanup timer.
A private helper ignored termination and delayed the old entry by five seconds.
The entry now allows two seconds for the command and one more before forced termination.
The test checked the timeout warning and preserved the compositor's exit status of 7.

The silent parent fixture accepted a Wayland connection and read the registry request without replying.
The old nested process still waited after ten seconds. The updated process reported a registry timeout in 8.021 seconds.
It left no compositor sockets behind. The interactive harness also bounds registry, keymap and input round trips.
Another parent answered registry discovery but never configured the initial surface.
The previous release still waited after 10.55 seconds. The new release exited with an error after 8.001 seconds.
Its socket and lock files disappeared. A configured session stayed responsive while hidden for 9.16 seconds.
The test restored its workspace and captured a screenshot.
These fixtures establish independent failure modes. They cannot identify the original login timeout.

The tray fixture kept a GLib callback ready continuously. The test now checks pixels between dispatches.
A temporary Mako probe delayed the first notification sample by 4.1 seconds.
The previous check accepted that frame. The current check rejects it under a shared four-second deadline.

At `48a277e`, the native-drm portal check failed after all nine input actions completed.
During cleanup, `pw-dump` returned two consecutive JSON arrays. The second started at byte 43.
A separate private PipeWire client disconnected during each of 40 probes.
Nine replies contained multiple arrays. The updated reader found the driver node in all 40 replies.
It applies removals in order, requires the core object and rejects truncated JSON.

The same run missed a full screenshot within the five-second shortcut deadline.
The Cargo test profile now optimizes PNG filtering and DEFLATE without changing the encoder settings.
Three captures per build used two solid-color 1280×720 outputs in the native-drm test profile.
Median server CPU time fell from 0.72 to 0.38 seconds. Median elapsed time fell from 0.729 to 0.402 seconds.
All six files measured 7,118 bytes. The check compared every decoded pixel against the expected red and blue rows.
The shortcut deadline stayed at five seconds. These timings do not identify why the original request timed out.

One further native-drm run failed before Waybar showed its first frame.
A separate six-second startup delay reproduced the same failure. The previous check stopped after 5.826 seconds.
The new check allows eight seconds for tray registration before spending four seconds on the first visible frame.
The delayed fixture passed. The original run did not record how long registration took.

Tests cover incomplete pointer schemas and invalid saved output layouts, including a private login with a malformed file.
Waybar 0.9.24 logged `basic_string::_M_create` with the original XDG description, even with an empty configuration.
Appending the connector in parentheses restored its output identifier and cleared the error.
The panel test selects `PickleDE output 1` by that identifier on the private desktop.
The isolated bus lacks the desktop appearance portal and a system bus by design.
Workspace, sharing and tray rendering checks passed in five consecutive fresh environments.

During a rerun at `2fcbb7f`, the private login check failed under `native-input`.
The 45-second session deadline expired before unittest printed the traceback. The original cause remains unconfirmed.
Three isolated login runs and a separate `native-input` session run passed.
The harness now stops at the first Python failure and prints the private Sway log on failure.
After 120 seconds the harness requests termination. It allows five seconds before forcing shutdown.
Both private Python harnesses print the blocked stack on SIGTERM.
The session harness uses temporary log files so a detached child cannot delay completion by retaining stderr.
A temporary two-second deadline reproduced a 5.77-second wait when a helper inherited the error pipe.
With files, the same probe returned in 2.04 seconds and included the blocked Python call.
This reproduces a harness delay. The original login failure did not retain its stack.
The interactive chooser now uses the selection deadline described below.
Ten further runs passed before the shutdown changes.
The updated test waits for the fullscreen window and checks the session script's final exit code.
Ten consecutive runs passed with these assertions. The `native-input` session harness passed separately.
An isolated fixture reproduced a shutdown warning when socket removal followed IPC disconnection.
The session entry now waits up to 200 ms for socket removal after a failed exit request.
If the socket remains, the entry reports the error. The original intermittent failure remains unattributed.
A separate regression test observed DisplayConfig ownership while synchronous activation still blocked the settings bridge.
The bridge now acquires the name after activation and initial sleep inhibitor setup.
The private activation helper checks the bus name before returning. The test then queries and changes the layout.
An injected 3.25-second introspection delay preceded the three-second display query timeout.
The first query took 3.258 seconds with automatic introspection and 0.004 seconds without it.
Both private display clients now specify the configuration signature directly.
All fullscreen tree queries during login share one three-second mapping deadline.
Precreated empty plugin records also reproduced a test failure. The harness now waits for complete lines.
A separate regression test reproduced a delayed monitor event invalidating the current display serial.
The settings bridge now rechecks changed geometry against the compositor and ignores obsolete events.
The private login service also tests the inhibitor request without implicit introspection.
A simulated 3.1-second lock confirmation used to release the sleep inhibitor.
The initial query, lock request and confirmation now share a three-second deadline.
The bridge retains the inhibitor on a late reply. No host suspend occurred.

Regression checks include delayed duplicate clipboard reads, large text previews and cancellation during lock.
They cover PNG revocation during encoding and settings bridge reconnection without losing the sleep inhibitor.
The bridge stops retrying if a new session replaces the original control socket.
The regression test queues another lock and output event before changing the socket.
The bridge now discards those buffered changes. A four-second timer stops the test loop even without EOF.

A reload from a named pipe without a writer exceeded a three-second test deadline.
The compositor now rejects that file without blocking. The previous region remains available through IPC.
The same watcher received the following successful reload.
Private socket tests truncated a screenshot before its final chunk and again before its last byte.
The CLI now returns an error with empty stdout. The screenshot tool creates no file and sends no notification.
Incomplete query and watch lines also fail. Complete images still pass unchanged.

## Timeout probes through `7329dc7`

These Linux checks used private sockets, test processes and isolated buses at idle priority.
They reproduce individual stalls. The original login and portal timeouts lack enough evidence to identify their causes.

| Probe | Earlier result | Result after correction |
| --- | --- | --- |
| Full Unix socket queue | The control connection still waited after four seconds. | Control and nested parent connections have separate two-second limits. |
| Fragmented control command | The server accepted the command after 2.46 seconds. | It closed the stream after 2.05 seconds. |
| Slow screenshot fragments | The CLI accepted a transfer lasting 5.62 seconds. | It rejected the transfer after about five seconds with empty stdout. |
| Stalled reader of a 2 MiB snapshot | A partial write restarted the timer. The worker waited 4.08 seconds. | The three IPC tests finished together in 2.05 seconds. |
| Idle status reader closed | The watch still waited after three seconds. | It exited in under 10 ms without another event. |
| Parent registry bookkeeping | Eight consecutive nested launches failed after a display ID deletion. | All 16 reruns passed after handling transient reads. |
| Inherited logout error pipe | Session exit took 4.21 seconds. | It took 0.23 seconds and preserved exit status 7. |
| Silent system bus | Startup still waited after 4.2 seconds. | The power watch started in 2.11 seconds. The handshake socket closed. |
| Session bus paused after connection | DisplayConfig registration still waited after 4.42 seconds. | It failed in 2.01 seconds. The resumed bus had no late owner. |

The current partial-write regression uses a small socket buffer and a 30 ms budget.
It drains the peer after the first partial write. The expired message stops and a fresh message succeeds.
An idle watch remained connected for 5.5 seconds without measurable CPU ticks and then reported a workspace change.
The release compositor opened and closed 320 watches in 68 ms and returned to one thread and 15 descriptors.
With 32 simultaneous watches it rejected a further query. Closing those watches restored normal queries.
Replacing the control socket ended the settings subscription even without another notification.

Two simultaneous silent buses still produced all 27 panel reports in 2.14 seconds with a warning for each bus.
The silent system bus test reads the initial NUL separately from the D-Bus authentication line.
It accepts fragmented reads within two seconds and checks for EOF after cancellation.
The login fixture also checked a delayed session bus connection. The power watch continued without DisplayConfig.
When the bus resumed, the background attempt finished without advertising a service.
Private login and portal tests passed together in eight consecutive fresh environments.

The first clean run at `8a1bdda` stopped with status 1 when GLib dispatched an earlier bus disconnection.
Running the display name conflict test immediately before the GSettings test reproduced the exit.
A minimal dbus-python client reproduced the same exit after closing its private connection.
The bridge now disables automatic exit on disconnect. Both tests passed in the same order.
After the private session daemon stopped, the bridge delivered another power event and exited cleanly on socket removal.

The Linux drivers request a termination signal for private helpers if their spawning thread exits.
A test killed a sacrificial Python driver with a live compositor and watch connection.
The parent observed EOF and socket removal. A second test ended only the Rust thread that spawned the compositor.
The compositor previously survived the five-second check. It exited cleanly in 0.03 seconds after the change.

## Clean build on 2026-12-12

The following command used a fresh temporary target directory and the local dependency cache.
The first build took 6 minutes and 48 seconds alongside a low-priority release build.

```bash
env -u CARGO_TARGET_DIR CARGO_PROFILE_TEST_DEBUG=0 PICKLEDE_TEST_TIMEOUT=600s bash scripts/headless suite
```

| Cargo features | Passed | Failed | Ignored |
| --- | ---: | ---: | ---: |
| Default | 32 | 0 | 0 |
| native-drm | 35 | 0 | 0 |
| native-input | 33 | 0 | 0 |
| All features | 36 | 0 | 0 |

These counts include repeated tests across configurations. Each session harness counts as one Cargo test.
The local Ubuntu amd64 package was extracted into a temporary directory.
Its release executable passed the virtual seat test separately. The host received no package installation.
All 45 package names in its dependency fields existed in the local index.

## Regression run on 2026-12-12

The second run tested source commit `312d2c6` with the existing Cargo build cache.
Each profile used a private bus and ran tests serially.

```bash
CARGO_TARGET_DIR="$PWD/target" bash scripts/headless suite
```

| Cargo features | Passed | Failed | Ignored |
| --- | ---: | ---: | ---: |
| Default | 42 | 0 | 0 |
| native-drm | 45 | 0 | 0 |
| native-input | 43 | 0 | 0 |
| All features | 46 | 0 | 0 |

The 176 passes include repeated tests across profiles.
Regression coverage includes workspace pins, scratchpad transfers, surface output events and process groups after launcher exit.
The tests also cover region shortcuts, the placement menu, nested popups, tab headers and fullscreen panel visibility.
Clicking a disjoint window exits regional fullscreen while retaining the lock.

A private parent compositor hid its nested child until the lock request arrived.
The nested session withheld confirmation until the parent acknowledged its frame.
After the test locker exited, one replacement unlocked the session through the Wayland protocol.
A logind double checked inhibitor retention during a timeout. No host suspend occurred.

The all-features release was packaged as `picklede_0.1.0_amd64.deb`.
The extracted executable matched the stripped release. All three session helpers matched their sources.
The extracted executable passed the virtual seat test on Linux 6.8.0-155-generic.
The local package SHA-256 was `7c320a72b077a7763bab3b74d2cfef53ca7e2a67355909c6d4112d1d334a1640`.
Package timestamps can change this digest on another build.

Formatting and desktop entry validation passed. Clippy reported 21 warnings, including 19 collapsible conditionals.

## Workload and results

The measurements below used CPU 2, nice 19, one build job and serial tests on Linux x86-64.
They describe one run. Scheduling load, build profile and processor speed affect the results.

| Workload | Observation |
| --- | --- |
| Standalone server with one idle socket and one 1280×720 output | RSS stayed at 15,124 KiB and the open descriptor count stayed at 16. |
| Two seconds after a 180 ms startup allowance | The process accrued zero user and kernel ticks at 100 Hz. |
| Simulated key press and release through the seat to a Wayland client | Median 98.1 µs, p95 126.7 µs and maximum 200.1 µs. |

The idle test uses Linux process statistics. Zero measured ticks does not establish zero CPU use.
The input test warms up with 32 pairs and times 256 pairs with a monotonic clock.
It verifies both events after each client round trip and checks that window groups are released.
The test runs the client and server in the same process over a private socket.
It excludes physical device delays, screen refresh and application drawing.
The idle server excludes desktop services, plugins, nested presentation and XWayland.

### Repeat measurements on `312d2c6`

The same workload ran three times after the regression suite. Each row includes 256 timed input pairs.

| Run | Stable RSS (KiB) | File descriptors | CPU ticks in two seconds | Median (µs) | p95 (µs) | Maximum (µs) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 15,232 | 16 | 0 | 105.8 | 1,145.1 | 1,361.2 |
| 2 | 15,468 | 16 | 0 | 136.9 | 1,196.8 | 3,439.0 |
| 3 | 15,468 | 16 | 0 | 110.3 | 772.4 | 2,362.2 |

The p95 timings increased relative to the first sample. These runs did not control for background load.
They cannot identify the cause of the difference.

### Paired clocks on Linux

The follow-up used `CLOCK_THREAD_CPUTIME_ID` and a monotonic wall clock around each client round trip.
Both the client and server dispatch on the measured thread. Clock calls add some measurement overhead.
Each run uses 32 warmup pairs and 256 timed pairs on CPU 2 at nice 19.
The final column covers the 13 slowest elapsed times in each run.
It divides the sum of elapsed time outside the thread CPU clock by the sum of those elapsed times.

| Run | Wall median (µs) | Wall p95 (µs) | Thread median (µs) | Thread p95 (µs) | Off CPU in slowest pairs |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1 | 108.7 | 151.4 | 107.5 | 145.8 | 35.5% |
| 2 | 105.2 | 1,140.6 | 104.0 | 155.4 | 86.4% |
| 3 | 106.9 | 1,131.7 | 105.8 | 152.0 | 85.1% |

Thread CPU time stayed relatively stable across these three runs.
Time off CPU accounted for most of the slowest samples in runs 2 and 3.
The clocks cannot distinguish scheduler delays from blocking I/O or explain earlier runs without paired clocks.
The test keeps its low priority and has no timing threshold.

### Repeat measurements on `7329dc7`

Three serial runs used `bash scripts/headless measure` with the default debug profile and a cached target directory.
Each idle sample lasted 2.001 seconds. RSS stayed constant within each sample, with 16 descriptors and zero measured CPU ticks.
Each input run measured 256 pairs. The slowest 13 pairs spent 82.6% to 84.2% of their elapsed time off CPU.

| Run | RSS (KiB) | Wall median (µs) | Wall p95 (µs) | Thread p95 (µs) | Clipboard list (µs) |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1 | 15,260 | 150.3 | 1,212.4 | 211.4 | 250.8 |
| 2 | 15,448 | 113.5 | 1,185.5 | 190.8 | 1,291.4 |
| 3 | 15,496 | 139.7 | 1,187.9 | 200.7 | 254.5 |

### Clipboard preview workload

The debug workload creates four 4 MiB entries in a private compositor.
Each entry starts with 120 four-byte characters and ends in a distinct search marker.
Listing the four previews took 103.32 ms before limiting decoding and 0.25 ms afterward in two individual runs.
The timer covers listing and JSON encoding. It excludes IPC, data generation and the separate full-text search check.
The test verifies the last marker remains searchable and checks the full byte count.
It uses synthetic data and has no timing threshold.

## Capacity limits

- The nested presenter reuses two SHM buffers. It defers another submission if both are busy.
- A parent dispatch accepts at most 1,024 input events. Overflow closes the nested session to avoid stuck keys.
- Pointer routing tracks up to 32 simultaneous buttons. Releasing a grab clears held state.
- The native presenter uses two scanout buffers and waits for page flip confirmation.
- IPC accepts 32 concurrent connections, 32 queued messages and four pending replies per connection.
- A command occupies at most 8,192 bytes. A slow subscriber can reconnect for a fresh snapshot.
- Each capture session can retain four images. Pending Wayland frame requests do not occupy image slots.
- The compositor and CLI each limit one encoded screenshot to 16 MiB, including the final PNG chunk.
- A raw snapshot uses four bytes per pixel until encoding finishes or the worker cancels the request.
- Four virtual outputs can request frames together. Revocation invalidates old requests even after sharing restarts.
- Clipboard history retains at most 32 entries, 4 MiB each and 16 MiB overall.
- On Linux with glibc, removing at least 4 MiB through clear or stricter settings requests heap trimming.
  Library tracing confirmed three requests across a limit reduction, a clear and a switch to text only.
  Automatic eviction made no requests. The test checks that the active selection survives.
- X11 clipboard exports use at most four transfers. Large pastes wait for each 64 KiB chunk to be consumed.
- Destroying four waiting X11 windows closes all four Wayland writers within the test's one-second deadline.
- The next paste succeeds. A stalled X11 save also expires without adding a partial history entry.
- The clipboard handles 64 X11 events per dispatch. A 257-request test checks that the final reply arrives without further input.
- `bash scripts/headless x11` tests Wayland text, images, restored entries, focus loss, disabled history and separate primary selection.
- Each new X11 copy replaces the previous request window. Stale replies cannot complete a later transfer.
- X11 imports check the 4 MiB limit even without an incremental size hint. Truncated transfers never enter history.
- Private session-lock tests interrupt incoming and outgoing X11 transfers. They check access during lock and recovery after unlock.
- Old Wayland offers for X11 and restored copies cannot read bytes after focus loss, replacement or unlock.
- Switching windows within one client preserves its offer. An empty workspace denies requests from both sides.
- XWayland can associate a window before its first buffer arrives. A remap test verifies automatic focus after drawing.
- The same test switches to Wayland before drawing and checks that the late frame cannot reclaim clipboard access.
- The full-size workload retains six old Wayland offers through eviction and clearing to measure compositor memory use.
- Changing the X11 owner in the background cannot replace the saved foreground selection across a lock.
- The X11 manager waits for the final chunk before acknowledging a save. Canceled transfers and unsupported targets fail.
- The UTF-8 test checks both charset capitalizations with and without a space after the semicolon.
- Restoring identical text from those X11 targets offers all four spellings and keeps one history entry.
- With history disabled, disconnecting the Wayland source releases the X11 selection after pending pastes finish.
- A live 4 MiB Wayland paste into X11 matches every byte and leaves history empty.
- Private `wl-copy` and `xclip` checks covered one byte below, at and above 64 KiB and 4 MiB.
  Both 4 MiB plus one byte attempts failed without delivering partial data. The next valid paste succeeded each time.
- A private Xlib check paused a 4 MiB paste at the first chunk and stopped `wl-copy`.
  The receiver got every byte. Later `xclip` requests for `TARGETS` and `UTF8_STRING` failed as expected.
- Four concurrent IPC searches can share stored bytes. Each snapshot stays alive only during its search.
- A lock cancels pending history results and compositor clipboard transfers. Previously delivered bytes cannot be recalled.
- Configuration limits plugins to 16. The compositor tracks at most 256 direct application children and 256 launch groups.
- Linux keeps up to 256 empty stdin pipes for 30 seconds to match Wayland clients after launcher exit.
- Output count is bounded at four. These limits do not cap memory allocated by client applications.

## What the tests establish

The virtual seat test booted Linux 6.8.0-155-generic with vkms in a headless QEMU guest.
A real DRM lease, page flip, guest evdev devices, Wayland input and CRTC teardown passed.
The guest checks both inherited evdev descriptors for close-on-exec and nonblocking mode.
An additional test plugin counted its own evdev descriptors after launch.
It inherited two descriptors at `c11a14d` and none after the fix. Keyboard and pointer events still reached the Wayland client.
The tests do not establish physical GPU behavior, external lease provisioning, hotplug, VT switching or real device compatibility.

The private login test uses Sway's headless backend, Pixman and the packaged settings bridge.
It calls the display service over an isolated bus and checks a change from one to two outputs.
Another test saves two vertical outputs, switches temporarily to one and restarts the private desktop.
The settings service restores both outputs from the original file with mode 0600.
Waybar and Fuzzel render on a virtual output with hardware-dependent modules excluded.
Another package check drove Fuzzel 1.9.2 through its four placement menus on a private headless Sway seat.
The temporary application directory contained one entry for a wrapped `weston-simple-shm` client.
Escape cancelled launch. A second run preserved an argument containing spaces and placed the client on workspace 3.
The right half measured 640×720 at (640, 0).
Selecting `notes&docs` kept the fullscreen client at (430, 75) with size 610×480.
Unlocking expanded it to 1280×720. The right-half check used a temporary fixture.
The Linux interactive suite now repeats the custom-region check after the original launcher exits.
It waits for the launcher to be reaped before opening the Wayland connection.
Only the isolated test process adopts the detached client. No external desktop applications appear in its menu.
Waybar runs the packaged workspace helper against the private IPC socket.
The test checks panel pixels across workspace switches and sharing changes, including restoration of the original display.
A private StatusNotifierItem registers a tray icon and disconnects. The tray returns to its original pixels.
The virtual pointer clicks Waybar's workspace label. Fuzzel selects workspace 3 using the private keyboard.
Super+0 selects workspace 10. Super+1 restores the initial label pixels and active workspace.
Service doubles cover radio, audio, authentication, suspend sequencing and missing services.
The notification test ran with Ubuntu's Mako 1.8.0 extracted under a temporary directory.
It checked the shipped plugin command, replacement by notification ID and removal from the virtual display.
The private notification bus name disappeared when the test desktop exited.
The harness allows the bus to finish processing disconnects. It retries a missing portal owner during backend replacement.
The screenshot helper saved a 2560×720 desktop and a 4×1 selection spanning the two outputs.
The test validates PNG dimensions and private file permissions with scripted selection and notification helpers.
The real slurp client also selected a 200×80 region across two differently colored outputs.
The PNG matched the original pixels after the selection overlay closed.
Escape returned no coordinates. Both paths released the pointer and restored keyboard focus.
An application menu kept its grab below the selector and accepted pointer input again after selection.
Clicking outside the menu then dismissed it.
The private Sway suite also sends the packaged Print and Shift+Print shortcuts through the nested seat.
Dragging from (600, 100) to (700, 180) in the parent saved a 201×81 region across two virtual screens.
The region and full-screen PNG files matched direct captures. Escape produced no file or notification.
Cancellation and invalid regions produced no files or success notices.
Simulated disk exhaustion left the previous screenshot intact and removed the partial file.
Display settings tests cover failed writes, rejected configurations and failure to replace the saved layout.

The X11 shortcut test uses the login profile's layout, initial focus settings and Super+C binding.
It waits for XTerm to gain focus automatically and copies UTF-8 text followed by a PNG.
It sends Super+C through the virtual seat and waits for Fuzzel to appear.
Selecting the older entry replaces the image owner. An independent xclip request verifies the original text bytes.
When installed, wl-paste verifies the same bytes after its Wayland window gains focus.
The `e6d7ccb` package passed six consecutive runs with both clients.

The package passed all 14 interactive tests and all 78 session checks with a temporary Mako executable.
A separate harness ran all 22 private XWayland tests against the extracted executable.
Two additional tabbed sessions checked 32 text and PNG transfers with automatic focus and no IPC focus commands.
GTK 3, GTK 4, Qt 5 and Qt 6 X11 clients exchanged text and PNG images with wl-clipboard.
GTK stored text and images immediately before exiting. Both remained available after exit.
The GTK 4 client offered a `GdkTexture` so X11 clients could request `image/png`.
The test verified text and three images after the client completed `store_async` and exited.
An additional 538,655-byte JPEG matched in both directions and after restoration.
Stopping the private XWayland server removed its windows. Wayland could paste the imported text and make another copy.

The wl-clipboard test uses a separate runtime directory. It explicitly focuses each temporary helper window via IPC.
It copies, searches, restores and pastes multiline UTF-8 text and a PNG from the test compositor.
After restoration it requests the original UTF-8 type, plain text and `UTF8_STRING` and compares the bytes.
The interactive test opens the clipboard menu while the active selection contains a PNG.
The private keyboard sends Super+C and Escape before the search test. The PNG remains unchanged.
The sample contains an embedded NUL byte. Fuzzel displays a visible symbol in its place.
The test compares the restored bytes with the original, including the NUL.
Cancelling full-text search preserves the PNG. A second search finds a suffix beyond the visible preview.
The test selects that match and checks the complete text with wl-paste.
Interactive authentication, actual suspend, physical power management and a login-manager installation require separate testing.
A lock inside a nested window only protects PickleDE content.

The stream test uses a private PipeWire daemon with no hardware providers, a portal frontend double and the wlr backend.
A GStreamer receiver checks every pixel of a 1280×720 raw frame.
With swaybg installed, the first output is red and the selected second output is blue.
Without swaybg the test checks a black frame on the only output.
The test revokes access while the receiver runs. It checks node removal and replacement of the backend bus owner.
On Ubuntu, xdg-desktop-portal-wlr 0.7.1-1build2 sent success followed by an extra `UnknownMethod` reply.
A private bus trace showed identical reply serials for each pair during `CreateSession`, `SelectSources` and `Start`.
The bus rejected the duplicate replies. The successful calls returned a working stream.
The backend sends its output list to a scripted chooser. A declined request leaves the private graph unchanged.
The next request checks the selected output's position, dimensions and pixels.
After the receiver exits, the test verifies that only the original nodes remain.
A new stream survives an unchanged output configuration and a rejected output count.
Changing the display dimensions removes the stream, replaces the backend and clears the sharing indicator.
When installed, the real desktop portal then takes over the frontend name on the same isolated bus.
It reads the packaged ScreenCast selection and uses the wlr backend for a new request.
The test checks the public response signals and the peer of the file descriptor returned by `OpenPipeWireRemote`.
The public session requests process-lifetime selection only. Closing the session removes its stream node.
The installed portal 1.18.4 also received duplicate replies from wlr 0.7.1. The private bus rejected those duplicates.
The private bus has no RealtimeKit service. The scripted cancellation can produce a missing-output diagnostic.
An isolated test runs the default chooser command `slurp -f %o -or` with a virtual pointer and keyboard.
Clicking the second monitor returns `HEADLESS-2`. Escape cancels without selecting a monitor.
A fresh chooser also accepted a second click at the same location without any intervening pointer motion.
A separate package check replaced the scripted chooser with the wlr backend's default command.
It ran nested under headless Sway with Pixman. A temporary helper used only the private host's verified socket.
Escape declined the first request without creating a PipeWire node. A right click selected an output in this version.
Selecting the second output delivered the expected blue frame. Revocation and resizing removed the nodes.
The public portal also returned the selected monitor position and a connection to the private PipeWire instance.
This manual headless check used temporary test code outside the regular suite.
Two runs timed out during output selection before resizing. The exact cause remains unknown.
An isolated chooser that exited immediately reproduced a misleading wait for a missing overlay.
The interactive harness now processes D-Bus replies while checking the overlay on each display.
It gives the request, input, dismissal and response one four-second deadline.
An early response reports its code and stage before the test sends any input.
The final fixture kept the same virtual input devices and monitored an image strip across both displays.
It checked that the chooser disappeared after each selection. Five consecutive runs passed with the packaged executable.
The Linux suite now includes an automated run with the real chooser under a private headless Sway host.
It uses the packaged Super+Shift+P binding during active capture.
The test waits for the permission flag to clear, the stream node to disappear and the backend to restart.
It cancels the session menu once and verifies that sharing stays disabled.
It opens the menu again and selects Allow sharing before the next request.

At `83b4cee`, the native-input run failed during private Sway startup and again during session menu dismissal.
The first failure lacked a child status. The second followed Escape, before the next SelectSources request.
All five interactive checks passed on an isolated rerun before further changes.
These failures did not establish the cause of the earlier selection timeouts.
The host check now probes the socket on waking and distinguishes child exit from socket timeout.
On failure, the harness reports the longest poll gap or the timing of each input round trip.
The menu check rejects transient blank frames and requires a row from the packaged Fuzzel palette.
The test confirms both original backgrounds before opening the menu and after dismissal.
Each readiness poll passes the remaining time to its commands and rejects late success.
A simulated 4.1-second response previously passed the four-second check.
After the full suite, two more native-input runs passed all five interactive tests each.

The test submits the backend request asynchronously and checks a strip on each output before sending input.
Both halves now come from a single 2560-pixel scanline to prevent combining different frames.
Alternating one-sided changes do not trigger input. Five consecutive private chooser runs passed with this check.
The test checks that both strips return to their original pixels after the chooser closes.
It also removes and restores the second output without moving the pointer.
Before the fix, the pointer stayed at x=1279 and selected the first output after restoration.
The nested host now retains the original pointer position and scales it to the current desktop.
This wrong-output regression was reproducible. The earlier timeouts did not include enough information to attribute them to it.
Two Wayland clients also reproduced a lost first click after pointer leave without a button release.
The nested compositor now cancels the stale grab and keeps keyboard focus until a new click.
Browser prompts remain unverified.
The SHM-only backend supplies both format identifiers for [the xdpw 0.7.1 startup check](https://github.com/emersion/xdg-desktop-portal-wlr/blob/v0.7.1/src/screencast/screencast.c#L176-L193).
It exposes no DMA-BUF allocator. Only the configured portal process sees screencopy.

XWayland tests exercise a synthetic Steam launcher, transient dialog and game identifier.
XKB may warn about unavailable multimedia key names. The child can report a closed connection during compositor shutdown.
A temporary launcher started a separate process session and exited before the Wayland client connected.
The private keyboard opens both packaged launch menus with Super+D and Super+Shift+D.
Escape dismisses each menu without starting the test application.
Originally the window appeared unlocked on workspace 1. The updated build restored the lock on workspace 3.
The fullscreen client stayed within its 610×480 region until explicitly unlocked.
Regression tests cover output removal while waiting and a second client after unlocking and moving the group.
One check keeps the output lock between windows from a running launch despite a conflicting rule.
Another follows a live launcher above a nested process group without stopping at its leader.
Actual Steam, GPU-accelerated games and detached clients that replace stdin remain unverified.
See [settings integration](settings.md) for GNOME panel coverage and limitations.

All 27 panel launch entries on the Ubuntu 24.04 test host matched the packaged inventory.
All 25 external panel provider packages were present in the local APT index.
The package test checks dependency metadata. It does not install providers or assert full GNOME Shell compatibility.
