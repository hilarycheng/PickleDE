# Capture an AMDGPU incident

## Automatic recording since 0.1.0-21

After installing, sign in to the new PickleDE session. Open **Settings → System**
(or `/opt/PickleDE/bin/picklede-tools settings system`), enable **Record GPU resets
automatically** and choose **Apply**. The switch defaults to off. The saved
`gpu_recording` boolean in the ordinary PickleDE desktop preferences also
takes effect on the next sign-in. No terminal or extra login service is needed.

Check the status below the switch. **Watching for faults and resets** means
both sources are active. A journal-only status means the graphics observer could
not connect or was disconnected. Use **Refresh** for a current status.
**Stop for now** pauses until **Resume** or the next sign-in. Turn the switch
off and apply to disable recording across logins. **Open folder** opens Pickle FM.
The session owns the recorder through a pipe. On logout or pipe closure it
finishes a pending report and stops its reader. A lock ends compositor tracing.
The journal remains active. Unlock requests a fresh compositor history.

### Startup status in 0.1.0-22

A saved switch means recording is requested. Check the status to confirm it
is running. Run `/opt/PickleDE/bin/picklede --ctl gpu-capture status` inside
the signed-in desktop to check without changing the session.

| Status | Meaning |
| --- | --- |
| `tracing` | The kernel journal and compositor observer are active. |
| `journal-only` | The journal reader is active without compositor timing. |
| `kernel-empty` | No readable kernel entry for the current boot after two probes. This can include restricted visibility. |
| `kernel-timeout` | The second attempt timed out. |
| `kernel-unavailable` | The journal command could not start or returned an error. |

Only an empty, invalid or timed-out initial result triggers one automatic
retry in managed mode. The first check has a three-second limit. After a
500 ms delay the second has 1.7 seconds. An explicit command failure stops
immediately. **Retry** runs a fresh check. There is no background polling
or change to journal access. A stop or logout cancels a pending check.

## Manual recording

To record only the journal, run the first command as your ordinary user.
For additional compositor timing use the second command instead. Stop with
**Ctrl+C**. The automatic and manual modes share one exclusive reports folder.
The manual graphics observer stays disconnected after locking.

```bash
/opt/PickleDE/bin/picklede-tools gpu-capture
/opt/PickleDE/bin/picklede-tools gpu-capture --compositor
```

Both modes use the current boot's journal through `/usr/bin/journalctl`.
An empty, inaccessible or unavailable kernel journal stops recording. Check
the status and retry once the journal is available. No elevated privilege is
requested. A sudden power loss or failure of the journal can lose events.
Do not provoke a reset.

## What to expect

An AMDGPU page fault, ring timeout, GPU reset or ring reset after startup
triggers a report. The recorder retains up to 384 matching
events from the preceding 60 seconds. It keeps the first triggering event and
up to 127 later records. A further trigger extends the 10-second tail, up to
30 seconds from the first trigger. The recorder sleeps between input and
deadlines. Stopping during a capture saves a partial report. If the journal
stream ends, the command reports an error and labels the partial report.

Reports are private JSON files under `$XDG_STATE_HOME/picklede/gpu-capture`
(default `~/.local/state/picklede/gpu-capture`). Each is limited to 128 KiB.
Only the newest eight recorder reports are retained. Copy any report you
need to keep to a separate private directory. Check the contents before
sharing. Nothing is uploaded.

Compare `mono_us` within one boot. Values use the journal's monotonic
microsecond timestamps. The file includes the time of saving in Unix
microseconds, the reason recording ended, selected AMD fault fields, ring
and reset events, and relevant journaled PickleDE display errors. A reported
process name and PID are diagnostic clues. A same-user executable basename
is included only when available and consistent with the process name.
Neither event order nor a process name establishes the cause of a GPU hang.

The recorder inspects AMD device dump availability at trigger and completion.
It never reads the contents, which could include private graphics data. It
stores no raw journal messages, command lines, screenshots or video. Events
that the kernel or display manager does not send to the accessible journal
can be missing.

## Compositor metadata

The single, optional `watch gpu-trace` subscriber receives 16-byte records
from the session control socket. Timestamps use the same Linux monotonic
clock as the journal. A slow reader loses records instead of stalling rendering.
The reader stores up to 65,536 records (1 MiB of event data). The incident
includes counts in the time window and selected samples near the trigger,
across the interval and for each observed operation. A busy desktop can evict
older events before 60 seconds. `evicted_since_start`, `disconnected` and
`sequence_gaps_since_start` help interpret missing samples. Sequence deltas
wrap at 65,536. Reports near the size limit drop samples first and then the
optional compositor section if necessary.

Events cover surface commits, destruction of client buffer objects, renderer
DMA-BUF import outcomes, Pixman and GLES rendering, EGL swap, parent SHM
submit and release, scanout composition, legacy modesets, page flip submission,
completion, slot reuse and recovery paths. A buffer destruction does not prove
the client's release time. Slots refer to the compositor's own buffers. This
renderer uses legacy KMS flips. No atomic commit, client direct scanout, explicit
GPU fence or per-client release timing is inferred. No pixels, window titles,
input events or application identifiers enter the graphics stream.

## Separate administrator diagnostics

These optional steps require an authorised administrator on a maintenance
machine. They are outside the recorder and were not run in package tests.

- For ftrace, use a private root shell with `umask 077`. Check
  `/sys/kernel/tracing/available_events` and the exact event format first.
  Use a new, uniquely named directory under `/sys/kernel/tracing/instances/`.
  In that instance only, set `tracing_on` to 0, select `mono` in `trace_clock`
  if supported and set a small `buffer_size_kb` per CPU. Enable just the
  reviewed event, for example `events/drm/drm_vblank_event/enable` if present.
  Set `tracing_on` to 1 for a short observation, then 0. Copy `trace` into a
  private file, disable the selected event and remove only that instance.
  If instances or permissions are unavailable, stop. Leave global tracing alone.
- A naturally occurring device dump may expire quickly. Verify the resolved
  `/sys/class/devcoredump/devcdN/failing_device/driver` is `amdgpu` before
  deciding whether to collect it. Only with separate approval, read that exact
  `data` file into restricted local storage with an explicit byte limit, for
  example `head -c 16777216` to retain at most 16 MiB. Mark possible truncation.
  Never write to the sysfs file or force a dump. Raw data can contain private
  memory. Do not upload or share it.
