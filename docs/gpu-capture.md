# Capture an AMDGPU incident

The recorder is off by default. Run it in a terminal as your ordinary user before
working normally. Keep the terminal open and stop with **Ctrl+C**.

```bash
/opt/PickleDE/bin/picklede-tools gpu-capture
```

It uses the current boot's journal through `/usr/bin/journalctl`. If the kernel
journal is empty or unreadable, capture exits. No permission change, login service,
driver option or restart is required by the recorder. Do not provoke a reset.

## What to expect

A GPU or ring reset or an AMDGPU ring timeout after startup triggers a report.
Standalone page faults are context. The recorder retains up to 384 matching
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
can be missing. No ftrace, renderer instrumentation, direct scanout, DMA-BUF
or fence tracing is enabled by this tool.
