# Pickle Text Viewer

The read-only viewer uses Slint and a shared Rust core. Merge and performance work remain deferred.
The design below includes proposed work. Windows runtime validation remains open.

## Reading and copying

Text, Log and text Compare wrap by default. Hex displays 16 bytes per row.
Move with `h j k l` or drag to select. Use `v` for characters and `V` for whole logical lines.
Use `Ctrl+V` in the document for a rectangular selection. Press `Esc` to cancel.
Copy with `y` or `Ctrl+C`. Without a selection, copy takes the current line.
Selections and clipboard output have a 1 MiB limit.

Focus Search with `/` or Jump with `:`. Both fields accept `Ctrl+V`.
In the document, `p` pastes into the last active field, initially Search.

## Why a viewer

Opening a very large log in Vim can delay the first useful action. A reader
usually wants to inspect a few lines, jump to the end, find an error or compare
two captures. Open read-only at the requested position and draw the first
viewport as soon as its bytes arrive. Keep Vim's familiar navigation. Skip a
whole-file editor buffer, syntax tree, undo history and initial line count.
Editing or merging requires a separate, explicit action.

A 10 GiB log is an ordinary workload. The same design must support 100 GiB and
larger seekable files without an application size cap. File length affects the
time to read every byte. It should have little effect on the work required to
open a file, seek to a byte or display one screen.

## Entry points and UI

- Run standalone on Windows and Linux, including a native Wayland session on
  PickleDE. No resident viewer process or desktop session dependency.
- Offer **Open With → Pickle Text Viewer** for a file in Pickle File Manager.
  Offer **Compare** for two files or two folders, with the left and right names
  visible before a merge. Support the same choices in the standalone file picker.
  Leave existing file associations alone.
- Use a native themed window with a mode selector, a document area and a compact
  status bar for position, encoding, follow state and cancellable work. Keep
  keyboard focus and the selected byte when switching representations.
- Follow PickleDE font, accent, theme and light/dark changes. Support Windows
  system colors, fonts and custom themes. Check keyboard navigation, scaling,
  contrast and screen-reader labels on both platforms.
- Share one Rust file core and keep platform adapters small. Measure Slint as a
  candidate before choosing a toolkit. Compare first paint, input latency, text
  shaping, accessible controls, idle CPU and memory on both platforms. Avoid a
  WebView and duplicate heavyweight platform implementations.

## Four modes

| Mode | Actions |
| --- | --- |
| Log | Tail live output, pause when scrolling back and resume on request. Follow rotation or truncation with a visible marker. Show severity, custom highlights and filters. Search progressively by literal or regular expression, inspect surrounding lines, bookmark matches and jump to a timestamp. |
| Text | Use `j` and `k` for lines, `gg` and `G` for start and end, `/` for search, and `n` and `N` for next and previous. Jump to a line or a decimal/hex byte offset. Show progress if reaching an unvisited line requires counting. |
| Hex | Open any byte stream from a file, including invalid text and binary data. Show offset, hexadecimal bytes and ASCII together. Search for bytes. Switch to Text and back at the exact byte, including a byte inside a multibyte character. |
| Compare | Align two text views or two binary/hex views. Show a folder tree with added, missing, changed, unchanged and unreadable entries. Navigate to the previous or next difference. Show pending comparisons separately from equal results. Offer directional merge only after preview. Defer three-way comparison. |

Support explicit encoding overrides including UTF-8, UTF-16 LE/BE and Big5.
Preserve byte positions across decoding, display malformed input visibly and
allow immediate Hex access. A text detection failure must never block opening.

## File and search model

1. Use checked 64-bit byte offsets, lengths, seek positions and match ranges
   throughout, including UI navigation. Read bounded windows around the visible
   range. Decode only visible text with enough overlap for split characters,
   line endings and matches. Display a segment of a huge line without reading
   its entire length. Jump to the tail by offset without counting prior lines.
2. Keep a fixed memory budget for read windows, decoded fragments, queued work,
   match pages and comparison blocks. Reuse recent windows and cheap controls.
   Limit read-ahead and discard stale work on a seek, file change or close.
   Keep only sparse, capped in-memory checkpoints as needed for line jumps.
   Do not build a mandatory index, write a disk index by default, rescan at
   launch or persist a full result list. Avoid writes to the source.
3. Run scans away from the UI in cancellable chunks. Surface the first result,
   scanned bytes, progress and partial-result state while scrolling, seeking
   and Hex remain available. Bound results even when every line matches.
   Handle matches crossing chunk boundaries. Define regex limits explicitly
   and report unsupported patterns or exceeded budgets instead of silently
   losing matches. Time jumps must handle missing or unordered timestamps.
4. Track file identity and generation as well as length. Observe change events
   when following, coalesce appends and sleep when idle. Detect replacement,
   truncation, deletion and temporary access failures. Invalidate affected
   results and checkpoints. Never join bytes from different generations.
5. Stream tree traversal, byte checks and block comparisons with backpressure.
   Treat size and time as hints. Mark incomplete regions when exact alignment
   exceeds the work budget and allow targeted refinement. Keep previews and
   difference navigation useful before a whole comparison finishes.

## Safe merge

Start both sides read-only. In a separate merge mode, show the source and
destination, explicit left-to-right or right-to-left direction, changed regions,
encoding and line-ending effects. Preview the result before **Save As**.
Require explicit confirmation before replacing any existing destination.
Recheck identity and changes immediately before saving, handle same-file aliases
and refuse stale or ambiguous writes. A cancellation or failed write must leave
the originals intact. Avoid implicit directory synchronization or deletion.

## Acceptance plan

These are proposed checks, with no measured results yet.

| Fixture | Evidence required on Linux and Windows |
| --- | --- |
| Populated 10 GiB synthetic log | Measure launch to first readable screen, first input, end and random seeks, first match and complete literal/regex scans. Test frequent, absent and boundary-spanning matches. Record bytes read, throughput and cancellation latency while scrolling and switching to Hex. |
| Sparse 100 GiB or larger file with known markers | Verify first screen, jumps on either side of 4 GiB, midpoint, last byte and round-trip offsets. Cancel progressive work early. Avoid writing 100 GiB of padding. Sparse seeks do not establish real-media full-scan speed. |
| Huge single line, invalid encodings and arbitrary binary | Bound first paint, horizontal navigation and RAM. Check byte searches, split characters, encoding overrides and exact Text/Hex positions. |
| Growing, rotated, replaced and truncated log | Check follow, pause, resume, bookmark validity, stale results, file removal and recovery. Verify low sustained idle CPU and no busy polling. |
| Two populated files and folder trees | Verify partial and complete differences, previous/next, both merge directions, preview, Save As, cancellation, conflicts, permissions and external changes. Hash both originals before and after read-only operations and failed saves. |

Separate cold and warm runs. Record file layout, storage, build, OS and hardware,
time to first screen, repeated interaction latency, sustained idle CPU, resident
and peak process memory, filesystem reads and writes. Separate application
memory from the OS page cache. Compare small and large files at the same window
size and memory budget. Confirm that no disk index appears on open, search or
close. Report real throughput only from populated data. Sub-second full scans
of 10 GiB are aspirational. A single pass in one second would already need
10 GiB/s of reads before accounting for decoding and regex work.

## Interaction references

[Klogg](https://klogg.filimonov.dev/) illustrates large-log inspection and regex
filtering. [WinMerge](https://winmerge.org/) illustrates side-by-side file and
folder comparison. Use these workflows as references for an original design.
