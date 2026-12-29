# Desktop speed and memory

Start with **Settings → Session health** for the renderer and driver.
Record the backend from the session query before comparing two sessions.
The [Settings guide](settings.md#renderer-and-updates) explains how to change renderers.
For the measurements available for a specific package, check its accompanying `dist/Verification.md`.

## Latency and memory policy

Prioritize the time from an action to the first useful response. Measure
window mapping separately from usable content. Test the first launch in a
fresh profile and repeated operations in the same window. Record the cache
state, input path, renderer, workload, CPU scheduling and any outliers.

- Prepare inexpensive controls and models before the action that needs them
  when this preserves first use. Keep recent state available within a budget
  across ordinary focus, pane and tab switches. Avoid repeated teardown and
  reconstruction. Keep the existing close and exit behavior.
- Size previews for the viewport. Bound heavy buffers, caches and outstanding
  requests. Cancel stale work and process large changes incrementally.
  Keep expensive applications on demand.
- React to events, coalesce bursts and avoid idle polling. Measure settled
  and peak PSS, process CPU time and idle CPU. Separate private allocations
  from changes in shared mappings. Preserve features, report regressions
  and use measurements to decide where to optimize.

## Notification surfaces and screenshot history in 0.1.0-34

Use the same extracted package, software seat and accounting as the
[wallpaper test](#local-wallpaper-memory-in-010-34). Set the test profile's
`clipboard_mib` to 6. Load a 1920 × 1080 RGB PNG made from
`random.Random(217).randbytes(1920 * 1080 * 3)` through the private
light and dark wallpaper keys. This gives large, distinct PNGs and a
known background. Never use real desktop images or a personal clipboard.

1. Check `picklede --ctl clipboard usage` is empty. For i from 0 to 6,
   press Shift+Print, wait for the selection overlay and drag a region
   from (157 + 31i, 142 + 6i) of width 1040 + 6i and height 640. Verify
   a new saved PNG and its dimensions. Dismiss the first notification
   with ×. For the other six click the image to copy, verify the newest
   history entry matches the saved byte count, then close the confirmation.
2. Check history sizes in newest-first order after every copy. Drop the
   oldest expected entries until the retained bytes fit 6,291,456.
   The six copies took the count through 1, 2, 3, 3, 3 and 3. The last
   three occupied 6,168,590 bytes. Dismissal alone saved no history.
3. Open `picklede-preferences --clipboard` and choose **Clear history**.
   Enter activated **Cancel** and preserved the totals. Choose **Clear
   history** again and click **Clear now**. Check zero saved entries and
   bytes, the disabled button, and all seven files' original SHA-256s.
   Paste with Ctrl+V into the GTK test receiver. Every pixel matched
   the last 2,067,728-byte PNG. History stayed empty.
4. Check the initial processes after each action. Inspect the
   `memfd:picklede-notification` mappings of the compositor and notification
   service in the private PID namespace. Each shared buffer is listed
   once below even though both processes see it. The empty queue clears
   the windows and canvas in `rust/notifications/src/display.rs`.

| State | Core PSS (KiB) | Compositor PSS (KiB) | Notifications PSS (KiB) | Shared card (KiB) | History bytes |
| --- | ---: | ---: | ---: | ---: | ---: |
| Before first capture | 45,697 | 33,164 | 2,187 | 0 | 0 |
| First preview | 51,035 | 33,546 | 7,673 | 468 | 0 |
| First dismissal | 50,571 | 33,312 | 7,439 | 0 | 0 |
| First copy confirmation | 53,088 | 35,315 | 7,959 | 96 | 2,010,094 |
| Six copies, all dismissed | 56,124 | 39,278 | 7,559 | 0 | 6,168,590 |
| Cleared, current offer retained | 53,742 | 37,031 | 7,488 | 0 | 0 |
| After paste and receiver exit | 53,758 | 37,043 | 7,488 | 0 | 0 |

Every dismissal removed the card mappings. The notification service
kept about 5.2 MiB more PSS after first use. Clearing saved bytes did not
clear the active offer or reduce PSS by the same number of bytes.
Neither observation alone establishes a leak. After the first dismissal
and the last copy, wait 2.5 s to account for delayed cleanup. In five
2.25 s idle intervals (before capture, first dismissal, six copies,
clear and paste), the four core processes accrued one tick in total,
in the compositor after clear. With seven shots, Shift+Print to overlay
had a 32 ms median and a 34 ms maximum. To a saved file and visible
card it took 204 and 238 ms, including the synthetic selection. These
are short trials on tmpfs with one scale and virtual output.

## Local wallpaper memory in 0.1.0-34

A 4K wallpaper could leave about 60 MiB in worker allocations on glibc
after switching to solid color. The serving compositor now makes the same
256 KiB mmap threshold request as Pic before starting its workers. It skips
the request if any `MALLOC_*` or `GLIBC_TUNABLES` setting is present.
The policy applies to this process's allocator and can affect other large
allocations in the compositor. No environment variable is exported, and
the launcher, CLI, workers in separate programs and system settings keep
their allocation policy. The active picture remains ready to draw.

Run the [private File Manager and Pic seat](validation.md#file-manager-transfer-prompts)
with XWayland disabled, one 1920 × 1080 software output, GTK Cairo, Cinder,
one CPU at nice 19 and idle I/O. Use the private keyfile settings backend
for both apps and the desktop. Create a solid #135987 3840 × 2160 RGB
PNG called `A 01#圖.png` on tmpfs. Select it in File Manager, press Space,
wait for the title and pixels, press Ctrl+B and confirm. Check both
background URIs and zoom mode. Close the apps, verify the original
processes and sample a central 12 × 12 region on the desktop.

For three cycles set the disposable desktop override to solid, reload,
verify #1c1a19, then clear the override, reload and verify the picture.
Measure time from writing the cleared override to the matching crop,
including reload, IPC, capture and polling every 25 ms. Finish on solid.
Check original bytes and no extra process after each cycle. Use
`/proc/PID/smaps_rollup` for proportional set size (PSS) and inspect
large compositor mappings in `smaps`. Allow 840 ms after closing the
apps, 380 ms after the 500 ms solid switch and 760 ms after each
restored picture. Check CPU ticks over 2.4 s on the last picture and
the final solid color at 100 ticks/s.

Two seats per revision in order -33, -34, -33, -34. The first -34
compositor was the staged binary, byte-identical to the one in the
archive. The last seat used the extracted archive. The baseline was
the released -33 package. Core means compositor, panel, notification
service and settings bridge. All PSS figures are in KiB.

| Version | Login core | After Pic | Last picture | Final solid | Compositor on solid | Sampled compositor peak during restores | Final picture / solid CPU ticks |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| -33 first | 37,949 | 55,382 | 110,138 | 102,058 | 90,632 | 98,687 | 0 / 1 |
| -34 first | 40,094 | 49,769 | 49,988 | 42,169 | 30,506 | 59,004 | 0 / 2 |
| -33 second | 40,029 | 55,595 | 110,377 | 102,281 | 90,762 | 98,822 | 2 / 1 |
| -34 second | 36,585 | 51,720 | 51,948 | 42,387 | 30,651 | 59,682 | 0 / 1 |

The paired reduction at final solid color was 59,889 and 59,894 KiB
(about 58.5 MiB). The two anonymous 30 MiB regions from -33 disappeared.
Both versions still mapped two 8,100 KiB shared frame buffers and a
private region of about 8,104 KiB at that point. Shared frame PSS varied
at login. The parent compositor is outside the totals. Samples every
40 ms can miss short-lived allocations. These figures describe repeated
4K picture changes on this software seat, not a saving on every login.

Across six restores per version the median / nearest-rank p95 time
to the first matching pixels was 373.5 / 387 ms on -33 and 424.5 /
471 ms on -34. A separate test of Space in a 10,000-entry folder also
showed slower first pixels on -34. Ten new Pic processes on one fresh
seat per version gave 280.5 / 393 ms and 395 / 432 ms. The first seven
-33 launches and the first three -34 launches were in the 264–286 ms
range. Later launches reached 393 and 432 ms respectively. Both versions
measured zero Pic CPU ticks over ten 920 ms idle intervals. Median
settled Pic PSS was 32,267.5 and 32,883 KiB.

Repeat on four fresh seats per workload in order -34, -33, -33, -34,
six operations per seat, one CPU with idle scheduling. Use the same
image checks and normal OS cache. For wallpaper sample PSS outside the
timed interval, wait 220 ms after verifying solid and 320 ms after
verifying the image. Sum compositor process user and system ticks from
`/proc/PID/stat` across each restore. For previews, close Pic 210 ms
after returning to the original image instead of waiting to measure
idle. Measure process ticks at the first matching crop and after that
210 ms interval. CPU time excludes the parent, IPC clients and test
driver. Values have 10 ms resolution. These are small sequential trials
on a shared machine, not a hardware frame-time benchmark.

| 4K restoration, 12 changes each | -33 median / p95 | -34 median / p95 |
| --- | ---: | ---: |
| Reload to matching pixels | 349.5 / 398 ms | 358.5 / 402 ms |
| Compositor CPU | 155 / 190 ms | 165 / 200 ms |
| Compositor PSS after restore | 99,143.5 / 117,168 KiB | 38,551.5 / 39,047 KiB |

The second trial reduced the difference in wall time to 9 ms at the
median. The extra 10 ms of median compositor CPU time equals one tick.
Allow for some additional work on an explicit wallpaper change. The
memory difference was much larger and repeated across seats. No new
idle worker, timer or per-frame processing was introduced.

| Preview measure, 12 launches each | -33 median / p95 (ms) | -34 median / p95 (ms) |
| --- | ---: | ---: |
| Space to mapped Pic | 202 / 210 | 201 / 348 |
| Space to matching pixels | 269.5 / 290 | 272.5 / 485 |
| Right to second image | 136.5 / 145 | 142 / 259 |
| Left to first image | 113 / 130 | 118.5 / 207 |
| Compositor CPU to first pixels | 20 / 30 | 20 / 30 |
| Pic CPU to first pixels | 145 / 150 | 140 / 260 |

The first four -34 previews in the reversed trial took 457–485 ms,
including about 260 ms of Pic CPU per launch. The next eight took
253–293 ms and 140–150 ms of Pic CPU. Both archives have the same Pic
binary. The final six launches had a 270 ms median. The earlier -33
trial also slowed down mid-run. The alternating trials give closer
medians but retain slower outliers on -34. They do not establish the
cause or rule out a tail-latency regression.

See the [UI and package checks](validation.md#local-wallpaper-from-file-manager-and-pic).
The [original measurements and control trials](#local-wallpaper-memory-in-010-33)
explain why trimming the heap after decoding was discarded.

## Local wallpaper memory in 0.1.0-33

Use the [same private procedure](#local-wallpaper-memory-in-010-34).

On the first -33 seat, four-process PSS rose from 37,949 KiB at login
to 55,382 KiB after closing the apps. The next three picture readings
were 85,830, 110,133 and 110,138 KiB. Solid color removed the expected
8,100 KiB image. Two private anonymous regions still accounted for
30,436 and 30,420 KiB PSS on the final solid color. The compositor alone
used 90,632 KiB then, and the four processes used 102,058 KiB. No CPU
ticks accrued on the final picture and one panel tick on solid. The
plateau does not establish an unbounded leak.

Two diagnostic runs used the same steps. Asking glibc to trim after the
decode on the worker still left 109,331 KiB on solid. That experiment
was discarded. In another fresh -33 seat, only the private desktop
process tree inherited `MALLOC_MMAP_THRESHOLD_=262144` at launch.
The last image used 50,086 KiB across the four processes, the final
solid color 41,993 KiB and the compositor 30,512 KiB. The two 30 MiB
regions were absent. This test also affected helper allocation behavior.
The [compositor-only test](#local-wallpaper-memory-in-010-34) isolates the change.

## File Manager transfer prompts in 0.1.0-33

Run two independent File Manager processes on the same private Wayland
seat. In one, cut 1,000 local text files from tmpfs using Ctrl+A and
Ctrl+X. In the other, paste into an empty folder. Time Ctrl+V until the
compositor reports the new **Move Here** dialog, checking every 4 ms.
This includes input and query overhead. Allow 89 ms, press Escape and
wait for the dialog to close. Repeat 20 times with 70 ms between cycles.
Check the count in the first and last prompt, the bytes of all 1,000
source files, the empty destination and the return to baseline on exit.

Use fresh 1920 × 1080 seats in order -32, -33, -33, -32. The first -33
run used the staged binary identical to the archive, the second used the
extracted package. Use one CPU, nice 19, idle I/O, Cairo, Cinder, ordinary
OS caches and no XWayland. Sample each process's PSS every 40 ms. Compare
combined PSS before the first paste and after the last dismissal, 420 ms
to settle and another 1.9 s idle. Sum CPU ticks across both processes in
that idle interval at 100 ticks/s.

| Revision and run | Median / p95 ms | Combined PSS before → after (KiB) | Highest single process sample (KiB) | Idle ticks |
| --- | ---: | ---: | ---: | ---: |
| -32 first | 54 / 72 | 57,343 → 61,567 | 32,122 | 0 |
| -33 first | 53 / 57 | 61,633 → 64,961 | 34,117 | 0 |
| -33 second | 58 / 66 | 59,867 → 64,012 | 33,893 | 0 |
| -32 second | 64 / 126 | 61,396 → 64,789 | 34,113 | 0 |

Across 40 prompts per version the median and p95 were 57 and 126 ms on
-32 (48–128 ms), 53.5 and 65 ms on -33 (43–68 ms). Seven slow samples
in the second -32 run account for much of the difference. These trials
show no obvious slowdown from checking the cut sources before asking.
They cannot establish a speedup or predict metadata latency on a cold
disk or a network share. See the [transfer checks](validation.md#file-manager-transfer-prompts).

## Pickle Pic folder navigation in 0.1.0-32

Use the [isolated viewer test](validation.md#editing-while-a-folder-is-being-indexed)
with a 1920 × 1080 virtual output, one CPU, nice 19, idle I/O, Cairo,
Cinder, ordinary OS caches and no XWayland. In tmpfs put two different
1920 × 1080 PNGs first by name, then 9,998 numbered hard links to the
second one. Select the first picture in File Manager and press Space.
Check the focused native window and sample a central 12 × 12 region
until the expected pixels appear. Press Right to scan the folder and
show the second photo, then Left to return with the index already built.

Close Pic between launches. Require the original process identities,
selection and source bytes. Run ten launches per fresh seat in order
-31, -32, -32, -31. These are new viewer processes with the OS cache
left alone. Sample viewer PSS every 40 ms, wait 610 ms after returning,
then measure CPU ticks through another 920 ms and record settled PSS.
Figures exclude File Manager, test clients and the desktop itself.

| 20 launches per version | -31 | -32 |
| --- | ---: | ---: |
| First image in each seat, ms | 267 / 230 | 268 / 264 |
| Window mapped, median / p95 ms | 195 / 248 | 199.5 / 215 |
| Space to first pixels, median / p95 ms | 257 / 339 | 263.5 / 297 |
| Right to next pixels, median / p95 ms | 132.5 / 147 | 134.5 / 141 |
| Left to previous pixels, median / p95 ms | 113 / 146 | 114.5 / 140 |
| Settled PSS, median KiB | 31,943.5 | 32,090 |
| Sampled peak PSS, median / max KiB | 45,402 / 48,153 | 45,340 / 47,756 |
| CPU ticks over 20 × 920 ms idle | 0 | 0 |

In these samples the first image median rose 6.5 ms and settled PSS
rose 146.5 KiB. The range from Space to paint was 230–340 ms on -31
and 255–429 ms on -32. The -32 sample includes one 429 ms
launch. The batches are too small to attribute these differences to the fix.

P95 uses nearest rank. The compositor query and screenshot polling
are included in timings. PSS varies with concurrent use of shared
libraries. Samples can miss peaks. These tests cover enumeration,
decoding and presentation of synthetic files on software seats,
without physical disk seeks or hardware scanout.

In the separate packaged editor workload, viewer PSS was 44,414 KiB
before Edit, 45,068 KiB after opening the tools and 45,249 KiB after
100 strokes. The pasted pixels matched the saved PNG exactly.

## Settings search in 0.1.0-31

Compare extracted -30 and -31 in the
[private five-profile network test](validation.md#settings-search-and-saved-connections).
Use a 1920 × 1080 virtual seat, one CPU at nice 19, idle I/O priority,
Cinder, GTK Cairo and no XWayland. Launch
`picklede-tools settings ip` ten times per seat. Test seats in the order
-30, -31, -31, -30. Close the editor and verify process identities
between launches. Keep normal OS caches. These were new processes in
disposable profiles, not cold boots.

| 20 launches per version | -30 | -31 |
| --- | ---: | ---: |
| First window in each seat, ms | 309 / 351 | 302 / 319 |
| Window mapped, median / p95 ms | 308.5 / 323 | 308.5 / 326 |
| Profile reads plus 70 ms, median / p95 ms | 380.5 / 395 | 381 / 399 |
| Editor PSS after another 600 ms, median KiB | 35,850 | 36,070 |
| Editor PSS after 1.5 s idle, median KiB | 35,913.5 | 36,066.5 |
| Highest sampled editor PSS, KiB | 36,546 | 39,363 |
| Editor CPU ticks during 20 × 1.5 s idle | 0 | 0 |

The first measurement ends when the compositor reports a focused native
window. The second waits for both profile reads, `nmcli` exit and a 70 ms
settling interval. Neither times a hardware frame. P95 uses nearest rank.
Read PSS from `smaps_rollup` and CPU ticks at 100 Hz. Samples exclude
the private service, test driver and other processes. A single -31
sample of 39,363 KiB settled to 36,101 KiB. Sampling twice can miss
short peaks. The late median rose by 153 KiB. Both versions returned
to the original processes after each close. No claim about cold disk,
physical network latency or background CPU below timer resolution.

## On-demand desktop actions in 0.1.0-30

Use the [packaged release](validation.md#failed-file-and-folder-activation)
and -29 in separate 1920 × 1080 private software seats. Keep one
low-priority CPU, Cinder, Cairo, ordinary OS caches and the four native
desktop processes. Omit XWayland, user autostart, real hardware, system bus,
input method and portals. Measurements exclude the parent compositor,
test driver and private D-Bus daemon. The original PID, executable and
start time of **every** process had to return after each action.

Run two passes in the same login. Press Print and cancel. Open the region
selector with Shift + Print and cancel. Save three 350 × 220 regions,
choosing Open, Folder and Copy separately. Close the viewers. Let the
confirmation expire. Cancel **Super + C** and use **Super + Return** to
start Alacritty 0.13.2 with the private shell, then type `exit`. Measure
until the native window has focus or a pixel changes under the selector.
Mapping can precede the first usable frame. Sample PSS 390 ms later.
Measure close until the original processes return, including typing for
the terminal. Read the four-process PSS another 500 ms later.

Each cell gives the two passes in order. PSS is in KiB. Only the first
column of timings is from -29. The remaining columns are from -30.

| Action | -29 start ms | Start ms | Open core | Open helper | Close ms | Closed core |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Print picker | 127 / 124 | 131 / 132 | 36754 / 42807 | 21669 / 21560 | 22 / 24 | 36412 / 42627 |
| Region selector | 29 / 122 | 30 / 32 | 36500 / 42628 | 1359 / 1376 | 23 / 21 | 36501 / 42620 |
| Open → Pic | 201 / 176 | 221 / 202 | 49280 / 49988 | 27883 / 27906 | 30 / 27 | 41968 / 42660 |
| Folder → File Manager | 215 / 222 | 214 / 206 | 49825 / 50013 | 33471 / 35321 | 75 / 72 | 42489 / 42676 |
| Clipboard history | 184 / 202 | 194 / 206 | 43336 / 43587 | 22696 / 22771 | 24 / 24 | 42607 / 42849 |
| Alacritty and shell | 295 / 181 | 306 / 190 | 46413 / 46658 | 108873 / 99828 | 246 / 243 | 42627 / 42852 |

The terminal column includes the shell. The PickleDE terminal launcher
replaced itself. Software graphics in this test can make the terminal
expensive. The optional Ptyra provider and physical
GPU memory were outside this check. No persistent helper was added.

Read the same PSS counters and measure CPU during a three-second idle
interval just before and just after each two-pass workload. One tick is
10 ms of CPU time.

| Process | -29 before | -29 after | -30 before | -30 after |
| --- | ---: | ---: | ---: | ---: |
| Compositor | 24812 | 27922 | 24723 | 27248 |
| Panel | 8973 | 7401 | 7241 | 6941 |
| Notifications | 2073 | 6363 | 2101 | 6326 |
| Settings bridge | 2408 | 2411 | 2334 | 2342 |
| **Total** | 38266 | 44097 | 36399 | 42857 |
| CPU ticks in 3 s | 0 | 1 | 1 | 0 |

The two initial Open timings were higher on -30. Repeat the action
ten times per login on -29, -30, -30 and -29 in order. Open a new 350 × 220
PNG from its notification, check the focused viewer title against the file,
close it after 260 ms and sample PSS 250 ms after the original processes
return. With 20 launches per version, the median and nearest-rank p95
to focus were 169 and 213 ms on -29, 154.5 and 192 ms on -30. The corresponding
times to confirm the filename were 182.5 and 225 ms, then 176.5 and 200 ms.
Median notification PSS after closing Pic was 6,193 KiB versus 6,185.5 KiB.
The short-run slowdown did not recur consistently. A small number of
software-rendered logins cannot establish a hardware speedup.

In another disposable -30 seat use the supplied Sway bindings. Two normal
`picklede-auth` launches without logind returned failure in 12 ms each
and left no process. Its 18 ms `--check` verified the polkit library
only. **Ctrl + Shift + L** took 72 ms to the first confirmed protected
frame. The locked query omitted window data. Screenshot and clipboard
usage requests both failed with zero output bytes. After Print, Super + C
and Super + Return, only the expected lock process had appeared. The four
original processes used 44,275 KiB PSS. The lock process protects its
memory details, so record only the public RSS estimate of 12,148 KiB
separately. No CPU ticks accrued over three seconds. The harness stopped the
private compositor while still locked. The locker reported a broken
pipe after its Wayland socket closed.

No password was submitted. Authentication with a real agent, successful
unlock, post-unlock memory and physical seat recovery remain unmeasured.

## File Manager launches and scrollbars in 0.1.0-29

Use one private software Wayland seat with Cairo, 1920 × 1080, one
low-priority CPU, normal OS caches and a tmpfs folder with 9,999 numbered
text files and one 800 × 480 PNG. Start -28, -29, -29 and -28 in order.
Time the window map and first visible names separately. Select the PNG,
copy its path, move away and open it with Enter three times, closing Pic
between opens. Count File Manager user and system CPU ticks at 100 Hz from
Enter through Pic exit, the listing becoming visible and a 380 ms settling
period. Sample File Manager PSS about every 40 ms. Measure an additional
1.55 s of idle time after a 1.16 s pause at the end of each run.

| Measurement | -28 | -29 |
| --- | ---: | ---: |
| Median File Manager map, two launches | 226.5 ms | 217.5 ms |
| Median first rows | 514 ms | 531 ms |
| Median Enter to Pic map, six opens | 227.5 ms | 204 ms |
| Median Enter to first image pixels | 287.5 ms | 260.5 ms |
| Range to first pixels | 251–439 ms | 235–270 ms |
| Third open in each run | 439 and 433 ms | 235 and 269 ms |
| Median File Manager CPU per open and close | 140 ms | 30 ms |
| Median final File Manager PSS | 43.33 MiB | 43.68 MiB |
| Highest sampled File Manager PSS | 45.43 MiB | 45.00 MiB |
| Idle CPU ticks over both intervals | 0 and 0 | 0 and 0 |

Before changing the scrollbars, the same measurement comparing -28 with
the handler fix alone gave 258 and 257.5 ms median Enter to first pixels.
The third open took 430 and 446 ms on -28, 438 and 411 ms with only the
handler fix. The effect appeared even with 29 files and disappeared after
waiting 3.6 s following selection. A separate pointer test with no image
launch isolated two bursts of work on pointer entry and about two seconds
later. A settings.ini probe alone did not establish the active settings.
Using a private keyfile backend and verifying the actual GTK properties
showed that either disabling animations or keeping the scrollbar visible
removed the second burst. The change is local to overflowing file lists.
No other GTK animations or system preferences change.


Repeat the check without launching Pic. Place 700 small text files in a
single folder. Alternate the old overlay policy at `e42f0dc` and the final
scrollbar policy in the same order as above. After mapping, move outside
the list and wait 820 ms. Count File Manager CPU ticks for the next 1.2 s.
Click once and immediately move away. Count ticks for 3.2 s. Move back over
one row without clicking and measure for another 3 s. Each tick was 10 ms.

| File Manager CPU time | Handler fix only | Final scrollbar |
| --- | ---: | ---: |
| Settled | 0 and 0 ms | 0 and 0 ms |
| Select and leave | 570 and 540 ms | 130 and 130 ms |
| Pointer returns | 570 and 590 ms | 10 and 0 ms |

This targets work after a pointer enters a scrollable list. The 10,000-file
test shows **17 ms more** to the first rows and about **0.35 MiB more** final
PSS in the two new launches. With this small sample these differences alone
do not establish a startup or memory trend. The repeated open and pointer
tests showed fewer CPU ticks. Zero ticks means less than the sampling
resolution. The numbers do not predict physical storage, cold cache, a
direct GPU session or a particular display refresh rate.

## Pickle Pic editing after an unreadable file in 0.1.0-28

Run the -27 and -28 viewers on one private 1920 × 1080 software Wayland
seat with normal caches and one low-priority CPU. Use the same synthetic
1920 × 1080 opaque PNG on tmpfs. Start a new viewer process each time in
the order old, new, new, old, old, new. Time the first mapped window and
the first frame containing the expected centre pixels separately. In each
window press M and Esc three times each. Measure until toolbar pixels appear
and disappear. Count process CPU at 100 Hz during a 1.55 s idle interval
per window. Sample viewer PSS roughly every 40 ms through exit.

| Viewer measurement | -27 | -28 |
| --- | ---: | ---: |
| Median first map, three launches | 173 ms | 179 ms |
| Median first painted image | 271 ms | 254 ms |
| First painted image range | 247–292 ms | 247–266 ms |
| Median Edit, nine trials | 57 ms | 58 ms |
| Median Escape, nine trials | 55 ms | 55 ms |
| Median final PSS | 36.37 MiB | 36.24 MiB |
| Highest sampled PSS | 42.87 MiB | 43.27 MiB |
| Idle CPU ticks across three intervals | 0 | 0 |

At this scale the changes in first map and paint went in opposite
directions. The input measurements include command dispatch, rendering,
polling and screenshot capture. They cannot resolve a one-millisecond
difference in handling a key. These short samples do not establish cold
disk latency, long-term idle cost or hardware performance. No viewer
process was left after closing a window.

## File Manager folder changes in 0.1.0-27

Compare -26 with the File Manager from `685d4f6` in one private 1920 × 1080
software Wayland session. Both used the same compositor before the separate
Escape fix. Pin the whole group to one low-priority CPU. Use a fresh home
and 10,000 numbered text files on tmpfs. Run in order old, new, new, old
with normal OS caches. Time the first mapped window and first visible rows
separately. Select the first file. Calibrate footer screenshots with and
without one extra file sorted last. Alternate creation and removal twice per
launch. Measure from the change to the corresponding footer, including the
existing 220 ms monitor delay. Count File Manager user and system ticks at
100 Hz through 370 ms past the footer change. Sample PSS around every 40 ms
from launch through the updates.

| File Manager measurement | -26 | -27 |
| --- | ---: | ---: |
| Median first map, two launches | 217.5 ms | 208 ms |
| Median first rows, two launches | 440 ms | 456.5 ms |
| Median update, eight changes | 537.5 ms | 481 ms |
| Range across the eight changes | 521–714 ms | 344–632 ms |
| Median CPU time per change | 365 ms | 230 ms |
| Median final PSS | 38.80 MiB | 38.25 MiB |
| Highest sampled PSS | 48.14 MiB | 41.27 MiB |

The first rows took 16.5 ms longer in this small sample. These runs cannot
establish a general startup difference or cold SSD performance. Updates
still enumerate and sort the directory. The new model splice leaves an
unchanged prefix and suffix in place and avoids scrolling to a selection
outside the viewport. The new code adds no polling.

A 1.55 s interval starting 2.13 s after the calibration write with the
pointer over a row was noisy, with 1 and 31 ticks on -26 and 30 and 28
ticks on -27. In a separate run, move the pointer away and
sample every 0.5 s. Both builds did work after selection and in the first
interval after the file changes. Neither recorded further process CPU
ticks over 8.5 s after creation and 4.5 s after deletion. This is a short
settled observation at 10 ms resolution.

## File Manager dual pane in 0.1.0-26

Compared the packaged -25 and -26 executables with 10,000 generated local
text files in one folder. The private 1920 × 1080 Wayland seat used Cairo,
one idle-priority CPU and memory-backed temporary storage. Each run launched
a new process. The first launch used a fresh profile with the normal OS cache.
No disk caches were flushed. These results measure process startup. Cold SSD
reads remain untested.

Run each build four times on separate seats, then interleave four launches
per version on one seat in the order 25, 26, 26, 25, 26, 25, 25, 26. On
each launch, wait for the mapped window and visible left-hand rows. Press
F3 and wait for right-hand rows, then leave both panes idle for 1.55 s.
Switch focus six times with F6. Create a second tab and use Ctrl + Tab six
times to alternate between populated single and dual layouts. Observe the
active address border and listings via compositor captures. Close the tab
and application, then confirm a return to the four-process baseline. Sample
File Manager PSS from `smaps_rollup` roughly every 40 ms. Read user and
system CPU ticks from `/proc/PID/stat` before and after each idle interval.
The clock resolution was 10 ms per tick.

| Median unless specified | -25 | -26 |
| --- | ---: | ---: |
| Fresh-profile map / first rows, one run (ms) | 256 / 534 | 249 / 543 |
| Map, eight launches (ms) | 229 | 236.5 |
| First rows (ms) | 543.5 | 553 |
| First rows, full range (ms) | 490–1,992 | 503–1,394 |
| F3 to second listing (ms) | 363 | 358.5 |
| F6, 48 focus changes (ms) | 64 | 68 |
| Ctrl + Tab, 48 switches (ms) | 94.5 | 88 |
| One pane PSS (MiB) | 41.17 | 38.17 |
| Two panes PSS (MiB) | 49.25 | 47.60 |
| Largest sampled PSS during the workflow (MiB) | 61.43 | 61.62 |
| File Manager idle CPU ticks over eight samples | 0 | 0 |

The increases for mapping, first rows and F6 were small relative to the
variation between runs. The observation loop includes IPC, a 9 ms polling
delay and frame delivery. It cannot establish a few milliseconds of gain or loss. There
were no idle CPU ticks over 12.4 seconds of observation per build. This
does not establish zero cost over a longer period. F3 enumerates a second
listing. Switching existing panes and tabs keeps their state. Drop hints
react only to changes of drag target and reuse the current folder and
visible row metadata. No file scans or new idle timers are involved.

A separate shorter check reversed the version order for four more launches
per version. It collected anonymous PSS after opening each layout, without
the idle and tab phases. In that slower interval, -25 and -26 respectively
had median first rows of 1,191.5 and 1,279 ms, F3 of 866.5 and 890.5 ms,
and F6 of 153.5 and 143 ms. Median anonymous PSS was 21.38 and 21.30 MiB
for one pane, 30.67 and 30.73 MiB for two. Total PSS includes shared pages
whose attribution varied. The lower total median in the table is insufficient
evidence of a memory saving. Across both interleaved checks, mean process
CPU time through the first settled listing was 549 and 560 ms respectively.
These measurements leave room to improve first use. A physical check on
a stable system is still needed before claiming latency parity.

## Automatic GPU recording in 0.1.0-21

On 2026-12-29 the packaged recorder and real `journalctl` added about 4.3 MiB
of proportional memory on a private 1920×1080 nested Pixman seat. No report was
written without an incident. CPU percentages are shares of one logical CPU.

| Median over three runs per mode | Off | On |
| --- | ---: | ---: |
| Desktop CPU, idle with three windows open | 6.98% | 7.32% |
| Desktop CPU, window activity | 34.71% | 34.86% |
| Desktop PSS, idle / active (KiB) | 103137 / 103095 | 107485 / 107407 |
| Desktop RSS, idle / active (KiB) | 233264 / 233264 | 248456 / 248380 |
| Recorder and reader CPU, idle / active | 0 / 0 | 0.21% / 1.15% |
| Recorder and reader PSS, idle / active (KiB) | 0 / 0 | 4375 / 4407 |
| Recorder and reader RSS, idle / active (KiB) | 0 / 0 | 15208 / 15240 |
| Commit to frame callback, p50 / p95 (ms) | 15.93 / 17.02 | 15.76 / 17.05 |
| Callbacks over 16.667 ms, pooled | 73 / 540 | 67 / 540 |
| Missed 60 Hz target including client wakeup, pooled | 271 / 540 | 279 / 540 |

To reproduce, use the [private package session](validation.md) with one idle-priority
CPU, an isolated synthetic journal and the same packaged FM and Pic windows.
Tile them horizontally with a third xdg-shell client. Warm up once. Use the order
off/on, on/off, off/on with fresh recorder starts. For each run take about 3.22 s
idle and about 3.04 s active. Alternate pointer focus between the file list and
image six times, with three navigation or zoom keys per visit. In parallel submit
180 frames paced at 60 Hz on a 640×420 SHM client with 56 changing rows. Measure
from each commit until its frame callback on CLOCK_MONOTONIC. All 1,080 requests
returned. Callbacks measure client responsiveness, not physical scanout or dropped
frames. One active run reached 21.07 ms p95. Small differences are within the
variation of this short, low-priority software test.

Sum per-thread `schedstat` CPU time and read `smaps_rollup` and `io` in the
private PID namespace. Desktop totals cover the compositor, panel, settings
bridge, notifications, FM, Pic and any recorder and journal reader. The parent
seat, input and timing fixtures are excluded. RSS double-counts shared pages.
No-fault runs showed zero report files and zero tracked disk write bytes.
The synthetic journal is small. Real journal history, GPU drivers, refresh
rates and other workloads can change these costs.

A separate synthetic fault and reset following the last run produced a 23,356-byte
JSON report in 10.045 s on private temporary storage. It covered 2,572 compositor
events before and 393 after, 348 samples and no sequence gaps. The two recording
processes averaged 0.10% of a core over that quiet tail and ended at 5,113 KiB
PSS and 15,984 KiB RSS. This measures the full interval, not the peak cost of
saving the report or physical storage latency.

## Screen sharing startup

Keep the configured screencast backend under compositor supervision at login. On
2026-12-29 the normal ordering worked in five fresh private sessions. In a separate
late-start test, a GTK portal request caused D-Bus to start the distribution's wlr
service first. That process was not the compositor's registered child. It could not
see the private screencopy interface and exited. The desktop portal then published
no ScreenCast interface. Loading the registered child 56 ms after a profile reload
gave it the correct bus name, but the already running front end still lacked
ScreenCast 800 ms later. Do not grant all Wayland clients access or restart the
user's portal to save this allocation.

Use the [isolated application seat](applications.md#reproduce-the-private-session)
and `tests/pipewire.conf` with a private `picklede-test` socket. This graph has no
device discovery or realtime scheduling. Use PipeWire 1.0.5, GStreamer pipewiresrc
1.0.5, xdg-desktop-portal 1.18.4, GTK 1.15.1, wlr 0.7.1 and slurp 1.5.0. Bind the
packaged portal configuration, GTK and wlr descriptors, and private D-Bus service
files. Reproduce the two orders with the wlr profile line added using a private
reload, either before portal activation or after the first Settings read. Include
the distribution's wlr D-Bus activation file for the late-start test.

| Stage | Median ms | Nearest-rank p95 ms | Median wlr PSS (KiB) | Median combined service PSS (KiB) |
| --- | ---: | ---: | ---: | ---: |
| Reload to wlr name ownership | 57 | 67 | 1,763 | 3,115 |
| First desktop portal call to ScreenCast version | 188 | 207 | 1,672 | 18,969 |
| CreateSession to first Start response | 623 | 627 | 1,720 | 19,085 |
| CreateSession to first full frame | 783 | 816 | — | — |
| Half a second after revocation | — | — | 1,695 | 19,595 |

The first combined sample covers PipeWire and wlr. Later samples include the front
end, GTK and the permission store. Exclude these services when comparing the four
native processes alone. The different time intervals are not additive. Selection
included a 450 ms wait for the chooser. With five samples, p95 equals the maximum.

* Check with `wayland-info` that ordinary clients never see screencopy. Cancel
  SelectSources in slurp and require response 1 and no stream. In another trial,
  select the output without a compositor grant. Start returned 2 and created no node.
* Use `picklede --ctl share start` in the isolated session. Select the virtual
  display. Require a single source node and a PipeWire remote descriptor connected
  to the private socket. Link that node and a private GStreamer consumer with
  `pw-link`. The first complete frame was 8,294,400 bytes. Pixel (925, 543) had
  BGR bytes `87 59 13`, matching the solid synthetic Wayland window.
* Press Super + Shift + P. Check the grant is off, the old node is gone and the
  registered backend has a new bus owner. Grant again, start another stream, close
  that session and stop sharing. Each trial ended with only the graph driver.
  The private environment logged unavailable system services and PipeWire shutdown.
  No physical output, real desktop, camera or audio source was captured.

## Starting XWayland at first use

Keep XWayland's existing launch path. A disposable first-connection experiment saved
about 29 MiB until an X11 client connected. The desktop's normal launch path failed
in that state. In a private `picklede --ctl exec xmessage` check, the child reported
that it could not open a display. The IPC display was still null. In a separate idle
check the compositor logged a startup timeout, removed the socket and retired the
test process. At 12.8 s only the four native desktop processes remained.

In `src/x11.rs`, PickleDE publishes DISPLAY and releases waiting login applications
when XWM initialization succeeds. The startup check assumes a 12 s upper bound.
A production implementation needs separate reserved, starting and running states,
a display available to the launcher, login clients and activated services, and a
timeout that still detects a failed launch. A wrapper alone cannot satisfy those
requirements. No wrapper, startup policy change or reduced graphics mode ships.

### Isolated comparison on 2026-12-29

Use the original 0.1.0-17 binaries, XWayland 23.2.6, the private application seat,
one 1920 × 1080 headless Pixman output and the Cinder theme. Start the compositor
with the panel, notifications and settings bridge. Exclude portals, the IME and
client PSS. Provide the distribution's xkb data and software DRI libraries read-only.
Keep the real X socket directory, system bus, home, GPU and network out of the seat.
Check `xdpyinfo -queryExtensions` for GLX and `glxinfo -B` for llvmpipe. All 20
trials used LLVM 22.1.5. These are software results.

1. Alternate normal and delayed starts in five fresh pairs for each client count.
   For the delayed test only, put a private executable named Xwayland first in PATH.
   Record its display argument in the disposable runtime directory. Block in
   `poll` on the inherited listener and Wayland connection closure without accepting
   a client. On readability replace that process with the real Xwayland, preserving
   its arguments and descriptors. The waiting process used zero clock ticks during
   each 550 ms idle sample.
2. Register a private StatusNotifierItem before launch. For timing only, give the
   clients the reserved display explicitly. Start one or two simultaneous xmessage
   clients requesting 400 × 200 with background `#135987`, unique titles and a
   four-second timeout. Check X11 window titles in IPC. Sample the compositor's
   pixels at (824, 396) after all titles appear. This bounds first visible content
   and includes query time. It is not a display frame interval.
3. Sample proportional memory before launch, 450 ms after paint and 600 ms after
   the last window disappears. Send text from xclip through PickleDE history,
   restore it and read it back with xclip. Require clean client exits, the same
   tray registration and no remaining desktop processes after logout. All passed
   with the explicitly supplied display. XEmbed, Steam, direct login, hardware
   graphics and game frame times still need dedicated testing.

| Start and clients | First X11 map ms | All mapped ms | Sampled paint ms | XWayland PSS before / open / closed, KiB | Native core PSS before / open / closed, KiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| Normal, one | 106 / 184 | 128 / 209 | 147 / 242 | 29,755 / 45,506 / 30,295 | 30,595 / 40,423 / 32,713 |
| Delayed, one | 157 / 168 | 179 / 191 | 198 / 209 | 121 / 45,486 / 30,275 | 30,513 / 40,532 / 32,813 |
| Normal, two | 139 / 151 | 212 / 219 | 232 / 238 | 29,775 / 61,189 / 30,443 | 30,715 / 48,137 / 32,832 |
| Delayed, two | 186 / 331 | 266 / 445 | 285 / 476 | 121 / 61,105 / 30,375 | 30,379 / 48,221 / 32,779 |

Times show median / nearest-rank p95 (maximum of five) from the first client launch.
The all-mapped check samples IPC again even for one client. PSS columns use independent
medians from `smaps_rollup`. The delayed before sample includes the waiting process.

In separate sums of individual `smaps` entries for normal single-client trials,
median heap PSS was 2,824 / 3,104 / 3,352 KiB. Shared mappings accounted for
0 / 15,460 / 0 KiB and private graphics library mappings for 23,066 KiB throughout.
Two clients raised the shared component to 30,920 KiB, again returning to zero.
Count heap, then mappings marked shared, then private DRI, GL, EGL, LLVM, Gallium,
GBM and DRM libraries. Rounding individual mappings yields smaller totals than
`smaps_rollup`. These figures do not include VRAM.

## Identify the graphics path

In the test session, run `picklede --ctl query` while unlocked.

| Field | Interpretation |
| --- | --- |
| `backend` | Direct login owns the display seat. Nested presentation also depends on a parent compositor. Headless tests use virtual outputs. |
| `renderer` | `gles` uses OpenGL ES. `pixman` uses CPU composition. Automatic selection can fall back to Pixman. |
| `graphics_driver` | Check the actual driver. Mesa llvmpipe renders in software. An unavailable name leaves acceleration unconfirmed. |
| `dmabuf` | Compatible clients can submit shared buffers when this capability is available. Individual applications choose their buffer paths. |
| `x11_dri3` | XWayland reports extension availability when the probe succeeds. An unknown result leaves the X11 path unconfirmed. |

A successful GLES test on software Mesa validates rendering behavior. It cannot establish hardware performance.
An available DMA-BUF or DRI3 path alone says little about a particular game or video decoder.
For a slow remote viewer, compare its frame rate against the same stream, resolution and decoder on the same hardware.
Check CPU use in the viewer, XWayland and the compositor separately. Keep display scale and refresh rate fixed.

## Account for memory

The [direct backend](../src/direct/output.rs) keeps two scanout buffers per active output.
The table gives raw storage at four bytes per pixel. It excludes stride padding and device-specific allocation overhead.

| Physical mode | One buffer | Two buffers |
| --- | ---: | ---: |
| 1920 × 1080 | 7.91 MiB | 15.82 MiB |
| 3840 × 2160 | 31.64 MiB | 63.28 MiB |

These estimates cover only scanout. Clients, rendering targets, wallpaper, textures and screenshots can need additional buffers.
Driver allocations can live in graphics memory or shared system memory. Avoid adding them to process RSS without checking ownership.
Task Manager displays RSS per process. Summing RSS can count shared pages more than once.
For an isolated test, read `Pss` from each test process's `/proc/PID/smaps_rollup` and report the included processes.
Record graphics memory separately when driver counters are available. Mark missing counters as unavailable.

## Reduce idle and background work

- Close Settings, Task Manager and the launcher after use. They run on demand.
- In Task Manager, use **Pause**, the five-second interval or **Performance** to reduce process sampling.
- Review **Panel** and **Applets**. Disable unused monitors, external providers and login utilities.
- Set a smaller **Clipboard** memory limit. Zero disables saved history. Active clipboard transfers can still need memory.
- Use **Desktop → Gaming mode** for fullscreen applications. Check `gaming_outputs` to see where it applies.
- Compare opening effects with **Off**. Shorter animations reduce animation time without changing decoder speed.

[Gaming mode](settings.md#gaming-mode) skips wallpaper and opening effects on covered outputs.
It also defers selected background callbacks. Independent panel sampling and application timers continue.

## Compare reproducible runs

Run `bash scripts/headless measure` from the repository root for the debug workloads.
The [test harness](validation.md#isolated-compositor-checks) uses a private home and software rendering.
These workloads cover cases such as idle operation, callback requests, workspace switches and clipboard transfers.
Use matching release builds for desktop comparisons. Record the archive hash, features, display modes, clients and sampling period.

1. Let startup finish. Sample the idle desktop before opening any monitoring windows.
2. Exercise one change per run. Separate opening, typing, switching workspaces, scrolling and fullscreen playback.
3. Close test clients and repeat the idle sample. Compare retained memory and service counts across runs.
4. Report elapsed time and CPU time separately. State whether 100% means one core or the entire machine.
5. Include the parent compositor only when measuring the whole nested stack. Record any excluded services.

## Measure the staged desktop

Build the release tools and compositor together. Use the same release directory for all comparisons.
The following commands run without a visible preview or a login session.

```bash
bash scripts/build-session
export PICKLEDE_RELEASE_DIR="${CARGO_TARGET_DIR:-$PWD/target}/release"
for mode in desktop desktop-nested desktop-x11 desktop-settings desktop-launcher desktop-capture
do
    bash scripts/headless "$mode" "$PICKLEDE_RELEASE_DIR/picklede" || break
done
```

Use a prepared `PICKLEDE_RELEASE_DIR` instead of rebuilding when testing a staged release.
The [measurement driver](../tests/desktop_usage.py) uses Python 3, PyGObject and GdkPixbuf.
It reads process counters from Linux procfs and emits JSON records.
The common 1920×1080 profile uses software rendering, the native panel, notifications and the settings bridge.
It excludes login authentication, physical devices, personal startup apps and external account feeds.

| Mode | Additional checks |
| --- | --- |
| `desktop` | Open and close Settings twice. Cycle the two wallpapers and solid color. |
| `desktop-nested` | Use a separate headless PickleDE parent. Switch workspaces 48 times and compare three rendered panel frames. |
| `desktop-x11` | Repeat the nested run with a private software XWayland server. This requires XWayland. |
| `desktop-settings` | Verify focus recovery, an explicit second Settings window and buffer use during 16 border changes. |
| `desktop-launcher` | Open and close the application picker six times through both launch paths. Check for remaining helpers. |
| `desktop-capture` | Record three full PNG captures, their encoded sizes and the compositor's peak RSS. |

Each run reports the desktop process tree's proportional memory in KiB.
The preview and desktop measurements let GTK select its renderer while Mesa runs in software.
Forcing Cairo on GTK 4.14.5 retained shared-memory pools during repeated window resizes in a private test.
The Settings measurement reports compositor file descriptors and GDK mappings after four and sixteen border changes.
Separate GTK checks still exercise Cairo. Renderer choice affects both initial memory and memory after resizing.
The idle sample records CPU ticks, ticks per second and elapsed time over roughly three seconds.
Zero ticks means the sample detected no change at that resolution. Use longer observations for idle power estimates.
The private bus, measurement driver and parent stay outside the desktop total. Nested runs report the parent separately.
Window mapping times include IPC and polling. They cannot establish physical input latency.

## Independent desktop baseline, 2026-12-29

The native core is the compositor, panel, notification service and settings bridge.
The `core_pss_kib` and `other_pss_kib` fields add up to the original process-tree `pss_kib`.
The latter group includes the UI while open and any private XWayland server.
Each `tool_closed` record follows window dismissal and the return of the same resident PIDs,
executable names and process start times. Changes in thread and descriptor counts remain visible.
The final `closed` record preserves the original reporting point.

Run one mode at a time. Use only complete logs from matching builds and environments.

```bash
bash scripts/low-priority /usr/bin/python3 -B tests/test_desktop_metrics.py
samples=$(mktemp -d)
for number in $(seq 1 20)
do
    bash scripts/headless desktop "$PICKLEDE_RELEASE_DIR/picklede" > "$samples/$number.jsonl" || break
done
bash scripts/low-priority /usr/bin/python3 -B tests/desktop_metrics.py "$samples"/*.jsonl
```

Twenty fresh private sessions used the staged amd64 0.1.0-17 binaries from archive
`911da0aafaf8fd163b574ad3af7350428c00881a7270e0c4d8438c28b4902633`.
The workload used one 1920×1080 headless Pixman output, Nightfall, GTK 4.14.5 with automatic
renderer selection and software Mesa, CPU 2 and nice 19. Each run started with a fresh home and cache.
System disk caches were left intact. The first use and relaunch both started a new Settings process.
The table uses independent medians and nearest-rank p95 values.

| Measurement | Median | p95 |
| --- | ---: | ---: |
| Control socket ready | 32 ms | 33 ms |
| Panel and wallpaper visible | 114.5 ms | 119 ms |
| Idle CPU, one logical processor | 0% | 0.333% |
| Compositor idle PSS | 23,555 KiB | 23,600 KiB |
| Panel idle PSS | 9,319.5 KiB | 9,396 KiB |
| Notifications idle PSS | 2,251.5 KiB | 2,270 KiB |
| Settings bridge idle PSS | 2,187 KiB | 2,192 KiB |
| Four-process idle PSS | 37,315.5 KiB | 37,402 KiB |
| Settings first map | 1,568 ms | 1,623 ms |
| Settings relaunch | 604.5 ms | 620 ms |
| Settings UI alone, 400 ms after first map | 245,166.5 KiB | 245,506 KiB |
| Settings UI alone, 400 ms after relaunch | 174,469.5 KiB | 174,884 KiB |
| Core 500 ms after the second close | 37,389 KiB | 37,465 KiB |
| Paired change from idle at that point | +68 KiB | +284 KiB |

All 40 closes returned to the original four processes. The paired changes ranged from −1,032 to +1,348 KiB.
Shared pages can change attribution during teardown. The immediate per-close readings can be lower than idle.
These short samples do not exclude slower growth. On the third wallpaper cycle, Nightfall measured
38,360 KiB and solid color 32,284 KiB at the median. The 10–19 MiB stretch target remains unproven.

Single diagnostic runs used the same binaries. Six launcher opens through both entry points left no helpers,
with 37,362 KiB at idle and 37,426 KiB after the last close. The Settings reuse and resize check passed.
The two nested modes each matched three presented frames. With private shared-memory XWayland and GLX
disabled, the nested core used 42,494 KiB and XWayland used 5,863 KiB at idle. Three PNG captures completed
in 77, 80 and 83 ms. These separate workloads do not enter the table.

The four-process profile excludes the authentication agent, input methods, private bus, portals, XWayland,
test driver and physical GPU memory. The parent is also excluded in nested mode. Mapping includes IPC and
polling. Actual login latency, hardware frame times and whole-session PSS require separate measurements.

### Mouse, touchpad and keyboard comparison

A follow-up used 20 pairs with the same isolated workload. The first build alternated
between the original archive above and the optimized input snapshot at `90c6ba3`
(archive SHA-256 `60536f5ab6cd481f0c7a62853612e92c8cf3546230cedf8ec68841d453d00c0c`).
This snapshot predates the display and service pages. The last column uses the median of the
20 pairwise differences. Each of the other columns gives a median and p95.

| Measurement | Original | Input snapshot | Paired change |
| --- | ---: | ---: | ---: |
| Socket ready, ms | 32 / 34 | 32.5 / 35 | 0 |
| Panel and wallpaper visible, ms | 120 / 293 | 121 / 256 | −2.5 |
| Idle CPU, % of one processor | 0 / 0.333 | 0 / 0.333 | 0 |
| Four-process idle PSS, KiB | 36,148 / 37,344 | 36,068 / 37,376 | −54.5 |
| Settings first map, ms | 1,710.5 / 3,722 | 1,745 / 3,735 | +30.5 |
| Settings relaunch, ms | 646 / 1,380 | 654 / 1,472 | +1.5 |
| Settings first map + 400 ms, UI PSS in KiB | 244,685 / 245,279 | 245,030 / 245,674 | +337.5 |
| Settings relaunch + 400 ms, UI PSS in KiB | 173,823.5 / 174,571 | 174,284.5 / 174,848 | +262 |
| Core 500 ms after second close, KiB | 36,122.5 / 37,337 | 36,572 / 37,388 | +19.5 |

All 80 closes left the original four processes. Idle PSS increased in ten pairs and decreased
in ten. The first Settings map took longer in 14 of 20 pairs. The wide timing tails warrant
repeating these measurements on the full build and on hardware before attributing a slowdown.

### Packaged desktop comparison on 2026-12-29

Run `bash scripts/headless desktop "$PICKLEDE_RELEASE_DIR/picklede"` in 20 fresh pairs.
Alternate which build starts first. Use the original 0.1.0-17 archive with the staging
script and session assets at `90c6ba3`, then the [0.1.0-18 archive](validation.md#pickle-fm-and-pickle-pic-package-on-2026-12-29)
with its matching scripts at `64e7d95`. The desktop measurement driver is identical.
Use one CPU, nice 19, software Mesa, a headless Pixman output at 1920 × 1080, Nightfall,
no XWayland and two Settings launches per session. The middle columns report median / p95.
The last column is the median of the 20 differences within each pair.

| Measurement | 0.1.0-17 | 0.1.0-18 | Paired change |
| --- | ---: | ---: | ---: |
| First visible desktop, ms | 119 / 172 | 115 / 175 | -4 |
| Socket ready, ms | 32 / 34 | 32 / 32 | 0 |
| Idle PSS, KiB | 37014 / 37384 | 37262 / 37482 | +154.5 |
| After closing, KiB | 37154 / 37461 | 37298 / 37486 | +80 |
| First Settings window, ms | 1630 / 5959 | 1578.5 / 3981 | -44.5 |
| Second Settings window, ms | 626.5 / 1363 | 654 / 1360 | +50 |
| First Settings, non-core KiB | 244827 / 245340 | 246787.5 / 247322 | +1824.5 |
| Second Settings, non-core KiB | 174374.5 / 174817 | 176508.5 / 176915 | +2071 |
| After close minus idle, KiB | 80.5 / 2087 | 14.5 / 92 | -64 |
| Idle CPU, % | 0 / 0.333 | 0 / 0.333 | 0 |
| Compositor, KiB | 23441 / 23567 | 23523 / 23696 | +74 |
| Notifications, KiB | 2221 / 2263 | 2220.5 / 2256 | +2.5 |
| Panel, KiB | 9224 / 9347 | 9312 / 9421 | +76 |
| Settings bridge, KiB | 2174 / 2205 | 2175.5 / 2191 | -5 |

All 80 Settings closes restored exactly the original compositor, panel, notifications
and settings bridge. Neither FM nor Pic ran at startup or after either Settings close.
The Settings readings include non-core processes 400 ms after mapping with GTK's automatic
software rendering. The [daily app table](#packaged-daily-apps-on-2026-12-29) uses GTK Cairo.
These are different workloads. Neither includes a display manager, physical login, an active
sound or network stack, input method or full portal set.

The second Settings map took 50 ms longer within a typical pair. The first map was
44.5 ms earlier. Large p95 variation at idle priority makes the first-use difference
inconclusive. Paired idle PSS rose by 154.5 KiB. The four-process median was 36.4 MiB.

After three rounds switching Daybreak → Nightfall → Solid, median core PSS on 0.1.0-18
was 38,165.5 KiB for Nightfall and 32,099 KiB for Solid. The corresponding 0.1.0-17
medians were 38,214 and 32,138 KiB. The Pixman framebuffer stores 1920 × 1080 × 4
bytes (7.91 MiB). The packed built-in texture stores 1920 × 1080 × 3 bytes (5.93 MiB).
The measured change is consistent with one released texture. Simply removing this texture
leaves the tested desktop far above 19 MiB. The current 10–19 MiB stretch range is infeasible
for this profile without further changes. Other graphics paths need separate measurement.

### Settings page startup and exit

Use the same 0.1.0-18 archive in the private 1920 × 1080 application seat.
Use Cairo, software rendering, no XWayland and no live system services. Launch
`picklede-preferences` with each direct page flag in [panel order](panels.md)
as listed below, then repeat in reverse. Close every instance with Ctrl + W.
Time from launch to a focused Wayland window. In pass A wait another 290 ms
and save a checksum of the heading at (249, 95), 454 × 38 pixels. In pass B
time from launch until the same heading appears. All 40 headings were distinct.
This measures the page opening before any slow service necessarily replies.

Read editor PSS from `smaps_rollup` after the heading check and settling delay.
After exit, wait for the window, process and bus rules to return to baseline,
then allow 140 ms before reading the four desktop processes. The last column
is the cumulative change since the initial 38,761 KiB, including memory kept
from earlier windows. It cannot be attributed to the last visited page alone.

| Page | Focus A / B, ms | Heading B, ms | Editor A / B, MiB | Desktop after A / B, KiB change |
| --- | ---: | ---: | ---: | ---: |
| Layout | 405 / 405 | 470 | 36.9 / 36.7 | +2182 / +2738 |
| Desktop | 356 / 306 | 323 | 39.0 / 38.7 | +2522 / +2738 |
| Themes | 294 / 301 | 314 | 37.7 / 37.9 | +2582 / +2738 |
| Wallpaper | 297 / 294 | 309 | 38.3 / 38.1 | +2582 / +2735 |
| GTK & GNOME | 354 / 361 | 377 | 37.4 / 37.1 | +2582 / +2738 |
| Panel | 513 / 513 | 528 | 39.3 / 39.4 | +2590 / +2623 |
| Applets | 288 / 289 | 303 | 36.5 / 36.4 | +2590 / +2622 |
| Notifications | 298 / 294 | 308 | 36.6 / 36.9 | +2590 / +2622 |
| Displays | 354 / 356 | 370 | 36.1 / 36.0 | +2594 / +2622 |
| Color & Tablets | 406 / 403 | 419 | 36.1 / 36.0 | +2594 / +2622 |
| Mouse & Touchpad | 354 / 357 | 368 | 36.4 / 36.6 | +2594 / +2622 |
| Keyboard | 351 / 352 | 365 | 37.8 / 37.8 | +2598 / +2622 |
| Input Method | 289 / 294 | 314 | 36.2 / 36.2 | +2606 / +2622 |
| Shortcuts | 355 / 354 | 371 | 37.2 / 37.0 | +2646 / +2619 |
| Printers | 240 / 240 | 258 | 35.9 / 35.7 | +2646 / +2587 |
| Network | 445 / 468 | 490 | 36.3 / 36.1 | +2646 / +2587 |
| Wi-Fi | 255 / 257 | 272 | 36.0 / 36.0 | +2651 / +2579 |
| IP & DNS | 247 / 246 | 261 | 35.9 / 35.7 | +2651 / +2579 |
| Proxy | 354 / 346 | 361 | 36.9 / 36.3 | +2655 / +2575 |
| VPN & Mobile | 294 / 301 | 326 | 36.4 / 36.4 | +2655 / +2575 |
| Bluetooth | 298 / 359 | 369 | 36.0 / 36.0 | +2655 / +2575 |
| Bluetooth Devices | 245 / 300 | 310 | 36.1 / 35.8 | +2655 / +2573 |
| Sharing | 349 / 355 | 372 | 36.3 / 36.2 | +2655 / +2570 |
| Sound | 359 / 362 | 377 | 37.2 / 37.2 | +2655 / +2570 |
| Microphones | 242 / 242 | 256 | 35.9 / 35.8 | +2655 / +2566 |
| Audio Profiles | 362 / 252 | 266 | 35.8 / 35.8 | +2546 / +2566 |
| Default Apps | 683 / 251 | 264 | 36.6 / 36.5 | +2538 / +2558 |
| Search | 574 / 299 | 314 | 36.3 / 36.1 | +2542 / +2558 |
| Startup apps | 250 / 232 | 246 | 36.7 / 36.5 | +2542 / +2558 |
| Clipboard | 437 / 304 | 321 | 36.4 / 36.4 | +2546 / +2558 |
| App Permissions | 599 / 254 | 270 | 35.9 / 35.9 | +2546 / +2558 |
| Online Accounts | 570 / 301 | 317 | 35.9 / 35.8 | +2550 / +2558 |
| System | 444 / 309 | 323 | 35.9 / 36.1 | +2550 / +2558 |
| Power & Lock | 442 / 510 | 526 | 36.6 / 36.6 | +2550 / +2558 |
| Date & Time | 314 / 271 | 285 | 35.9 / 35.7 | +2550 / +2558 |
| Region & Language | 309 / 295 | 315 | 36.0 / 35.8 | +2558 / +2558 |
| Users | 384 / 267 | 287 | 35.7 / 35.9 | +2558 / +2558 |
| Privacy | 439 / 461 | 477 | 36.3 / 36.2 | +2558 / +2558 |
| Accessibility | 366 / 382 | 394 | 36.4 / 36.3 | +2558 / +2558 |
| Session health | 349 / 451 | 467 | 35.9 / 35.8 | +2558 / +2558 |

Across the 40 pages, median / p95 focus times were 354 / 574 ms and
302.5 / 468 ms. The repeated heading appeared at 322 / 490 ms. Median
time from the close key returning to process and window exit was 50 ms
in both passes. The median incremental change after each visit was 0 KiB
and p95 was +40 KiB. The first visit accounted for 2,182 KiB of the final
2,738 KiB increase. All 80 closes restored the same four processes and
five bus rules. The preferences file stayed byte-identical. This software
seat and the preceding desktop startup comparison use different renderers.
Keep their absolute PSS and timing figures separate. A display manager,
real providers and accelerated rendering still need a dedicated login.

### Whole packaged session at 1080p

Use [0.1.0-19](validation.md#local-amd64-package-010-19-on-2026-12-29) in a private
1920 × 1080 login. Route the session launcher to a nested software output as in
the login smoke test. Keep the stock plugins, XWayland, Cinder, Cairo clients,
a Cangjie 3 Fcitx5 profile, the public desktop portal, both backends, the session
bus and the test PipeWire graph. Check the X11 mode with `xdpyinfo` and query
ScreenCast version 5 without granting capture. Exclude the harness, parent
compositor and dummy system bus. This is the whole **test** session. It has no
hardware graph, working login agent, user systemd services or display manager.

Use `/proc/PID/smaps_rollup` and sample CPU ticks over three seconds at idle.
The first run totalled 88,300 KiB PSS, including 36,799 KiB for the four PickleDE
processes. No ticks accrued. All memory columns below are KiB. The first three
columns of figures give total PSS and its anonymous and shared-memory portions.
The next three use `smaps` for the named heap, memfd or /dev/shm mappings, and
mappings for GL, EGL, Vulkan, Mesa, GBM and LLVM. These categories overlap PSS.
They exclude unaccounted GPU allocations. The final PSS is after two passes.

| Process | Idle | Anon | Shared | Heap | memfd | Graphics | Final | Idle CPU % |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| picklede | 24648 | 10340 | 14032 | 832 | 8328 | 12 | 27597 | 0.0 |
| Xwayland | 21164 | 13132 | 64 | 3008 | 64 | 14334 | 21169 | 0.0 |
| fcitx5 | 13586 | 6864 | 0 | 4244 | 0 | 0 | 13510 | 0.0 |
| picklede-panel | 7875 | 3604 | 2100 | 824 | 228 | 0 | 7673 | 0.0 |
| xdg-desktop-portal-gtk | 7663 | 4492 | 248 | 2716 | 248 | 0 | 7495 | 0.0 |
| xdg-desktop-portal | 4911 | 3264 | 0 | 1044 | 0 | 0 | 4917 | 0.0 |
| picklede-settings | 2207 | 1244 | 712 | 264 | 0 | 0 | 2220 | 0.0 |
| picklede-notifications | 2069 | 1060 | 848 | 228 | 0 | 0 | 2074 | 0.0 |
| xdg-desktop-portal-wlr | 1515 | 1040 | 0 | 296 | 0 | 12 | 1516 | 0.0 |
| pipewire | 1319 | 1000 | 4 | 352 | 4 | 0 | 1319 | 0.0 |
| dbus-daemon | 690 | 568 | 0 | 256 | 0 | 0 | 703 | 0.0 |
| xdg-permission-store | 653 | 500 | 0 | 116 | 0 | 0 | 655 | 0.0 |

After the idle sample, take a synthetic 1350 × 800 screenshot. Use Super + comma
and search for mouse controls. Launch FM on the private home through compositor
Exec, add a tab, split and close it. Open the screenshot in Pic and toggle actual
pixels and fit. Refresh Task Manager from Ctrl + Shift + Escape. Search the picker
with Super + D. Use the Calculator key and verify 6 × 7 with MATE Calculator.
Close each window before the next. Record launch to focused Wayland surface,
open PSS after a 390 ms delay, close to the exact original process identities,
then PSS 500 ms later. The paired values are passes one and two in order.
Focus can precede usable content.

| Application | Focus ms | Open KiB | Exit ms | Closed KiB | Closed core KiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| settings | 529 / 505 | 132427 / 133080 | 105 / 100 | 90663 / 90765 | 39426 / 39511 |
| files | 215 / 219 | 131350 / 131328 | 88 / 84 | 90723 / 90760 | 39486 / 39515 |
| pic | 212 / 222 | 129595 / 130320 | 51 / 41 | 90725 / 90759 | 39498 / 39519 |
| tasks | 226 / 215 | 129171 / 129015 | 105 / 48 | 90735 / 90763 | 39498 / 39523 |
| picker | 197 / 198 | 114767 / 114958 | 38 / 41 | 90739 / 90795 | 39499 / 39532 |
| calculator | 251 / 248 | 106474 / 106501 | 42 / 50 | 90763 / 90848 | 39519 / 39564 |

A separate five-pass run also returned to exactly the same processes after all
30 closes. The compositor started at 24,708 KiB with 46 descriptors and four
threads. It reached 27,703 KiB and 48 descriptors at the first pass end, then
27,707–27,711 KiB, 49 descriptors and six threads at the next four. The extra
descriptors were two `picklede-frame` mappings and one Smithay keymap. The
memfd subtotal rose from 8,328 to 8,336 KiB. After 11 more idle seconds it
remained at 27,708 KiB with the same handles and threads. The four core processes
grew from 37,073 to 39,811 KiB. Whole-session PSS started at 100,650 and ended at
91,093 KiB. In that run XWayland alone changed from 32,891 to 21,080 KiB.
Sharing of mapped libraries can affect PSS. Do not count the drop as an app saving.

### Optional Trash service

The private local Files session returned to the same four desktop processes after Trash
and Restore. In a second seat with an explicitly started GVfs 1.54.4 service, opening Trash
also started the shared `gvfsd-trash` backend. Immediately after Files closed, the optional
`gvfsd` and `gvfsd-trash` processes measured 1,181 and 1,664 KiB PSS respectively. Include
them in the session cost on systems using this service. Files does not stop a shared
service that other applications may still need.

## Calculator comparison

The reference was GNOME Calculator 46.3. Alternatives were MATE Calculator 1.26 and Galculator 2.1.4
from the Ubuntu 24.04 archive. The two GTK 3 candidates used extracted packages verified against the
local package index. No package was installed. The test ran offline, so exchange rates could not update.
All three opened a focused Wayland window through their real desktop entry. No GNOME session, GNOME
Control Center, X server or calculator process was required at login.

[The isolated workflow](validation.md#companion-application-checks) ran five fresh homes per provider,
two launches per home, rotating application order. A 1920 × 1080 software-rendered nested seat used
one CPU at idle priority. These developer builds measure the candidates on the same pre-integration
desktop. A fresh profile does not imply a cold OS file cache. Times start at Enter in the picker. The
visible sample includes a screenshot check. The result sample requires `2+3*4` to copy `14` through
Wayland and includes a 140 ms allowance for asynchronous evaluation. The process monitor samples
every 40 ms and can miss short peaks. The idle tick interval is about half a second.

Times in milliseconds and process PSS in MiB give the median and nearest-rank p95. With five runs
p95 is the maximum. The last two columns give medians only. The final change is PSS for the four
desktop processes after closing relative to initial idle. It includes launcher and clipboard activity.
All 30 closes restored the original process identities. The test makes no claim about GPU allocations.

| Program | Profile | Mapped | Visible | First result | Idle PSS | Sampled peak | Idle CPU % | Closed Δ MiB |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| mate-calc | Fresh | 300 / 348 | 358 / 389 | 542 / 573 | 22.9 / 23.0 | 23.7 / 23.8 | 0.00 | +2.4 |
| mate-calc | Relaunch | 310 / 331 | 366 / 384 | 543 / 561 | 23.0 / 23.0 | 23.8 / 23.8 | 0.00 | +2.5 |
| gnome-calculator | Fresh | 423 / 451 | 453 / 480 | 639 / 669 | 44.5 / 44.6 | 45.4 / 45.6 | 1.78 | +2.4 |
| gnome-calculator | Relaunch | 397 / 431 | 426 / 462 | 609 / 691 | 44.4 / 44.5 | 45.3 / 47.8 | 1.80 | +2.5 |
| galculator | Fresh | 339 / 378 | 410 / 442 | 688 / 711 | 25.2 / 25.7 | 35.6 / 35.7 | 0.00 | +2.3 |
| galculator | Relaunch | 353 / 378 | 425 / 448 | 673 / 718 | 25.1 / 25.1 | 35.6 / 35.8 | 0.00 | +2.3 |

MATE Calculator supports precedence, parentheses, percentages, trigonometry in degrees, numeric
keypad input, recovery after division by zero and clipboard round trips. **Alt + Up** recalled both
previous expressions. The light default and PickleDE's generated dark GTK 3 palette were distinct on
screen. GNOME Calculator handled the same arithmetic, keypad and paste operations. Both use MPC and
MPFR. MATE uses GTK 3 and its own schemas. GNOME Calculator uses GTK 4, libadwaita, GtkSourceView
and libsoup. Galculator has fewer direct library dependencies and uses libquadmath. In Basic mode,
typing `200*15%` and `sin(30)` returned `3000` and `30` in the paced test. Dedicated buttons or another
mode may give different results. Repeated digits entered faster than the button animation could be lost.

Select MATE Calculator for a clean desktop. Existing GNOME Calculator remains usable without a GNOME
desktop. An extra native arithmetic engine and a larger Qalculate installation were unnecessary for the
tested workflow. This comparison covers keyboard commands and everyday arithmetic only.

## File and image application comparison

This is a small **software Wayland** comparison. Hardware measurements remain separate. Use the same staged release
directory and `scripts/headless applications` sandbox as the calculator tests. The unprivileged
Bubblewrap namespace supplies a private PID tree, home, session bus and virtual devices. It has no
network, host system bus, X server, GNOME desktop, package installer or access to personal files.
The four desktop processes, including the compositor, came from the optimized `90c6ba3` snapshot. The outer
test seat used the development driver. All workloads share CPU 2 at nice 19 with idle scheduling,
GTK Cairo and software Mesa where required. Shader and filesystem caches can change the timings.

```sh
export PICKLEDE_RELEASE_DIR=/absolute/path/to/staged/bin
bash scripts/headless applications imv-wayland 2
PICKLEDE_APP_SIZE=3840x2160 bash scripts/headless applications imv-wayland 2
bash scripts/headless applications picklede-fm 2
PICKLEDE_FOLDER_COUNT=10000 bash scripts/headless applications picklede-fm 2
bash scripts/headless applications pcmanfm 2
PICKLEDE_FOLDER_COUNT=10000 bash scripts/headless applications pcmanfm 2
PICKLEDE_FOLDER_COUNT=10000 bash scripts/headless applications file-roller 2
PICKLEDE_APP_ROOT=/path/to/satty-prefix bash scripts/headless applications satty 2
```

For Satty, stage a trusted binary at `usr/bin/satty` under that prefix. The x86-64 release archive
for Satty 0.23.1 had SHA-256 `a1de4d34489c6ca4b7b64f40e7dde48c8c2fb8d036b4a31f1e27bf8db97aaeae`.
It required a working GL path, including the EGL vendor files in the sandbox. Satty reported GTK
theme parser warnings here. imv 4.4.0 also needs GL. Caja 1.26.3 with `--no-desktop` and GIMP
2.10.36 both stopped with “Cannot open display” on this Wayland-only seat. No X11 fallback was used.
The GIMP test included BLAS and LAPACK. PCManFM 1.3.2 opened both directories despite GTK and GIO
warnings on this reduced desktop. File Roller 44.3 used locally generated ZIP archives with the same
50 or 10,000 small text files. The sandbox included zip, unzip, gzip and tar.

Each pair is one launch in a new home and one relaunch. These are individual samples. Do not treat
them as medians or p95. Usable means rendered source pixels or the first populated file rows.
This is separate from finishing a large listing. PSS in MiB covers the named app process, sampled
about every 40 ms for peaks. CPU is the process tick change over a quiet second after at least
750 ms. Exit measures close request to process exit. Closed Δ is the four desktop processes' total
PSS change 350 ms after all additional processes exit. All successful trials recovered the original
process identities. Shared mappings, reclaimed pages and clipboard history can shift that total
in either direction. External helpers and GPU allocations are outside the per-app peak.

| Workload | Usable ms | Idle MiB | Peak MiB | CPU % | Exit ms | Closed Δ MiB |
| --- | --- | --- | --- | --- | --- | --- |
| PCManFM • 50 | 299 / 268 | 27.5 / 27.4 | 31.4 / 34.7 | 0.0 / 0.0 | 45 / 47 | -1.1 / -1.0 |
| PCManFM • 10,000 | 980 / 1521 | 39.9 / 39.7 | 44.5 / 46.4 | 0.0 / 0.0 | 85 / 78 | +2.2 / +2.2 |
| Pickle FM browser • 50 | 314 / 323 | 34.2 / 34.2 | 35.0 / 35.0 | 1.0 / 1.0 | 46 / 29 | -1.2 / -0.8 |
| Pickle FM browser • 10,000 | 468 / 561 | 40.5 / 40.8 | 42.1 / 41.6 | 1.0 / 1.99 | 80 / 78 | +0.5 / +0.9 |
| File Roller • 50 | 351 / 336 | 39.9 / 39.9 | 40.4 / 40.3 | 0.99 / 1.99 | 8508 / 8555 | +2.3 / +2.7 |
| File Roller • 10,000 | 2973 / 1370 | 55.6 / 55.4 | 57.5 / 55.6 | 0.0 / 0.0 | 79 / 78 | +2.5 / +2.6 |
| imv • 1080p | 451 / 348 | 124.8 / 118.3 | 124.8 / 122.1 | 0.0 / 0.0 | 25 / 27 | +2.5 / +2.5 |
| imv • 4K | 1911 / 1396 | 284.3 / 277.9 | 299.7 / 293.4 | 0.0 / 0.0 | 85 / 85 | -12.5 / -12.5 |
| Satty • 1080p | 2971 / 1315 | 208.5 / 176.9 | 258.2 / 231.2 | 0.0 / 0.0 | 92 / 48 | +2.3 / +2.5 |
| Satty • 4K | 2152 / 1419 | 326.6 / 300.0 | 517.3 / 488.5 | 0.0 / 0.0 | 80 / 139 | +2.3 / +2.6 |
| Pic prototype • 1080p | 723 / 552 | 27.5 / 27.4 | 49.3 / 49.0 | 0.0 / 0.0 | 47 / 32 | +2.5 / +2.6 |
| Pic prototype • 4K | 695 / 1403 | 50.9 / 50.7 | 160.3 / 160.6 | 0.0 / 0.0 | 55 / 51 | +2.5 / +2.7 |
| Pic with Paint • 1080p | 392 / 305 | 43.4 / 43.5 | 56.4 / 56.5 | 0.0 / 0.0 | 106 / 27 | +2.4 / +2.5 |
| Pic with Paint • 4K | 484 / 435 | 83.5 / 83.5 | 159.8 / 168.1 | 0.0 / 0.0 | 48 / 51 | +2.8 / +2.8 |

The [Pickle FM](files.md) browser rows are for the first optimized navigation build. The 50-file
case missed the 15–25 MiB goal. Both 10,000-file trials were just above 40 MiB and faster to first
rows than PCManFM here. Neither browser met the 100 ms target. The one-second CPU sample
can include GTK animations and is too short to establish a steady background cost.

File Roller kept working after the first rows appeared in a 10,000-entry ZIP. The quiet samples
ended 27.9 and 15.8 seconds after first rows. Closing the smaller archive sooner left File Roller
alive until its application timeout. No process stayed after the tests.

### Packaged daily apps on 2026-12-29

Use the 0.1.0-18 amd64 archive and the isolated [application workloads](#file-and-image-application-comparison).
Set `PICKLEDE_RELEASE_DIR` to its extracted `opt/PickleDE/bin`. Use five launches per command, one fresh
home per row, XWayland off, virtual input, GTK Cairo and one CPU at nice 19. For FM set
`PICKLEDE_FOLDER_COUNT` to 50 or 10000. For Pic set `PICKLEDE_APP_SIZE` to 1920x1080 or 3840x2160.
Use `bash scripts/headless applications picklede-fm 5` or replace the app with `picklede-pic`.
No host caches were flushed. Each cell gives median / nearest-rank p95. With five launches p95 is
the slowest or highest observation. Closed Δ is the change in total PSS of the four original
desktop processes. The observer samples app PSS at 40 ms intervals, so peaks can be higher.

| Workload | Usable ms | Idle MiB | Peak MiB | Sample CPU % | Exit ms | Closed Δ MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| FM • 50 entries | 303 / 307 | 35.8 / 35.8 | 36.6 / 40.0 | 1.99 / 2.98 | 33 / 46 | −0.1 / −0.1 |
| FM • 10,000 entries | 463 / 542 | 44.6 / 44.8 | 45.5 / 45.5 | 1.99 / 2.98 | 84 / 88 | −0.9 / −0.9 |
| Pic • 1080p markup | 291 / 334 | 36.4 / 36.5 | 46.4 / 47.5 | 0 / 0 | 30 / 43 | −1.1 / −1.1 |
| Pic • 4K markup | 494 / 560 | 81.0 / 81.1 | 130.7 / 136.5 | 0 / 0 | 48 / 97 | +2.6 / +2.9 |

First launch / median of four reopens took 303 / 300 ms and 463 / 478.5 ms for FM,
291 / 287 ms and 560 / 487.5 ms for Pic. Every close returned to the same process identities.
The 100 ms warm launch and PSS goals remain open. These software results exclude direct login and GPU buffers.
Pic starts with markup active. Capture, circle, copy and paste into a GTK client took 1,205 / 1,379 ms
at 1080p and 2,315 / 2,436 ms at 4K. Stroke start to a PNG on the clipboard took 464 / 488 and
846 / 910 ms respectively. The pasted dimensions, sample colours, stroke and original bytes matched.
The separate viewer-first `applications pic 1` trial used 46,386 KiB before markup, 46,810 KiB
with markup and 46,395 KiB after 100 edits. Other process allocations can change between these readings.

To check interaction cost, type a unique four-digit substring in **Ctrl + F** in 10,000 files
named `account N.txt`. Immediately press Enter and **Ctrl + Shift + C**. All five paths matched.
From Enter to a matching clipboard preview took 76–90 ms, median 82 ms. With the folder open,
CPU ticks stopped increasing between seconds three and six. The one-second samples in the table
can include short-lived startup work. Open a tab, split it with F3, press F6 and close the tab
six times. The process kept 13 descriptors and six threads. Its PSS rose from 45,546 to 65,941 KiB
after the extra views closed. Repeated tab closures need a separate memory check.

### Pickle FM and Pic in 0.1.0-19

Repeat [the preceding application workloads](#packaged-daily-apps-on-2026-12-29)
on the new archive. Each pair is median / slowest or highest of five.
Absolute times vary on a shared machine with idle scheduling. The viewer binary
was unchanged and slower in this run. Use paired trials for causal comparisons.

| Workload | Usable ms | Idle MiB | Peak MiB | Sample CPU % | Exit ms | Closed Δ MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| FM, 50 files | 330 / 434 | 35.7 / 35.8 | 36.5 / 36.6 | 1 / 1.99 | 46 / 92 | +2.7 / +2.7 |
| FM, 10,000 files | 580 / 596 | 44.7 / 44.9 | 45.5 / 45.7 | 1.99 / 2.99 | 81 / 83 | +2.7 / +2.7 |
| Pic, 1080p | 363 / 368 | 36.5 / 36.6 | 43.3 / 46.7 | 0 / 0 | 37 / 49 | +2.4 / +2.5 |
| Pic, 4K | 736 / 794 | 81.0 / 81.1 | 133.5 / 134.2 | 0 / 0 | 86 / 88 | +2.9 / +3.0 |

The first launch and median reopen took 434 / 328 ms for a small folder,
580 / 556.5 ms for 10,000 files, 365 / 362.5 ms for 1080p and 794 / 730 ms
for 4K. All closes restored the original process set. Capture to paste took
1,517 / 1,526 ms at 1080p and 2,983 / 3,388 ms at 4K. Viewer-first editing
measured 40,583 KiB before Markup, 41,002 with tools and 41,157 after 100 edits.
Warm startup and large-image memory remain above the initial targets.

### Reusing large Pickle FM folders

The 0.1.0-18 executable kept much of the memory used for listings after the
corresponding tabs closed. Compare it with the optimized follow-up on glibc,
in the same 1920 × 1080 private seat. Create 10,000 `account N.txt` files, open
the directory, wait six seconds, then search for five different four-digit
numbers with Ctrl + F. Press Enter immediately and verify the full copied path
with Ctrl + Shift + C each time. Repeat Ctrl + T, F3, F6 and Ctrl + W six times.
Wait one second, alternate Icons and Details three times, go Home, go Back and
refresh five times. Sample only the FM process via `smaps_rollup`.

| Step | 0.1.0-18, KiB PSS | Follow-up, KiB PSS |
| --- | ---: | ---: |
| Initial listing | 45,842 | 45,864 |
| After six split tabs closed | 67,964 | 48,804 |
| After switching views | 65,620 | 49,645 |
| Home | 65,683 | 41,966 |
| Back, then five refreshes | 68,119 | 48,102 |
| Two more split tabs opened and closed | 69,339 | 49,671 |

Both runs ended with 13 descriptors and six threads. The median from Enter to
the verified path was 77 and 78 ms. These are individual sequential traces,
including test input and IPC delay. A second baseline retained 66,053 KiB
after the first six tabs. Two intermediate trials releasing just closed tabs
and replaced folders retained 49,371 and 49,107 KiB there. The final build
also schedules recovery after changing views. One delayed glibc trim per
window coalesces releases of at least 2,048 entries. Smaller lists and filter
keystrokes do not schedule it. Other allocators need separate measurements.

### Capture, circle and paste

An isolated GTK test document fills a 1920 × 1080 or 3840 × 2160 output. The compositor saves an
actual PNG. The harness opens that same source pattern in ellipse mode, drags once, copies using
Enter in Satty or Ctrl + C in Pickle Pic, focuses a fresh GTK chat stand-in and presses Ctrl + V.
There are no tool-selection clicks. The test checks original and pasted dimensions, four reference
colors, the presence of at least 500 solid orange pixels and the unchanged original file. This
checks a real cross-client paste on a private seat. It does not send a message to any service.

The timing adds the actual capture, first usable image, drag, copy and paste including receiver
launch, PNG serialization and fixed 150, 120 and 100 ms input pauses. It excludes source fixture
setup, interposed idle sampling and post-paste pixel checks. Times below are milliseconds.

| Editor | Capture | Drag through copy | Whole sequence |
| --- | --- | --- | --- |
| Satty • 1080p | 66 / 55 | 2262 / 1056 | 6519 / 3273 |
| Pic prototype • 1080p | 126 / 117 | 1110 / 1082 | 3394 / 3185 |
| Satty • 4K | 113 / 113 | 2872 / 2530 | 6373 / 6623 |
| Pic prototype • 4K | 180 / 359 | 3161 / 4209 | 6471 / 8257 |
| Pic with Paint • 1080p | 88 / 81 | 622 / 454 | 2068 / 1301 |
| Pic with Paint • 4K | 101 / 100 | 815 / 808 | 2199 / 2338 |

**Decision.** Include simple markup on demand in Pickle Pic. The prototype kept far less resident
memory, used the existing GTK stack and retained a full-resolution clipboard image without another
installed program. Satty had a faster 4K copy in both trials and offers richer tools. Keep it as
an optional editor. The initial prototype is a single-circle preview built separately from the
desktop package. It requested a 960 × 640 decode box before layout and reloaded the full image at
export. These figures cannot stand in for final full-detail viewing, startup or release measurements.
Neither application met the aspirational 100 ms warm-start target on this virtual seat.

### Pickle Pic editor checks

The Pic with Paint rows above use the optimized 0.1.0 viewer with folder navigation and
display-size decoding. Run `bash scripts/headless applications picklede-pic 2` with each output
size. Both pairs preserved the source and delivered 4,939 or 9,056 solid stroke pixels. The editor
uses substantially more PSS than the smaller prototype preview, particularly at 4K. The warm
launch and memory targets remain open. The virtual seat and CPU scheduling affect all samples.

On a 1080p screenshot, toggle fullscreen twice, zoom, fit, show and hide markup, then request the
next picture 18 times and go back once in a 20-image folder. In two separate private trials,
releasing unused glibc pages after decode reduced initial PSS from 60,660 to 39,525 KiB and the
post-burst sample from 84,880 to 47,857 KiB. This is one comparison, not a steady-state bound.
An additional seat check reached Frame 17, verified pan, fit, actual size, rotation and undo, then
cancelled and accepted Ctrl + B. Both background URIs pointed to that image and the compositor
showed its marker. Cancelling Delete preserved a second original. Confirming moved its exact bytes
and trash metadata to the test home's Trash. No real wallpaper or files were changed.


Run `bash scripts/headless applications pic 1` against a staged build. The registered app opens from
the picker, follows Cinder → Paper → Cinder and opens an image via its MIME entry. After exercising
fullscreen, zoom and fit to settle GTK buffers, one 1080p run reported 50,610 KiB PSS before opening
markup, 50,614 KiB after opening it and 50,615 KiB with 100 ellipses. A separate run measured +26
and +0 KiB for those steps. These small changes include allocator reuse and sampling noise. The test
undoes all 100 shapes, checks redo and discard cancellation, cancels Save As, saves a separate file
and compares all pixels against a real GTK paste. The original bytes and idle process set must survive.

### Viewing and then opening Markup

The previous comparison started with tools already visible. To isolate their cost, launch
the optimized viewer in normal mode with a synthetic desktop PNG on an isolated Pixman
seat. Wait 1.55 s after the first painted pixels, then press M, draw a circle and undo.
Sample the viewer's proportional memory after 700–750 ms at each step. Both runs use
one idle-priority CPU, GTK's Cairo renderer and the same headless compositor.

| Output | Before, view → tools (KiB) | After, view → tools (KiB) | After one stroke / Undo (KiB) |
| --- | ---: | ---: | ---: |
| 1920 × 1080 | 39,033 → 46,277 | 39,807 → 40,111 | 40,115 / 40,115 |
| 3840 × 2160 | 86,231 → 116,447 | 86,113 → 86,513 | 86,513 / 86,513 |

On glibc the viewer now returns temporary render allocations after a 300 ms pause in
resizing, drawing or navigation. It retains the current decoded image and drawing operations.
The 4K fitted image still exceeded the initial 55 MiB goal. Its two Wayland mappings
accounted for 31,656 KiB of PSS and a decoded frame for about 28,816 KiB before accounting
for GTK and other libraries. Actual Size and a return to Fit retained 114,461 KiB on that
seat. These are single diagnostic samples and are sensitive to renderer and allocator state.

In the separate `bash scripts/headless applications pic 1` sequence, after zoom,
fullscreen and theme changes, the viewer measured 49,529 KiB before Markup, 49,949 KiB
with tools visible and 50,111 KiB after 100 shapes. All 100 undos worked. The saved PNG
matched the one pasted into a second GTK application pixel for pixel.

### Fit the first decode to the allocated canvas

0.1.0-19 starts a 960 × 640 decode when GTK has not yet assigned the canvas
a size. In a large tile this reads the source twice. The follow-up keeps the
latest path pending until allocation. Subsequent changes of zoom, view size or
orientation still request additional detail when needed.

Run four alternating pairs of the archive and the follow-up in the same private
Wayland seat per size and format. Fill an output-sized image with vertical
two-pixel stripes of RGB 26 and 233. Use a lossless PNG and a quality 94 JPEG.
Watch only that file with inotify for opens and closes. After mapping, sample
a 250 × 14 patch around the middle until its mean is in the 96–164 range.
Then take samples at intervals of at least 35 ms for 730 ms or 1,150 ms at 4K.
After another 240 ms compare with the final patch. Report the first sample
showing the pattern area and the first matching the final checksum separately.
At 4K the old first preview averaged these stripes to flat grey.

| Image | First sample ms | Final detail ms | App CPU ticks | Settled KiB PSS |
| --- | ---: | ---: | ---: | ---: |
| 1080p PNG | 287 → 312.5 | 446 → 312.5 | 22.5 → 17.5 | 34268.5 → 34205.5 |
| 1080p JPEG | 202.5 → 301 | 356 → 301 | 18 → 17.5 | 34397 → 34400.5 |
| 4K PNG | 548 → 751.5 | 956.5 → 751.5 | 58.5 → 44 | 80634.5 → 80720.5 |
| 4K JPEG | 356.5 → 615 | 687.5 → 615 | 45 → 39 | 80826.5 → 80735 |

Each figure is a median. All 16 pairs matched final pixels. The earlier coarse
preview appeared sooner. The new first sample already showed final detail and
each large image opened once instead of twice. A 600 × 340 PNG opened once
in both versions. Timings include the IPC sampler and software rendering.
The 100-edit run added 412 KiB opening Markup and a further 168 KiB for edits.

### Full-width screenshots at Fit and Actual Size

When the picture area spans the display and only a small strip is missing,
allow the decoder to target the whole display. The allowance is at most 180
logical rows, one fifth of canvas height and 655,360 more pixels in the target
rectangle. This avoids scaling the image twice. Other windows retain the
canvas target. Existing file and image limits still apply.

Compare `0784acb` with the full-height target in three alternating pairs per
case. Use a private Wayland seat, one CPU and a screen-sized image of alternating
two-pixel dark and light stripes (26 and 233 per channel, PNG or JPEG quality 94).
Sample 250 × 14 pixels near the center, count source opens with inotify, then
press **1** and wait 1.2 s. Medians include sampling and software drawing.

| Image | First visible ms | Fitted PSS KiB | PSS at 1:1 KiB | Viewer CPU ticks through 1:1 |
| --- | ---: | ---: | ---: | ---: |
| 1080p PNG | 656 → 452 | 33,453 → 35,247 | 35,300 → 35,248 | 30 → 20 |
| 1080p JPEG | 433 → 316 | 34,444 → 36,008 | 36,304 → 36,187 | 24 → 15 |
| 4K PNG | 1,246 → 806 | 80,591 → 84,025 | 84,205 → 84,072 | 71 → 37 |
| 4K JPEG | 1,197 → 796 | 80,685 → 84,147 | 84,350 → 84,224 | 65 → 35 |

The fitted stripe sample's channel standard deviation rose from 51.8 to
84.6 at 1080p and from 56.0 to 84.3 at 4K. Actual Size produced 103.5 in
both builds. Zoom required one additional file open before and zero after.
Fitted memory rose by 1.5–3.4 MiB here, with similar usage at 1:1. These
measurements describe this pattern and layout. A clean rebuild with the
additional one-fifth height guard matched all four improved sample hashes
and open counts. A separate 480 × 650 run checked small-window behavior.

### First zoom on a 4K picture

Run the preceding viewer and the candidate in order A, B, B, A on the same private 4K
seat. Open one synthetic 3840 × 2160 PNG, press 1, 0, Right to another copy, 1, Right
to a truncated PNG, Right back to the first file, 1 and Left to the truncated PNG again.
Allow 1.5 s at each step. All samples below are viewer PSS in KiB, with CPU seconds
from the viewer's process counters over the sequence.

| Build | Fit | First 1:1 | Second 1:1 | Third 1:1 | Last error | CPU seconds |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| A, `5afdffd` | 86,234 / 86,097 | 114,182 / 114,033 | 89,840 / 89,687 | 91,018 / 90,861 | 58,610 / 58,453 | 1.89 / 1.85 |
| B, viewer allocation change | 84,036 / 84,057 | 87,656 / 87,641 | 87,664 / 87,652 | 89,003 / 88,966 | 56,599 / 56,559 | 1.90 / 1.90 |

On glibc the viewer requests a 256 KiB mapping threshold at startup unless explicit
allocator options are present. The setting applies only to that process. First zoom retained
about 26 MiB less in these runs. First painted content varied from 381 to 926 ms in the
candidate and from 415 to 558 ms before it. The sample does not establish a startup gain.
The 100-shape test measured +405 KiB for the toolbar and +166 KiB for the edits.

## Accelerated XWayland in 0.1.0-12

This test compared 0.1.0-11 with 0.1.0-12 on a Radeon RX 6600 and Xeon E3-1230 v3.
Each release ran under a private 1920×1080 headless Sway output with GLES, a temporary home and private D-Bus.
Both used the same panel, settings and notification helpers. CPUs 1–6 were available to the test.
The compositor used Mesa 26.2.4 in both builds.
XWayland mapped Gallium 26.1.3 before the change and 26.2.4 afterwards. DRI3 remained available.

Each series discarded one warm-up pair and alternated launch order.
The table shows medians across 20 launches per build. Each launch included ten workspace switches.

| Measurement | 0.1.0-11 | 0.1.0-12 |
| --- | ---: | ---: |
| Wayland display announcement | 102.03 ms | 96.67 ms |
| First matching panel and wallpaper crop | 157.47 ms | 150.34 ms |
| First observed X11 display after that crop | 227.38 ms | 233.95 ms |
| Workspace command round trip, 200 requests | 826 µs | 830 µs |
| Desktop PSS | 117.78 MiB | 110.34 MiB |
| Compositor PSS | 65.08 MiB | 56.49 MiB |
| XWayland PSS | 42.01 MiB | 43.17 MiB |
| XWayland anonymous PSS | 18.34 MiB | 23.18 MiB |
| XWayland file PSS | 23.59 MiB | 19.92 MiB |
| XWayland heap mapping PSS | 13.33 MiB | 10.90 MiB |

Timing started before process launch. The 192×140 crop matched across all measured runs.
The 95th percentile rose from 173.63 to 175.02 ms for the crop and 253.83 to 254.06 ms for X11.
The timing distributions overlap. These results give no clear overall startup gain.
Polling and screenshot encoding add latency. Direct login and physical presentation were outside this test.

Desktop PSS includes the compositor, XWayland and the three helpers measured 350 ms after the crop.
It excludes Sway, other applications and dedicated GPU memory.
The group used 7.44 MiB less PSS, while idle XWayland gained 1.16 MiB.
The heap is part of anonymous memory. A smaller heap alone does not establish lower process memory.
File sharing across processes affects PSS. Other desktop processes on this machine also used graphics libraries.

### X11 clients and retained memory

Six more pairs ran a double-buffered GLX client followed by XCB `vkcube` on the same XWayland instance.
The GLX workload drew 12 rotating triangles at 1920×1050. It measured 150 swaps after 45 warm-up frames.
Vulkan elapsed time includes launch, 150 frames and exit. Memory samples started 650 ms after each launch.

| Median per run | 0.1.0-11 | 0.1.0-12 |
| --- | ---: | ---: |
| GLX frames per second | 59.76 | 59.72 |
| GLX 95th percentile frame time | 16.831 ms | 16.843 ms |
| Vulkan elapsed time | 2523.83 ms | 2521.65 ms |
| XWayland PSS during GLX | 43.18 MiB | 40.55 MiB |
| XWayland PSS during Vulkan | 44.58 MiB | 42.59 MiB |
| Desktop and GLX client PSS | 144.62 MiB | 133.34 MiB |
| Desktop and Vulkan client PSS | 140.18 MiB | 129.31 MiB |
| XWayland PSS 2.4 seconds after Vulkan exit | 44.70 MiB | 45.85 MiB |
| Desktop PSS at the same point | 120.61 MiB | 112.87 MiB |

Each server retained about 2.7 MiB above its own idle PSS after the two clients exited.
One cycle cannot establish a leak or predict memory use during long Steam sessions.
Both builds passed direct GLX rendering and Steam Linux Runtime 32-bit and 64-bit OpenGL and Vulkan checks.
The 32-bit Vulkan probe used the runtime's JSON-GLib library. Both Vulkan probes reported RADV 26.2.4 and successful drawing.
These tests exclude Steam itself, Proton and actual games. Refresh-limited frame times cannot establish maximum throughput.

A further pair ran a fullscreen GLX workload, then opened and closed 12 GLX and Vulkan client pairs.
Between cycles one and twelve, anonymous XWayland PSS changed by 0 KiB before and 8 KiB afterwards.
The test found no sustained growth over these short cycles.

### Uncapped GLX and Gaming Mode

The client disabled vertical sync and called `glFinish` after every swap.
All workloads discarded 120 warm-up frames. Fullscreen tests checked that Gaming Mode engaged and cleared.
Rates describe client throughput. The physical monitor did not present these frames.

| Workload | 0.1.0-11 median FPS | 0.1.0-12 median FPS | Median of paired FPS changes |
| --- | ---: | ---: | ---: |
| Tiled triangles, 1920×1050 | 1744.9 | 1672.7 | −5.86% |
| Fullscreen shader, 1920×1080 | 2046.2 | 2066.9 | −2.79% |
| Heavier fullscreen shader, 1920×1080 | 506.8 | 505.6 | −0.05% |

Two tiled batches covered ten pairs. Each launch ran three 1,500-frame samples.
The FPS columns include all 30 samples per build. Paired changes compare each launch's median with its counterpart.
The fullscreen shader ran 48 iterations per pixel over 1,500 frames in eight pairs.
Six of eight pairs slowed down, despite the higher overall median.
The median per-run 95th percentile frame time rose from 0.633 to 0.685 ms.
The heavier shader ran 320 iterations per pixel over 900 frames in eight additional pairs.
Its median per-run 95th percentile frame times were 2.029 and 2.035 ms, respectively.

The tiled baseline ranged from 1,511 to 2,296 FPS. The new build ranged from 1,496 to 2,161 FPS.
These variations leave a possible uncapped performance regression unresolved.
Compare the same game, scene, driver, graphics settings and frame limit on a direct seat before claiming parity.

### Other XWayland memory options

Four additional runs per setting used 0.1.0-12 and changed only XWayland's launch options.
The default median was 43.11 MiB PSS. Limiting glibc to two arenas yielded 43.08 MiB.
Setting the trim and mmap thresholds to 128 KiB yielded 43.19 MiB.
Using 64 KiB thresholds with two arenas yielded 42.90 MiB.
These small differences do not justify changing allocation behavior for every X11 client.
Disabling glamor reduced XWayland to 24.07 MiB and removed DRI3 in this setup.
The release keeps acceleration and the system allocator defaults.

## Historical measurements

The following records describe earlier implementations and specific test machines.
They include hosted sessions, earlier helpers and old launch commands. Keep them for comparison with their original baselines.
Their measurements do not establish speed, RAM usage or stability for the native login package.
Use the procedures above for current builds.

<details>
<summary>Archived benchmarks and earlier test procedures</summary>

The measurements below use private Linux displays and cover specific workloads.
The original runs used CPU 2, nice 19, idle CPU and I/O scheduling, one build job and one test thread.
The original release samples used all Cargo features. The X11 clipboard release builds used default features.
Each paired comparison used the same logical CPU and workload for both versions.

## Session recovery

The [validated release](validation.md#session-recovery-on-2026-12-27) ran at 1920×1080 on private headless Sway with software rendering.
Both packages used CPU 6 with idle scheduling and nice 19.
Each profile used two independent logins. Measurements began after a 4.5-second warmup and lasted 25 seconds.
The order was previous, current, current, previous, then two Wayland-only samples.

| Profile | Resident processes | Desktop PSS | Anonymous PSS | Compositor PSS | Compositor CPU per 25 s |
| --- | ---: | ---: | ---: | ---: | ---: |
| Previous package | 11 | 95.80 MiB | 43.59 MiB | 25.06 MiB | 2.21 ms |
| Recovery package | 11 | 95.86 MiB | 43.59 MiB | 24.97 MiB | 2.07 ms |
| Recovery package, X11 disabled | 10 | 90.01 MiB | 40.02 MiB | 24.88 MiB | 2.34 ms |

Values are two-run means. Desktop totals include Sway, PickleDE, session scripts, the panel, workspace feed and surviving desktop helpers.
The totals exclude test tools, D-Bus daemons, PipeWire and the authentication agent, which exited without logind.
PSS apportions shared pages. Small differences depend on concurrent library use.
The new default session used 95.78 and 95.94 MiB PSS. Disabling X11 saved about 5.85 MiB here.
Keep X11 enabled for applications that need it.

Process clocks recorded no extra 10 ms ticks during these samples.
The table uses scheduler runtimes for the same compositor threads at both endpoints.
The new compositor consumed 1.14 and 3.00 ms, averaging about 0.008% of one logical CPU.
Several helper threads exited between readings. Endpoint samples cannot estimate full desktop CPU accurately.
Recovery adds no resident process. The compositor reuses child notifications and existing idle checks.

A longer check gave each default profile 34.5 seconds to settle.
It sampled the same 11 processes six times over 125 seconds.

| Profile | Starting anonymous PSS | Ending anonymous PSS | File descriptors | Scheduler time across live threads |
| --- | ---: | ---: | ---: | ---: |
| Previous | 44,632 KiB | 44,636 KiB | 143 | 11.58 ms |
| Recovery | 44,644 KiB | 44,644 KiB | 143 | 9.83 ms |

Both profiles kept 32 threads at each sample. Runtime includes the headless Sway host and all remaining desktop helpers.
Short-lived threads between reads can escape measurement.
The recovery sample used about 0.008% of one logical CPU across the measured desktop processes.
One longer run per package cannot establish an improvement.

### Window switching and fullscreen

A Wayland terminal and X11 event viewer shared one output below a 30-pixel panel.
Each 48-command run checked 24 focus changes, 12 fullscreen entries and 12 exits.
Each profile repeated the run twice after eight warmup commands.
The recovery runs followed an XWayland failure with the X11 window in fullscreen.

| Profile | Verified operations | Median reply | 95th percentile | Mean compositor CPU per run |
| --- | ---: | ---: | ---: | ---: |
| Previous package | 96 | 3.04 ms | 10.59 ms | 365 ms |
| Recovery package | 96 | 2.92 ms | 11.12 ms | 370 ms |
| After XWayland recovery | 96 | 3.44 ms | 9.86 ms | 365 ms |

Reply timing includes opening the local control socket, checking the peer and receiving the compositor acknowledgement.
A separate query checked focus and geometry after each command. Each run took about 6.3 seconds.
These timings exclude display scanout. The samples cannot establish a speedup or predict game latency.

### Recovery resources

- The same native window survived 24 XWayland restarts. Each sample recorded 47 file descriptors and five compositor threads.
- Anonymous compositor PSS rose from 10,040 to 10,080 KiB. The final five readings matched.
- A child closed its readiness pipe and stayed alive for 1.47 seconds. The compositor consumed 20 ms of CPU during that check.
- A stalled startup returned to a retryable state after 12.42 seconds. The compositor consumed 130 ms during repeated diagnostics.
- First opening Session health added 232 KiB of anonymous PSS in the Settings process.
- After 48 more refreshes, anonymous PSS remained 28,028 KiB. The process retained 11 descriptors and six threads.
- Page entry and 48 clicks triggered exactly 49 checks. The hidden page sent no additional requests before Settings closed.

These bounded checks cannot rule out slower memory growth. Hardware validation remains separate.

## Settings that affect memory

| Control | Effect |
| --- | --- |
| Wallpaper → Solid theme color | Releases the built-in wallpaper texture. Lock and blank frames still hide desktop content. |
| Layout → Login resolution | Adjusts the virtual output size at the next login. The 1080p preview keeps its fixed size. |
| Startup apps → X11 compatibility | Turning this off skips XWayland at the next login. Keep it on for legacy clients. |
| Applets and Startup apps | Empty lists skip the login helper. Each selected application can add a resident process. |
| Panel → Usage | CPU and RAM run inside Waybar by default. Disk is optional. |
| Panel → Mini usage charts | Keep 16 byte-sized readings per meter. Existing label updates drive redraws without a sampling timer. |
| Network | Run a bounded device query when the page opens or refreshes. There is no background polling. |
| Input Method | Use the existing Fcitx5 profile. Off stops the service managed by PickleDE. |
| Task Manager | Close the window to release the process. Pause stops automatic polling. Performance skips per-process sampling. |
| Panel → Tooltip delay | One timer serves the current widget. The popup uses the existing reading. Off keeps highlights and skips the timer. |
| Desktop → Monitors | Each selected `waybar-sysmon` widget runs a helper. No monitor helpers start by default. |
| Desktop → Workspace buttons | Waybar subscribes to workspace events. All buttons share one module. |
| Desktop → Opening | Off minimizes redraws. Both animation styles stop their timer when the window finishes opening. |
| Desktop → Gaming mode | Defer passive background frames on fullscreen outputs. See [measured callbacks](#gaming-mode-in-fullscreen). |
| Desktop → Title bar | Standard avoids additional title labels in horizontal and vertical tiles. Thin 3D caps the strip at 24 pixels. |
| Panel → Desktop shortcuts | The optional lower row runs in the existing Waybar process. |
| Clipboard | Set a 0–16 MiB limit or keep only text. A zero limit skips history reads. |
| Settings | Reopening Settings brings back the existing window. Use `--new-window` only when you need another copy. |
| Session health | Checks run on demand. The compositor reuses its existing child notifications and one-second idle checks. |

The resolution picker estimates the size of three 32-bit buffers per output.
The nested session can use one offscreen image and two shared presentation buffers.
At 1280×720 these hold 10.5 MiB. At 1920×1080 they hold 23.7 MiB. At 3840×2160 they hold 94.9 MiB.
The estimate excludes applications, wallpaper and parent compositor memory. Actual resident and shared memory vary.

## Task Manager resource use

The packaged GTK 3 application ran on a private 1440×900 Wayland desktop with software rendering.
The test started with 457 visible processes. It kept the default two-second update interval.
It measured only Task Manager after startup. The shell and other desktop processes are separate.

| View | Time | Mean CPU, one logical processor | Median private memory | Median PSS | Median RSS |
| --- | ---: | ---: | ---: | ---: | ---: |
| Processes | 30 s | 1.27% | 13.14 MiB | 20.99 MiB | 46.70 MiB |
| Performance | 30 s | 0.33% | 13.43 MiB | 21.37 MiB | 47.17 MiB |
| Performance, paused | 16 s | 0.00% | 15.55 MiB | 22.43 MiB | 47.17 MiB |
| Processes, revisited | 20 s | 1.35% | 15.14 MiB | 23.00 MiB | 48.76 MiB |

The test sampled `/proc/PID/smaps_rollup` once per second. PSS apportions shared pages across processes. RSS counts each shared page in full.
The CPU clock recorded 100 ticks per second. The paused interval recorded no additional ticks.
PSS depends on other applications sharing libraries and display buffers. Pausing retains the current window and history.
All four intervals had nine open descriptors per sample. Closing the window ended the process.
The application keeps up to 60 system samples and one record per visible Linux process.
The measurements do not predict physical GPU use or memory on other systems.

## Gaming mode in fullscreen

The release package ran on one private 1920×1080 software output with an idle Weston Terminal.
A 256×128 background surface requested another frame on each callback and damaged a 64×64 area.
The same two clients stayed connected through all five samples.
Only the Gaming mode switch or fullscreen state changed between samples.

| State | Fullscreen | Background callbacks in 3 seconds | Compositor CPU time |
| --- | --- | ---: | ---: |
| Off | Yes | 179 | 0.04 s |
| On | Yes | 0 | Below 0.01 s resolution |
| Exit fullscreen | No | 179 | 0.04 s |
| Enter again | Yes | 0 | Below 0.01 s resolution |
| Switch off while fullscreen | Yes | 179 | 0.05 s |

The compositor kept 22 file descriptors throughout.
Anonymous PSS stayed at 9,600 KiB and 9,612 KiB during the two suspended intervals.
The probe counts background callbacks. It does not measure game frame rates, physical GPU usage or power consumption.
Static backgrounds with no frame requests can show little change.
See [Gaming mode](settings.md#gaming-mode) for activation rules and limitations.

## Waybar tooltip memory

The managed GTK 3 module reuses one popup within the panel. It reads the existing widget's tooltip markup.
Leaving a widget cancels its timer. No polling thread runs while the pointer stays still.

Two private Waybar builds alternated between Settings and Session every visit.
The driver used a 100 ms timer and checked the popup and highlight on all 200 visits per build.
The table compares anonymous PSS at visits 20 and 200.

| Waybar | New GTK window per visit | Reused popup | Open descriptors |
| --- | ---: | ---: | ---: |
| 0.15.0 | +420 KiB | +36 KiB | 13 |
| 0.9.24 | +416 KiB | +36 KiB | 11 |

With popups disabled, anonymous PSS stayed at 8,884 KiB across 300 visits on Waybar 0.15.0.
A separate GTK 3 client loaded the packaged module under LeakSanitizer.
It reported 68,783 bytes across 2,608 Fontconfig allocations after 20, 300 and 1,000 popups.
The disabled control reported identical totals. This check cannot explain all memory changes in Waybar.

Before the accessibility fix, the packaged module completed 2,000 alternating visits in one Waybar 0.15.0 process.
The driver verified both icons and all 400 exits. It sampled both processes after every 20 visits.
An earlier attempt ended with status 143 after sample 1,220. Its private socket disappeared during capture.
The interruption source remains unknown. The table reports the complete repeat from zero.

| Process | Anonymous PSS at 20 | At 1,000 | At 2,000 | After 8 s idle | Open descriptors |
| --- | ---: | ---: | ---: | ---: | ---: |
| Waybar | 8,972 KiB | 9,140 KiB | 9,324 KiB | 9,324 KiB | 13 |
| PickleDE | 12,408 KiB | 12,412 KiB | 12,412 KiB | 12,412 KiB | 26 |

Waybar retained an additional 352 KiB from visit 20. The last 1,000 visits added 184 KiB.
PickleDE's anonymous PSS stayed unchanged during the final 1,000 visits.

### Repeated GTK signal connections

A trace of the same popup found a new `destroy` handler on each show.
Twenty visits retained 20 signal connections and 20 closures after another 20 visits.
The two allocations per visit requested 56 and 72 bytes, totalling 2,560 bytes for that batch.
These allocations remained reachable from the live window.

The [GTK 3.24.41 accessibility watcher](https://github.com/GNOME/gtk/blob/3.24.41/gtk/a11y/gtktoplevelaccessible.c#L204-L218) skips windows with the tooltip role.
The module now sets `ATK_ROLE_TOOL_TIP` before showing the reused popup.
The corresponding batch retained no signal allocations in the second trace.
The trace found no repeated destroy handlers across 60 visits.

Separate runs without tracing checked 100 alternating visits and 20 exits per configuration.
Each popup and hover highlight appeared with a configured delay of 100 ms.

| Waybar | Tooltip role | Anonymous PSS at 20 | At 100 | Change | Open descriptors |
| --- | --- | ---: | ---: | ---: | ---: |
| 0.15.0 | Before | 8,972 KiB | 8,984 KiB | +12 KiB | 13 |
| 0.15.0 | After | 8,980 KiB | 8,984 KiB | +4 KiB | 13 |
| 0.9.24 | After | 9,024 KiB | 9,028 KiB | +4 KiB | 11 |

The 0.15.0 runs ended at the same anonymous PSS.
These short samples confirm the handler fix but cannot attribute the entire historical increase to it.

## Opening and closing windows with Waybar

The 2026-12-26 run used the extracted amd64 package, a private 1920×1080 output and one idle-priority CPU.
Waybar 0.15.0 displayed numbered workspaces and eleven static monitor samples on a 36 px panel.
The session used horizontal tiling, Thin 3D titles, 2 px borders and 8 px gaps.
One terminal stayed open while the driver launched 1,950 terminals and 50 Settings windows.
Each of five stages ran 400 cycles.
They covered Off, Reveal at 80 and 180 ms, and Slide up at 120 and 180 ms.
The driver requested 1,500 closes immediately after mapping and delayed 500 by 230 ms.

All 2,000 clients exited normally. Each close restored the reference window's identity, geometry and keyboard focus.
The median close request to verified restoration took 35.21 ms. The 95th percentile took 68.62 ms.
The maximum was 177.76 ms. These intervals exclude physical display refresh.

| Process | PSS at 20 | PSS at 1,000 | PSS at 2,000 | Change over last 1,000 | Mean CPU |
| --- | ---: | ---: | ---: | ---: | ---: |
| PickleDE | 21.51 MiB | 21.74 MiB | 21.76 MiB | +20 KiB | 9.48% |
| Waybar | 26.62 MiB | 26.63 MiB | 26.63 MiB | +2 KiB | 1.08% |

CPU figures cover 386.22 seconds on one logical processor, including waits. They exclude external monitor helpers.
All 100 restored samples had 31 compositor descriptors and six threads. Waybar had 16 descriptors and nine threads.
Compositor PSS increased by 255 KiB from cycle 20. Its empty baseline rose by 3,456 KiB after the reference terminal closed.
Retained allocations and library sharing affect PSS. These measurements cannot exclude a slow leak.

The compositor used Pixman. System GPU usage included unrelated work.
A separate test used 50 offscreen OpenGL ES clients on an AMD Radeon RX 6600.
Each drew six 640×360 buffers, then submitted its final image through Wayland shared memory.
All 50 displayed the expected center pixel and exited normally.
Median GPU engine time was 1.329 ms per client. Hardware composition and scanout remain unmeasured.

### Nested run with tooltip activity

The release package repeated the 2,000 launches on a private 1920×1080 Sway host.
Each twentieth client stayed open while the pointer hovered over Settings or Session.
The driver checked popup pixels and keyboard focus, closed the client and moved the pointer away.
All 100 tooltips appeared and cleared. All 2,000 closes restored the reference window and keyboard focus.
The median close took 39.28 ms. The 95th percentile took 73.05 ms. The maximum was 196.81 ms.

| Process | PSS at 20 | PSS at 1,000 | PSS at 2,000 | Mean CPU |
| --- | ---: | ---: | ---: | ---: |
| PickleDE | 27.95 MiB | 29.64 MiB | 28.64 MiB | 12.91% |
| Waybar | 21.09 MiB | 21.16 MiB | 19.86 MiB | 0.95% |

These percentages use one logical CPU. The parent Sway host and test driver have separate counters.
Other tests shared library pages at different points. A drop in attributed PSS can reflect sharing.
All restored samples showed 36 compositor descriptors and 16 Waybar descriptors.
The compositor had six threads except at cycle 800, when it had seven. Waybar had nine throughout.
The nested output and pointer activity both changed between runs. The differences cannot isolate tooltip cost.

## Title bars at idle

Nine private sessions compared two tiled Weston Terminal clients at 1920×1080 on logical CPU 6.
Each session used a fresh compositor, a 2 px border, 8 px gaps and the Mist · Steel palette.
Slide up ran for 180 ms when each window opened. The test waited 1.5 seconds before each ten-second sample.
The table reports medians across three runs per style. The order rotated between runs.

| Title bar | Effective strip | Compositor PSS | Anonymous PSS | Main thread CPU per 10 s |
| --- | ---: | ---: | ---: | ---: |
| Standard | None | 23.96 MiB | 9,560 KiB | 0.414 ms |
| Compact | 32 px | 26.26 MiB | 11,056 KiB | 0.366 ms |
| Thin 3D | 24 px | 26.39 MiB | 11,044 KiB | 0.461 ms |

Linux scheduler runtime measures the main thread. Process counters recorded zero 10 ms ticks except one tick in one Compact run.
These small differences do not establish a speed ranking.
Both decorated styles cache visible text and a small button texture. The bevel uses two clipped one-pixel lines.
No title bar timer runs at idle.

Another run closed every window between 500 terminal launches in one compositor.
It changed styles every 100 launches. All empty samples had 16 open descriptors.
The first decorated title increased PSS by 4,354 KiB, including 2,874 KiB of file-backed pages.
The first 100 Thin 3D launches ended 30 KiB above that first decorated sample.
Anonymous PSS stayed at 11,160 KiB across the final 100 launches.
File sharing affects PSS. These short observations cannot exclude slower growth.

## Window effects at idle

Four private 1280×720 sessions each displayed two static GTK windows.
The test build used CPU 6 at idle priority and no panel or wallpaper helper.
Both animation runs used a 2 px border, 12 px inner gap, 16 px outer gap and smart gaps.
Both animations lasted 120 ms. The two control runs used the default settings.
Each sample covered ten seconds after the windows settled.

| Run | Effects | Compositor PSS (KiB) | Anonymous PSS (KiB) | CPU ticks |
| --- | --- | ---: | ---: | ---: |
| 1 | Off | 19,112 | 5,364 | 0 |
| 2 | Reveal | 18,945 | 5,368 | 0 |
| 3 | Slide up | 18,872 | 5,364 | 0 |
| 4 | Off | 19,101 | 5,364 | 0 |

The CPU counter resolves 10 ms ticks, so smaller costs can go undetected.
A second set used the all-features release build at 1920×1080 with the same windows, timing and effects.
The Linux process CPU clock captured activity below one tick.

| Run | Effects | Compositor PSS (KiB) | Anonymous PSS (KiB) | CPU time in 10 seconds |
| --- | --- | ---: | ---: | ---: |
| 1 | Off | 24,459 | 9,544 | 0.381 ms |
| 2 | Reveal | 24,175 | 9,548 | 0.330 ms |
| 3 | Slide up | 24,143 | 9,544 | 0.344 ms |
| 4 | Off | 24,442 | 9,548 | 0.322 ms |

Each compositor held 24 file descriptors and one thread.
Shared library usage can change total PSS. These samples do not establish a memory saving.
They exclude opening frames, active applications, panel widgets and physical display drivers.

The compositor stores four solid strips for the focus border and one pending animation.
Both effects clip the existing surface. Slide up moves its input region with the visible pixels.
One timer requests updates every 30 ms during opening. The last update restores the full view.
The animation schedules no more frames after completion.
Battery, brightness and media are opt-in Waybar modules.
Battery updates every 60 seconds and brightness every 10 seconds.
Media follows player events and refreshes every five seconds to clear stale titles on Waybar 0.9.24.

## Window opening CPU time

A private 1920×1080 output ran the all-features release build on CPU 6 at idle priority.
Each trial opened one static GTK window in a 980×680 floating frame with a 2 px border.
The test rotated the order after each round and discarded the first round to warm up the renderer.
It read the compositor's process CPU clock before starting GTK and 300 ms after the client's ready signal.
The client sent that signal 160 ms after presenting the window.

| Opening style | Median compositor CPU time over nine openings |
| --- | ---: |
| Off | 3.600 ms |
| Reveal, 120 ms | 6.504 ms |
| Slide up, 120 ms | 6.752 ms |

A second run compared all durations on the same setup, with seven measured openings per combination.
The median with opening animations disabled was 3.986 ms in this run.

| Opening style | 80 ms | 120 ms | 180 ms |
| --- | ---: | ---: | ---: |
| Reveal | 6.222 ms | 7.203 ms | 9.027 ms |
| Slide up | 5.973 ms | 6.962 ms | 9.394 ms |

Choose 80 ms for fewer animation frames. Off used the least CPU in both runs.
The order of the two styles changed between runs at 120 ms.
These times include mapping and drawing the window. They exclude client CPU time.
Window visibility latency requires a separate wall clock measurement.
Other clients, output sizes and display drivers can change the results.

## Workspace buttons

The numbered buttons share Waybar's workspace module and one event subscription.
An attention request updates the relevant workspace without starting a timer.
The compositor keeps at most eight pending Wayland activation requests per client and 64 in total.
It rejects requests older than five seconds, consumes each token once and discards pending tokens on lock.

The panel disables GTK transitions on workspace buttons and their labels. Window opening animations remain independent.
Four fresh 1920×1080 sessions compared the original transitions with immediate changes in each scene.
The run order was original, immediate, immediate, original. Each value averages two runs.
After eight warm-up changes, the driver switched between two workspaces 60 times at 75 ms intervals.
It allowed 250 ms for the final draw. Process CPU clocks included all threads.
Totals include the software compositor, Waybar 0.9.24 and the workspace label process.
They exclude the driver, terminal clients and optional monitors.

| Scene | Original CPU time | Immediate CPU time | Reduction |
| --- | ---: | ---: | ---: |
| Empty workspaces | 560.0 ms | 255.3 ms | 54% |
| One static terminal per workspace | 654.5 ms | 428.0 ms | 35% |

With two terminals, Waybar alone used 210.8 ms with transitions and 63.4 ms without them.
These figures describe repeated workspace switches on a software output. They do not measure whole-session CPU savings.

### Numbered buttons compared with the text label

The extracted amd64 package ran four more 1080p sessions with one static terminal on each workspace.
The first and last sessions used the default label. The middle two used numbered buttons and the compact picker.
Each session included eight warm-up switches, a 3.5-second pause, a 15-second idle sample and 60 switches.
Each row averages two samples from the same three processes described above.
The memory totals use Linux proportional set size (PSS) at the end of the idle interval.

| Workspace display | Idle PSS | CPU time in 15 s idle | CPU time for 60 switches |
| --- | ---: | ---: | ---: |
| Default text label | 53.49 MiB | 0.53 ms | 545.3 ms |
| Numbered buttons | 53.97 MiB | 0.54 ms | 481.9 ms |

The numbered buttons added approximately 0.48 MiB PSS. Both configurations used less than one millisecond of idle CPU time.
Active times varied from 519.7 to 570.8 ms with the text label and 436.1 to 527.6 ms with buttons.
These ranges overlap. The measurements cannot establish which display will use less CPU on a different machine.

### Settings window on the packaged desktop

The separate `desktop-settings` check used the packaged executable at 1920×1080 with the default workspace label.
It included Waybar, the workspace helper, wallpaper and settings bridge. It excluded hardware indicators and external monitors.
The idle session used 61.40 MiB PSS. Opening Settings raised the total to 122.24 MiB.
Ten requests from another workspace returned to the original window. An explicit second window raised PSS to 169.85 MiB.
Closing Settings returned the session to 61.50 MiB.
Switching from Nightfall to a solid background reduced PSS from 62.49 to 56.56 MiB in the final pair.
These are single-machine observations. A full login with device services and XWayland will use additional memory.

## Optional panel widgets

CPU and RAM start enabled. Select Disk for root filesystem usage. Clear any checkbox to stop that reading.
Studio and Compact draw small line charts. Classic draws bars. Each chart stores up to 16 percentage values.
The GTK module uses existing Waybar label updates, without a separate process or additional sampling timer.
The Settings preview uses fixed examples. Disabling **Mini usage charts** keeps the selected numeric readings.
The detailed monitors add I/O rates, temperature, GPU statistics or richer tooltips.
Select only the extra readings you use. **Clear monitors** switches these helpers off on Apply.
Detailed network, CPU, memory and volume monitors suppress duplicate native indicators.
Disk space and disk throughput measure different things and can appear together.

**Local only** selects seven helper modes. **Waybar preset** selects eleven.
The latter includes Codex, which starts its own app server, and ping, which starts short-lived probes.
Volume listens to audio events. Tibo and weather refresh from external services.
These choices do not change the applications selected for startup.
The figures below cover the built-in modules and exclude the external monitor helpers.

A private 1280×720 nested session ran the packaged compositor with Waybar 0.9.24 on a software Sway output.
Each run started Waybar with a static label and the listed modules. Each interval lasted 31 seconds after startup.
The usage meters read CPU, memory and root disk usage at their standard intervals.
The test player kept the same track active. The private bus ran playerctld 2.4.1.

| Modules | Waybar CPU | Waybar PSS | Waybar threads | Compositor CPU |
| --- | ---: | ---: | ---: | ---: |
| Static label only | 0.080 ms | 21,643 KiB | 6 | 1.080 ms |
| CPU, RAM and Disk | 9.257 ms | 21,867 KiB | 9 | 4.602 ms |
| Media controls | 14.168 ms | 22,188 KiB | 7 | 2.648 ms |
| Static label after media | 0.068 ms | 21,725 KiB | 6 | 0.846 ms |

Media controls also activated `playerctld`. It used 2.472 ms of CPU and 715 KiB of PSS during the sample.
The track disappeared 4.15 seconds after the player exited.
The shared service remained available after removing the widget. It held 723 KiB of PSS during the final sample.
The table excludes the parent compositor, player, D-Bus and test driver.
These single samples illustrate the cost of each group. Track changes and other panel modules can change the results.

## Reproduce the samples

The following commands cover the standard desktop workloads. The window and widget measurements above used separate private clients.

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

</details>
