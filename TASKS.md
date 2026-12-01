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
- Record hardware limitations explicitly; headless results alone do not prove hardware compatibility.

## 1. Compositor foundation

- [x] Create a minimal Rust project.
- [x] Select compositor libraries that support the required Wayland features.
- [x] Start the compositor event loop and Wayland socket.
- [x] Add a headless backend with virtual outputs.
- [x] Add a test client that opens and closes a window.
- [ ] Provide one command for the headless test suite.
- [ ] Render a Wayland application window.
- [ ] Route keyboard and pointer events to the focused window.
- [ ] Add native display output support.
- [ ] Add native keyboard and pointer input.
- [ ] Shut down cleanly when clients disconnect or the session exits.

## 2. Window layouts

- [ ] Tile new windows with sensible defaults.
- [ ] Add horizontal splits.
- [ ] Add vertical splits.
- [ ] Support nested splits.
- [ ] Resize adjacent tiled windows.
- [ ] Move windows between split containers.
- [ ] Focus windows by direction.
- [ ] Add tabbed layouts.
- [ ] Add stacked layouts.
- [ ] Toggle windows between tiled and floating modes.
- [ ] Move and resize floating windows.
- [ ] Toggle fullscreen and restore the previous layout.
- [ ] Close windows through a compositor command.
- [ ] Hide windows in the scratchpad.
- [ ] Recall scratchpad windows and restore focus.

## 3. Workspaces and monitors

- [ ] Create ten workspaces with default keys 1–9 and 0.
- [ ] Switch workspaces and restore their focused windows.
- [ ] Move windows between workspaces.
- [ ] Arrange multiple monitor outputs.
- [ ] Move windows between monitors.
- [ ] Move workspaces between monitors.
- [ ] Preserve reachable windows when a monitor disconnects.

## 4. Configuration and commands

- [ ] Load configuration with usable defaults.
- [ ] Report invalid configuration clearly.
- [ ] Add customizable shortcuts for application launching.
- [ ] Add customizable shortcuts for window and workspace commands.
- [ ] Reload valid configuration without logging out.
- [ ] Preserve the working configuration when a reload fails.
- [ ] Expose compositor commands through local IPC.
- [ ] Expose window, workspace, and output state through IPC.
- [ ] Emit state changes for status bars and plugins.
- [ ] Add a CLI for IPC commands and queries.

## 5. Placement rules and locks

- [ ] Add simple application matching rules.
- [ ] Apply rules for workspace and monitor placement.
- [ ] Apply rules for floating and fullscreen behavior.
- [ ] Define selectable desktop regions.
- [ ] Choose placement before launching an application.
- [ ] Define precedence between launch choices, rules, and active locks.
- [ ] Track launched applications and related windows.
- [ ] Inherit placement across related windows and launched applications.
- [ ] Lock a window group to a workspace, monitor, or region.
- [ ] Keep fullscreen windows inside their locked region.
- [ ] Explicitly unlock groups through shortcuts and IPC.
- [ ] Preserve group placement when windows close or monitors disconnect.
- [ ] Handle Steam launch chains, dialogs, and games without manual per-window rules.

## 6. Desktop session and services

- [ ] Install a session entry and start required desktop components.
- [ ] Start a Waybar-style status bar with useful defaults.
- [ ] Add a system tray.
- [ ] Integrate networking controls and status.
- [ ] Integrate Bluetooth controls and status.
- [ ] Integrate audio controls and status.
- [ ] Integrate desktop notifications.
- [ ] Start an authentication prompt agent.
- [ ] Integrate screen locking.
- [ ] Add idle locking and display power management.
- [ ] Lock the session before suspend.
- [ ] Restore session state after resume.

## 7. GNOME Control Center

- [ ] Map settings panels to their required services and interfaces.
- [ ] Connect display settings to compositor outputs.
- [ ] Connect keyboard and shortcut settings to compositor input configuration.
- [ ] Connect pointer and touchpad settings to input devices.
- [ ] Connect appearance settings to desktop themes.
- [ ] Connect networking, Bluetooth, and audio panels to their services.
- [ ] Connect power and locking settings to session behavior.
- [ ] Resolve remaining panel dependencies from the settings map.
- [ ] Persist settings and apply supported live changes without restarting the session.

## 8. Application compatibility

- [ ] Start and supervise XWayland for legacy applications.
- [ ] Apply normal focus, layout, and placement behavior to X11 windows.
- [ ] Integrate input methods.
- [ ] Support drag and drop between applications.
- [ ] Integrate screen-sharing portals and stream delivery.
- [ ] Stop screen-sharing streams when access ends.

## 9. Desktop tools and extensions

- [ ] Provide a Fuzzel-style application launcher.
- [ ] Expose pre-launch placement choices in the launcher.
- [ ] Provide full-screen screenshots.
- [ ] Provide region selection for screenshots.
- [ ] Keep bounded clipboard history for text and images.
- [ ] Search clipboard history.
- [ ] Restore a selected clipboard item.
- [ ] Apply consistent desktop themes.
- [ ] Define a minimal optional plugin interface.
- [ ] Load and disable optional plugins through configuration.
- [ ] Report plugin failures without crashing the desktop.

## 10. Essential headless checks

Implement these checks alongside their corresponding features.
Keep each scenario focused and reuse the same headless fixtures.

- [ ] Test layout geometry and focus across splits, tabs, stacks, floating, fullscreen, and scratchpad transitions.
- [ ] Test workspace moves and monitor removal using two virtual outputs.
- [ ] Test placement inheritance, explicit unlock, and fullscreen bounds inside locked regions.
- [ ] Test valid reloads and rejected configuration without losing working state.
- [ ] Exercise window creation, input, resize, and close with a real Wayland test client.
- [ ] Exercise IPC commands, state queries, and events through the CLI.
- [ ] Exercise XWayland windows and representative Steam-style window relationships.
- [ ] Exercise input-method and drag-and-drop protocols with representative clients.
- [ ] Verify text and image clipboard transfers, search, and history limits.
- [ ] Verify screenshot bounds and screen-sharing start, stop, and permission handling.
- [ ] Verify lock-screen input isolation and capture restrictions.
- [ ] Verify settings updates and missing-service handling using service doubles.
- [ ] Verify an optional plugin failure leaves the compositor running.

## 11. Ready-to-use delivery

- [ ] Package the session, default configuration, and required desktop tools.
- [ ] Document installation, startup, default shortcuts, and the headless test command.
- [ ] Run the headless suite from a clean environment.
- [ ] Measure idle resource use and input responsiveness in a repeatable headless workload.
- [ ] Bound queues, buffers, and caches that grow during that workload.
- [ ] Record remaining hardware validation and integration limitations.
