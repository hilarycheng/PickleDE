# System panel coverage

Open **PickleDE Settings** with **Ctrl + Super + Space** and find a page by name. Each page creates its controls
when opened. Static page labels and icons require no service scan. Moving away drops the page and cancels
page-specific reads. Pending edits remain in the editor until Apply or close. Leaving a page also
stops unfinished NetworkManager, PulseAudio, locale and CUPS queries. Confirmed actions such as
connecting a profile run separately. Immediate service actions are
described on the relevant [Settings page](settings.md). Optional editors and specialist services are
separate processes with their own lifetimes. There is no always-running Settings plugin host.

This table maps the compatibility [inventory](../session/panels.json) to native pages. The first column
also names the arguments for `picklede-tools doctor` and `picklede-tools system-panel`. The former inspects
dependencies for compatibility. The latter explicitly requests an external editor if available. A missing
GNOME interface in a diagnostic does not imply the native page is unavailable. Shared schemas are data
files and can be installed independently of any running GNOME desktop.

| Compatibility panel | Native pages | Requirements and limits |
| --- | --- | --- |
| `display` | Displays, Layout | Arrange supported outputs with timed rollback. Login modes require a compatible physical display. Rotation, mirroring and fractional scaling are unavailable. |
| `keyboard` | Keyboard, Input Method, Shortcuts | XKB layout and repeat, optional Fcitx, custom bindings. Hardware keys and IME behavior need separate checks. |
| `mouse` | Mouse & Touchpad | Shared schemas and libinput. The direct backend reports capabilities per connected device. |
| `background` | Wallpaper, Themes, GTK & GNOME | Local wallpaper, desktop colors and shared GTK preferences. Some applications override styling. |
| `network` | Network, IP & DNS, Proxy, VPN & Mobile | NetworkManager and nmcli. Create personal wired profiles, switch saved connections and edit addresses and DNS. Use an optional editor for advanced setup. PAC requires application support. |
| `wifi` | Wi-Fi, Network | NetworkManager and a wireless adapter. Visible and hidden personal and open networks are supported. Use a saved profile or an external editor for enterprise authentication. |
| `wwan` | VPN & Mobile | Requires a provisioned modem, ModemManager and NetworkManager. Carrier and roaming setup stay external. |
| `bluetooth` | Bluetooth, Bluetooth Devices | BlueZ and a powered adapter. Pairing needs permission and sometimes a passkey or physical confirmation. |
| `sound` | Sound, Microphones, Audio Profiles | PipeWire with PulseAudio compatibility, wpctl and pactl. Available profiles and channels depend on the card. |
| `power` | Power & Lock | UPower, logind, power-profiles-daemon and the lock helper. Battery, blanking and suspend require hardware validation. |
| `privacy` | Privacy, Power & Lock, App Permissions | Shared privacy preferences, screen lock and installed portals. Individual programs decide which preferences to honor. |
| `notifications` | Notifications | PickleDE controls delivery, colors and timeout. GNOME Shell notification rules are separate. |
| `applications` | Default Apps, App Permissions, Search | GIO handlers, optional portal store and application visibility. Handlers change only on user request. |
| `online-accounts` | Online Accounts | Read metadata from a running provider. Sign-in and synchronization require an optional provider editor. |
| `printers` | Printers | CUPS clients for queues, defaults and jobs. Driverless queue administration needs local CUPS, cups-pk-helper and authorization. Test paper output separately. |
| `system` | System, Session health | View system information and PickleDE component health. Host details depend on hostname1. |
| `system about` | System | Machine and operating system details. Hardware identifiers vary by host. |
| `system datetime` | Date & Time, Panel | Use timedated for clock, zone and NTP changes with authorization. The panel controls clock display. |
| `system users` | Users | AccountsService and polkit. Local user management has administrator safeguards. Credentials remain with trusted system tools. |
| `system region` | Region & Language, Keyboard | Installed locales apply to the next login. Some bus-activated applications may inherit other defaults. localed supplies the system locale. |
| `search` | Search | Local application metadata and hidden entries. GNOME Shell search extensions are not used. |
| `universal-access` | Accessibility | Shared toolkit settings and optional AT-SPI or Orca. GNOME Shell magnification is unavailable. |
| `color` | Color & Tablets | Optional colord inventory. No compositor ICC transforms or calibration. |
| `sharing` | Sharing | PickleDE screencast control requires consent and an installed backend. Network sharing services require separate configuration. |
| `multitasking` | Layout, Desktop, Shortcuts | PickleDE manages ten workspaces and tiling. GNOME Shell dynamic workspaces and overview extensions do not apply. |
| `wacom` | Color & Tablets, Mouse & Touchpad | No native tablet mapping, pad buttons or pen pressure. Only devices exposing a pointer can use mouse controls. |
| `ubuntu` | Panel, Applets | PickleDE panel and optional applets provide the local alternatives. Ubuntu Dock and GNOME Shell extensions require GNOME Shell. |

The [validation notes](validation.md) separate virtual seats, simulated provider checks and work requiring
physical hardware. A private bus verifies the client request and its error handling. It cannot certify a
real radio, printer, GPU, system policy or login manager.
