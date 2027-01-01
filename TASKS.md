# Tasks

## TODO

### Hard boundary checks

- [x] Separate Dev, Preview and official Final checks.
- [x] Silence passing checks and preserve failure logs.
- [x] Report latency distributions and enforce P95 across 100 samples.

### Pickle Text Viewer

- [ ] Run the viewer on Windows and check input, clipboard, scaling and file handling.
- [ ] Review [merge safeguards](docs/text-viewer-design.md#safe-merge) before enabling any file writes.

### Screenshot actions

- [x] Saved captures offer Copy, Open, Markup, Folder and confirmed Trash actions in banners and Notification Center.

### Clipboard Link Monitoring

- [ ] Define trusted app identity and resource limits for [Clipboard Link Monitoring](docs/clipboard-link-monitoring.md).
- [ ] Add per-app permissions in Settings and event-driven subscriptions for magnet links and exact HTTPS hosts.
- [ ] Enforce [CM01–CM15](docs/clipboard-link-monitoring.md#hard-boundaries) with unit tests and isolated headless checks.

### Performance research

- [ ] Measure large-file navigation and search on Linux and Windows with the [viewer workloads](docs/text-viewer-design.md#acceptance-plan).
- [ ] Resolve launcher discovery in the [deferred XWayland experiment](docs/performance.md#starting-xwayland-at-first-use) before considering on-demand startup.
- [ ] Measure first-use latency and idle memory for screenshot selection, clipboard history, locking, authentication and terminal handoff.
- [ ] Compare startup latency, idle CPU, frame times and PSS across equivalent direct sessions.
- [ ] Track XWayland memory from first launch through Steam idle, gameplay and game exit, including shared buffers.
- [ ] Compare stock XWayland, a reduced configuration and YSERVER in isolation under the [same workload](GOALS.md#x11-experiment).
- [ ] Measure Firefox memory and tab resume latency under a [repeatable browsing workload](GOALS.md#browser-memory).

### Final phase — ScreenCast and RemoteDesktop

Start after everyday applications, desktop tools, Settings and performance work.
Follow the [sharing requirements](docs/sharing.md#required-boundaries).

- [ ] Authenticate portal callers and connect each Start request to a local, single-use approval prompt.
- [ ] Restrict each capture connection and PipeWire stream to its approved source and session.
- [ ] Show the requester, source, permissions and elapsed time for each share.
- [ ] Add individual session controls alongside the existing global stop action.
- [ ] Connect portal owner loss, cancellation and session closure to the compositor's revocation logic.
- [ ] Implement RemoteDesktop with separate keyboard and pointer grants, view-only access and protection for local security prompts.
- [ ] Determine whether an authorized provider supports EIS and keep unsupported input paths disabled.

### Last phase — Personal unattended RDP

Start only after ordinary sharing and remote control pass their checks.

- [ ] Bind approval to one verified server installation and configuration, requiring server authentication and encrypted transport.
- [ ] Separate persistent viewing and input permissions for an unlocked session from lock, remote login and ordinary application requests.
- [ ] Provide a local rejection period, visible indicator, immediate stop, disable and revoke controls.

## Completed

### Desktop

- **Compositor** — The Rust Wayland compositor runs directly on a seat or inside another Wayland session.
- **Rendering** — The direct backend prefers GBM and EGL with OpenGL ES and falls back to Pixman.
- **GPU diagnostics** — [Local capture tools](docs/gpu-capture.md) record graphics events for troubleshooting.
- **Window management** — Windows support resizable splits, tabs, stacks, floating, fullscreen and scratchpad access.
- **Workspaces** — Users can move windows and workspaces between monitors across ten workspaces.
- **Focus policy** — Keep Active preserves activation for selected apps on hidden workspaces while keyboard and pointer focus move away.
- **Placement** — [App workspaces](docs/settings.md#app-workspaces) assigns shortcuts, Steam games and running apps to workspaces or monitors with optional child tracking, locking and Follow on Launch.
- **X11** — The compositor starts XWayland during session startup when enabled.
- **Input** — The desktop supports configurable shortcuts, input methods and cross-application drag and drop.
- **Automation** — IPC, CLI commands, event subscriptions and optional plugins expose desktop controls.
- **Configuration** — Users can reload supported preferences without logging out.

### Session and services

- **Login** — The [native greeter](docs/greeter.md) supports session selection and opt-in greetd configuration through Debconf.
- **Session** — PickleDE runs independently of GNOME Shell and retains optional GNOME Control Center integration.
- **Panel** — The status bar integrates the system tray, calendar, clock and device controls.
- **Radio** — A user service plays stations independently of the panel and remembers station and volume.
- **Notifications** — Banners accept input on deliberate pointer entry and release focus on exit or dismissal.
- **Authentication** — The session provides a polkit authentication agent for privileged actions.
- **Locking and power** — The desktop supports manual locking, automatic locking and power management.
- **Screen sharing** — Users can allow or stop sharing globally, and locking or resizing the desktop revokes access.
- **Sharing policy** — The [Rust policy](src/sharing.rs) tracks per-session approval, device limits, timeout and revocation independently of the live portal.
- **Packaging** — One Debian package distributes the desktop, session components and bundled tools.

### Settings

- **Workspace controls** — [UX01–UX03](scripts/verify-workspace-ux) check Settings margins, single and batch assignments, and the first frame on an empty workspace.
- **Control Center** — [PickleDE Settings](docs/settings.md) loads native pages on demand and offers external editors for specialist tasks.
- **Appearance** — Users can change themes, wallpaper, panel appearance and desktop layout.
- **Displays and input** — Settings exposes display arrangements, mouse, touchpad, keyboard and shortcut controls.
- **Network** — Settings supports Wi-Fi discovery and connection, Ethernet profiles, IP, DNS, proxy, OpenVPN import and mobile APN creation.
- **Bluetooth** — Users can discover, pair, connect and remove devices.
- **Audio** — Users can adjust volume, microphone settings, device selection and sound card profiles.
- **Printing** — Users can add driverless local queues, remove queues, select a default printer and cancel jobs.
- **Accounts and region** — Settings provides user account, language, region and input source controls.
- **Preferences** — Settings covers privacy, application permissions, accessibility, search and online account integration.

### Everyday applications

- **Launcher** — Users can launch applications and find open windows across workspaces.
- **Clipboard** — Clipboard history supports text, images, search and restoration.
- **Screenshots** — Users can capture a region or the full screen and open images for markup.
- **Pickle File Manager** — [Files](docs/files.md) supports dual panes, file transfers, conflict handling and archive handoff.
- **Thumbnails** — Files caches compressed previews in a private SQLite database with a 128 MiB limit and 30-day expiry.
- **Pickle Text Viewer** — The [viewer](docs/text-viewer-design.md) supports read-only Log, Text, Hex and Compare modes with keyboard and mouse selection.
- **Pickle Pic** — [Pic](docs/pic.md) supports image navigation, zoom, markup and Save As.
- **Calculator** — The [calculator integration](rust/calculator.rs) honors the selected provider and prefers MATE Calculator in automatic mode.
- **Task Manager** — Task Manager displays processes, resource usage and available fan speeds without a resident monitor.
- **Application integration** — The desktop uses [installed providers](docs/applications.md) for documents, terminals, browsers and media.

## Reference

Keep changes small and compatible with [DESIGN.md](DESIGN.md).
Follow the [latency and memory policy](docs/performance.md#latency-and-memory-policy) and add tests alongside changes.
See [validation records](docs/validation.md) for tested workloads and coverage limits.

### Wayland and XWayland memory baseline

PickleDE 0.1.0-17 used Pixman and XWayland 23.2.6 with GLX on one headless 1280 × 720 output.
Median PSS across three runs excludes clients, panels and desktop services.

| Workload | Compositor | XWayland | Combined |
| --- | ---: | ---: | ---: |
| Before the first X11 client | 8.40 MiB | 38.75 MiB | 47.15 MiB |
| One 400 × 200 xmessage window | 10.17 MiB | 44.66 MiB | 54.82 MiB |

A separate live GLES sample with Steam measured 67.59 MiB XWayland PSS, including about 14.1 MiB shared with steamwebhelper.
