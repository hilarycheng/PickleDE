# PickleDE installation and technical guide

[Desktop overview](../README.md) · [Settings](settings.md) · [Validation](validation.md) · [Performance](performance.md)

Run commands from the repository root.

## Try the tiling desktop

Use the [headless checks](#headless-tests) for automated work without a visible window.
For a visual preview, build the session and run the preview script from a Wayland desktop.

```bash
bash scripts/build-session
bash scripts/picklede-preview-1080p.sh
```

The preview starts Welcome and Task Manager in a nested 1920×1080 desktop.
Add `--desktop` to start without sample windows. Add `--fullscreen` to request fullscreen from the parent.
Select **Close Preview** in the power menu, press **Super + Shift + Q** or close the outer window.
The script stages the release in a temporary directory. Set `PICKLEDE_RELEASE_DIR` to use an existing build.
It uses a private session bus and temporary settings. It skips personal login apps and system services.
Programs launched inside it still run with your file permissions.
A nested preview cannot lock its parent desktop or verify hardware scanout.

In a full login, try these controls first.

1. Press **Super + D** and type an application name. Press **Enter** to open it.
2. Open a second app. The supplied login profile uses tabs. Press **Super + E** for a split layout.
3. Press **Ctrl + Super + Space** or click the gear to open [PickleDE Settings](#picklede-settings).
4. Open **Session health** to check graphics and background services.

## Install a login session

The [Ubuntu package builder](../scripts/package-session) targets Ubuntu 24.04. Run it from the repository root.
Start from a committed checkout with the external rule guard installed.
**Dev** is the default. The guard derives the required tests from the changed files.
Unmapped changes stop Dev. Check the mapping before continuing.
Track the current features and bugs in TASKS.md. Tick each item when complete.

```bash
scripts/low-priority ~/.local/share/picklede/rules/rule-guard --dev &&
scripts/low-priority scripts/package-session --dev &&
scripts/low-priority scripts/package-session --dev-greeter
```

The two Dev packages share a verified payload digest. Their versions carry the `~dev` suffix.
Successful tests stay silent. Failure reports identify the failing test or command.
Dev records performance as **NOT RUN**.

When the current scope is complete, run **Preview**. Use `--preview` on both the guard and the packager.
Preview runs all functional, security and integrity checks. Performance stays **NOT RUN**.
Stop here unless an official release is requested.
Preview versions carry the `~preview` suffix. The packager also prints an APT-readable path under `/var/tmp`.
To build only the executables, use `bash scripts/build-session`.

Choose **Final** for an official release with `scripts/low-priority ~/.local/share/picklede/rules/rule-guard --final`.
Final repeats Preview and checks idle CPU, memory and latency after the load preflight.
Each launcher size uses five warm-ups and 100 measured launches.
Desktop mapping uses five sessions with one warm-up and 20 measurements each.
Only nearest-rank P95 gates latency. Mean, median, minimum, maximum, P90 and P99 provide context.
Success exits silently with code 0. Failures identify the check and its local log.
Exit code 75 means the host was too busy for a timing verdict.
Inspect `target/rule-results.jsonl` for the mode and verdicts.
A latency miss or deferral blocks official packaging and preserves only a matching Preview pass.
A failed functional check invalidates packaging receipts.
The external guard binds each receipt to the commit, rule fingerprint and staged payload digest.
Only a full Release pass allows version tags and official packages.
Package commands never start acceptance automatically.

```bash
scripts/package-session --release
archive="dist/picklede_0.1.0-37_$(dpkg --print-architecture).deb"
dpkg-deb --info "$archive"
dpkg-deb --contents "$archive"
bash scripts/headless package "$archive"
```

Use a trusted archive. The package test extracts and runs code from it in isolated sessions.
Check the actual filename in `dist/` when building another revision.
To install the reviewed file, run `sudo apt install "./$archive"` in that shell.
Select **PickleDE** from the display manager at the next sign-in.
Use a separate test login until you verify the [hardware checklist](settings.md#before-using-picklede-as-your-main-desktop).

The executables, default configuration, application entries, palettes and wallpapers live under `/opt/PickleDE`.
Two files provide system discovery.

- `/usr/share/wayland-sessions/PickleDE.desktop` registers the login session.
- `/usr/share/xdg-desktop-portal/picklede-portals.conf` selects the portal backends.

PickleDE adds `/opt/PickleDE/bin` to its own PATH. Use absolute paths when inspecting a build outside that session.
The login entry starts `picklede-session --login`, which enters `picklede --serve --direct`.
It uses the default [login profile](../session/config.toml) unless `~/.config/picklede/config.toml` exists at sign-in.
An absolute `XDG_CONFIG_HOME` replaces `~/.config`. User preferences live beside the profile in `picklede/desktop.json`.
The compositor reads copied 0.1.0-5 login profiles without rewriting them.
It translates the previous bundled service commands and recognizes the old stock placement rules.
Settings and Task Manager open in the current layout by default.
Custom placements take priority. See [renderer and updates](settings.md#renderer-and-updates) before switching sessions.

Version 0.1.0-34 reduces [memory retained after large local wallpaper changes](performance.md#local-wallpaper-memory-in-010-34)
on Linux with glibc. Save your work and sign out and back in to run the
new compositor. Existing wallpaper choices and pictures are unchanged.

Version 0.1.0-33 checks for [source changes](files.md#copy-and-move)
while confirming a move or handling an existing file name. Let transfers
finish and reopen File Manager to use the change from -32.

Version 0.1.0-32 keeps [Pickle Pic edits and Save As](pic.md#browse-and-manage-pictures)
on the displayed photo during a folder scan. Complete any edits and reopen
Pickle Pic. On older versions, check copies saved immediately after the first
navigation in a large folder before sharing them.

Version 0.1.0-31 fixes [Settings search](settings.md#picklede-settings) in
compact windows and long menus. IP & DNS shows IPv4 or IPv6 before each
profile name. From -30, finish pending edits and reopen Settings.

Version 0.1.0-30 shows a [notification](settings.md#notifications) when a
default application rejects the Files shortcut or an Open or Folder action
on a saved screenshot. The image stays in its original directory. Save
work and log back into PickleDE for the updated notification service.

Version 0.1.0-29 keeps newly launched local file viewers on
[File Manager's workspace](settings.md#app-workspaces) after you move it.
Long file lists keep their scrollbar visible to avoid repeated redraws.
Finish any transfers and reopen File Manager to pick up both changes from -28.

Version 0.1.0-28 lets you leave Edit in [Pickle Pic](pic.md#browse-and-manage-pictures)
when a picture cannot open. Reopen Pic, use **Done**, **M** or **Esc** to hide
the tools, then use the arrow keys to keep browsing.

Version 0.1.0-27 keeps [File Manager](files.md#browse-files) in place when
another app saves a file. To cancel a pending drag, press **Esc** before
releasing the mouse button. Reopen File Manager for the folder refresh fix.
Save your work and log back into PickleDE to load the compositor shortcut.

Version 0.1.0-26 gives [Pickle File Manager](files.md#copy-and-move) its full
name in the launcher. Reopen it and choose **Dual Pane** or press **F3**.
Drag to copy and check **Copy to** before releasing the button. To move,
use **Ctrl + X**, **F6** and **Ctrl + V**. Existing folder defaults still apply.

Version 0.1.0-25 adds a pencil and **Edit** button to [Pickle Pic](pic.md#annotate-a-screenshot).
The header fits narrow windows again after resizing or leaving fullscreen.
Reopen Pic after upgrading. Use **M** to show or hide the tools.

Version 0.1.0-24 shows the active handler in [Default Apps](settings.md#default-applications)
when the first saved application is unavailable. Reopen Settings after upgrading from -23.

Version 0.1.0-23 adds [app workspace defaults](settings.md#app-workspaces)
and [background Radio](settings.md#radio-after-logout). Account lingering
requires a separate confirmation and working audio access after the last logout.
Pickle Pic now handles navigation while the first image is still loading.

Version 0.1.0-22 supports [floating title-bar drag and resizing](settings.md#window-title-bars)
on the assigned output. Try holding the left button over the middle of MATE
Calculator's header. **Super + Shift + Space** toggles floating. Automatic GPU
recording now retries one temporary startup failure and explains failures in
[Settings](gpu-capture.md#startup-status-in-010-22).

Version 0.1.0-21 adds automatic local [AMDGPU incident recording](gpu-capture.md).
After signing in to the new version, open **Settings → System**, turn on
**Record GPU resets automatically** and click **Apply**. It is off by default.
Check the status below the switch. **Stop for now** pauses this login and
**Open folder** shows saved reports. Switch it off and apply to disable future logins.

Version 0.1.0-20 adds [opt-in AMDGPU incident reports](gpu-capture.md) and keeps
keyboard range selection aligned in Pickle FM. Pickle Pic decodes for the allocated
canvas and keeps detail for full-width screenshots. Both apps follow live theme changes.

Version 0.1.0-19 reduces retained memory after closing large Pickle FM folders
and adds [personal wired profiles](settings.md#network-bluetooth-and-input-method) in Network.

Version 0.1.0-18 adds [Pickle FM](files.md) and [Pickle Pic](pic.md), screenshot markup,
on-demand calculator selection, fan readings and more [native Settings pages](panels.md).
Use **Settings → Default Apps** to choose the file manager or viewer for this desktop.
Installing the package leaves existing file associations in place.

Version 0.1.0-17 repairs GTK theme sync on Apply and handles stale Settings portals at login.
Version 0.1.0-16 supports Wayland server-side decorations.
Compatible apps use existing tabs or a themed floating title bar.
Minimize sends a floating window to the scratchpad. Press Super+Minus to bring it back.

Version 0.1.0-15 adds actions to saved screenshot notifications.
Version 0.1.0-14 adds six wallpapers, a screenshot picker and native weather icons.
Version 0.1.0-13 releases the CPU copy of built-in wallpapers after GPU upload.
The notification service returns unused memory after large inline images and a quiet period.
Accelerated XWayland keeps the session’s graphics library selection from 0.1.0-12.
It keeps Hong Kong radio with independent volume controls and scrolling programme titles from 0.1.0-11.
It keeps the panel width and Settings placement fixes from 0.1.0-10.
It retains the direct GPU orientation fix from 0.1.0-9 and earlier login recovery changes.
Save your work and choose **PickleDE** at the next sign-in to load the updated compositor.
You can install the package from another working desktop. No system reboot is required.

### Build dependencies

Use Rust with edition 2024 support and the locked Cargo dependencies for the compositor and helper crates.
Build with pkg-config and development libraries for GTK 4.10+, GLib, GDK Pixbuf, PangoCairo, Pixman and Wayland.
The standalone backend also needs EGL, GLES, GBM, DRM, libseat, libudev, libinput and libxkbcommon.
Provide XKB data, fonts, PulseAudio client libraries, PAM and the polkit agent and GObject libraries.
Packaging uses Python 3.11+, binutils and dpkg-deb. These build tools do not implement any session component.

`scripts/build-session` uses `scripts/low-priority`. Set `CARGO_TARGET_DIR` to reuse a build directory.
To inspect an unpackaged release, stage it into an empty temporary directory.

```bash
stage=$(mktemp -d)
DESTDIR="$stage" scripts/install-session
find "$stage" -type f
```

The staging script expects all twelve release executables. `PICKLEDE_RELEASE_DIR` can select a prepared release directory.
The installation tree contains both `opt` and `usr`.

### PickleDE Settings

Click the panel gear or run `picklede --ctl preferences`. Use **Apply** or **Ctrl + Enter** to save.
The [Settings guide](settings.md) covers the first login guide, 48 palettes, GTK, panels, notifications and shortcuts.
It also explains per-app audio routing, NetworkManager, Fcitx5 and optional system tools.

Open **Desktop** to compare [window borders and spacing](settings.md#window-borders-and-spacing).
The [1080p recording](screenshots/window-borders.mp4) shows the four styles and the Slide up animation.
The [animation comparison](screenshots/opening-animations.mp4) shows Slide up and Reveal side by side.

| Command | Purpose |
| --- | --- |
| `picklede-preferences --welcome` | Replay the first login guide |
| `picklede-preferences --tunnels` | Import a trusted OpenVPN profile or set up mobile data |
| `picklede-preferences --proxy` | Stage automatic or manual proxy settings and exceptions |
| `picklede-preferences --addresses` | Edit a saved connection's IPv4, IPv6 and DNS settings |
| `picklede-preferences --wifi` | Find a wireless network or request a temporary connection |
| `picklede-preferences --defaults` | Choose or restore per-format default applications for PickleDE |
| `picklede-preferences --system` | Show desktop, OS and system information |
| `picklede-preferences --datetime` | Check network time or set a time zone, date and time |
| `picklede-preferences --power` | Inspect battery and power profiles or configure idle locking |
| `picklede-preferences --displays` | Preview a connected display row or column and confirm it within 15 seconds |
| `picklede-preferences --keyboard` | Select an XKB layout and adjust key repeat |
| `picklede-preferences --mouse` | Set mouse and touchpad speed, scrolling, handedness and tapping |
| `picklede-preferences --shortcuts` | Open keyboard shortcuts |
| `picklede-preferences --theme` | Choose a desktop and GTK palette in Settings |
| `picklede-preferences --startup-apps` | Edit the login app list |
| `picklede-preferences --color` | Check colord display records and tablet limitations |
| `picklede-preferences --search` | Choose searchable application metadata and hide entries from the launcher |
| `picklede-preferences --online-accounts` | Review an active provider's supported services |
| `picklede-preferences --sharing` | Grant or revoke screen access for the configured portal backend |
| `picklede-preferences --accessibility` | Adjust accessibility preferences and check AT-SPI status |
| `picklede-preferences --privacy` | Stage privacy preferences and review lock or clipboard controls |
| `picklede-preferences --permissions` | Inspect and reset individual portal decisions |
| `picklede-preferences --users` | Manage display names and local accounts with system authorization |
| `picklede-preferences --region` | Select the next PickleDE login's language and regional formats |
| `picklede-preferences --printers` | Manage local queues, select a default printer and cancel your print jobs |
| `picklede-preferences --audio-profiles` | Inspect and switch available sound card profiles |
| `picklede-preferences --microphones` | Set the default input, mute a microphone or adjust its volume |
| `picklede-preferences --sound` | Choose an output, adjust volume and mute |
| `picklede-preferences --network` | Inspect devices and switch saved connections |
| `picklede-preferences --pairing` | Manage adapters, scan, pair devices or remove a pairing |
| `picklede-preferences --bluetooth` | Connect or disconnect paired devices |
| `picklede-preferences --input-method` | Check input methods and test typing |
| `picklede-preferences --panel` | Adjust the clock, panel and widgets |
| `picklede-preferences --health` | Check session components |
| `picklede-tools power` | Open the session menu |
| `picklede-tools calculator` | Open the saved calculator or the first compatible installed provider |
| `picklede-tools tasks` | Open or focus Task Manager |
| `picklede-tools doctor session` | Inspect the running session |
| `picklede --ctl reload` | Reread the selected profile and preferences |

Reload keeps applications open. It cannot replace the running compositor binary.
After installing a package, see [renderer and updates](settings.md#renderer-and-updates) before restarting any component.

### Panel controls

The native panel shows workspace controls, CPU and RAM, a clock, system indicators and a tray.
Click a resource indicator to open Task Manager. Right-click a workspace to search windows.
Click the sound, network or Bluetooth indicator to open its page in PickleDE Settings.
Right-click the gear for **Session health**.
Click the clock for the [calendar](settings.md#calendar). Right-click it to edit the clock format.
In **Settings → Panel**, choose **Arrange widgets** to drag controls between the left, center and right sections.
**Load Sway layout** is an optional preset. Review its external feeds before applying it.
The [panel guide](settings.md#panel-and-widgets) lists click actions, monitor providers and privacy considerations.

## Headless tests

Run tests from the repository root. The harness creates temporary user directories and a private session bus.
It uses software rendering and a blocked system bus. Keep local Unix sockets available.
The shell needs Bash, util-linux, timeout and dbus-run-session. Integration drivers have additional [test requirements](validation.md).
Cargo runs offline. Populate the dependency cache before starting the isolated harness.

```bash
bash scripts/headless default
bash scripts/headless standalone
bash scripts/headless gpu "$PWD/target/release/picklede"
```

The GPU command expects a built binary. It exercises the graphics path on software Mesa.
For direct seat tests, use the [guest-only KMS procedure](#virtual-native-seat-acceptance).
The [validation guide](validation.md) distinguishes those checks from physical hardware acceptance.

## Native display and input

The `standalone` feature enables the direct login backend. It needs a fresh login seat.
The compositor uses libseat for device access, udev for discovery and libinput for the keyboard and pointer.
It tries the primary GPU first, then other cards until it finds usable connected outputs on one card.
Up to four connectors can receive separate workspaces when compatible CRTCs are available.

Automatic resolution prefers the display's advertised preferred mode.
An explicit login size takes priority when the connector offers it.
The compositor uses the first output's startup size for logical workspace geometry.
It scales that geometry for scanout when another output has a different mode.
Independent per-monitor scale factors, rotation and arbitrary arrangements remain limitations.

The renderer tries GBM and EGL with OpenGL ES first. It can fall back to Pixman on KMS.
Open **Settings → Session health** or inspect `picklede --ctl query`.
Check `backend`, `renderer`, `graphics_driver`, `dmabuf` and `x11_dri3`.
A GLES renderer can use software Mesa. See [interpreting performance](performance.md) before drawing hardware conclusions.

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
Direct login and nested presentation have separate graphics paths.

### Screenshots

Press **Print** or run `picklede-launcher screenshot`. Choose the full desktop, a region or the active window.
Select a delay of zero, three, five or ten seconds. For a region, the timer starts after selection.
Active window captures the visible screen rectangle of the focused window when the timer expires.
Overlapping windows can appear in that rectangle.
Save to `~/Pictures/Screenshots` or copy a PNG to the clipboard. Press **Esc** to cancel the picker or selection.
After saving, move into the banner and choose **Copy** to copy the original PNG.
[Notification Center → Screenshot Actions](settings.md#notifications) keeps those actions available after expiry.
**Open** launches your image viewer. **Markup** opens the original in [Pickle Pic](pic.md) with
the drawing tools visible. **Folder** opens the screenshot directory.
**Delete** asks for confirmation before moving only the selected capture to Trash.

**Shift + Print** selects a region and saves it. **Ctrl + Shift + Print** selects a region,
saves the PNG and opens Markup directly. You can also run `picklede-tools capture region 0 markup`.
**Esc** cancels the selection before saving. Custom profiles keep their bindings. A saved remap
that already uses **Ctrl + Shift + Print** takes precedence. The notification button still works.

Run `picklede --ctl screenshot > screen.png` to capture the desktop.
Use `picklede --ctl screenshot active > window.png` for the focused window.
Append `copy` to a screenshot command instead of redirecting its output to copy the PNG.
The clipboard history size and text-only preferences still apply to saved history.
Supply four integer arguments for x, y, width and height to capture a region. Out-of-bounds requests fail.
The compositor stops encoding when the PNG exceeds 16 MiB, including the final chunk.
The CLI enforces the same limit and checks both ends of the PNG before writing to stdout.
The limit covers compressed data. The raw snapshot still needs four bytes per pixel during encoding.

## Layers, locking and capture

Layer shell clients such as status bars can reserve an edge. Overlay clients can request keyboard focus.
The Sway profile uses Ctrl + Shift + L to lock. The PickleDE profile uses Super + L.
The command `picklede --ctl lock-session` starts the native `picklede-lock` client. Only the launched locker can bind the session lock protocol.
The lock screen uses a solid desktop palette background. The default is Cinder.
While locked, the compositor hides normal surfaces, disables shortcuts, redacts IPC snapshots and rejects capture.
The locker uses the login account's PAM stack. PickleDE authentication prompts for administrative actions use polkit separately.
The redacted snapshot reports `locked` immediately and `lock_confirmed` after the protected frame.
Nested sessions wait for the parent compositor's frame callback. This does not certify physical scanout.
If the locker exits without unlocking, the compositor keeps the output locked and starts one replacement.
If that attempt fails, the session remains locked. Use an isolated test environment during development.
Use top-level `idle_lock` and `idle_blank` in seconds to request idle locking and blank locked frames.
Zero disables a timer. Blanking clears the framebuffer without switching physical display power.

The optional `screencast` plugin can run the wlr portal backend in the session.
Only that process can bind the screencopy protocol. The compositor initially denies frame requests.
Use `picklede --ctl share start` to allow the backend to copy shared-memory frames.
Run `picklede --ctl share stop` to revoke access. Locking or changing the desktop dimensions also revokes access.
The session menu offers **Allow sharing** and **Stop sharing**. The panel sharing control can revoke access.
The access grant applies to the configured backend until revoked.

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
PickleDE tries the advertised text formats first. It converts X11 URI lists into plain links.
If a source refuses a text format, PickleDE tries the next compatible target.
Text becomes available before an optional PNG or JPEG finishes transferring.
The live offer can contain both within the 4 MiB limit. History saves one entry, preferring text.
Text-only history excludes saved images. Applications can still paste a live image.
An X11 window needs keyboard focus to start a copy or request a paste. X11 clients share one display.
Super + C searches both sources. PickleDE skips incomplete or oversized X11 transfers.
Switching to Wayland or locking cancels pending exports. Data already delivered cannot be revoked.
Disabling history still allows live pastes. The compositor uses its existing XWayland connection.
PickleDE keeps the last completed X11 selection if its owner exits.
X11 applications can request [`SAVE_TARGETS`](https://wiki.freedesktop.org/ClipboardManager/) before exiting.
PickleDE acknowledges supported formats after the transfer finishes.
It also keeps a completed Wayland history copy when the source disconnects with XWayland enabled.
Explicitly clearing the active clipboard removes the selection. Saved history has its own clear command.
The active selection can retain up to 4 MiB outside history. Shared entries reuse the same bytes.

**Settings → Input Method** follows the existing Fcitx5 profile at login.
Use the test field to switch languages and check candidate selection.
See [Network, Bluetooth and input method](settings.md#network-bluetooth-and-input-method) for controls and optional packages.
A custom profile can configure a foreground input method v2 process under `input-method`.
Only the managed process can bind the input method and virtual keyboard managers.

## Window shortcuts

Super is the logo key. A split places the next window beside or below the selected window.
The supplied login profile starts new workspaces in tabbed mode. Existing custom profiles retain their layout choices.
New tabs receive keyboard focus. Closing a selected tab restores focus to the next visible window.
Use Super + Left and Right to change tabs.
The supplied login profile uses Sway shortcuts. Choose **Settings → Shortcuts → Shortcut profile** to switch.
Existing remaps keep their original profile. Each profile remembers its own changes.
Layout changes affect the selected container. Click a tab or stack strip to select its window.
The scratchpad recalls the last hidden window in this workspace.

Press Super + Tab or right-click the workspace indicator on the panel to search all open windows.
The list puts other windows on the current workspace first. The focused window appears last.
Select a title with Return to switch to its workspace and reveal hidden tabs or scratchpad windows.
Escape cancels without changing focus. The chooser runs only while open.

| Session shortcut | Action |
| --- | --- |
| Super + D or Super + P | Search applications |
| Super + Return | Start the preferred terminal |
| Super + Ctrl + Space or Super + Alt + Space | Show Settings |
| Super + Ctrl + Shift + Space | Open Themes in Settings |
| Calculator key | Open Calculator in the packaged profile |
| Ctrl + Shift + Escape | Open or focus Task Manager |
| Super + Shift + D | Choose a workspace, output, placement and group lock before launching |
| Super + C | Search clipboard history or restore an entry |
| Super + comma | Open PickleDE Settings |
| Print | Choose a screenshot mode, delay and destination |
| Shift + Print | Drag to save a region to `~/Pictures/Screenshots` |
| Ctrl + Shift + Print | Save a region and start drawing in Pickle Pic |
| Super + Shift + Escape | Open the session menu |
| Super + Shift + P | Stop sharing |
| Volume Up, Down, Mute | Change the default audio output's volume or mute state |

The next table uses the supplied Sway shortcut profile. This name describes key assignments.
PickleDE handles the commands, including workspace **0** for workspace ten.

| Shortcut | Action |
| --- | --- |
| Super + B or V | Split horizontally or vertically |
| Super + E | Toggle horizontal and vertical splits |
| Super + H, J, K or L | Focus left, down, up or right. Add Shift to move. |
| Super + R | Resize with H, J, K, L or arrows in 10 px steps. Press Enter or Escape to finish. |
| Super + Shift + C | Reload configuration |
| Ctrl + Shift + L | Lock the session |
| Super + Shift + E | Open session options |
| Super + W or S | Use tabs or a stack |
| Super + arrows | Focus a neighbor |
| Super + Shift + arrows | Move a tile |
| Super + Ctrl + arrows | Grow toward a neighbor by 20 pixels. Add Shift to shrink. |
| Super + Space | Switch focus between tiled and floating windows |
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

The PickleDE profile retains Super + H for horizontal splits and Super + Space to cycle focus.
Super + E and Super + Shift + E select horizontal or vertical tiles in that profile.

The headless backend defaults to 1280×720. Set `PICKLEDE_OUTPUT_SIZE=WIDTHxHEIGHT` before starting it for another size.
A virtual output supports up to 3840×2160. The login entry clears this variable and selects display modes separately.
New outputs skip workspaces pinned to existing outputs. Adding outputs fails if too few workspaces are available.
Each shows one workspace. Sending a workspace to a different output exchanges the visible workspaces.
Removing an output reassigns its workspaces to the first output. The active workspace stays visible.
The inherited DRM lease backend supports one leased output. Direct login follows the connected output count.
Full-output fullscreen hides that output's status bar. Overlays and bars on other outputs stay visible.

## Configuration and IPC

Start with `picklede --serve` in a private runtime directory. The server prints the assigned Wayland display name.
Set `WAYLAND_DISPLAY` to that value in the shell running the CLI. Both processes use the same `XDG_RUNTIME_DIR`.
The default config path is `$XDG_CONFIG_HOME/picklede/config.toml`, with `~/.config` as the base directory fallback.
An absent default file enables built-in shortcuts. Use `--serve --config PATH` to require a specific file.
Run `picklede --ctl reload` or press **Super + Shift + C** in the supplied profile.
The PickleDE key profile uses **Super + Shift + R**. A failed reload keeps the previous configuration.
The config must be a regular file of at most 64 KiB. A named pipe is rejected without waiting for a writer.
Super + Return launches `picklede-terminal` in the login profile.
It tries `~/.local/bin/ptyra`, then `ptyra` on PATH, then Alacritty.
Super + D opens the native launcher. Desktop entries marked `Terminal=true` use `picklede-terminal -e` by default.
The terminal wrapper uses Alacritty for commands with arguments.
For compatibility, the launcher can read a custom `terminal` command from `[main]` in `~/.config/picklede/fuzzel.ini`.
PickleDE opens D-Bus-only entries normally. Explicit placement requires a launchable `Exec` command.

```toml
default_layout = "horizontal"
tab_height = 20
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
The supplied profiles use 20 pixels. Change this value in **Settings → Layout** to resize existing headers.
Reload applies a new default layout to empty workspaces. Occupied workspaces adopt it when their last window closes.
Without these keys the standalone server keeps horizontal tiling and click-to-focus.
Bindings use XKB key names with optional Super, Ctrl, Alt and Shift.
Bindings for `lock region` and `launch region=...` must reference a region in the same configuration.
Plugin entries start separate programs with the session display. Programs can use the same CLI to observe changes and issue commands.
Remove an entry and reload to stop a plugin. Startup errors and unexpected exits appear on stderr.
Open [Session health](settings.md#session-health) to check processes, missing tools and recovery options.
The login session supervises the native panel, notifications and settings bridge.
It stops after three retries. A full minute of stable operation resets the count.
Executable arguments support quotes. The compositor does not evaluate shell expressions.

| Arguments after `picklede --ctl` | Result |
| --- | --- |
| `query` or `watch` | Print one JSON snapshot or stream changes, one per line |
| `watch desktop` | Stream workspace, output, sharing and wallpaper changes for desktop services |
| `health` | Report configured service states and recovery options while unlocked |
| `input-status` | Report accepted keyboard and pointer preferences and direct libinput readback while unlocked |
| `retry NAME` | Start a stopped, configured service or recover XWayland without reloading the desktop |
| `restart NAME` | Restart a supported running component without replacing the compositor |
| `status` | Stream compact workspace and sharing labels in JSON |
| `waybar` or `waybar buttons` | Emit compatibility labels for existing clients |
| `exec PROGRAM ARGS...` | Launch a program on this display |
| `launcher` | Open the native application picker |
| `workspace N` or `move workspace N` | Select a workspace or send a window to it |
| `outputs N horizontal` or `outputs N vertical` | Arrange outputs. Only virtual backends allow choosing the count. |
| `outputs preview N AXIS ID` | Try the other axis for the existing 2–4 outputs for 15 seconds. Use a new positive numeric ID. |
| `outputs keep ID` or `outputs revert ID` | Confirm or cancel that preview. Settings saves confirmed choices to `outputs.json` separately. |
| `focus output N`, `move output N`, `workspace output N` | Focus an output, send a window, or move the active workspace |
| `focus window ID` | Switch to a window from `query`, including a hidden tab or scratchpad window |
| `preferences` | Focus the current workspace's Settings window, restore one elsewhere or open Settings |
| `shortcuts` | List editable actions, active keys and protected combinations in an unlocked session |
| `switch next` or `switch previous` | Switch between recent windows on the current workspace |
| `split MODE` or `layout MODE` | Use horizontal, vertical, tabbed or stacked layout |
| `focus DIR`, `move DIR`, `resize DIR PX` | Use left, right, up or down with a signed resize amount |
| `move DX DY`, `resize DW DH` | Adjust the floating window in pixels |
| `focus next`, `floating`, `fullscreen`, `close` | Cycle, toggle a mode or request close |
| `scratchpad hide` or `scratchpad show` | Hide or recall a window |
| `reload` | Apply the selected profile and user preferences |
| `lock-session` | Start the locker for the current login |
| `logout` | End the login session. Save your work first. |

The private Unix stream socket uses the display name with a `.ctl` suffix and mode 0600.
Send one UTF-8 command per connection, ending in a newline. Replies use `ok`, `error MESSAGE`, or JSON.
A successful screenshot starts with `png\n` followed by the image bytes. An oversized image returns only an error line.
The server accepts 32 simultaneous connections and commands up to 8192 bytes. A stalled subscriber can miss updates and disconnect.
Reconnect with `watch` to receive the current state.
Queries reply only to the caller. Commands that redraw the desktop notify subscribers during that redraw.
Sharing shortcuts also notify subscribers when the desktop needs no redraw.
The panel and settings bridge use `watch desktop`. The compositor skips encoding when those fields stay unchanged.
This stream omits window titles, application IDs, regions and plugin metadata.
When locked, both streams expose only `locked`, `lock_confirmed` and `blank`.
The CLI can fall back to the full stream while an older compositor still runs.
On Linux, the CLI waits up to two seconds for space in the control socket's connection queue.
The server allows two seconds for a complete command.
Each outgoing command, reply or watch update has a two-second write deadline, including partial writes.
The CLI allows five seconds for the first reply line and another five for a screenshot transfer.
An idle watch waits indefinitely. Each update must finish within five seconds of its first bytes.
Closing the output pipe stops an idle watch or status stream without waiting for another update.
The server releases disconnected watch slots even when the desktop stays idle.
The binary i3 IPC subset retains workspace selection, workspace subscriptions and a limited tree for compatible clients.
The tree omits window titles and application metadata.
Focusing a window by ID preserves placement and raises it on its assigned workspace.
It restores tiling if another fullscreen window covers the target. Unknown IDs leave the current focus unchanged.

## Placement and locks

Use [App workspaces](settings.md#app-workspaces) for an editable default.
For example, `"app_workspaces": {"org.picklede.Files": 3}` in `desktop.json`
sends future Pickle File Manager windows to workspace 3. The map accepts up to 128
exact, case-sensitive application IDs or X11 classes. Numeric entries retain their original behavior.
For a locked group, use `"app_workspaces": {"steam": {"workspace": 3, "monitor": "DP-1", "children": true, "lock": true}}`.
Use the connector name from `outputs[].name` in the IPC query. Omit either destination for automatic placement.
Child tracking defaults to enabled and locking defaults to disabled.

A mapped native owner can pass its current workspace to a new child process
even when the child has a different ID. PickleDE checks the Wayland peer's
Linux ancestry up to 24 parents and verifies the owner's process start time.
Moving a child does not redirect a sibling. X11 dialogs use their transient
parent. Separate X11 processes without that link, services launched elsewhere
and processes whose parents exited or cannot be verified may need an explicit
rule. A shared window title or process group alone does not establish this link.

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
The Sway profile uses Super + Ctrl + Shift + L to lock placement to a workspace.
The PickleDE profile uses Super + Shift + L. Super + Shift + U or `unlock` removes the lock and region.
Region bounds apply to fullscreen windows. Output removal moves affected workspaces to the first remaining output.
Regional fullscreen keeps unrelated windows visible when their layout bounds lie entirely outside the region.
Clicking one restores the previous layout and keeps the placement lock.

## Headless input

The virtual seat provides keyboard and pointer capabilities.
Pointer hit-testing follows mapped surface input regions within each tile.
A pointer press sets keyboard focus. Unmapping or destroying the focused window clears it.
An implicit pointer grab keeps motion and release on the pressed window until release.
The standalone headless server receives no device events without explicit native input descriptors.
There is no public input injection interface.

## Headless lifecycle

A disconnected client loses its windows and input focus without stopping the server or other clients.
Its pointer grab is cancelled. A later button release does not reach another client.
The framebuffer redraws remaining windows, or clears to black after the last window disconnects.

SIGTERM, SIGINT, and SIGHUP request an orderly stop of `picklede --serve`.
The server closes client connections and removes its own socket and lock file, preserving unrelated runtime files.

## Inherited DRM leases for testing

The lease backend is separate from the display manager login path.
The optional `native-drm` Cargo feature enables Linux DRM/KMS output through the existing CPU renderer.
`picklede --serve --drm-lease-stdin` requires an externally granted DRM lease descriptor on standard input.
An external lease provider must grant an isolated output and pass that descriptor to the process.
The descriptor must be nonblocking and reserved for this process's event reads.
The default `picklede` and `picklede --serve` behavior stays headless.

The backend duplicates the inherited descriptor. It never opens a DRM device or requests DRM master.
Lease resource queries cannot prove that a descriptor belongs to a lessee rather than a master.
The caller must supply a trusted lease, never a descriptor controlling the active desktop.
The backend rejects active outputs and requires one connector and one compatible CRTC.
The configured resolution must support a progressive mode at exactly 60 Hz. The default is 1280×720.
It advertises `LEASE-1`, copies rendered pixels into two dumb buffers, and waits for page flip completion before reuse.
Each buffer receives a full first frame. Later uploads track up to eight regions changed since its last use.
Shutdown disables its activated CRTC and releases its buffers.

Physical scanout, driver compatibility, lease revocation and hotplug recovery need separate testing.
A trusted external provider manages the seat and lease for this backend.
The virtual KMS test exercises the lease, activation, page flip and shutdown paths.

## Inherited input descriptors for testing

The optional `native-input` feature accepts trusted inherited Linux evdev descriptors.
Use `picklede --serve --keyboard-fd FD --pointer-fd FD`. Either input option can be omitted.
An external provider must authorize and supply distinct keyboard and relative-pointer devices.
Each descriptor must be readable, nonblocking, and reserved for this process's reads.
The backend marks both original and duplicate descriptors close-on-exec before starting applications or plugins.
It preserves shared file status flags and validates evdev identity and required capabilities before reading.
It never opens device paths, claims a seat, grabs devices or creates kernel input devices.
These options can accompany `--drm-lease-stdin`. Physical display acceptance remains separate.

Keyboard presses and releases use the existing XKB routing. Kernel repeats are ignored for Wayland client-side repeat.
Relative X/Y motion is clamped to the output and applied before button events.
Existing focus and implicit-grab rules determine the receiving client.
Each readiness callback reads at most 64 native records, then immediately flushes Wayland events.
EOF, malformed records, and SYN_DROPPED stop the server instead of continuing with uncertain input state.

Headless tests feed simulated native records through a private stream and verify delivery to real Wayland clients.
Production descriptor validation rejects files and sockets. the test stream is internal to the test binary.
Physical device reads, unplug behavior and physical acceptance remain unverified.
Acceleration, touchpads, absolute motion, scrolling, and hotplug discovery are outside this backend's current scope.
The virtual seat test exercises descriptor validation and delivery using guest-only evdev devices.


## Legacy applications

Set `xwayland = true` in the profile to support X11 applications. The packaged profile enables it.
Select **Settings → Layout → Wayland only** to disable XWayland at the next login.
The preference takes effect at the next login. Existing X11 clients keep their display.
Some legacy applications and tray icons require XWayland. Enable compatibility again before using them.
The switch only appears when the profile permits XWayland.
PickleDE starts a rootless Xwayland server on an unused high display number.
The IPC snapshot lists `x11_display` once the window manager is ready.
Programs started through `exec` or `launch` then inherit this display.
Matching uses WM_CLASS. Transient dialogs float and follow their parent group.
On disconnection PickleDE removes the legacy windows. Native Wayland apps stay open.
Use **Settings → Session health → XWayland → Retry** or run `picklede --ctl retry xwayland`.
Wait for **Running**, then reopen affected apps from the launcher. Existing X11 connections cannot resume.
An already running terminal may retain a stale `DISPLAY` if the new server uses a different display number.
The standard headless test harness wraps XWayland for software rendering with GLX disabled.
The tests exercise a Steam-style launcher, transient dialog and game identifier with synthetic clients.
They do not run Steam or verify accelerated games.
For a constant pointer offset, start the game in **Windowed** mode and press **Super + F**.
This uses compositor fullscreen with the default shortcut. Press it again to restore the window.
See the historical [1080p Wine comparisons](validation.md#win32-fullscreen-and-menu-coordinates) for the measured offsets and resize sequence.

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

## Virtual native seat acceptance

Use a matching guest kernel and VKMS module with [scripts/headless-vkms](../scripts/headless-vkms).
Build the compositor with all features to cover both inherited descriptors and the direct seat in the same guest image.
The direct guest also needs `seatd` and libinput data in the build environment.

```bash
bash scripts/low-priority cargo build --locked --all-features
export PICKLEDE_KERNEL=/path/to/guest/vmlinuz
export PICKLEDE_VKMS=/path/to/guest/vkms.ko.zst
scripts/headless-vkms
scripts/headless-vkms --direct
```

Set `PICKLEDE_BIN` to use a specific compositor executable.
The script stages a temporary initramfs. QEMU uses software emulation without forwarding host input devices.
The guest creates the displays and input devices. It cannot certify your graphics card, monitor or physical login seat.
The optional `--virgl` path uses virtual graphics with software host rendering and requires additional guest dependencies.
Use `PICKLEDE_VIRGL_1080P=1 scripts/headless-vkms --virgl` to check a 1920×1080 virtual monitor.
Both direct tests check the active display buffer, cursor position and clicks at all four corners.

## Measurements and coverage

See [performance](performance.md) for renderer checks, memory accounting and the [desktop measurements](performance.md#measure-the-staged-desktop).
See [validation](validation.md) for current commands, scope and previous results.
For a packaged build, check `dist/Verification.md` alongside the archive for the exact test run.
