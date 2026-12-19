# PickleDE

A tiling Wayland desktop with a Rust compositor.
See [DESIGN.md](DESIGN.md) for goals and [TASKS.md](TASKS.md) for progress.

## Try the tabbed desktop

Use the [1080p preview](#nested-presentation) from a Wayland session after building the release binary.
The preview needs Weston Terminal, gedit, Waybar, Fuzzel and the GTK 4 Python bindings.

```bash
bash scripts/low-priority cargo build --locked --release --all-features
bash scripts/picklede-preview-1080p.sh
```

1. Type in the focused terminal. Click **Welcome.md** for shortcuts, then click the terminal tab to return.
2. Click **Settings** on Waybar to [choose a layout, theme, indicators and startup programs](#picklede-settings).
3. Click **Session** and choose **Close this preview**. This also works when the parent desktop reserves Super shortcuts.

Run `bash scripts/picklede-preview-1080p.sh --desktop` for an empty workspace with the Cinder palette and Nightfall wallpaper.
The bottom row opens Applications, Terminal, Text Editor, Themes and Settings.
Use **Settings → Panel → Desktop shortcuts** to switch icons or hide the row.
Add `--fullscreen` to either preview command to fill the parent display.

The preview discards its settings on exit. It skips [login applets and startup applications](docs/settings.md#login-services-and-applets).
For a persistent desktop, see [Install a login session](#install-a-login-session) and [validation limits](docs/validation.md#what-the-tests-establish).

## Headless tests

Run this single shell command from the repository root on Linux.
CPU 2 is the assigned logical CPU on this host.
The command uses one CPU, one build job and one test thread.
Compiler and test processes run at nice 19 with Linux idle CPU and I/O scheduling.
The Cargo test profile optimizes `png` and `miniz_oxide` for full-screen capture checks.
The compositor retains debug checks. The release profile and screenshot deadlines stay unchanged.
The launcher warns if `chrt` or `ionice` cannot apply its idle policy.
The other limits still apply. Disk scheduling depends on the underlying device and scheduler.
Use `bash scripts/low-priority cargo check --locked` for the same limits on a separate build.
The launcher only affects that command and its children.

The Rust toolchain, native build dependencies, and locked Cargo dependencies must already be available locally.
Rendering requires Pixman and PangoCairo development libraries, plus a sans-serif font for tab titles.
Keyboard initialization requires local XKB data for the evdev rules, pc105 model, and US layout.
The shell needs Bash, `taskset`, `nice`, `mktemp`, `dbus-run-session`, and `timeout`.
The Linux test drivers use `setpriv --pdeathsig TERM` from util-linux for long-lived child processes.
The environment must permit CPU 2 affinity and local Unix socket creation.
If a sandbox blocks socket binding, use a permitted local shell.

```bash
bash scripts/headless
```

Tests require Python 3.11+, GNOME settings schemas, PyGObject, dbus-python, dpkg-deb, binutils and Xwayland.
Install wl-clipboard for the private copy, search, restore and paste test.
With Sway, Fuzzel, XTerm and xclip installed, run `bash scripts/headless interactive fuzzel_restores_an_x11`.
These applications only drive this test. PickleDE handles clipboard transfers internally.
Install slurp to test cross-output selection and Escape cancellation on an isolated Wayland socket.
Install GdkPixbuf introspection data for the interactive two-output checks (`gir1.2-gdkpixbuf-2.0` on Ubuntu).
With Waybar and Fuzzel installed, the suite checks pixels on a private virtual desktop.
Install GTK 4 introspection data to exercise PickleDE Settings, application selection and palette changes.
Weston Terminal, gedit, Waybar and Fuzzel enable the private 1080p preview checks.
Use swaybg for the separate GNOME wallpaper and layer tests.
Run `bash scripts/headless interactive preview_script` to check the launcher and type into its disposable shell.
With grim installed, the check waits for a resized preview frame before clicking the scaled tabs.
Run `bash scripts/headless interactive desktop_preferences` to check the panel, launcher and GTK controls.
With Mako and notify-send installed, the suite checks notification creation, replacement, dismissal and theme switching.
Install PipeWire tools, GStreamer tools, its PipeWire plugin and xdg-desktop-portal-wlr for the stream test.
Install swaybg to verify capture of the second virtual output with distinct background colors.
Install xdg-desktop-portal to verify the public ScreenCast API and its PipeWire socket in the private session.
On Linux, `bash scripts/headless interactive` runs the real chooser through the portal on a private headless Sway seat.
This check uses slurp, swaybg and the stream dependencies. It verifies the host socket's PID before sending simulated input.
It checks that Super + Shift + P disconnects the active stream.
With Fuzzel installed, it also cancels the session menu and enables sharing through a new menu.
With Fuzzel and weston-simple-shm installed, it also tests pre-launch placement after the launcher exits.
The same command exercises clipboard search and the packaged screenshot shortcuts using synthetic input.
With Waybar installed, it opens the workspace menu and verifies workspace switches on the private display.
Use `bash scripts/headless interactive portal_chooser` to repeat just the sharing workflow.
Optional client tests skip missing tools. The private D-Bus configuration disables service activation.

Set `PICKLEDE_CPU` to choose a different CPU. The command clears desktop connection variables and uses a temporary build directory by default.
Set `CARGO_TARGET_DIR` to an isolated absolute directory to reuse builds; that directory is retained after testing.
Each socket test creates its own private runtime directory inside the temporary directory.
Temporary files are removed when the command exits.
The command tests default, native-drm, native-input, and combined builds serially in the same build directory.
Each configuration has ten minutes for a low-priority build, followed by five minutes for tests.
The launcher allows five seconds for termination. Individual client and service deadlines stay unchanged.
Set `PICKLEDE_TEST_TIMEOUT=900s` to use a single combined deadline per configuration instead.
Native tests use mocks, ordinary files, and private socket streams; they never open real display or input devices.

The suite covers CLI startup, virtual output, xdg-shell configure timing, ACK handling, and lifecycle cleanup.
It also renders a real client's shared-memory buffer with Pixman and checks every framebuffer pixel.
The checks cover window colors, clear background, unmap, remap, and destruction.
They also verify that buffers submitted before configure ACK never appear in the framebuffer.
The `--serve` test verifies SHM submission, frame callbacks, buffer release, and clean socket shutdown.
It also checks the virtual seat, keymap, and pointer focus announcement.
Two real clients verify keyboard and pointer routing with simulated events, including implicit grabs and unmap cleanup.
Tiling checks use one, two, and three real clients with configure sizes and exact framebuffer pixels.
They cover geometry offsets, tile clipping, input coordinates, reflow, and a grab across window removal.
It does not verify physical displays, input devices, or GPU buffers.

## Headless rendering

`picklede --serve` keeps one 1280×720 CPU framebuffer with an opaque black background.
Newly mapped toplevels occupy equal-width columns by default. One window receives the entire output.
Initial configure suggests the prospective tile size without reserving space for an unmapped client.
Map, unmap, role destruction, and disconnect recalculate the layout and configure affected clients.
Clients receive four tiled-edge states and redraw at the suggested size.
Existing buffers remain unscaled and clipped to their tiles while clients respond.
Window geometry offsets apply equally to rendering and pointer coordinates.
Rendering runs after surface changes, without a continuous refresh loop.
The server paces consecutive frame callbacks at the advertised 60 Hz. Waiting surfaces share a one-shot timer.
Hidden tabs and workspaces keep their requests until they become visible again.
Pointer and keyboard dispatch do not wait for a frame timer.
The compositor clips drawing to the assigned rectangle. It does not negotiate client size constraints.
This foundation has no GPU rendering.
Run `picklede --ctl screenshot > screen.png` to capture the desktop.
Supply four integer arguments for x, y, width and height to capture a region. Out-of-bounds requests fail.
The compositor stops encoding when the PNG exceeds 16 MiB, including the final chunk.
The CLI enforces the same limit and checks both ends of the PNG before writing to stdout.
The limit covers compressed data. The raw snapshot still needs four bytes per pixel during encoding.

## Layers, locking and capture

Layer shell clients such as status bars can reserve an edge. Overlay clients can request keyboard focus.
Super + L or `picklede --ctl lock-session` starts swaylock. Only the launched locker can bind the session lock protocol.
The lock screen uses a solid desktop palette background. The default is Cinder.
While locked, the compositor hides normal surfaces, disables shortcuts, redacts IPC snapshots and rejects capture.
The redacted snapshot reports `locked` immediately and `lock_confirmed` after the protected frame.
Nested sessions wait for the parent compositor's frame callback. This does not certify physical scanout.
On Linux, each nested buffer uses a size-sealed shared file when available.
The compositor copies changed rectangles after the parent releases the buffer. Other systems use bounded row writes.
If the locker exits without unlocking, the compositor keeps the output locked and starts one replacement.
If that attempt fails, the session remains locked. Use an isolated test environment during development.
Use top-level `idle_lock` and `idle_blank` in seconds to request idle locking and blank locked frames.
Zero disables a timer. Blanking clears the framebuffer without switching physical display power.

The optional `screencast` plugin can run the wlr portal backend in the session.
Only that process can bind the screencopy protocol. The compositor initially denies frame requests.
Use `picklede --ctl share start` to allow the backend to copy shared-memory frames.
Run `picklede --ctl share stop` to revoke access. Locking or changing the desktop dimensions also revokes access.
The headless suite uses a scripted chooser to decline one request and select an output for another.
It checks an isolated PipeWire graph during capture and after revocation.
The suite separately drives the default slurp chooser on two virtual outputs and checks cancellation.

## Clipboard and input methods

Wayland clients use the seat data device for drag and drop and text or image selections.
Run `picklede --ctl clipboard` for recent entries or `picklede --ctl clipboard search WORDS` to filter them.
Use `picklede --ctl clipboard restore ID` to offer the selected bytes again.
By default the in-memory history keeps up to 32 distinct entries and 16 MiB of content.
Open **Settings → Clipboard** to adjust the limit, turn image storage off or clear saved entries.
**Apply** saves the limit and image preference. **Clear history… → Clear now** acts immediately.
**Refresh** shows usage without listing copied content. The page never polls in the background.
Run `picklede --ctl clipboard usage` for the entry count, saved bytes, byte limit and text-only flag.
Run `picklede --ctl clipboard clear` to discard history and cancel pending searches and reads.
The current selection stays available for pasting. A restored selection can still hold its own data.

In `desktop.json`, set `"clipboard_mib": 2` for a 2 MiB limit or use 0 to disable history.
Set `"clipboard_text_only": true` to exclude images. Use `picklede --ctl reload` after editing the file.
The limit accepts whole numbers from 0 to 16. Lowering it discards oversized entries and then the oldest entries.
Turning off images removes saved images. Later increases do not recover removed entries.

Super + C opens a list of 120-character previews. Type to filter these previews.
The menu displays embedded NUL bytes as ␀. Restoring the entry preserves the original bytes.
Choose **Search full text** to find text beyond a preview, then select a matching entry.
Escape cancels the search and preserves the current clipboard.
History supports UTF-8 text, PNG and JPEG. It skips transfers larger than 4 MiB or the configured total limit.
Restored UTF-8 text offers plain text and `UTF8_STRING` alongside the original type.
Images and invalid UTF-8 keep their original type only.
Clients using temporary Wayland windows for clipboard access still need keyboard focus.
For restored and retained copies, PickleDE invalidates old Wayland offers when the selection or focused client changes.
Moving between windows of the same client keeps the offer valid.
Locking cancels pending compositor clipboard transfers and rejects new clipboard commands.
Completed history stays available after unlock and disappears when the session exits.

With XWayland enabled, copy and paste up to 4 MiB between Wayland and X11 applications.
PickleDE supports UTF-8 text, PNG and JPEG on `CLIPBOARD`. Mouse selection (`PRIMARY`) stays separate.
PickleDE converts legacy X11 `STRING` data to UTF-8. It only sends `STRING` when Latin-1 preserves every character.
PickleDE imports one format per X11 copy. It prefers PNG, then JPEG, then text.
Text-only history gives text priority. An image can still be pasted without entering history.
An X11 window needs keyboard focus to start a copy or request a paste. X11 clients share one display.
Super + C searches both sources. PickleDE skips incomplete or oversized X11 transfers.
Switching to Wayland or locking cancels pending exports. Data already delivered cannot be revoked.
Disabling history still allows live pastes. The compositor uses its existing XWayland connection.
PickleDE keeps the last completed X11 selection if its owner exits.
X11 applications can request [`SAVE_TARGETS`](https://wiki.freedesktop.org/ClipboardManager/) before exiting. PickleDE acknowledges the supported format after the last chunk arrives.
It also keeps a completed Wayland history copy when the source disconnects with XWayland enabled.
Explicitly clearing the active clipboard removes the selection. Saved history has its own clear command.
The active selection can retain up to 4 MiB outside history. Shared entries reuse the same bytes.

For text input v3, configure a foreground input method v2 process under the plugin name `input-method`.
Only this process receives access to the input method manager.

## Window shortcuts

Super is the logo key. A split places the next window beside or below the selected window.
The login profile and 1080p preview start all ten workspaces in tabbed mode.
New tabs receive keyboard focus. Closing a selected tab restores focus to the next visible window.
Use Super + Space to cycle or Super + Left and Right to change tabs.
Layout changes affect the selected container. Click a tab or stack strip to select its window.
The scratchpad recalls the last hidden window in this workspace.

Press Super + Tab or right-click the workspace label in Waybar to search all open windows.
The list puts other windows on the current workspace first. The focused window appears last.
Select a title with Return to switch to its workspace and reveal hidden tabs or scratchpad windows.
Escape cancels without changing focus. The chooser runs only while open.

| Shortcut | Action |
| --- | --- |
| Super + H or V | Split horizontally or vertically |
| Super + E or Shift + Super + E | Arrange the current container horizontally or vertically |
| Super + W or S | Use tabs or a stack |
| Super + arrows | Focus a neighbor |
| Super + Shift + arrows | Move a tile |
| Super + Ctrl + arrows | Grow toward a neighbor by 20 pixels. Add Shift to shrink. |
| Super + Space | Cycle focus |
| Alt + Tab or Alt + Shift + Tab | Switch between recent windows on this workspace in either direction |
| Super + Tab | Find an open window by title, application or workspace |
| Super + Shift + Space | Toggle floating |
| Super + Alt + arrows | Move a floating window. Add Shift to resize it. |
| Super + F | Toggle fullscreen and restore the previous layout |
| Super + Shift + minus | Hide in the scratchpad |
| Super + minus | Recall and focus a hidden window |
| Super + Shift + Q | Request that the focused client close its window |
| Super + 1–9 or 0 | Switch to workspaces 1–10 and recall focus |
| Super + Shift + 1–9 or 0 | Send the selected window to workspaces 1–10 |

The headless backend defaults to one to four 1280×720 virtual outputs in a row or column.
Set `PICKLEDE_OUTPUT_SIZE=WIDTHxHEIGHT` before startup to select another size.
Each dimension can be at most 3840×2160, with no more than 3840×2160 pixels per output.
New outputs skip workspaces pinned to existing outputs. Adding outputs fails if too few workspaces are available.
Each shows one workspace. Sending a workspace to a different output exchanges the visible workspaces.
Removing an output reassigns its workspaces to the first output. The active workspace stays visible.
The experimental DRM backend supports one leased output.
Full-output fullscreen hides that output's status bar. Overlays and bars on other outputs stay visible.

## Configuration and IPC

Start with `picklede --serve` in a private runtime directory. The server prints the assigned Wayland display name.
Set `WAYLAND_DISPLAY` to that value in the shell running the CLI. Both processes use the same `XDG_RUNTIME_DIR`.
The default config path is `$XDG_CONFIG_HOME/picklede/config.toml`, with `~/.config` as the base directory fallback.
An absent default file enables built-in shortcuts. Use `--serve --config PATH` to require a specific file.
Run `picklede --ctl reload` or press Super + Shift + R to reload. A failed reload preserves the previous config.
The config must be a regular file of at most 64 KiB. A named pipe is rejected without waiting for a writer.
Super + Return launches Alacritty. Super + D launches Fuzzel.

```toml
default_layout = "tabbed"
tab_height = 28
focus_on_map = true

[bindings]
"Super+Return" = "exec alacritty"
"Super+Shift+b" = "move workspace 2"
"Super+F1" = "layout stacked"
"Super+q" = "disabled"

[plugins]
# status = "/path/to/status-plugin"
```

`default_layout` accepts `tabbed`, `stacked`, `horizontal` or `vertical`.
`tab_height` controls tab and stack rows in pixels. It accepts 18 to 48 and defaults to 18 when omitted.
The supplied profiles use 28 pixels. Change this value in **Settings → Layout** to resize existing headers.
Reload applies a new default layout to empty workspaces. Occupied workspaces adopt it when their last window closes.
Without these keys the standalone server keeps horizontal tiling and click-to-focus.
Bindings use XKB key names with optional Super, Ctrl, Alt and Shift.
Bindings for `lock region` and `launch region=...` must reference a region in the same configuration.
Plugin entries start separate programs with the session display. Programs can use the same CLI to observe changes and issue commands.
Remove an entry and reload to stop a plugin. Startup errors and unexpected exits appear on stderr.
Executable arguments support quotes. The compositor does not evaluate shell expressions.

| Arguments after `picklede --ctl` | Result |
| --- | --- |
| `query` or `watch` | Print one JSON snapshot or stream changes, one per line |
| `watch desktop` | Stream workspace, output, sharing and wallpaper changes for desktop services |
| `waybar` | Stream Waybar JSON when visible workspaces, sharing or lock status change |
| `exec PROGRAM ARGS...` | Launch a program on this display |
| `launcher` | Open Fuzzel using the current desktop theme and application launch prefix |
| `workspace N` or `move workspace N` | Select a workspace or send a window to it |
| `outputs N horizontal` or `outputs N vertical` | Set the virtual output count and arrangement |
| `focus output N`, `move output N`, `workspace output N` | Focus an output, send a window, or move the active workspace |
| `focus window ID` | Switch to a window from `query`, including a hidden tab or scratchpad window |
| `preferences` | Focus the current workspace's Settings window, restore one elsewhere or open Settings |
| `switch next` or `switch previous` | Switch between recent windows on the current workspace |
| `split MODE` or `layout MODE` | Use horizontal, vertical, tabbed or stacked layout |
| `focus DIR`, `move DIR`, `resize DIR PX` | Use left, right, up or down with a signed resize amount |
| `move DX DY`, `resize DW DH` | Adjust the floating window in pixels |
| `focus next`, `floating`, `fullscreen`, `close` | Cycle, toggle a mode or request close |
| `scratchpad hide` or `scratchpad show` | Hide or recall a window |

The private Unix stream socket uses the display name with a `.ctl` suffix and mode 0600.
Send one UTF-8 command per connection, ending in a newline. Replies use `ok`, `error MESSAGE`, or JSON.
A successful screenshot starts with `png\n` followed by the image bytes. An oversized image returns only an error line.
The server accepts 32 simultaneous connections and commands up to 8192 bytes. A stalled subscriber can miss updates and disconnect.
Reconnect with `watch` to receive the current state.
Queries reply only to the caller. Commands that redraw the desktop notify subscribers during that redraw.
Sharing shortcuts also notify subscribers when the desktop needs no redraw.
Waybar and the settings bridge use `watch desktop`. The compositor skips JSON encoding when those fields stay unchanged.
This stream omits window titles, application IDs, regions and plugin metadata.
When locked, both streams expose only `locked`, `lock_confirmed` and `blank`.
The CLI can fall back to the full stream while an older compositor still runs.
On Linux, the CLI waits up to two seconds for space in the control socket's connection queue.
The server allows two seconds for a complete command.
Each outgoing command, reply or watch update has a two-second write deadline, including partial writes.
The CLI allows five seconds for the first reply line and another five for a screenshot transfer.
An idle watch waits indefinitely. Each update must finish within five seconds of its first bytes.
Closing the output pipe stops an idle watch or Waybar status helper without waiting for another update.
The server releases disconnected watch slots even when the desktop stays idle.
Focusing a window by ID preserves placement and raises it on its assigned workspace.
It restores tiling if another fullscreen window covers the target. Unknown IDs leave the current focus unchanged.

## Placement and locks

Add named regions as output-local rectangles in pixels. Rules match the first exact app ID or prefix ending in `*`.
The supplied profiles set `half_screen_regions = true` at the top level to match the current output size.
An explicit `left` or `right` region overrides that half. Custom profiles can omit this option to define only their own regions.
The placement menu reads `regions` from the latest unlocked IPC snapshot whenever it opens.
The default half-screen regions keep their short labels. Custom rectangles appear under their configured names.

```toml
[regions]
left = [0, 0, 640, 720]

[[rules]]
app_id = "org.example.Editor*"
workspace = 3
output = 1
region = "left"
floating = true
fullscreen = false
lock = true
```

Use `picklede --ctl launch workspace=3 output=1 region=left lock -- PROGRAM ARG...` to choose placement before launch.
Options also include `floating` and `fullscreen`. Use `launch inherit -- PROGRAM` to join the focused group.
Related windows follow their group's placement. A launch choice takes priority over an application rule.
An active launch retains its output lock between closing its last window and opening the next.
New unrelated windows use the first matching rule or the active workspace.
Groups follow xdg parents, shared Wayland connections and the process ancestry of tracked launches.
The Linux ancestry check follows up to 24 processes, including ancestors above nested process groups.
On Linux, placement survives launcher exit while a descendant remains in the original process group.
For Wayland clients, `launch` also supplies an empty stdin pipe that returns immediate EOF.
A detached client can inherit placement if it keeps that stdin and maps within 30 seconds of launch.
PickleDE checks the verified peer's descriptor link without reading its input or environment.
It retains at most 256 recent pipe identities. A closed or replaced stdin loses this fallback.
An unambiguous Steam group also accepts Wayland clients named `steam_app_*` and `steamwebhelper`.
Reused external services and detached X11 games may require separate handling.

Use `lock workspace`, `lock output` or `lock region NAME` on the focused group.
Super + Shift + L locks the workspace. Super + Shift + U or `unlock` removes the group lock and region.
Region bounds apply to fullscreen windows. Output removal moves affected workspaces to the first remaining output.
Regional fullscreen keeps unrelated windows visible when their layout bounds lie entirely outside the region.
Clicking one restores the previous layout and keeps the placement lock.

## Headless input

The virtual seat provides keyboard and pointer capabilities.
Pointer hit-testing follows mapped surface input regions within each tile.
A pointer press sets keyboard focus; unmapping or destroying the focused window clears it.
An implicit pointer grab keeps motion and release on the pressed window until release.
The standalone headless server receives no device events without explicit native input descriptors.
There is no public input injection interface.

## Headless lifecycle

A disconnected client loses its windows and input focus without stopping the server or other clients.
Its pointer grab is cancelled; a later button release does not reach another client.
The framebuffer redraws remaining windows, or clears to black after the last window disconnects.

SIGTERM, SIGINT, and SIGHUP request an orderly stop of `picklede --serve`.
The server closes client connections and removes its own socket and lock file, preserving unrelated runtime files.
Tests use two real clients.
The owned server must exit within five seconds, even with a mapped window.
They check server-side resource removal, surviving client input and rendering, and client socket closure after shutdown.
Forced termination, crash recovery, real session-manager teardown, and native device cleanup are not covered.

## Experimental native display output

The optional `native-drm` Cargo feature enables Linux DRM/KMS output through the existing CPU renderer.
`picklede --serve --drm-lease-stdin` requires an externally granted DRM lease descriptor on standard input.
An external lease provider must grant an isolated output and pass that descriptor to the process.
The descriptor must be nonblocking and reserved for this process's event reads.
The default `picklede` and `picklede --serve` behavior stays headless.

The backend duplicates the inherited descriptor; it never opens a DRM device or requests DRM master.
Lease resource queries cannot prove that a descriptor belongs to a lessee rather than a master.
The caller must supply a trusted lease, never a descriptor controlling the active desktop.
The backend rejects active outputs and requires one connector and one compatible CRTC.
The configured resolution must support a progressive mode at exactly 60 Hz. The default is 1280×720.
It advertises `LEASE-1`, copies rendered pixels into two dumb buffers, and waits for page flip completion before reuse.
Each buffer receives a full first frame. Later uploads track up to eight regions changed since its last use.
Shutdown disables its activated CRTC and releases its buffers.

The headless command checks feature builds, safe startup rejection, row copying, and mocked submission behavior.
Physical scanout, driver compatibility, lease revocation, and recovery after hotplug remain unverified.
There is no seat acquisition, VT switching, or automatic lease provider.
The separate virtual KMS test exercises the lease, activation, page flip and shutdown paths.

## Experimental native input

The optional `native-input` feature accepts trusted inherited Linux evdev descriptors.
Use `picklede --serve --keyboard-fd FD --pointer-fd FD`; either input option can be omitted.
An external provider must authorize and supply distinct keyboard and relative-pointer devices.
Each descriptor must be readable, nonblocking, and reserved for this process's reads.
The backend marks both original and duplicate descriptors close-on-exec before starting applications or plugins.
It preserves shared file status flags and validates evdev identity and required capabilities before reading.
It never opens device paths, claims a seat, grabs devices or creates kernel input devices.
These options can accompany `--drm-lease-stdin`; physical display acceptance remains separate.

Keyboard presses and releases use the existing XKB routing; kernel repeats are ignored for Wayland client-side repeat.
Relative X/Y motion is clamped to the output and applied before button events.
Existing focus and implicit-grab rules determine the receiving client.
Each readiness callback reads at most 64 native records, then immediately flushes Wayland events.
EOF, malformed records, and SYN_DROPPED stop the server instead of continuing with uncertain input state.

Headless tests feed simulated native records through a private stream and verify delivery to real Wayland clients.
Production descriptor validation rejects files and sockets; the test stream is internal to the test binary.
Physical device reads, unplug behavior and physical acceptance remain unverified.
Acceleration, touchpads, absolute motion, scrolling, and hotplug discovery are outside this backend's current scope.
The virtual seat test exercises descriptor validation and delivery using guest-only evdev devices.

## Legacy applications

Set `xwayland = true` at the top of the configuration and restart the session.
The packaged profile already enables it. For a Wayland-only session, turn off **Settings → Startup apps → X11 compatibility**.
The preference takes effect at the next login. Existing X11 clients keep their display.
Some legacy applications and tray icons require XWayland. Enable compatibility again before using them.
The switch only appears when the profile permits XWayland.
PickleDE starts a rootless Xwayland server on an unused high display number.
The IPC snapshot lists `x11_display` once the window manager is ready.
Programs started through `exec` or `launch` then inherit this display.
Matching uses WM_CLASS. Transient dialogs float and follow their parent group.
On disconnection PickleDE removes the legacy windows. Restart the session to recover X11 support.
The headless suite requires Xwayland and uses shared memory with GLX disabled.
The tests exercise a Steam-style launcher, transient dialog and game identifier with synthetic clients.
They do not run Steam or verify accelerated games.

## Nested presentation

`picklede --serve --nested` uses the parent Wayland seat and presents a fullscreen surface through the viewporter protocol.
On Linux, startup waits up to two seconds for space in the parent socket queue.
An inherited `WAYLAND_SOCKET` still takes precedence over the display path.
Startup stops with an error if the parent accepts the connection but leaves its registry request unanswered for eight seconds.
After the first surface commit, the parent has eight seconds to send the initial xdg-shell configure.
The startup timer never applies to later frame callbacks or hidden windows.
The parent supplies pointer coordinates, scrolling, button events and keyboard keys.
The compositor scales its virtual desktop to the host window and holds at most two presentation buffers.
Changing the host or virtual desktop size also updates the coordinates of a stationary pointer.
Leaving the host surface cancels pointer grabs without changing keyboard focus.
Re-entry accepts the next click even if the parent dropped the previous release.
Closing the parent window stops this instance. Nested mode excludes inherited device descriptors.
Use a dedicated host for a login session. A nested window cannot secure or lock a general-purpose parent desktop.

Run `bash scripts/picklede-preview-1080p.sh` from a Wayland session to open a 1920×1080 preview window.
The parent controls its outer size. The virtual desktop stays at 1920×1080 as you resize the window.
Add `--fullscreen` to request the entire display. Regular nested sessions still request fullscreen.
Build `target/release/picklede` first. The launcher uses a temporary HOME, runtime directory and D-Bus session.
Install Weston Terminal, gedit, Waybar, Fuzzel and the GTK 4 Python bindings for this preview.
Click Settings on Waybar to try preferences. The preview discards them on exit and skips login applications.
By default the launcher waits up to eight seconds for the Welcome tab before opening the focused terminal.
The `--desktop` option skips both initial windows and displays shortcuts behind applications.
The shell starts in the temporary home. This isolates preferences but does not sandbox arbitrary programs or file access.
It exits when you press Super+Shift+Q or close the parent surface.

## Install a login session

The session uses PickleDE for desktop composition and a dedicated Sway instance for hardware access.
Log out requests a close on the PickleDE window. The session entry then stops its dedicated Sway host.
The default server remains headless. The login entry starts a separate fullscreen session.
Use a disposable test login until hardware, session locking and service behavior have been validated.

Build with a stable Rust toolchain supporting edition 2024, pkg-config, Pixman, PangoCairo, libxkbcommon and XKB data.
Install Sway, swaylock with ext-session-lock support, Xwayland, Alacritty, Fuzzel, Waybar, Slurp, Mako and notify-send.
Install Python 3.11 or newer with PyGObject, GTK 4 introspection and dbus-python under `/usr/bin/python3`.
The optional Adw 1 bindings keep Settings controls together on wide screens.
Install GNOME Control Center, GNOME settings schemas, gsd-rfkill and a polkit prompt agent.
The defaults use Ubuntu paths for polkit-gnome and xdg-desktop-portal-wlr.
Provide NetworkManager, BlueZ, logind, PipeWire, pipewire-pulse, WirePlumber, xdg-desktop-portal and its GTK and wlr backends.

Build and stage the package in an empty directory.

```bash
bash scripts/low-priority cargo build --release --locked
DESTDIR="$PWD/target/session" scripts/install-session
```

The installer accepts `PICKLEDE_BIN` for a different binary path.
Ubuntu 24.04 builds can run `scripts/package-session` after the release build.
This produces a local Debian package in `target` with dependencies from the GNOME panel inventory.
The package builder requires binutils, dpkg-deb and Python 3.11 or newer.
Run `bash scripts/headless package target/picklede_0.1.0_amd64.deb` to test the local archive on amd64.
Use only a trusted local build. This command executes programs from the archive in private headless sessions.
Each session extracts its own copy of the executable, helpers and configuration without installing the package.
The command prints the archive checksum, skipped client checks and session test counts.
For other distributions, package the staged `usr` tree for the target system.
Running `sudo scripts/install-session` without DESTDIR installs directly under `/usr`.
Select PickleDE from a fresh display manager login.
The entry refuses an existing display, including a connection inherited through `WAYLAND_SOCKET`.
No host installation is needed for headless tests.

The login default is [session/config.toml](session/config.toml).
Copy it to `~/.config/picklede/config.toml` before login for user overrides.
Change the plugin paths for other distributions. The login session reloads its selected file.
Copy [fuzzel.ini](session/fuzzel.ini) to the same user directory to customize the launcher.
Super + D and the application buttons use the compositor's `launcher` command.
Super + Shift + D still opens the placement menus. The `picklede-tools launch` command remains available.
The [settings guide](docs/settings.md) lists supported GNOME controls and known gaps.
The settings helper uses swaybg for local wallpaper files and switches images with the desktop color scheme.

### PickleDE Settings

Click **Settings** in Waybar, search for **PickleDE Settings** in Fuzzel or press Super + Alt + Space.
Opening Settings again focuses its existing window, including unsaved changes.
This works across workspaces and the scratchpad. Each compositor has its own window.
The default panel and shortcut use the compositor's `preferences` command. Existing windows need no Python launcher.
Use `picklede --ctl preferences` in scripts or bind `preferences` directly in the compositor configuration.
Run `picklede-preferences --new-window` to open another copy explicitly.
Right-click Settings for GNOME Control Center.
Use **Layout** to choose a default for empty workspaces. The header switches to a menu in narrow windows.
**Layout → Login resolution** sets the virtual desktop size for the next login.
The memory estimate covers one compositor buffer and two nested presentation buffers per output.
The 1080p preview keeps its own size. Fixed window regions must fit the chosen size.
Press Apply or Ctrl + Enter to save. Escape closes the window.
The session stores choices in `$XDG_CONFIG_HOME/picklede/desktop.json` (normally `~/.config/picklede/desktop.json`).
These override the corresponding profile defaults. Existing TOML files remain intact.
When reload rejects an edit, Settings restores the previous preferences file.
Reopen a stale Settings window after changing preferences elsewhere, including the quick theme chooser.
Malformed preferences leave the running configuration intact. A fresh login can still start with the profile defaults.
**Themes** offers 28 built-in palettes. Search by name or filter by light, dark or custom colors.
Start with Cinder for warm charcoal and amber, or Paper for a light background.
Select **Customize** to edit background, text, accent and selection colors. Save up to 32 custom palettes.
Select **Profile default** to restore the profile colors.
Selecting a sample previews it in Settings. Apply updates the desktop. Close discards any unsaved preview.
Super + Ctrl + Shift + Space opens the quick chooser. Confirm a theme with Return or cancel with Escape.
Changing the theme updates tab labels and restarts the packaged Waybar and Mako when their commands change.
New Fuzzel menus use the chosen palette. The helper writes generated files under `picklede/generated/` in the config directory.
The picker preserves your original Fuzzel configuration. GTK and wallpaper follow a palette only when configured to do so.

**Wallpaper** offers the GNOME background at login, Nightfall, Daybreak and a solid theme color.
**Follow desktop** chooses Nightfall for dark palettes and Daybreak for light ones.
The compositor shares one built-in texture across outputs. A solid background needs no wallpaper texture or helper.
**GTK & GNOME** controls the account's color scheme, supported themes, fonts, text scale, cursor and animations.
See [application appearance](docs/settings.md#application-appearance) before changing shared settings.

**Panel** shows switches for the clock, tray, network, Bluetooth and audio indicators in the supplied Waybar profile.
Adjust height, font size, icons, spacing, corners and borders. The live sample shows the effective height.
The panel can follow the desktop palette or use a different one.
Under **Usage**, select CPU, RAM or Disk independently. The sample shows example percentages.
Waybar reads system CPU every five seconds, memory every ten and root disk use every thirty.
All three start disabled. Enabling them adds no helper process.
Enable **Desktop shortcuts** for a bottom row of color or GTK icons behind the windows.
The same Waybar process draws both rows. The shortcut row reserves no window space.
The preview omits hardware controls. Profiles with custom panel commands or configuration paths keep their own controls.
Changes restart Waybar using a generated copy. The original file and the Settings button remain available.
**Applets** offers NetworkManager, Blueman, pasystray and udiskie. Install each desired applet separately.
**Add applet** selects up to 32 other installed tray applications. **Remove** drops one from the next login.
Keep the system tray visible for these icons. Hide duplicate Waybar indicators in **Panel**.
**Startup apps** lists installed desktop applications. Search by name and tick up to 64 entries.
Both lists start empty. Changes take effect at the next PickleDE login and never start programs on reload.
See [login services and applets](docs/settings.md#login-services-and-applets) for startup behavior and package names.

| Session shortcut | Action |
| --- | --- |
| Super + D | Open Fuzzel |
| Super + Tab | Search open windows, including hidden tabs and scratchpad windows |
| Super + Alt + Space | Open PickleDE Settings |
| Super + Ctrl + Shift + Space | Choose a theme |
| Super + Shift + D | Choose workspace, output, region and placement lock before launching |
| Super + C | Search and restore clipboard entries |
| Super + comma | Open GNOME Control Center |
| Print or Shift + Print | Save a desktop or region screenshot under ~/Pictures/Screenshots |
| Super + Shift + Escape | Lock, enable sharing, stop sharing or log out |
| Super + Shift + P | Revoke sharing and disconnect active streams |
| Audio keys | Adjust the default PipeWire sink |

The bar provides workspace selection, a status notifier tray, network, Bluetooth and audio actions.
Right-click the launcher for placement options. Right-click networking for Wi-Fi or audio for mute.
Enabling sharing permits the configured backend to request frames until revoked.
The panel indicates this permission. Approve the desired output in the portal chooser.
The compositor restarts the backend on revocation to disconnect its PipeWire streams.

## Virtual native seat acceptance

Run the separate Linux acceptance test with a readable x86-64 kernel and its matching vkms module.
The kernel needs built-in DRM, evdev, uinput, devtmpfs and gzip initramfs support.
Install QEMU, a C compiler, libdrm and Wayland client development files, wayland-protocols, binutils, cpio, gzip and zstd.
Use trusted local binaries. The script never downloads or installs kernel packages.

```bash
bash scripts/low-priority cargo build --locked --all-features
PICKLEDE_KERNEL=/path/to/vmlinuz PICKLEDE_VKMS=/path/to/vkms.ko.zst scripts/headless-vkms
```

The script creates a temporary initramfs and boots a software-emulated guest with 384 MiB RAM.
The guest build and QEMU use the same idle scheduling as the headless suite.
The guest has no display, network, host device passthrough or shared filesystems.
Only the guest loads vkms, creates test input devices and grants an isolated DRM lease.
It checks that both original evdev descriptors stay nonblocking and close on exec inside the compositor.
A Wayland client checks an actual page flip, pointer motion and buttons, keyboard focus and key delivery.
It also reads both virtual scanout buffers after four single-pixel updates and two pairs of separated changes.
After server exit it checks the inactive CRTC and socket cleanup. The VM then powers off.
The test uses no host input events. It does not establish physical driver compatibility.

## Measurements and coverage

See [desktop speed and memory](docs/performance.md) for measured costs, scope and reproducible commands.
Use `bash scripts/headless measure` for an isolated idle sample, Wayland input and small tabbed window updates.
The X11 clipboard workload checks six full-size copies, history eviction and restoration on a private display.
The cursor sample alternates two shared buffers and updates an 8×18 rectangle near the bottom of a 1280×720 output.
Linux reports thread CPU time for 64 updates after eight warmups. Each update includes the client and compositor.
It also compares 1,024 unchanged status checks with a full subscriber and a desktop subscriber.
Another sample opens 12 windows and compares 64 recent-window switches with a full subscriber's updates.
Each switch includes a separate query. The test reports compositor main-thread CPU time for all 64 pairs.
After a release build, run `bash scripts/headless desktop` for a separate 1920×1080 Linux sample.
It starts a private compositor, Waybar, workspace monitor, wallpaper and settings bridge at idle priority.
It opens and closes GTK Settings twice and cycles through the built-in wallpapers and solid color.
Each JSON line reports process PSS in KiB, idle CPU ticks or elapsed milliseconds.
The sample excludes the parent compositor, test bus, hardware services, authentication, notifications, XWayland and login applications.
Use `bash scripts/headless desktop-nested` to include presentation to a private 1080p headless Sway output.
Use `bash scripts/headless desktop-x11` for the same workload with an isolated software XWayland server.
The nested test measures 48 workspace switches and reports the parent separately.
The `switches` record includes compositor main thread CPU time and CLI round trips in microseconds.
CLI latency includes process startup and scheduling. It excludes physical input and display refresh.
Use `bash scripts/headless desktop-capture` to measure three full-size PNG captures.
Each record lists the compositor's resident high-water mark before the series and after that capture.
Use `bash scripts/headless desktop-settings` to test rapid launches and measure Settings window reuse.
Use `bash scripts/headless desktop-launcher` to compare opening Fuzzel directly and through the compatibility script.
It reports PSS after returning to the original window and after opening a second copy explicitly.
Scheduler contention affects elapsed times. Compare several runs under similar load.
Linux reports thread CPU time alongside elapsed time for the same 256 input pairs.
The slowest 13 pairs also show the fraction of elapsed time spent off CPU.
See [validation results](docs/validation.md) for tested conditions, service doubles, limits and remaining integration checks.
