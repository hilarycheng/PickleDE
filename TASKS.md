# Tasks

Implement the goals in `DESIGN.md` through small, reviewable changes.
Keep `AGENTS.md` and `DESIGN.md` unchanged.

## Working rules

- Follow the sections in dependency order.
- Mark a checkbox complete only when its behavior and relevant checks pass.
- Add tests alongside the feature they cover.
- Keep existing behavior compatible. Avoid refactoring and rewrites.
- Prefer existing desktop services and tools where they meet the design.

## Headless test approach

- Run automated checks without physical displays or an active desktop session.
- Use Rust unit tests for layout, placement, configuration, and state transitions.
- Use a headless compositor backend with virtual outputs and representative Wayland clients.
- Run integration tests with a private runtime directory and an isolated session bus.
- Use service doubles for hardware-dependent integrations.
- Use bounded waits and clean up test clients, processes, and temporary files.
- Reuse fixtures and cover representative behavior, important failures, and regressions.
- Treat physical GPU, device, and suspend behavior as separate hardware validation.
- Record hardware limitations explicitly. Headless results alone cannot establish hardware compatibility.

## Native login and release acceptance

The current package uses a direct Rust compositor and native desktop helpers.
Use the [Settings guide](docs/settings.md) for current controls and the [validation guide](docs/validation.md) for release checks.
The release report in `dist/Verification.md` records the tested archive and any skipped cases.

### Isolated component checks

- [x] Exercise the Settings pages, keyboard editor, panel placement and first login guide on a private display.
- [x] Check the 48 supplied palettes and opt-in GTK theme changes in a temporary account profile.
- [x] Check application search, placement, window selection, workspace selection, clipboard and session menus.
- [x] Check the authentication library interface and isolated prompt behavior with a mock conversation.
- [x] Test native sound controls on two silent outputs and check saved network connections and paired Bluetooth devices with service doubles.
- [x] Confirm power actions, permission failures and cancellation against a private login service.
- [x] Exercise nested menus, narrow tiles, floating windows, output boundaries and workspace changes.
- [x] Check four window border styles, spacing, focus changes and fullscreen across Wayland and XWayland.
- [x] Check the clock calendar, month navigation, keyboard focus and dismissal with a private Wayland seat.
- [x] Check the opt-in 1823 calendar, daily retry limit, offline dates and selection of marked holidays.
- [x] Verify left-aligned notification images with a private Firefox profile and wide previews for PickleDE captures.
- [x] Check stale login hints, abandoned sockets and settings bridge shutdown after an abrupt compositor exit.
- [x] Check final GPU and Pixman output, partial updates and cursor alignment at all four display corners.
- [x] Check text, links and mixed clipboard formats across XWayland and Wayland with synthetic data.
- [x] Check XWayland recovery while keeping native applications open and preserving a completed selection.
- [x] Load the previous packaged profile and verify custom placement rules survive migration.

### Release checks for each build

- Inspect the package contents. Verify the runtime directory and the two system discovery files.
- Run the default and standalone compositor suites, then exercise the extracted archive in isolation.
- Compare nested GLES and Pixman output. Check missing-driver recovery with software rendering.
- Validate direct seat startup, output and input in a disposable virtual machine.
- Record resource measurements with the tested workload, driver and display mode.
- Report unsupported checks separately. Retain the package checksum with each report.

### Physical checks still required

- [ ] Verify the real display manager, session selection and recovery from a failed login.
- [ ] Confirm hardware acceleration, physical display modes, hotplug and mixed-output pointer alignment.
- [ ] Check fullscreen game coordinates and remote video playback with representative applications.
- [ ] Confirm authentication, locking, suspend and resume on a dedicated machine.
- [ ] Test device reconnection, audio routing, input methods and portal consent in a separate test account.

## Proposed desktop apps

The first workflow to test is simple. Capture a region, circle a detail and paste the marked image into chat.
Keep the original PNG intact. Choose the annotation tool after measuring the alternatives.

### 1. Measure the existing tools

- [ ] Compare Caja, File Roller, GIMP, Satty and the current image viewer where available. Record versions and missing dependencies.
- [ ] Use the same 1080p and 4K screenshots, ordinary folders and a folder with 10,000 files.
- [ ] Measure cold and warm launch to first usable view, idle and peak PSS, idle CPU and memory after closing.
- [ ] Time the full capture, circle, copy and paste sequence. Count clicks and check output resolution and clipboard fidelity.
- [ ] Compare Satty with a small Pickle Pic prototype before committing to built-in markup. Record the decision and trade-offs.

### 2. Pickle Pic and screenshot markup

- [ ] Build a minimal Wayland viewer using Rust and GTK4. Follow the desktop palette and hide controls in fullscreen.
- [ ] Support PNG, JPEG, WebP, BMP and GIF. Add folder navigation, zoom, pan, fit, actual size and rotation.
- [ ] Add Copy Image, Copy Path, Set as Wallpaper and Move to Trash. Keep advanced editing in external apps.
- [ ] Decode at display size when possible. Bound image caching and cancel obsolete work during rapid navigation.
- [ ] Add Markup beside Open and Folder in saved screenshot notifications. Preserve preview clicks and Copy to Clipboard.
- [ ] Check shortcut conflicts before offering Ctrl + Shift + Print for direct region capture and markup.
- [ ] If built in, start with circles, rectangles, arrows, colour and line width. Store undo and redo as drawing operations.
- [ ] Evaluate pen, text, highlighting, opaque redaction and crop. Flatten edits at export and verify redacted pixels stay hidden.
- [ ] Copy with Ctrl + C without creating another file. Offer Save As and protect the original on cancellation or failure.

### 3. Pickle FM

- [ ] Start with Windows Explorer conventions. Include breadcrumbs, an editable address bar, search, Quick Access, drives and Trash.
- [ ] Add tabs, Details and Icon views, per-folder view preferences, F3 split view and Space preview through Pickle Pic.
- [ ] Support familiar navigation and editing shortcuts, mouse history buttons and Ctrl + wheel icon sizing.
- [ ] Cover copy, move, paste, rename, new folders, drag and drop, Trash and confirmation before permanent deletion.
- [ ] Show progress, cancellation and conflict handling. Add hidden files, Properties, Open With and Open Terminal Here.
- [ ] Load thumbnails for visible entries first. Bound the cache and cancel requests when the folder changes.
- [ ] Delegate ZIP and TAR.GZ creation and extraction to File Roller or a compatible external archiver.
- [ ] Handle missing archive tools gracefully. Leave occasional SMB and SFTP access to GIO and available GVfs backends.

### 4. Integration and acceptance

- [ ] Connect panel and screenshot actions. Offer reversible default app changes without replacing existing associations automatically.
- [ ] Keep the existing single Debian package. Launch apps on demand and exit after the last window closes.
- [ ] Run isolated Wayland tests for clipboard, file operations, archive handoff, missing handlers and large folders.
- [ ] Repeat the baseline measurements and compare desktop login time and PSS with both apps closed.

Initial targets are estimates. Aim for warm launches under 100 ms and no extra resident process at login.
Target 15–25 MiB PSS for ordinary folders and 25–40 MiB for large folders.
Target 18–30 MiB for 1080p viewing and 35–55 MiB for 4K.
Aim for under 5 MiB extra when opening markup and under 1 MiB for 100 simple shape edits.

## Historical implementation checklist

The original checklist below tracks earlier builds. Its status markers belong to those implementations.
Some older entries refer to hosted sessions or retired helpers. Use the current acceptance checks for native releases.

<details>
<summary>Original project phases and recorded completion status</summary>

## 1. Compositor foundation

- [x] Create a minimal Rust project.
- [x] Select compositor libraries that support the required Wayland features.
- [x] Start the compositor event loop and Wayland socket.
- [x] Add a headless backend with virtual outputs.
- [x] Add a test client that opens and closes a window.
- [x] Provide one command for the headless test suite.
- [x] Render a Wayland application window.
- [x] Route keyboard and pointer events to the focused window.
- [x] Add native display output support.
- [x] Add native keyboard and pointer input.
- [x] Shut down cleanly when clients disconnect or the session exits.

## 2. Window layouts

- [x] Tile new windows with sensible defaults.
- [x] Add horizontal splits.
- [x] Add vertical splits.
- [x] Support nested splits.
- [x] Resize adjacent tiled windows.
- [x] Move windows between split containers.
- [x] Focus windows by direction.
- [x] Add tabbed layouts.
- [x] Add stacked layouts.
- [x] Toggle windows between tiled and floating modes.
- [x] Move and resize floating windows.
- [x] Toggle fullscreen and restore the previous layout.
- [x] Close windows through a compositor command.
- [x] Hide windows in the scratchpad.
- [x] Recall scratchpad windows and restore focus.

## 3. Workspaces and monitors

- [x] Create ten workspaces with default keys 1–9 and 0.
- [x] Switch workspaces and restore their focused windows.
- [x] Move windows between workspaces.
- [x] Arrange multiple monitor outputs.
- [x] Move windows between monitors.
- [x] Move workspaces between monitors.
- [x] Preserve reachable windows when a monitor disconnects.

## 4. Configuration and commands

- [x] Load configuration with usable defaults.
- [x] Report invalid configuration clearly.
- [x] Add customizable shortcuts for application launching.
- [x] Add customizable shortcuts for window and workspace commands.
- [x] Reload valid configuration without logging out.
- [x] Preserve the working configuration when a reload fails.
- [x] Expose compositor commands through local IPC.
- [x] Expose window, workspace, and output state through IPC.
- [x] Emit state changes for status bars and plugins.
- [x] Add a CLI for IPC commands and queries.

## 5. Placement rules and locks

- [x] Add simple application matching rules.
- [x] Apply rules for workspace and monitor placement.
- [x] Apply rules for floating and fullscreen behavior.
- [x] Define selectable desktop regions.
- [x] Choose placement before launching an application.
- [x] Define precedence between launch choices, rules, and active locks.
- [x] Track launched applications and related windows.
- [x] Inherit placement across related windows and launched applications.
- [x] Lock a window group to a workspace, monitor, or region.
- [x] Keep fullscreen windows inside their locked region.
- [x] Explicitly unlock groups through shortcuts and IPC.
- [x] Preserve group placement when windows close or monitors disconnect.
- [x] Handle Steam launch chains, dialogs, and games without manual per-window rules.

## 6. Desktop session and services

- [x] Install a session entry and start required desktop components.
- [x] Start a Waybar-style status bar with useful defaults.
- [x] Add a system tray.
- [x] Integrate networking controls and status.
- [x] Integrate Bluetooth controls and status.
- [x] Integrate audio controls and status.
- [x] Integrate desktop notifications.
- [x] Start an authentication prompt agent.
- [x] Integrate screen locking.
- [x] Add idle locking and display power management.
- [x] Lock the session before suspend.
- [x] Restore session state after resume.
- [x] Bound automatic retries for Waybar, Mako and the settings bridge without adding another daemon.
- [x] Check service states and tool availability in Settings. Retry one stopped service without applying other changes.
- [x] Recover XWayland manually after disconnection while keeping native windows and completed clipboard data.

## 7. GNOME Control Center

The [panel inventory](session/panels.json) lists package providers and session interfaces.
The [settings guide](docs/settings.md) records GNOME Shell restrictions and hardware requirements.

- [x] Map settings panels to their required services and interfaces.
- [x] Connect display settings to compositor outputs.
- [x] Connect keyboard and shortcut settings to compositor input configuration.
- [x] Connect pointer and touchpad settings to input devices.
- [x] Connect appearance settings to desktop themes.
- [x] Connect networking, Bluetooth, and audio panels to their services.
- [x] Connect power and locking settings to session behavior.
- [x] Resolve remaining panel dependencies from the settings map.
- [x] Persist settings and apply supported live changes without restarting the session.

## 8. Application compatibility

- [x] Start and supervise XWayland for legacy applications.
- [x] Apply normal focus, layout, and placement behavior to X11 windows.
- [x] Integrate input methods.
- [x] Support drag and drop between applications.
- [x] Integrate screen-sharing portals and stream delivery.
- [x] Stop screen-sharing streams when access ends.

## 9. Desktop tools and extensions

- [x] Provide a Fuzzel-style application launcher.
- [x] Expose pre-launch placement choices in the launcher.
- [x] Provide full-screen screenshots.
- [x] Provide region selection for screenshots.
- [x] Keep bounded clipboard history for text and images.
- [x] Search clipboard history.
- [x] Restore a selected clipboard item.
- [x] Apply consistent desktop themes.
- [x] Define a minimal optional plugin interface.
- [x] Load and disable optional plugins through configuration.
- [x] Report plugin failures without crashing the desktop.

## 10. Essential headless checks

Implement these checks alongside their corresponding features.
Keep each scenario focused and reuse the same headless fixtures.

- [x] Test layout geometry and focus across splits, tabs, stacks, floating, fullscreen, and scratchpad transitions.
- [x] Test workspace moves and monitor removal using two virtual outputs.
- [x] Test placement inheritance, explicit unlock, and fullscreen bounds inside locked regions.
- [x] Test valid reloads and rejected configuration without losing working state.
- [x] Exercise window creation, input, resize, and close with a real Wayland test client.
- [x] Exercise IPC commands, state queries, and events through the CLI.
- [x] Exercise XWayland windows and representative Steam-style window relationships.
- [x] Exercise input-method and drag-and-drop protocols with representative clients.
- [x] Verify text and image clipboard transfers, search, and history limits.
- [x] Verify screenshot bounds and screen-sharing start, stop, and permission handling.
- [x] Verify lock-screen input isolation and capture restrictions.
- [x] Verify settings updates and missing-service handling using service doubles.
- [x] Verify an optional plugin failure leaves the compositor running.

## 11. Ready-to-use delivery

- [x] Package the session, default configuration, and required desktop tools.
- [x] Document installation, startup, default shortcuts, and the headless test command.
- [x] Run the headless suite from a clean environment.
- [x] Measure idle resource use and input responsiveness in a repeatable headless workload.
- [x] Bound queues, buffers, and caches that grow during that workload.
- [x] Record remaining hardware validation and integration limitations.

## 12. Tabbed desktop and user preferences

- [x] Start login workspaces in Tabbed mode. Keep the split preview and focus new windows.
- [x] Keep nested labels independent and refresh titles for Wayland and XWayland clients.
- [x] Configure the default layout and tab height without regrouping occupied workspaces.
- [x] Open PickleDE Settings from Waybar, Fuzzel and the keyboard.
- [x] Select Waybar indicators, optional tray applets and installed startup applications separately.
- [x] Choose among 48 palettes and restore the desktop profile from Settings → Themes.
- [x] Preserve settings across failed reloads and reject stale edits.
- [x] Exercise the 1080p launcher, terminal input, tab selection and cleanup on a private software seat.
- [x] Verify scaled tab clicks after moving and resizing the preview, with an optional fullscreen mode.
- [x] Preserve terminal keyboard focus when clicking passive panels and restore it after an interactive panel closes.
- [x] Preview built-in and custom palettes in Settings before applying them to the desktop.
- [x] Expose hidden tray controls and missing applet packages from the Applets page.
- [x] Check delayed tray registration and bound the wait when the panel is unavailable.
- [x] Match display controls and automatic half-screen placement to the current virtual output.

## Desktop appearance and resource use

- [x] Edit custom palettes and stage GTK and GNOME changes until the compositor accepts the settings.
- [x] Share one built-in wallpaper texture across outputs and offer a solid color without a texture.
- [x] Pause passive background callbacks on fullscreen outputs with optional Gaming mode.
- [x] Verify XWayland click coordinates after fullscreen transitions, including clicks without pointer motion.
- [x] Reuse the Waybar tooltip with its accessible role and check repeated signal connections.
- [x] Tune Waybar height, fonts, icons, palette, spacing, borders and corners with a live preview.
- [x] Offer optional desktop shortcuts in the existing Waybar process and test all five preview actions.
- [x] Add and remove installed tray applications and avoid duplicate login launches.
- [x] Defer startup application discovery, palette widgets and GTK theme discovery until requested.
- [x] Offer a Wayland-only next login while preserving the current X11 display.
- [x] Measure private 1080p startup, idle PSS, workspace switches and screenshot peaks.
- [x] Reuse unchanged pixels in the compositor and track stale rows in both nested buffers.
- [x] Stream screenshot scanlines and copy authorized screencast regions directly into shared memory.
- [x] Preserve clean tab headers during small client updates and clip overlapping translucent layers.
- [x] Reduce title textures to their ink bounds and compare mixed-language stacked titles.
- [x] Skip unchanged desktop subscriptions and retain the full IPC stream for other clients.
- [x] Focus windows by ID and reuse Settings across workspaces and the scratchpad.
- [x] Verify accumulated native damage by reading both scanout buffers in a virtual KMS guest.
- [x] Offer optional CPU, memory and disk indicators without starting additional services.
- [x] Match keyboard focus accents and solid lock backgrounds to the selected palette.
- [x] Bound clipboard search memory and support text-only history, lower limits and clearing without interrupting paste.
- [x] Add on-demand clipboard usage, storage limits and confirmed clearing to GTK Settings.
- [x] Keep distant repaints separate and compare overlapping translucent tab updates with a full redraw.
- [x] Preserve gaps between distant changes on nested Wayland and both virtual KMS scanout buffers.
- [x] Search open windows from Fuzzel and the panel, including hidden tabs and scratchpad windows on other workspaces.
- [x] Save validated screenshots in bounded blocks and discard interrupted files without reporting success.
- [x] Release raw screenshot pixels before socket writes while retaining the transfer limit and revocation checks.
- [x] Pace client frame requests at the advertised refresh rate and resume callbacks when hidden windows return.
- [x] Drop redundant wallpaper alpha storage and compare rendered pixels across sizes and palettes.
- [x] Prepare smaller wallpapers on the worker and keep only one texture after delivery.
- [x] Subscribe to desktop changes from the settings bridge without a permanent CLI child on current servers.
- [x] Restore an existing Settings window without importing the GTK bindings in the launcher.
- [x] Focus existing Settings windows directly from the panel and keyboard across workspaces and the scratchpad.
- [x] Validate the next login resolution against fixed regions and preserve live output geometry on reload.
- [x] Choose among 13 login sizes in GTK and compare per-output buffer sizes before applying.
- [x] Copy narrow nested updates into size-sealed shared buffers and verify the resulting parent pixels.
- [x] Launch Fuzzel directly from the panel and shortcut while preserving terminal and placement choices.
- [x] Switch between recent windows on the current workspace with Alt+Tab and Alt+Shift+Tab.

</details>
