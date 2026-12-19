# Desktop speed and memory

The measurements below use private Linux displays and cover specific workloads.
The original runs used CPU 2, nice 19, idle CPU and I/O scheduling, one build job and one test thread.
The original release samples used all Cargo features. The X11 clipboard release builds used default features.
Each paired comparison used the same logical CPU and workload for both versions.

## Settings that affect memory

| Control | Effect |
| --- | --- |
| Wallpaper → Solid theme color | Releases the built-in wallpaper texture. Lock and blank frames still hide desktop content. |
| Layout → Login resolution | Adjusts the virtual output size at the next login. The 1080p preview keeps its fixed size. |
| Startup apps → X11 compatibility | Turning this off skips XWayland at the next login. Keep it on for legacy clients. |
| Applets and Startup apps | Empty lists skip the login helper. Each selected application can add a resident process. |
| Panel → Usage | CPU, RAM and Disk run inside Waybar. They start disabled and report system usage. |
| Panel → Desktop shortcuts | The optional lower row runs in the existing Waybar process. |
| Clipboard | Set a 0–16 MiB limit or keep only text. A zero limit skips history reads. |
| Settings | Reopening Settings brings back the existing window. Use `--new-window` only when you need another copy. |

The resolution picker estimates the size of three 32-bit buffers per output.
The nested session can use one offscreen image and two shared presentation buffers.
At 1280×720 these hold 10.5 MiB. At 1920×1080 they hold 23.7 MiB. At 3840×2160 they hold 94.9 MiB.
The estimate excludes applications, wallpaper and parent compositor memory. Actual resident and shared memory vary.

## Reproduce the samples

Build once, then run these commands separately from the repository root.
The runners use temporary profiles and independent buses. They leave running sessions alone.

```bash
bash scripts/low-priority cargo build --locked --offline --release --all-features
bash scripts/headless desktop
bash scripts/headless desktop-nested
bash scripts/headless desktop-x11
bash scripts/headless desktop-settings
bash scripts/headless desktop-launcher
bash scripts/headless desktop-capture
CARGO_TARGET_DIR="$PWD/target" bash scripts/headless measure
```

`desktop` samples a 1920×1080 compositor, Waybar, tray, workspace monitor, wallpaper and settings bridge.
It reads proportional set size (PSS) from each process's Linux `smaps_rollup` and sums the values.
PSS divides shared pages among processes. Other running programs can therefore change the results.
The parent compositor, test bus, measurement driver, login applications, device services, authentication and notifications are outside this total.
`desktop-nested` adds a private software Sway parent and reports its memory separately.
`desktop-x11` includes an idle software XWayland server without X11 applications.
Resource counters exclude display refresh latency and physical hardware.

## Startup and memory on 2026-12-13

These individual samples show the changes during development.
Visibility means the test observed both a wallpaper pixel and a Waybar pixel.
The clock starts before launching the compositor. It includes process startup and scheduler delays.

| 1080p desktop sample | Processes | Idle PSS | Visible |
| --- | ---: | ---: | ---: |
| Original workspace helper and swaybg (`94ae6a0`) | 8 | 96.4 MiB | 913 ms |
| Native workspace helper (`df4430b`) | 6 | 88.7 MiB | 750 ms |
| Compositor wallpaper (`26b4d25`) | 5 | 61.9 MiB | 368 ms |
| Releasable built-in texture (`aea14bc`) | 5 | 63.3 MiB | 335 ms |

The last sample recorded 56.2 MiB with solid color on both the first and third wallpaper cycles.
Each of these idle intervals lasted three seconds. No process gained a full CPU tick during those intervals.
The clock resolution was 100 ticks per second. Short samples can miss periodic activity.

Two nested runs at `097ef4b` measured 70.7 MiB with XWayland and 65.1 MiB without it.
XWayland accounted for about 5.5 MiB of PSS on its own. Applications, drivers and shared libraries affect this difference.

At `856bf31`, two rapid Settings launches produced one window.
Reopening it from another workspace took 223 and 171 ms across two runs.
An explicit second window increased desktop PSS by 43.1 and 43.2 MiB respectively.
The test also closed both windows and opened a fresh one.

## Opening applications

Three private sessions alternated launcher paths. Each method opened Fuzzel nine times in total.
The timer includes starting the CLI, launching the application menu and detecting its border and background.
The test samples pixels at intervals of at least 20 ms. It verifies that each menu exits before the next trial.

| 1080p application menu | Median time until detected | Median desktop PSS above idle while open |
| --- | ---: | ---: |
| `exec picklede-tools launch` | 199.1 ms | 13,567 KiB |
| `launcher` | 104.6 ms | 5,764 KiB |

The direct path skips the waiting Python process. Both paths retain the application launch prefix.
The placement menu still uses the helper to collect the user's choices.

## Reopening Settings

The `desktop-settings` workload switches away from a visible Settings window five times per run.
It checks that each launch restores the same window, workspace and keyboard focus.
Child CPU includes the launcher and its CLI commands. It excludes the compositor and existing GTK process.
Elapsed time includes delays at idle priority. These medians cover 15 launches per version.

| Launcher | Elapsed | Child CPU |
| --- | ---: | ---: |
| Original script at `0d81f79` | 178.0 ms | 109.6 ms |
| Defer GI and desktop imports until a new window is needed | 87.5 ms | 70.5 ms |

Three subsequent runs alternated the two launch methods on the same desktop.
Both restored the same window 15 times each. The first double click opened only one window.

| Paired reopen method | Median elapsed | Median child CPU |
| --- | ---: | ---: |
| `picklede-preferences` with deferred imports | 121.9 ms | 71.3 ms |
| `picklede --ctl preferences` | 10.7 ms | 5.3 ms |

The panel uses the second path. The shortcut issues the command within the compositor, without a CLI process.
The timings end when each command returns. They exclude the following focus check and physical display latency.

## Settings bridge subscription

Three paired 1080p runs used the release binary at `441eb6d` with the previous and updated session scripts.
The order was previous/current, current/previous and previous/current.
The new bridge reads the desktop stream directly. This removed one long-running CLI process.

| Median idle PSS | Previous | Direct subscription |
| --- | ---: | ---: |
| Bridge including its helper | 17,857 KiB | 16,011 KiB |
| Measured desktop | 60.1 MiB | 59.0 MiB |
| Process count | 5 | 4 |

Waybar's share of mapped libraries varied by about 3 MiB between samples.
The desktop total includes changes in shared pages across all four remaining processes.
No process gained a full CPU tick during these three-second idle samples.

## Built-in wallpaper storage

Both bundled images cover the full canvas. The build verifies every pixel is opaque before dropping the alpha channel.
The worker decodes RGB directly into Pixman's backing storage. It never creates a second RGBA copy while decoding.
One 1920×1080 texture now uses 6,220,800 bytes, down from 8,294,400 bytes at `d6b9ec4`.
All six framebuffer checksums matched across three release runs with each format.
The test covers both wallpapers at 1920×1080, 1280×720 and 900×1080.

For smaller screens the worker now crops and scales the source once before sending it to the compositor.
This path runs only when both dimensions fit and the native texture needs less memory than the RGB source.
The worker briefly holds both images. It releases the original mapping before delivery.
Switching wallpapers also keeps the previous image visible until its replacement arrives.
Larger outputs and allocation failures retain the packed source.

The following samples use Nightfall. Each value is the median of three release runs with 12 redraws per run.
The workload clears the target and draws the entire wallpaper. It excludes other surfaces and display transfers.

| Output | Retained bytes | CPU per redraw at `e0c49a7` | CPU per redraw after preparation | One-time worker CPU |
| --- | ---: | ---: | ---: | ---: |
| 1920×1080 | 6,220,800 | 3.43 ms | 3.25 ms | 12.0 ms |
| 1280×720 | 3,686,400 | 24.41 ms | 0.49 ms | 37.2 ms |
| 900×1080 | 3,888,000 | 1.59 ms | 0.59 ms | 14.8 ms |

The 1080p path stayed unchanged. Its small timing difference illustrates run-to-run variation.
Daybreak at 720p also dropped from 24.45 ms to 0.50 ms.
The test compares each frame against a render from the original image, including an odd 841×713 crop.

## Frame requests on an unchanged surface

One private Wayland client requests a new frame immediately after each callback for half a second.
It keeps the same pixels. The release test checks the callback count and three requests made on one commit.
Linux `schedstat` records compositor main-thread CPU time. The reported rate counts callbacks, not physical display refreshes.

| Scheduling | Callbacks per second in three runs | Main-thread CPU time |
| --- | --- | --- |
| Immediate reply (`9269fa9`) | 24,992, 26,152, 24,756 | 331.86, 332.22, 330.44 ms |
| One shared timer when needed | 59.8, 59.6, 59.8 | 4.82, 4.89, 4.80 ms |

Ordinary idle desktops do not generate this workload. An application can also commit pixels without waiting for a callback.
The server handles those commits and incoming input immediately.

## Workspace switches and small updates

The nested sample alternates between two empty workspaces 48 times.
It measures compositor main-thread CPU time using Linux `schedstat`, including asynchronous Waybar updates.
The CLI column measures elapsed command round trips. It includes creating a separate process for each command.
The private parent test compares three panel captures against the compositor after buffer reuse.

| Implementation | Runs | CPU for 48 switches | Median CLI time |
| --- | ---: | ---: | ---: |
| Full frames (`17ee783`) | 3 | 823.7 ms | 21.06 ms |
| Direct framebuffer access (`24fde8a`) | 3 | 699.5 ms | 16.07 ms |
| Surface damage (`c570b1f`) | 2 | 87.5–92.2 ms | 12.06–12.13 ms |
| Track rows in both parent buffers (`5c8615b`) | 1 | 32.7 ms | 11.35 ms |
| Paired row uploads (`2b3edb4`) | 3 | 22.28 ms | 9.023 ms |
| Paired mapped uploads | 3 | 17.68 ms | 9.027 ms |

Three-run rows use the median of the individual runs. The two-run row shows the range.
This workload exercises a small panel change. Switching between full-screen videos can still require complete repaints.
The last two rows alternate the previous and updated builds. The samples include the workspace indicator repaint.
The first unpaired runs showed a 1 ms increase in CLI time. The paired runs did not reproduce it consistently.

The parent and child now map the same sealed-size presentation buffers on Linux.
The compositor's PSS includes its share of these pages. The parent's share drops accordingly.
Across the three paired samples the median combined idle PSS was 96,528 KiB before and 96,371 KiB after.
These small differences fall within observed variation. The two mappings share the same storage.

The cursor test uses two Wayland tabs and an 8×18 update near the bottom of a 1280×720 output.
It alternates shared buffers, checks every release and frame callback, and compares the final framebuffer with a full redraw.
Each run warms up eight updates and measures 64 more. The client and server share the measured thread.

| Release test | Median thread CPU per update in three runs |
| --- | --- |
| Repaint the tab strip on every commit (`949f958`) | 691.5, 780.8, 689.7 µs |
| Keep unchanged headers (`aca7616`) | 39.5, 38.1, 38.2 µs |

The distant damage test changes two 8×18 patches near opposite corners of a 1280×720 Wayland surface.
It warms up nine updates, times 64 more, checks all frame callbacks and compares every final pixel.
The client and compositor share the measured thread. These numbers exclude copying to a parent or display.

| Release test | Median thread CPU per update in three runs |
| --- | --- |
| One bounding rectangle (`2a5f748`) | 515.5, 517.2, 525.6 µs |
| Keep up to eight separate regions | 34.3, 33.4, 36.6 µs |

Overlapping regions merge so translucent content blends once. Heavily fragmented updates fall back to a bounding rectangle.
The nested output tracks missed regions separately for each shared buffer.
On systems without sealed mappings, row writes still cover 276,480 bytes for two separated patches at 1920×1080.
Initial frames, deferred updates and locking still use a full upload.
Native scanout tracks up to eight rectangles per buffer. It copies only their columns, respecting the hardware row pitch.
The virtual KMS test reads both scanout buffers after four individual pixel changes and two separated pairs.

### Nested buffer copy cost

`headless_workload_nested_uploads` measures thread CPU for copying pixels into one warm 1920×1080 presentation buffer.
It excludes rendering, IPC, parent composition and display refresh. Every case compares all pixels after the timed loop.
Values are medians of three release runs. Small rectangles repeatedly touch the same cache lines.

| Update | Bytes at `65e9e76` | Bytes mapped | Previous CPU | Mapped CPU |
| --- | ---: | ---: | ---: | ---: |
| 8×18 caret | 138,240 | 576 | 9.40 µs | 0.048 µs |
| Two distant 8×18 changes | 276,480 | 1,152 | 25.11 µs | 0.118 µs |
| 1920×40 panel | 307,200 | 307,200 | 24.53 µs | 15.50 µs |
| 980×680 window | 5,222,400 | 2,665,600 | 491.67 µs | 407.40 µs |
| Full frame | 8,294,400 | 8,294,400 | 967.42 µs | 1,005.91 µs |

Full-frame results varied between runs. The mapped version also measured 882.66 µs in an earlier three-run series.
The separate nested parent test captures all 64 pixels after each of six single and paired updates.

The debug subscription test at `edbf750` ran 1,024 unchanged checks without windows.
A full subscriber used 98.0 ms of thread CPU. A desktop subscriber used 0.55 ms.
The desktop stream skips unchanged state before JSON encoding. A full subscriber still receives window changes.

The stacked title test used 12 mixed-language titles, including a long title and right-to-left text.
Texture storage fell from 1,657,584 bytes at `5109bf4` to 133,776 at `0616716`.
Both frame hashes matched on the same host. Fonts affect both texture dimensions and pixel values.

## Window switches with a full IPC subscription

`headless_workload_switch_and_query_with_full_subscriber` opens 12 small Wayland windows and one full `watch` connection.
It sends 64 `switch next` commands and queries the state after each change.
Each query must match the subscriber update and show the expected focus.
Ten paired release runs alternated which build ran first.

| Compositor | Median main-thread CPU for 64 pairs |
| --- | ---: |
| Repeat publication checks after commands and queries (`c11a14d`) | 25.21 ms |
| Publish once after rendering and skip read-only checks | 17.79 ms |

The median main-thread CPU time measured with Linux `schedstat` fell by 29.4%.
The test uses direct socket requests. It excludes CLI startup, physical input and display latency.

Waybar uses the smaller `watch desktop` stream. Six paired `desktop-nested` runs alternated which release ran first.
Each run switched between two empty workspaces 48 times on a 1080p desktop.
Both builds used a median of 21.3 ms of main-thread CPU time across those switches.
The median of the per-run CLI medians rose from 9.96 to 10.09 ms.
These timings include CLI startup. All three panel captures matched the parent display in every run.

## Clipboard pastes

The Linux test sends a 4 MiB selection through a 4 KiB pipe to a continuously reading client.
It compares every byte after EOF. Run `bash scripts/headless measure` to include this workload.

In one debug run, fixed sleeps between writes delivered 2,334,720 bytes before the three-second deadline (`0cddcd1`).
Waiting for pipe readiness delivered all 4,194,304 bytes in five runs, taking 9.6–13.7 ms.
These measurements exclude the Wayland roundtrip and any image decoding.

The stalled-reader workload keeps four Wayland writers open after sending partial data.
At `64e181b`, clearing history left the first writer connected beyond the one-second test deadline.
The compositor now shuts down pending reads on clear, stricter limits, text-only mode and lock.
Ten debug runs measured 116–306 µs per group of four across these actions.
The timer stops when all four writers observe disconnection. Scheduling and system load affect these times.

The transfer buffer test appends 60,000-byte chunks up to 4 MiB.
The original vector grew to 7,680,000 bytes on this machine.
The bounded buffer holds all 4,194,304 bytes without reserving beyond that limit.
This measures vector capacity, not process RSS.

## X11 clipboard responsiveness

Three paired release runs used a private XWayland display on one idle-priority CPU.
They compared the previous unbounded dispatcher with the packaged executable at `e6d7ccb`.
An XCB client submitted 48 bursts of 4,096 `TARGETS` requests per run.
It checked every reply before starting the next burst.
A second client queried `clipboard usage` over IPC five milliseconds after each reply.
The table shows medians across runs. The final column sums the three batches of 16 bursts.

| X11 events per dispatch | Median IPC | IPC p95 | Burst time |
| --- | ---: | ---: | ---: |
| Unbounded (`35a3e19`) | 16.03 ms | 37.46 ms | 1.008 s |
| 64 (`e6d7ccb`) | 2.37 ms | 4.22 ms | 1.072 s |

Yielding between batches improved IPC latency and increased total time for this synthetic workload.
The bridge wakes its private window when x11rb may still have buffered events.
This wakeup adds no timer, thread or file descriptor.

### Workspace switching with idle XWayland

Five paired 1080p runs used the private Sway, Waybar and Settings setup from `desktop-x11`.
Each run measured 80 workspace switches over direct IPC, then 80 using the CLI.
The driver waited 30 ms between switches. The table shows median results across runs.

| Build | Idle compositor PSS | Direct IPC p95 | CLI p95 |
| --- | ---: | ---: | ---: |
| Before the clipboard bridge (`9cc0efc`) | 28,583 KiB | 1.73 ms | 11.15 ms |
| Packaged bridge (`e6d7ccb`) | 28,532 KiB | 1.45 ms | 10.92 ms |

Both desktops ran five processes. All ten three-second idle samples recorded zero CPU ticks at 100 Hz.
The measurements exclude the parent Sway process. CLI timing includes starting a new process per switch.

### Live Wayland pastes into X11

Six paired release runs alternated versions on one idle-priority CPU with history disabled.
One Xlib window requested 64 pastes of 4 MiB from a live `wl-copy` source per run.
The client verified every chunk and timed each request through the final empty chunk.
A second client queried history usage five milliseconds after each IPC reply.
The table shows medians across runs, including total compositor main-thread CPU time for all 64 pastes.

| Read per dispatch | Median paste | Paste p95 | Main-thread CPU | IPC p95 |
| --- | ---: | ---: | ---: | ---: |
| 8 KiB (`1ec6709`) | 19.61 ms | 23.89 ms | 563 ms | 1.29 ms |
| 64 KiB (`e6d7ccb`) | 16.73 ms | 21.98 ms | 358 ms | 1.54 ms |

Each dispatch still performs one nonblocking read. The temporary stack buffer grows by 56 KiB.
The 4 MiB limit and four transfer slots stay unchanged.
The same runs checked 256 pastes of 128 bytes. Median paste time rose from 1.14 to 1.22 ms.
For 128 pastes of 65,537 bytes, median time rose from 1.79 to 1.92 ms.
An earlier six-pair comparison at `b781063` measured 545 and 341 ms of main-thread CPU time for the large pastes.
Run `bash scripts/headless measure` for a separate full-size integrity check using the Rust test client.
That client waits between property requests, so its elapsed time includes polling delays.

## X11 clipboard memory

Run `bash scripts/headless measure` on Linux for six 4 MiB copies with identical prefixes.
Each copy crosses from X11 to Wayland and returns to X11 through history restoration.
The test checks every byte and verifies the 16 MiB history limit after each copy.
It reports compositor RSS, peak RSS and descriptor counts. Elapsed time includes test client waits and CLI startup.

The Wayland client keeps obsolete offers through the final measurement.
The test replaces the selection with four bytes before clearing history.
These are median compositor RSS readings from three debug runs per version with `native-input` enabled.

| Data attached to Wayland offers | Warm | Four entries | After six copies | After clear |
| --- | ---: | ---: | ---: | ---: |
| Shared item (`d72663c`) | 23,884 KiB | 40,416 KiB | 48,620 KiB | 48,620 KiB |
| Offer serial | 23,872 KiB | 40,400 KiB | 40,452 KiB | 28,152 KiB |

All samples counted 32 compositor descriptors. Obsolete offers no longer keep copied bytes alive.
The current selection and pastes already in progress can still hold their own references.

Three paired release runs extended this workload to 24 copies while keeping all 24 Wayland offers alive.
Each sample counted 32 compositor descriptors. The table shows median RSS from the packaged executables.

| Build | Warm | Four entries | After 24 copies | After clear | Clear IPC time |
| --- | ---: | ---: | ---: | ---: | ---: |
| `f66351d` | 17,656 KiB | 34,176 KiB | 116,200 KiB | 116,200 KiB | 0.13 ms |
| `e6d7ccb` | 17,792 KiB | 34,312 KiB | 42,600 KiB | 17,816 KiB | 1.83 ms |

The newer build revokes obsolete offers. It also requests heap trimming after clearing large histories on Linux with glibc.
The final four-byte selection still pasted on Wayland after the clear.

Two longer private runs at `e6d7ccb` used xclip to import text, exit and request the bytes from PickleDE.
Each run checked 160 copies in ten batches and queried history usage concurrently.
Each batch ended with 38 or 39 compositor descriptors and three threads.
The driver replaced the active selection with 128 bytes before clearing history.

| Copy size | Compositor PSS after each batch | Peak RSS | PSS after clear | IPC p95 |
| --- | ---: | ---: | ---: | ---: |
| 4 MiB | 34,961–35,182 KiB | 46,732 KiB | 11,620 KiB | 4.67 ms |
| 2–4 MiB | 30,950–38,964 KiB | 49,060 KiB | 11,699 KiB | 3.00 ms |

The clipboard limit counts saved bytes. Allocator reuse changes how quickly the process returns memory to the OS.
Both runs finished with 38 descriptors and three threads.

### Clearing history on Linux with glibc

Wayland readers can leave free pages in allocator arenas after their threads exit.
PickleDE calls `malloc_trim(0)` when a manual clear or stricter setting removes at least 4 MiB of history.
This call checks the whole process heap. Normal copies, pastes and automatic eviction skip it.
It cannot release data still referenced by the current selection, a search or an ongoing paste.

Four paired release runs alternated builds on one idle-priority CPU with private XWayland.
Each cycle filled history with four distinct 4 MiB `wl-copy` selections.
The driver closed each source after capture and checked the bytes through `xclip`.
It then copied 128 bytes, cleared or disabled history, and verified that this selection still pasted.
The driver restored the default limit after disabling history. It sampled compositor PSS after 50 ms.

Each row shows medians from 24 cycles. Clear timing uses direct IPC. Reload timing includes the CLI.

| Action | Previous PSS (`b781063`) | PSS (`e6d7ccb`) | Previous time | Time (`e6d7ccb`) |
| --- | ---: | ---: | ---: | ---: |
| Clear history | 17,704 KiB | 14,687 KiB | 0.89 ms | 1.04 ms |
| Disable history | 15,976 KiB | 13,576 KiB | 8.27 ms | 8.45 ms |

Allocator state affects how much resident memory the process can release.

## Clipboard search

The release test searches one 4 MiB ASCII entry three times in a fresh test process.
One match crosses a 64 KiB boundary, another ends at the last byte, and the last query has no match.
The peak column shows the increase in Linux `VmHWM` after loading the entry.

| Search path | Peak increase in three runs | Elapsed time for three queries |
| --- | --- | --- |
| Lowercase the whole entry (`bb71824`) | 4,224, 4,096, 4,096 KiB | 15.7, 14.9, 12.4 ms |
| Fold blocks and retain a matching suffix | 64, 128, 256 KiB | 10.5, 10.5, 9.2 ms |

Large UTF-8 entries also use blocks. Greek capital sigma needs context, so those entries keep whole-string case conversion.
Very long queries also use that fallback. Invalid UTF-8 may require a separate replacement string.
Resident peaks vary with allocator reuse. These samples exclude the launcher and IPC clients.

## Screenshot peaks

Each release run captured three complete 1920×1080 PNGs after closing Settings.
The peak column is the increase in the compositor's resident high-water mark (`VmHWM`).
The PSS column compares the compositor just before the series with its sample after the third capture.

| Capture path | Peak increase | PSS change | Elapsed time |
| --- | ---: | ---: | --- |
| Full intermediate images (`a6c8919`) | 15,312 KiB | +7,072 KiB | 88, 78, 77 ms |
| Streamed rows (`d193e2c`) | 896 KiB | +136 KiB | 75, 74, 73 ms |

A high-water mark can already include earlier peaks. The difference does not measure every temporary allocation.
PNG size and timing vary with image content. The measurements exclude the CLI process.

The screenshot saver test uses a separate 1920×1080 PNG with uncompressed DEFLATE blocks.
The CLI validates the complete 6,222,423-byte reply. A private notification helper reads the saver's Linux `VmHWM`.
The test checks the saved file byte for byte. These peaks cover only the Python process running `picklede-tools screen`.

| Saver | Peak resident memory in three runs |
| --- | --- |
| Collect the whole CLI reply (`1889542`) | 26,704, 26,580, 26,756 KiB |
| Read blocks up to 64 KiB | 14,816, 14,796, 14,768 KiB |

One eight-second deadline covers the CLI and all reads. A failed transfer removes only its own partial file.

The slow-reader test requests a 2560×720 capture over a small private socket and pauses after the reply header.
Three other clients hold tiny captures. The server must refuse a fifth capture until the stalled transfer finishes.
These debug samples compare process RSS before capture with RSS while a 7,043-byte PNG waits for delivery.

| Raw image lifetime | Additional RSS in three runs |
| --- | --- |
| Through socket delivery (`741709a`) | 7,716, 7,660, 7,716 KiB |
| Through PNG encoding | 420, 420, 420 KiB |

The raw mapping holds 7,200 KiB. Encoding still needs those pixels. A slow receiver only keeps the encoded image.

### Ordinary 1080p screenshots

Six paired `desktop-capture` runs took three screenshots per build per run.
The median of 18 captures rose from 93.5 ms at `c11a14d` to 94.5 ms with bounded encoding.
The slowest capture took 129 ms before the change and 496 ms afterwards.
The next five runs with bounded encoding all finished each capture within 108 ms.
The median increase in compositor `VmHWM` across each three-image series rose from 958 to 1,010 KiB.

### Oversized screenshots

Three paired release runs used one 3840×2160 output and a synthetic RGB image displayed by `swaybg`.
Python's `random.Random(42)` generated each row with `randbytes(3840 * 3)`.
Each run first captured a plain background and a small region of the synthetic image.
The table shows medians for the next full-screen request over the control socket.

| Compositor | PNG bytes sent | Compositor peak RSS (`VmHWM`) | Time through end of reply |
| --- | ---: | ---: | ---: |
| Encode the entire image (`c11a14d`) | 24,898,470 | 130.9 MiB | 874.3 ms |
| Stop encoding at the CLI limit | 0 | 123.3 MiB | 591.7 ms |

The new compositor returned an error before sending any PNG bytes. Both CLIs rejected this image with empty stdout.
The plain 4K image and subsequent 64×64 crops matched byte for byte across both builds.
The 16 MiB limit applies to the encoded PNG. A raw 4K snapshot still occupies 31.6 MiB during encoding.

Three more paired runs sent five requests together for five rounds on the same 4K image.
Four workers captured the image. The fifth request returned `capture busy`.
The driver stopped sharing during rounds one, three and five. All pending captures then returned errors without image data.
The driver checked a small crop after each round. Each compositor returned to one thread and 18 descriptors.

| Storage | Median peak RSS | Median RSS increase after five rounds |
| --- | ---: | ---: |
| Grow the PNG on the heap (`c11a14d`) | 306.6 MiB | 12.1 MiB |
| Bound the PNG in an anonymous mapping | 266.0 MiB | 0.8 MiB |

Each mapping reserves 16 MiB of address space. Dropping it releases the written pages.
Small captures have a cost. Five paired runs timed 256 socket requests per size in each build.
The median of the per-run medians rose from 319 to 329 µs for one pixel.
For 64×64 crops it rose from 484 to 488 µs.
