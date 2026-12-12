# GNOME Control Center integration

Open GNOME Control Center with Super + comma or right-click **Settings** in Waybar.
Run `picklede-tools settings sound` to open an individual panel.
Left-click **Settings** or press Super + Alt + Space for [PickleDE Settings](../README.md#picklede-settings).
Only the control center process receives the GNOME desktop identifier.
The session keeps the PickleDE identifier for portal selection.

[The panel inventory](../session/panels.json) lists 27 panel entry points and their dependencies.
Use `picklede-tools doctor` to list missing commands, settings schemas and D-Bus names without starting services.
Use `picklede-tools doctor system users` to check one entry.
The package builder reads the same provider list. Core packages are required. Additional services are recommended.
The Ubuntu panel requires GNOME Shell and its dock in a GNOME session. Those packages are suggestions only.
An activatable bus name counts as available. This check cannot verify credentials, hardware or service health.
Both bus connections and their name queries share a two-second deadline.
If one bus stalls, the report keeps the other bus's replies and lists unconfirmed names as missing.
A timeout warning on stderr identifies the affected bus.

| Panel | Implementation | Limits |
| --- | --- | --- |
| Displays | The settings helper owns org.gnome.Mutter.DisplayConfig on the dedicated session bus. | One to four virtual outputs share the compositor's startup size and follow connector order. |
| Keyboard | GSettings input sources, key repeat and custom media-key bindings feed the XKB seat. | The selected XKB source takes priority. Configure an IME plugin for other methods. |
| Mouse and touchpad | The session sends speed, natural scrolling, handedness, tapping and event settings to Sway. | Requires the dedicated seat provider. |
| Appearance | GTK apps read desktop preferences. The profile follows the color scheme for tabs and stacks. | Local wallpaper files use swaybg. Preview 24 palettes in Settings before applying them to tabs, Waybar, Fuzzel and standard Mako notifications. |
| Networking and Wi-Fi | NetworkManager exposes connection state and settings. The GNOME rfkill helper supports radio controls. | Mobile data also requires ModemManager. |
| Bluetooth | BlueZ supplies adapters, pairing and device status. | Radio controls depend on the rfkill helper. |
| Sound | The panel and bar use PulseAudio compatibility. Media keys use wpctl. | Requires PipeWire, pipewire-pulse and WirePlumber. |
| Power and locking | Session idle delay and screensaver lock delay control swaylock. The seat powers down 30 seconds later. | Requires lock confirmation. Zero idle delay disables automatic locking. |
| Suspend | The helper requests a lock and waits for `lock_confirmed` before releasing logind's delay inhibitor. | On timeout the helper retains the inhibitor. logind controls the final deadline. |
| Resume | The bridge reacquires its inhibitor and restores output power and preferences. | Workspaces remain in the existing compositor process. Restart recovery is unavailable. |

The lock check, lock request and confirmation share one three-second deadline before sleep.
Each command uses at most two seconds of the remaining time.
The helper retains the inhibitor if confirmation arrives late.

GSettings persists preferences in the user session. Supported changes apply after a short debounce.
The bridge requests the DisplayConfig bus name after activation setup and the initial sleep inhibitor request finish.
It waits up to two seconds for a private session bus connection before starting the power watch.
The name request has its own two-second deadline. A failed request closes the private connection without joining a name queue.
The power watch stays active after a name conflict or session bus disconnection.
A late connection cannot publish DisplayConfig. The single background connection attempt ends when the bus responds or the bridge exits.
Wallpaper URI conversion and socket monitoring use local files without starting a remote filesystem service.
The bridge allows two seconds for the asynchronous logind connection and two seconds for the Inhibit request.
It skips automatic introspection. If the system bus is unavailable, it warns and continues without a sleep inhibitor.
Losing that bus does not terminate the display service.
This keeps synchronous startup work ahead of the first display query.
Custom shortcuts override TOML bindings and launch an argument vector without shell expansion.
The bridge retries deferred preferences after unlocking.
If a watch stream closes, the bridge keeps its sleep inhibitor and resubscribes to the same compositor.
Retries back off from 250 ms to four seconds.
The bridge checks the control socket before each subscription and before applying each event.
It monitors the socket path even while the subscription is idle.
If file monitoring fails, it checks the path once per second.
If the socket disappears or changes, the bridge discards pending events and stops its watch process.
Display verification rejects stale serials, unsupported modes, mirroring, rotation and scaling.
DisplayConfig reports the output dimensions from the compositor, including a custom `PICKLEDE_OUTPUT_SIZE`.
Saved rows and columns use the new dimensions after a restart. The saved file contains only the count and direction.
The bridge checks changed output geometry against a fresh query before advancing the display serial.
It ignores delayed events that describe an older layout. Locked sessions deny display queries and changes.
Permanent changes use `$XDG_CONFIG_HOME/picklede/outputs.json` or the matching path under `~/.config`.
The helper writes a temporary file before requesting a permanent layout change.
It replaces the saved layout only after the compositor accepts the change.
If the final rename fails, the live layout can differ from the saved layout until the next login.
Create additional virtual outputs with `picklede --ctl outputs 2 horizontal` before arranging them.

System panels depend on AccountsService, polkit, hostnamed, localed and timedated.
Other panels use installed services such as CUPS, colord, GOA, AT-SPI and desktop portals.
The inventory records their individual interfaces and restrictions.
GNOME Shell extensions, desktop search providers, workspace settings, tablet mapping and color transforms remain incomplete.
Mako handles notifications independently of GNOME per-application filters.
The test suite checks service doubles, private D-Bus serialization and in-memory settings changes.
It does not run an interactive GNOME session or make changes to real devices.

## Login services and applets

The [login profile](../session/config.toml) starts XWayland, Waybar, Mako, the authentication agent, the settings bridge, gsd-rfkill and the screencast backend.
Starting the backend leaves screen sharing disabled until you grant access.
The settings bridge starts swaybg when a local wallpaper is available.
The dedicated Sway host supplies display and input access.

Users of native Wayland apps can turn off **X11 compatibility** in **Startup apps** to reduce idle memory.
The setting saves `"wayland_only": true` in `desktop.json` and applies at the next login.
It never closes running X11 applications. Re-enable it before using legacy applications or X11-only applets.
The packaged login profile enables compatibility by default. The 1080p preview omits XWayland and hides the switch.
In `picklede --ctl query`, `xwayland` describes the current session and `xwayland_next_login` includes pending preferences.
The profile's `xwayland` field still requires a session restart when changed directly.

Waybar hosts StatusNotifierItem icons. GNOME Shell extensions require GNOME Shell.
Use **Panel** to hide a duplicate indicator. Leave **System tray** enabled for applet icons.
Use **Applets** to select optional programs for the next login.

| Applet | Ubuntu package | Login command |
| --- | --- | --- |
| NetworkManager | `network-manager-gnome` | `nm-applet --indicator` |
| Blueman | `blueman` | `blueman-applet` |
| Volume | `pasystray` | `pasystray` |
| Removable drives | `udiskie` | `udiskie --tray --no-automount` |

Missing programs show the Ubuntu package name. A previously selected missing applet can still be disabled.
If the tray is hidden, choose **Show tray** in **Applets** and press **Apply** to display icons.
**Startup apps** lists desktop entries visible to PickleDE. Search by application name or desktop file ID.
The two lists start empty. Disabling an entry prevents its next launch and leaves running processes alone.
When Waybar starts, the login helper waits up to three seconds for the tray watcher before launching selected applets.
Hiding the tray skips that wait. The desktop remains usable while the helper waits.
The 1080p preview uses a temporary home and skips both lists. Its Waybar excludes the three hardware indicators.
