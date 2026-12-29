# Tasks

Implement the goals in `DESIGN.md` through small, reviewable changes.
Keep `AGENTS.md` and `DESIGN.md` unchanged.

## Current delivery order

1. Prioritize Pickle File Manager and Pickle Pic. Test everyday workflows from the actual file manager,
   image viewer, keyboard and pointer. Measure response time and memory, fix observed defects,
   and verify the packaged applications together.
2. Complete the independent desktop and native Control Center checks.
3. Complete the remaining everyday tools, performance work and desktop acceptance; review Pickle Text Viewer before implementation.
4. Defer ScreenCast and ordinary RemoteDesktop approval and control until the final phase, after the everyday desktop and tools. Do not start this work in earlier rounds.
5. Leave persistent personal RDP last, after ordinary sharing and control pass. Do not enable it in earlier rounds.

## Responsiveness comes first

Make the first action feel immediate. Keep cheap controls, active models and
frequently reused state ready within a memory budget. Avoid unloading and
rebuilding them on normal pane, tab and app switches. Load expensive previews
for visible content, cap caches and cancel obsolete jobs. Coalesce changes
and use events while idle. Do not add a background process to prewarm an app.
Measure first use, repeated actions, idle CPU and steady and peak memory before
and after a change. Preserve features and investigate measured slowdowns.
See [desktop performance](docs/performance.md#latency-and-memory-policy).

## App workspaces and background Radio

- [x] Add editable default workspaces for applications and follow identified
  children and dialogs after moving the parent. Verify overrides, removal
  and unrelated launches in [0.1.0-23](docs/validation.md#app-workspace-checks).
  - [x] Verify [File Manager child placement and scrolling](docs/validation.md#file-manager-child-placement-and-scrolling)
    with conflicting app defaults, explicit moves, GIO action selection and independent launches.
- [x] Play direct stations in a single audio-only user service. Reconnect
  after a panel restart, retain station and volume, and provide explicit
  account lingering controls. Verify a zero-session logout, second login
  and Stop with a [virtual audio output](docs/validation.md#background-radio-checks).
- [ ] Check audible playback and output availability across a physical
  last logout and return, including changes of seat ownership.

## Floating windows

- [x] Drag native application headers and PickleDE title strips, honor size hints
  and visible borders, and verify focus and button checks on native Wayland and
  XWayland. Check Calculator mode changes, work-area edges, keyboard controls,
  workspace cancellation and private lock in [0.1.0-22](docs/validation.md#floating-controls).
- [ ] Check physical pointer handling and mixed physical display arrangements in a user test.

## Local GPU diagnostics

- [x] Provide a default-off [automatic GPU recorder](docs/gpu-capture.md), manual stop,
  status and a reports directory in System. Verify persistence, shutdown, quotas,
  synthetic incidents and virtual display timing in [0.1.0-21](docs/validation.md).
- [x] Retry an empty or timed-out recorder startup probe once, cancel on logout
  and distinguish unavailable, empty and timed-out journal results in
  [0.1.0-22](docs/validation.md#recorder-startup).
- [ ] Compare a naturally occurring AMDGPU reset on a physical seat with the recorded timeline.
  Never trigger a reset for this check.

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

## Independent desktop requirements

PickleDE owns login, window management, the panel, the tray, notifications, shortcuts, locking and Settings.
Keep the Rust compositor, current configuration, IPC, placement and recovery paths.
Support GTK 3, GTK 4, GIO and GSettings. Shared schemas can be used without running a GNOME desktop.
Retain optional GNOME Control Center integration for installed panels. Keep its desktop identity local to the editor.
Display managers, keyrings and account providers remain replaceable or optional.
See [the private login handoff](docs/validation.md#login-handoff-and-optional-editor) for the virtual display substitution and hardware limits.

- [x] Start a disposable PickleDE session without GNOME Shell, Mutter, GNOME Session, GNOME Settings Daemon or GNOME Control Center. Check login, essential services, application launch and shutdown.
- [x] Confirm the same controls work with optional GNOME integration installed. Preserve existing shortcuts, profiles, handlers and session identity.

## Startup, memory and responsiveness baseline

Load optional features only when the user invokes them.
Preserve existing shortcuts, saved layouts and compatibility with X11 applications.

### Memory and startup acceptance

See the [independent desktop baseline](docs/performance.md#independent-desktop-baseline-2026-12-29) for the isolated workload and exclusions.

- [x] Measure the four native core processes and other descendants separately at 1080p idle and after each Settings and launcher close. Require the tool processes to exit.

- [x] Benchmark an empty 1920 × 1080 test session after login and after each daily tool closes. See the [combined workload](docs/performance.md#whole-packaged-session-at-1080p).
- [x] Explore 10–19 MiB idle PSS for the combined PickleDE processes as a stretch goal. Establish feasibility before promising it. [This headless profile remains above 19 MiB](docs/performance.md#packaged-desktop-comparison-on-2026-12-29).
- [x] Report the compositor, panel, notifications, settings bridge and any resident helpers separately and together.
- [x] Report whole-test-session costs including XWayland, input methods and portals. Track observable shared memory and graphics mappings separately.
- [ ] Compare like-for-like hardware, renderer, wallpaper, resolution, services and workload. Keep direct and headless results separate.
- [ ] Record median and p95 startup, first-use latency, idle CPU and frame times before and after each change.
- [x] Profile compositor buffers, wallpaper copies, idle notification surfaces and screenshot history before changing behavior.
  - [x] Profile [notification surfaces and screenshot history](docs/performance.md#notification-surfaces-and-screenshot-history-in-010-34)
    on the private software seat. Check dismissal, eviction, cancellation, clear and paste.
  - [x] Measure the [local wallpaper and compositor buffers](docs/performance.md#local-wallpaper-memory-in-010-34)
    after setting a 4K image from Pic and switching between it and a solid color.
    Check File Manager, Settings, explicit allocator preferences and source bytes.
- [x] Check whether the screencast backend can start on request. [Keep the existing startup order](docs/performance.md#screen-sharing-startup) after testing portal activation, cancellation, capture and revocation.
- [x] Evaluate [starting XWayland on the first X11 connection](docs/performance.md#starting-xwayland-at-first-use). Keep current startup after reproducing a first-launch failure and a timeout. Preserve existing Steam, game, clipboard and tray handling.
- [ ] Keep notification delivery, shortcuts, authentication and input available. Measure the cost of any first-use delay.
- [x] Require zero extra idle processes for daily apps. Check retained buffers and workers through 30 closes. Record the one-time desktop allocations.
- [ ] Extend the same before-and-after idle accounting to the remaining optional helpers. Include screenshot selection, clipboard history, lock, authentication and terminal handoff.
  - [x] Measure [on-demand desktop actions](docs/performance.md#on-demand-desktop-actions-in-010-30)
    through the picker, region overlay, notification actions, clipboard history and terminal.
    Check the private lock and absence of a login service separately. Authenticated unlock remains open.

### Wayland and XWayland memory baseline

Local headless comparison with PickleDE 0.1.0-17, XWayland 23.2.6, Pixman and one 1280 × 720 output.
Values are median PSS in MiB across three runs with GLX available and hardware acceleration disabled.
The first column includes any XWayland process already running before the first X11 client.
The other columns use one xmessage window requesting 400 × 200 pixels. Window placement varies by compositor.
Totals exclude the client, panels and desktop services. Each column has its own median.

| Compositor | Before X11 client | Compositor with client | XWayland with client | Combined with client |
| --- | ---: | ---: | ---: | ---: |
| labwc | 13.78 | 13.98 | 39.78 | 53.76 |
| PickleDE | 47.15 | 10.17 | 44.66 | 54.82 |
| Cage | 6.95 | 6.95 | 49.79 | 56.76 |
| Sway | 12.41 | 16.11 | 45.99 | 62.11 |
| Weston kiosk | 14.16 | 22.11 | 50.35 | 72.43 |

Before the first client, PickleDE used 8.40 MiB for the compositor and 38.75 MiB for XWayland.
The other four compositors deferred XWayland until the first connection.
Disabling GLX reduced the PickleDE pair to 44.24 MiB in a separate diagnostic run.
Keep GLX and graphics acceleration available for Steam and games.

A separate live GLES sample with Steam showed 67.59 MiB XWayland PSS and 144.64 MiB RSS.
XWayland shared 26 System V segments with steamwebhelper. Their XWayland PSS share was about 14.1 MiB.
Keep this workload separate from idle targets. Shared memory savings depend on which clients retain the buffers.

- [ ] Measure direct login, first X11 launch, Steam idle, gameplay and memory after normal client exit.
- [ ] Record heap, shared segments and graphics library mappings alongside total PSS and frame times.
- [ ] Verify deferred startup preserves the first connection, simultaneous launches and tray clients without polling.
  - [x] Compare single and paired launches, mapped and rendered output, X11 clipboard round trips, tray registration and memory after exit with software GLX and an explicit test display. Normal launcher discovery still fails with the experimental delay.
- [x] Track launch latency separately. The isolated experiment saved only the initial allocation until an X11 client connected.

## Native Wayland application and service audit

See the [application checks](docs/applications.md) for tested providers, procedures and limits.

Use a fresh home, private bus and virtual display without an X display. Check compositor state for a mapped,
focused native window, then exercise the application through its real entry point. Record versions, optional
services, skips, launch time to usable content, peak and idle PSS and any workers left after the window closes.
Keep XWayland compatibility, nested presentation and physical login results separate.

- [ ] Test each application with XWayland disabled. Confirm a mapped Wayland window and exercise real document workflows.
- [x] Offer reversible default handlers for PDF, images, text, folders and archives. Check for Wine associations before changing defaults.
- [ ] Keep Evince for PDF. Search, zoom, copy, standalone preview and private CUPS spooling passed. Recheck the [Print dialog Preview button](docs/applications.md#documents-and-printing) in a separate test login.
- [x] Keep gedit as a lightweight editor option. Test CJK input, search, syntax colors and independent editor color schemes.
- [x] Keep GNOME Calculator as the baseline. Compare keyboard use, launch time and PSS before considering a replacement.
- [x] Compare imv-wayland with Pickle Pic. Load Paint tools only on first edit and release drawing buffers on exit.
- [x] Prioritize native file browsing where Caja requires X11. Keep File Roller available for archive operations on demand.
- [x] Audit terminal, browser, media, office, scanning, screenshot, clipboard and Open With workflows. Record remaining X11 exceptions.
  - [x] Test Writer and Calc edits and reopen, mixed clipboard formats, portal image handoff, WebKitGTK local pages, mpv seek and fullscreen, virtual SANE scans and Remmina profile cancellation. See [application results](docs/applications.md#office-documents).
  - [ ] Check Firefox page interactions in an already authorized test profile. Verify scanner hardware, media devices and remote connections in a separate lab.
- [ ] Check actions launched from Settings, the panel, file manager and notifications as well as direct launches.
  - [x] Verify [handler fallback and restoration](docs/validation.md#default-handler-fallback)
    from Settings, the Files shortcut, screenshot notifications and a running FM window.
    Match the actual viewer and preserve paths, source bytes and global associations.
  - [x] Report [failed file and folder activation](docs/validation.md#failed-file-and-folder-activation)
    from screenshot notifications and the Files shortcut. Check delayed, rejected and successful replies.
  - [x] Verify [early image navigation](docs/validation.md#pickle-pic-navigation-while-loading) from Pickle FM's Space preview and after changing folders in Pickle Pic.
  - [x] Check [folder changes and drag cancellation](docs/validation.md#folder-changes-and-drag-cancellation) after a Pickle Pic export, a rapid change of drop target and Escape before release.

## Native Control Center — inventory and loading

Cover every relevant system setting while keeping desktop login and idle memory costs low.
The historical GNOME checklist covers service integration. It does not guarantee a native page for each setting.
Keep GNOME Control Center integration available where installed.

PickleDE Settings is the primary control center. Provide native controls for everyday tasks.
Keep explicit external editor actions available for compatibility and specialist features.
Use one GTK4 window with the existing navigation, shortcuts, draft and Apply workflow.
Distinguish immediate service actions from staged changes. Offer cancellation, report failures and preserve working preferences.

| Priority | Panel inventory entries | Native scope and dependencies |
| --- | --- | --- |
| 1 | mouse, keyboard, display | GSettings, libinput, XKB and compositor output controls. Test rollback. Expose only supported modes, scales and arrangements. |
| 1 | background, notifications, multitasking | Reuse wallpaper, theme, notification, layout, workspace and shortcut pages. |
| 1 | power, system, system about, system datetime, applications | UPower, logind, power profiles, hostname, timedated, GIO handlers and portals. |
| 2 | network, wifi, wwan, bluetooth, sound | NetworkManager, ModemManager, BlueZ, PipeWire, PulseAudio compatibility and WirePlumber. |
| 2 | printers, system users, system region | CUPS, AccountsService, polkit, locale and input sources. Test device absence and denied operations. |
| 3 | privacy, universal-access, search, sharing, online-accounts | Portals, AT-SPI, search providers and optional sharing and account services. Keep unsupported providers isolated. |
| 3 | color, wacom, ubuntu | Check colord and tablet support before offering changes. Ubuntu Dock and Shell extensions require a different shell. |

### Loading and packaging

- [x] Map each control in the [panel inventory](session/panels.json) to a native page, optional plugin or external tool. Validate [all mappings](docs/panels.md) against the page list.
- [x] Document hardware requirements and any GNOME Shell features without a PickleDE equivalent.
- [x] Keep one PickleDE DEB. Reuse the existing GTK4 Settings window, navigation and Apply workflow.
- [x] Build common pages as Rust modules. Keep creating widgets only when the user opens a page.
  - [x] Check every section for a single mounted page. Verify keyboard search, empty results and staged edits across navigation.
  - [x] Verify [compact keyboard search](docs/validation.md#settings-search-and-saved-connections)
    against a direct Clipboard launch, including a partial page name.
  - [x] Open all 40 sections directly, reuse one editor, verify old page contents are released and check D-Bus subscriptions over three passes.
- [x] Pilot Mouse & Touchpad using the existing GSettings bridge before adding a separate plugin interface.
- [ ] Launch a bundled helper only when a specialist feature needs extra libraries or process isolation.
- [x] List optional tools from static metadata. Check their services and hardware when the user opens the relevant page.
- [x] Explain missing dependencies and offer compatible external tools. Keep other pages usable when a provider fails.
- [x] Release page subscriptions, timers and temporary resources on exit. Preserve pending edits across page switches.
- [ ] Exit optional helpers when their work ends. Add no login processes, background polling or permanent plugin host.

## Native Control Center — phased coverage

[Mouse, touchpad and keyboard checks](docs/validation.md) use real GTK controls and the bridge on two disposable
Wayland seats. The Displays group also verifies a real preview timeout on two virtual outputs. Keep physical
pointer behavior, acceleration, mixed devices, display modes and hotplug open for separate validation.

- [x] Stage mouse and touchpad speed, natural scrolling, handedness and tap-to-click. Check repeated visits, missing or read-only keys, rejected reloads, stale edits and bridge delivery.
- [x] Edit keyboard layouts and repeat timing from Settings without an external system editor. Preserve input methods and custom shortcuts.
- [x] Preview supported monitor changes and restore the last working arrangement when the user cancels or confirmation expires.

- [x] Phase 1 — Add mouse, touchpad, keyboard layouts, key repeat and live monitor configuration with timed rollback.
- [x] Add power profiles, battery, idle timeout, screen lock, date, time zone, default applications and system information.
  - [x] Test staged idle and lock timing, battery reads, immediate profile changes and permission failures with private services.
  - [x] Show system information and check network time, manual time, zone changes, invalid dates and denied requests against private services.
- [ ] Phase 2 — Complete Wi-Fi discovery and authentication, Ethernet, IP, DNS, proxy, VPN and mobile broadband.
  - [x] Exercise native Wi-Fi discovery, explicit scanning, temporary personal profiles, stale access points and authorization denial on a simulated NetworkManager.
  - [x] Turn Wi-Fi off and back on through NetworkManager. Check global or hardware blocks, stale reads, authorization denial and unchanged service state using a private bus.
  - [x] Connect to a hidden Wi-Fi network on a selected adapter without a visible access point. Validate WPA2, WPA3 and open profiles offline and reject stale devices.
  - [x] Create a personal Ethernet profile with autoconnect off. Verify cancellation, duplicate names, changed adapters, authorization denial and saved settings on a private bus using libnm.
  - [x] Edit IPv4, IPv6 and DNS for saved Ethernet profiles. Verify manual and automatic modes, drafts, invalid fields, write conflicts and denied changes with a private nmcli fixture.
  - [x] Check filtered selection, IPv4 and IPv6 labels and DNS writes using
    [real nmcli and simulated profiles](docs/validation.md#settings-search-and-saved-connections)
    for Wi-Fi, Ethernet, mobile, VPN and WireGuard.
  - [x] Stage shared proxy modes, configuration URLs, manual hosts and exceptions. Test invalid entries, discard and authenticated HTTP endpoint protection on an isolated backend.
  - [x] Exercise OpenVPN import and switching, masked failures, modem absence and metered APN creation with simulated profiles. Validate mobile profile options using offline NetworkManager.
- [x] Add Bluetooth pairing and removal, microphone controls, audio profiles, region, language and user accounts.
  - [x] Control adapters and verify scan cancellation, connection cleanup and confirmed removal against private BlueZ, including denial and stale state.
  - [x] Register a temporary per-request Bluetooth agent. Verify the selected device, code display, rejection, cancellation, confirmation, pairing readback and cleanup on a private bus.
  - [x] Switch and mute input devices, preserve channel balance, exclude monitors and check stale data and disconnection on a private PulseAudio server with two silent sources.
  - [x] Inspect and change available sound card profiles. Test missing cards, denial, conflicts and verified activation against a private profile fixture.
  - [x] Stage separate application language and regional formats. Verify Apply and reset in GTK, plus login inheritance, missing locales and fallback through a disposable display-manager handoff.
  - [x] Exercise standard account creation, names, roles, locking, stale edits, denial and administrator safeguards against simulated AccountsService. Keep password handling with system tools.
- [x] Prioritize an on-demand Printers page. Query CUPS only when opened and show queues, status and the default printer.
- [ ] Support add, remove, default selection and job cancellation. Test offline devices, authorization and physical print output.
  - [x] Check missing and offline queues, per-user defaults and confirmed job cancellation using private clients. Verify lpstat output on a private IPP Unix socket.
  - [x] Add driverless local queues through simulated CUPS polkit, verify activation and guard removal against pending jobs. Exercise remote server detection, name collisions and denial.
- [x] Phase 3 — Cover privacy, application permissions, accessibility, sharing, online accounts and search.
  - [x] Stage privacy settings and verify scoped resets against a real private portal permission store. Check stale records and preserve unrelated apps and devices.
  - [x] Stage toolkit accessibility preferences, verify high contrast and restoration, and test absent and simulated AT-SPI status on a private bus.
  - [x] Verify explicit sharing consent, live compositor status, stale consent, revocation and backend absence on a virtual seat with an inert screencast process.
  - [x] Inspect optional provider metadata without starting an account daemon. Test missing providers, disabled services and sign-in warnings on a private bus.
  - [x] Verify description and keyword controls, hiding and restoring applications in the native picker, and Apply without changing file handlers.
- [x] Assess color management and tablet mapping against compositor support before exposing controls.
  - [x] Check read-only colord inventory, missing providers, disabled devices and records disappearing during refresh. Leave ICC output transforms and stylus mapping unavailable.
- [x] Review remaining inventory entries, including workspace behavior and distribution-specific settings.

### Acceptance

- [x] Test with and without GNOME Control Center. Verify existing launchers, shortcuts and fallback tools.
- [x] Test absent hardware, authorization cancellation, service failures, repeated navigation and helper shutdown on a private bus.
- [x] Compare [headless startup and idle PSS](docs/performance.md#packaged-desktop-comparison-on-2026-12-29) with the earlier package. Measure [each Settings page through exit](docs/performance.md#settings-page-startup-and-exit). Keep physical login below.
- [x] Verify unopened plugins start no processes. Check that repeated visits leave no extra listeners or helpers.

## Everyday applications — Calculator, Pickle Pic, Pickle File Manager and Task Manager

The first workflow to test is simple. Capture a region, circle a detail and paste the marked image into chat.
Keep the original PNG intact. Choose the annotation tool after measuring the alternatives.

### Calculator

Calculator is a required everyday tool. Use the same desktop, renderer and workload for all candidates.
Keep GNOME Calculator as the reference and compare galculator first, then mate-calc or Qalculate! GTK as needed.
Choose an existing independent GTK application if it meets the checks. Build a small native alternative only for a demonstrated gap.

- [x] Launch Calculator from the application picker with XWayland disabled. Test keyboard and keypad input, precedence, parentheses, percentages, scientific functions, history, error recovery and clipboard round trips.
- [x] Check light and dark appearance, optional GTK palette integration and independence from GNOME desktop processes.
- [x] Compare dependencies, cold and warm first usable view, idle and peak PSS and repeated exit. See the [selection and trade-offs](docs/performance.md#calculator-comparison). Cold means a fresh home, without flushing the host file cache.
- [x] Check the dedicated Calculator key on a disposable seat. Save and restore the provider through Default Apps and honor existing placement rules.

### Task Manager

- [x] Retain the existing Task Manager. Check Ctrl + Shift + Escape, panel and launcher access, focus reuse, pause, refresh and exit without a resident monitor.
- [x] Show read-only [fan speeds](docs/settings.md#fan-speeds) in Performance, System and the optional Temperature tooltip. Verify real RPM, valid zero, permission failures, missing and invalid readings, suspend and disconnection.

### 1. Measure the existing tools

- [x] Compare Caja, File Roller, GIMP, Satty and the current image viewer where available. Record versions and missing dependencies.
- [x] Use the same 1080p and 4K screenshots, ordinary folders and a folder with 10,000 files.
- [x] Measure cold and warm launch to first usable view, idle and peak PSS, idle CPU and memory after closing.
- [x] Time the full capture, circle, copy and paste sequence. Count clicks and check output resolution and clipboard fidelity.
- [x] Compare Satty with a small Pickle Pic prototype before committing to built-in markup. Record the decision and trade-offs. See [the measurements](docs/performance.md#file-and-image-application-comparison).

### 2. Pickle Pic and screenshot markup

- [x] Build a minimal Wayland viewer using Rust and GTK4. Follow the desktop palette and hide controls in fullscreen. See [Pickle Pic](docs/pic.md).
- [x] Support PNG, JPEG, WebP, BMP and GIF. Add folder navigation, zoom, pan, fit, actual size and rotation.
- [x] Add Copy Image, Copy Path, Set as Wallpaper and Move to Trash. Keep advanced editing in external apps.
- [x] Decode at display size when possible. Bound image caching and cancel obsolete work during rapid navigation.
- [x] Add Markup beside Open and Folder in saved screenshot notifications. Preserve preview clicks and Copy to Clipboard.
- [x] Check shortcut conflicts before offering Ctrl + Shift + Print for direct region capture and markup.
- [x] If built in, start with circles, rectangles, arrows, colour and line width. Store undo and redo as drawing operations.
- [x] Add a simple Paint mode with freehand pen, eraser, text, highlighting and crop. Keep ordinary viewing independent.
- [x] Make Edit and Done visible in Pickle Pic. Verify the pencil, shortcut, accessible names, narrow windows and [fullscreen return](docs/validation.md#pickle-pic-edit-controls).
  - [x] Verify [leaving Edit after a failed image](docs/validation.md#leaving-edit-after-a-failed-image), safe recovery and text annotation from File Manager.
  - [x] Protect [edits and Save As during the first folder scan](docs/validation.md#editing-while-a-folder-is-being-indexed).
    Compare exported pixels to the selected photo and verify confirmation,
    gesture completion, cancelled navigation and changed sources.
- [x] Evaluate opaque redaction. Flatten edits at export and verify redacted pixels stay hidden.
- [x] Copy with Ctrl + C without creating another file. Offer Save As and protect the original on cancellation or failure.

### 3. Pickle File Manager

- [x] Start with Windows Explorer conventions. See [Pickle File Manager](docs/files.md). Include breadcrumbs, an editable address bar, search, Quick Access, drives and Trash.
- [x] Add tabs, Details and Icon views, per-folder view preferences, F3 split view and Space preview through Pickle Pic.
- [x] Make File Manager and Dual Pane discoverable. Verify search aliases, directory defaults, drag destinations, cancellation and explicit move in [0.1.0-26](docs/validation.md#file-manager-dual-pane).
- [x] Support familiar navigation and editing shortcuts, mouse history buttons and Ctrl + wheel icon sizing.
- [x] Cover copy, move, paste, rename, new folders, drag and drop, Trash and confirmation before permanent deletion.
  - [x] Stop at a [changed source during transfer prompts](docs/validation.md#file-manager-transfer-prompts).
    Verify cross-window paste and drag, partial batches and the original copy and move behavior.
- [x] Show progress, cancellation and conflict handling. Add hidden files, Properties, Open With and Open Terminal Here.
- [x] Load thumbnails for visible entries first. Bound the cache and cancel requests when the folder changes.
- [x] Delegate ZIP and TAR.GZ creation and extraction to File Roller or a compatible external archiver.
- [x] Handle missing archive tools gracefully. Leave occasional SMB and SFTP access to GIO and available GVfs backends.

### 4. Integration and acceptance

- [x] Review the two daily apps at narrow and full desktop sizes. Exercise real file and image workflows, error recovery and keyboard and pointer navigation.
- [x] Repeat the performance checks on the optimized package. Record first usable content, interaction cost, idle and peak memory and exit after repeated use.

- [x] Connect panel and screenshot actions. Offer reversible default app changes without replacing existing associations automatically.
- [x] Keep the existing single Debian package. Launch apps on demand and exit after the last window closes.
- [x] Run isolated Wayland tests for clipboard, file operations, archive handoff, missing handlers and large folders.
- [x] Repeat the baseline measurements and compare desktop login time and PSS with both apps closed. The [packaged desktop comparison](docs/performance.md#packaged-desktop-comparison-on-2026-12-29) covers headless session startup. Physical login remains open below.

Initial targets are estimates. Aim for warm launches under 100 ms and no extra resident process at login.
Target 15–25 MiB PSS for ordinary folders and 25–40 MiB for large folders.
Target 18–30 MiB for 1080p viewing and 35–55 MiB for 4K.
Aim for under 5 MiB extra when opening markup and under 1 MiB for 100 simple shape edits.

## Upcoming design review

- [ ] Review the [Pickle Text Viewer proposal](docs/text-viewer-design.md) with the
  owner before implementation. Confirm the Windows and Linux UI, shared Rust
  file core, read-only Log, Text, Hex and Compare workflows, explicit merge
  safeguards and large-file acceptance checks.

## Existing application integration and optional utilities

Keep usable GTK applications independent of the desktop session. Preserve user choices and offer missing
providers on demand. A package name is a candidate until tested with a real document or service.

| Workflow | Initial choice and verification |
| --- | --- |
| PDF, text, archives | Evince, gedit and File Roller. Check printing, CJK input, ZIP and TAR.GZ handoff. Keep compatible alternatives available. |
| Terminal, browser and office | Keep the existing Ptyra or Alacritty launcher and user-selected browsers and office tools. Alacritty, LibreOffice and the [portal](docs/applications.md#portal-file-opening) passed private checks. Firefox first-run terms blocked page interaction. |
| Storage and logs | Offer folder usage from Files or a separate analyzer. Keep disk administration and journal viewing in dedicated tools. |
| Fonts and characters | Evaluate an on-demand font viewer and character picker such as Font Manager and Gucharmap. |
| Clock and calendar | Retain panel time, month navigation and opt-in holidays. Alarms, timers and synchronized calendars are optional. |
| Scanner, camera, audio and video | Prefer on-demand SANE and camera clients, mpv or a compatible media player. Record hardware and codec limits. |
| Remote access | Remmina is optional. It remains in the tray unless disabled. The installed FreeRDP Wayland client reports deprecation. Keep remote desktop hosting separate. |
| Contacts, maps, weather and software management | Keep optional providers outside the login path. |

- [ ] Record tested providers, missing handlers and X11-only exceptions. Check optional tools add no startup processes or silent file association changes.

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

## Ordinary sharing and remote control

Deferred to the final phase by the owner on 2026-12-30. Start only after the everyday applications, desktop, Control Center, performance and other tools are complete. Enforce the [per-request permission boundaries](docs/sharing.md).

- [x] Audit the installed ScreenCast, RemoteDesktop, EIS and optional server capabilities separately.
- [ ] Replace manual pre-authorization with an authenticated per-request PickleDE dialog. Require an explicit source and Allow once. Test cancellation, denial, stale callers, expiry and unsupported sources.
- [ ] Confine capture to each approved source and session. Verify the public portal and private PipeWire graph with simultaneous clients and no access for unrelated clients.
- [ ] Show who is sharing, what is shared and elapsed time. Stop one session or all. Revoke on lock, output changes, backend exit, requester disappearance and logout.
- [ ] Verify separate, least-privilege keyboard and pointer consent through the standard RemoteDesktop protocol. Check refusal before approval, view-only operation, revocation and isolation from local security prompts.
- [ ] Check EIS support with an authorized provider. Keep unsupported device APIs closed and document client limits.

## Last phase — personal unattended RDP (deferred)

Start only after daily functionality and ordinary sharing and control pass. This is future design work.

- [ ] Support one explicitly chosen and strongly verified server, bound to its installation and security configuration. Require independent server authentication and encrypted transport. Fail closed on changes.
- [ ] Separate viewing, keyboard and pointer approval. Distinguish sharing an unlocked session from lock and remote login. Never extend persistent approval to ordinary applications.
- [ ] Offer local Reject with a visible grace period before any explicitly permitted unattended connection. Keep the local indicator, immediate Stop, disable and revoke. Verify identity changes and revocation before any deployment.
