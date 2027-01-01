# PickleDE Settings

Press **Ctrl + Super + Space**, **Super + Alt + Space** or click the panel gear.
Run `picklede --ctl preferences` to bring Settings forward from a terminal in this session.
Settings opens in the current tab or split by default. **Super + Shift + Space** toggles floating.
The header contains close, maximize or restore, **Welcome** and **Apply**.
Press **Ctrl + F** to find a setting. Enter part of a page name or a term such as `trackpad`,
`battery` or `wifi`. **Enter** opens the first match. At narrow widths, use the searchable
section selector in the header. Type part of a page name such as `clip`,
then press **↓** to focus a result and **Enter** to open it. Searchable
menus match anywhere in the label on GTK 4.12 or later. On older GTK,
start with the beginning of the label.

Every section also has a direct command. Run `picklede-preferences --help` to list them.
Use `--layout`, `--desktop`, `--wallpaper`, `--gtk`, `--applets`, `--notifications`
or `--clipboard` for those sections. A running editor switches pages and retains pending
changes. From the tools launcher, `picklede-tools settings background` opens Wallpaper and
`picklede-tools settings multitasking` opens Layout. Use `picklede-tools system-panel`
with a panel name to request the optional system editor explicitly.

Use **Apply** or **Ctrl + Enter** to save. **Escape** or **Ctrl + W** closes the editor.
Page changes retain pending edits. Closing the window discards unsaved edits.
External editors, service restarts and confirmed clipboard clearing act independently.
A second editor can open with `picklede-preferences --new-window`.
Each floating editor keeps its own maximize state when another editor opens, closes or moves to a different workspace.
If another editor saves first, reopen the older window before applying changes.

## Where settings live

The login session reads `$XDG_CONFIG_HOME/picklede/config.toml` if present.
Otherwise it uses `/opt/PickleDE/config/config.toml`. The default configuration root is `~/.config`.
The selected profile controls input bindings, rules, regions and session services.
Copy the [supplied profile](../session/config.toml) into your personal configuration directory before login to customize those defaults.

Settings writes `picklede/desktop.json` under that configuration root.
It keeps unrelated fields and checks for conflicting edits. The file must fit within 64 KiB.
Apply requests a compositor reload. If the compositor rejects the file, Settings restores the previous version.
The editor never rewrites the TOML profile.
Use [the IPC guide](guide.md#configuration-and-ipc) for scripting and [Session health](#session-health) for service recovery.

## First login and keyboard shortcuts

**Welcome** opens on your first login with this version of PickleDE.
Use **Next** and **Back** to explore the launcher, panel, window layouts and everyday shortcuts.
The guide uses your active PickleDE shortcuts. It omits commands that your profile replaces or disables.
**Configure shortcuts** opens the keyboard editor in Settings. Existing Settings windows keep their pending changes.
**Finish**, **Skip** and closing the guide also complete the tour.
Previews only show the guide on request.

Reopen the guide with **Settings → Welcome** or `picklede-preferences --welcome`.
The login session records completion in `$XDG_CONFIG_HOME/picklede/welcome-v1`.
The default path is `~/.config/picklede/welcome-v1`. Manual tours leave this file alone.
The guide exits when you close it. No background tutorial process stays running.

### Change a keyboard shortcut

1. Open **Settings → Shortcuts** or run `picklede-preferences --shortcuts`. **Layout → Edit shortcuts** opens the same page.
2. Search by action or key combination. Select the current keys beside the action.
3. Choose modifiers and a key. The editor checks for conflicts as you edit.
4. Choose **Use shortcut**, then **Apply**. The new shortcut works immediately.

Use **Cancel** to discard the current edit. **Reset** restores one action.
**Restore defaults** clears remaps for the selected profile after **Apply**.
It leaves panel shortcuts, custom TOML bindings and GNOME settings intact.

Choose **Sway** or **PickleDE** under **Shortcut profile**. Press **Apply** to switch and load the matching action list.
New profiles use the Sway shortcut layout. Existing changes without a profile selection retain the PickleDE bindings.
Each profile stores its own changes. The selector leaves your Sway configuration untouched.
The Sway profile covers common commands. Parent container focus with Super + A remains unavailable.
In resize mode, use H, J, K, L or the arrow keys. Exit with Escape or Enter.
The packaged profile groups actions under Applications, Windows, Layout, Tools and Audio.
**Audio** includes the volume keys and mute toggle. Assign these hardware keys directly.
Letters, numbers and navigation keys require Super, Ctrl or Alt. Function keys F1 through F12 and Print can stand alone.
Existing profile bindings, original shortcuts and workspace controls remain reserved.
GNOME custom shortcuts take priority. Change those in GNOME Control Center.

Settings stores only changed key combinations under `keyboard_shortcuts` in `desktop.json`.
For example, `{"Super+d": "Super+Ctrl+r"}` moves the launcher to Super + Ctrl + R.
The compositor resolves the action from the active profile. Settings never rewrites `config.toml`.
If a profile change removes a saved action, restore defaults before choosing new keys.
Run `picklede --ctl shortcuts` to inspect available actions and reserved keys without exposing command lines.

## Layout and desktop

In **Layout**, choose Tabbed, Stacked, Horizontal tiles or Vertical tiles.
The supplied login profile starts in Tabbed mode. A new default affects empty workspaces.
Use the [window shortcuts](guide.md#window-shortcuts) to change the current layout immediately.
**Layout → Login resolution** and **Renderer** take effect at the next login.
Keep **Automatic · Native** for the monitor's preferred mode. Manual modes require support from the display.

### App workspaces

Open **Settings → Layout → App workspaces**. Search **Choose an application** for a desktop shortcut,
an installed Steam game or a running app. **Advanced** accepts a Wayland application ID or X11 class.
Choose a workspace, monitor or both, then click **Apply** or press **Ctrl+Enter**.
For several apps, click **Add to list** before choosing the next app. **Apply** saves the list and the current choice.
Edit saved rows directly or remove them with the delete button.

For example, choose **Brotato** and **Workspace 10 (0)**. Leave **Follow on Launch** off to stay on your current workspace.
Turn it on to switch to the game when it opens. The option applies separately to each app.
An identified game with its own destination takes precedence over Steam's placement, including Steam's lock.
Remove the game's rule to restore inheritance. The game must expose a recognisable ID for independent placement.

**Focus policy** defaults to **Default**. To try **Keep Active** with Brotato, select the game.
Choose **Auto workspace** and **Auto monitor** to keep its usual launch location.
Select **Keep Active**, then click **Apply**. For an existing rule, edit its focus policy directly.
Switch workspaces while the game has focus. The window retains activation, but keyboard and pointer input move away.
Games that pause on keyboard focus loss may still pause.

#### Hard rules

- Apply affects new groups only. Explicit launches and locked profile rules take priority over saved defaults.
- Workspace numbers range from 1 to 10. A monitor alone selects its visible workspace.
- Selecting both assigns the entire workspace to that monitor. Existing output locks take priority.
- **Follow child apps** includes identifiable descendants, even with different application IDs. Dialogs always follow their parent.
- **Lock** pins the group to its resolved workspace and any selected available monitor, including during fullscreen.
- **Super + Shift + U** unlocks the current group only. Saved rules remain active for future launches.
- Missing monitors fall back to an available output. New launches use the saved connector when it returns.

For example, set Pickle File Manager (`org.picklede.Files`) to workspace 3 with **Lock** off. A new window
opens there. Press **Super + Shift + 5** to move it. Open a local PNG in
Pickle Pic with **Space**, **Enter**, a double-click or **Ctrl + O** (Open With).
A newly launched viewer and its Open Image dialog open on 5. Starting Pickle Pic
separately still uses its own placement. Moving only the viewer leaves the next
viewer with File Manager. This also works with ordinary desktop entries that
start a new child process. Portal and D-Bus activation keep their usual behaviour.

Titles and similar names do not establish parentage. For apps that reuse a
previously running service, see [Placement and locks](guide.md#placement-and-locks).

### Window borders and spacing

Open **Settings → Desktop**. Choose a **Window border** style, adjust **Window spacing** and press **Apply**.
The supplied profile starts with borders and spacing off. Tabs share one tile.
To see a gap, open two tiled applications and press **Super + E** to split them.
Press **Super + W** to return to tabs.

| Style and screenshot | `effects.border_style` | Appearance |
| --- | --- | --- |
| [None](screenshots/border-none.png) | `none` | Removes the compositor frame and remembers the last width. |
| [Focused only](screenshots/border-focused.png) | `focused` | Draws only the focused frame. The other tiles reserve the same space to avoid resizing on focus changes. |
| [All windows](screenshots/border-all.png) | `all` | Uses the theme accent on the focused window and a quieter color on the others. |
| [Thin 3D](screenshots/border-thin_3d.png) | `thin_3d` | Adds light top and left edges and darker bottom and right edges. |

**Border width** accepts 1–6 px. Selecting **None** disables this control.
Profiles without `border_style` retain their original behavior. A positive width selects **Focused only** and zero selects **None**.
Fullscreen hides the compositor frame. Applications can still draw their own decorations.
Clicking a visible frame focuses its window. **Title bar** has a separate style control.

**Between windows** sets the gap between adjacent tiles. **Screen edges** sets the space around the usable area.
These distances are independent. With 8 px between windows and 10 px at the edges, adjacent frames sit 8 px apart.
Each accepts 0–48 px. **Smart gaps** removes the outer space when only one tile is visible.
Select **One window** in the preview to check that case. The two-window view highlights the right tile.

Choose **Off**, **Reveal** or **Slide up** under **Opening animation**.
Animations support 80, 120 and 180 ms. Press **Play** to preview the opening.
Compare [Slide up and Reveal](screenshots/opening-animations.mp4) at 180 ms in real time and at quarter speed.
**Reset** restores the default borders, spacing, title bar, animation and Gaming mode. Press **Apply** to save.

The [1080p recording](screenshots/window-borders.mp4) uses a temporary horizontal layout with Settings and Welcome tiled side by side.
Welcome normally opens as a floating window. To reproduce the final look, use these fields in your existing `desktop.json`.

```json
{
  "effects": {
    "border_style": "thin_3d",
    "border": 2,
    "inner_gap": 8,
    "outer_gap": 10,
    "smart_gaps": false,
    "animation": "slide_up",
    "duration_ms": 120
  }
}
```

### Application menus

Wayland menus can extend across a split when a tile is too small.
They stay on their parent's output and respect its locked region.
Floating windows and desktop overlays keep their position above tiled menus.
Clicking an ungrabbed menu sends pointer events to the menu and keeps its owner active.
Changing applications dismisses the previous application's menus. A temporary screenshot overlay preserves them.

## Window title bars

Use **Desktop → Title bar** to preview a style beside the border, gap and opening controls.
**Layout → Title bar** edits the same choice. Press **Apply** to update open windows.
**Reset** on the Desktop page restores Standard and preserves panel widgets.

| Style | Value in `desktop.json` | Behaviour |
| --- | --- | --- |
| Standard | `standard` or omitted | Tiles have no extra strip. Tabs and stacks keep their existing labels. |
| Compact | `compact` | A flat title bar shows a focus marker, maximize or restore, and close. |
| Thin 3D | `thin_3d` | Highlighted edges and raised controls use at most 24 pixels of height. |

**Layout → Title height** saves 18–48 pixels in `tab_height`. Switching away from Thin 3D restores that saved height.
Very narrow rows hide text first. Rows without room for controls keep normal header selection.
On floating windows, hold the left mouse button on an empty part of the title
bar and drag. PickleDE handles its own title strip and requests from applications
such as MATE Calculator. Release to drop. The window stays in its assigned output
and work area. With two outputs, use `picklede --ctl move output 2` to send the
focused window to the second output.

Drag an application resize handle or a visible PickleDE border to resize a
flexible window. An application can require a fixed size. Calculator changes its
own size when switching modes. Tiled windows retain their layout. Use
**Super + Shift + Space** to float one first. Restore maximized windows or leave
fullscreen before dragging. Fullscreen hides compositor title bars.

## Gaming mode

Open **PickleDE Settings → Desktop**, enable **Gaming mode** and press **Apply**.
The switch starts off. **Reset** on the Desktop page switches it off again.
The preference uses `"gaming_mode": true` in `desktop.json`.

Any application covering a whole output in fullscreen activates the mode on that output.
Maximized windows and fullscreen windows confined to smaller regions leave it inactive.
Other displays, overlays and lock screens keep their usual behavior.

PickleDE skips wallpaper drawing and window opening effects on affected outputs.
It defers frame callbacks for background and bottom layers without keyboard interaction.
A transparent fullscreen window may show a solid color behind it.
Switching off the setting or leaving fullscreen restores drawing and pending callbacks automatically.
The mode leaves independent application timers, panel sampling, graphics drivers and power settings alone.

While unlocked, `picklede --ctl query` reports the preference in `gaming_mode`.
The `gaming_outputs` list contains active output numbers starting at 1. An empty list means no output is affected.

## Themes and wallpaper

Use **Themes** or `picklede-preferences --theme` to see 48 built-in palettes.
Filter by name, light, dark or custom. Selecting a swatch previews its colors in Settings.
Choose **Profile default** to remove the saved desktop palette.
**Edit a copy** opens four color pickers for background, text, accent and selection.
Use a unique name of 1–40 letters, numbers, spaces, underscores or hyphens. Save up to 32 custom palettes.
Choose **Use theme** and then **Apply**. Each palette stores four six-digit RGB values in `custom_themes`.

The compositor draws the wallpaper. **Follow desktop** chooses Nightfall for dark colors and Daybreak for light colors.
Open **Wallpaper** to preview all eight backgrounds.
Alongside Nightfall and Daybreak, choose Starlight, Milky Way, Aurora, Moonlight, Chill Hills or Ocean Breeze.
**Themes** previews the current built-in wallpaper. A manual choice stays fixed when the palette changes.
Select **Solid theme color** to avoid retaining a wallpaper image.
**Use system wallpaper** follows the local GNOME background setting when the settings bridge supplies it.
The preview defaults to **Follow desktop**. An ordinary login can retain the system background.

## Application appearance

**Follow PickleDE** is optional. Find it in **Themes**, in the final Welcome step or under **GTK & GNOME → GTK theme**.
Selecting a desktop palette alone leaves shared GTK preferences unchanged.
Enabling palette sync updates GTK settings for this account, including other desktops using that account.
The preview uses a temporary settings backend.

- PickleDE generates named GTK 3 and GTK 4 themes under `$XDG_DATA_HOME/themes`, normally `~/.local/share/themes`.
- The names `PickleDE-A` and `PickleDE-B` alternate so compatible open windows can reload.
- Existing unrelated theme files are protected. PickleDE leaves global GTK CSS files alone.
- Supported GNOME applications receive a light or dark preference and the nearest available accent.
- Apply checks the active GTK theme and repairs missing generated files when Follow PickleDE is enabled.
- Some apps use their own styles or require reopening. Libadwaita support depends on the application and library version.

Libadwaita apps such as GNOME Calculator can follow light and dark mode while retaining their own palette.
On login, PickleDE checks an existing portal once after publishing the session environment.
If the Settings interface is missing and the previous Wayland socket is gone, it requests a user portal restart.
This check never starts an idle portal. It skips previews and leaves live displays alone.

Turn **Follow PickleDE** off and press **Apply** to restore saved account choices while a generated theme remains active.
A manually selected GTK theme remains available through the same page.
Settings stages these changes until the compositor accepts the desktop update.

| Control | Behavior |
| --- | --- |
| Color scheme | Choose Default, Light, Dark or Follow desktop. The Themes page previews your selection. Pickle File Manager and Pickle Pic follow light and dark changes while open unless you selected a named desktop theme. |
| GTK theme and accent | Select a local GTK theme. The GNOME accent control appears when available. App support varies. |
| Icons and cursor | Choose installed themes and adjust cursor size. A compositor can supply its own pointer. |
| Fonts and text scale | Choose interface, document and monospace fonts. Text scale ranges from 0.5 to 3.0. |
| Animations | Change the GNOME animation preference for applications that honor it. |
| Restore defaults | Stage schema defaults for writable controls on this page. Click Apply to confirm. |

## Panel and widgets

**Panel** shows a sample bar. **Studio** is the default. **Compact** fits more readings and **Classic** uses simpler styling.
Choose the desktop palette or a separate panel theme. Set height, font size, icon size, tray spacing, corners and border.
**Clock format** offers a date with seconds, date with minutes or time alone.
Use **Workspace buttons** for numbered workspaces. The tenth button reads **0**.
**Buttons only on the left** hides the launcher icon and workspace picker.

1. Enable the widgets you need and open **Arrange widgets**.
2. Drag a widget before or after another widget. Drop into **Left**, **Center** or **Right** to change sections.
3. To move without dragging, click the widget and use the section selector and arrow buttons.
4. Choose **Reset positions** to return to the normal order, or **Apply** to keep your arrangement.

**Reset panel** restores the panel defaults. **Desktop shortcuts** can add a row of color or symbolic icons.
CPU and RAM indicators start enabled. **Mini charts** displays recent readings. **Storage** shows filesystem use.
Other options include battery, brightness, media controls and the system tray.
**Tooltip delay** accepts 100, 200, 400 or 700 ms. The default is 200 ms. **Off** keeps hover feedback without popups.

| Target | Primary action | Other controls |
| --- | --- | --- |
| Launcher | Search apps | Right-click for placement |
| Workspace | Select a number or open the workspace picker | Right-click for windows. Scroll to switch. |
| CPU, RAM, storage, GPU or temperature | Open Task Manager | Hover for details |
| Network or traffic | Open Network | Right-click for saved connections, including Wi-Fi |
| Bluetooth | Open Bluetooth | Connect or disconnect a paired device |
| Audio | Open sound settings | Scroll for volume. Right-click to mute. |
| Hong Kong radio | Open the station list | Right-click the widget to stop playback. Right-click a station for its website. |
| Media | Play or pause | Scroll to change tracks. Right-click for next and middle-click for previous. |
| Battery or brightness | Open the session menu | Requires a compatible device |
| Tibo | Ask the provider to open the latest post | Hover for details |
| Clock | Open or close the calendar | Right-click to open Panel settings |
| Gear | Show PickleDE Settings | Right-click for Session health |
| Power | Show session actions | Confirm power changes separately |
| Active sharing indicator | Stop sharing | Super + Shift + P also revokes access |

### Hong Kong radio

The radio button appears by default. Use **Panel → Hong Kong radio** to hide it.
Use **Arrange widgets** to move it. The settings key is `panel.radio` and the position ID is `radio`.

The list includes 14 Hong Kong AM and FM channels. Eleven support direct
background playback. Three open their broadcaster's web player.
The menu stays open as you move the pointer. Press **Esc** or click outside to dismiss it.
Select a station to play it. Select another to switch, or select the same station again to stop.
The **Stop** row and a right-click on the panel button also stop playback.
Long station and programme names scroll inside the panel button. Short labels stay still.
Scroll over the radio button or use **−** and **+** in the menu to change radio volume.
Each step changes the level by five percentage points between 0% and 130%.
The player keeps its volume across station changes and panel restarts during playback.
A 4 dB boost and peak limiter apply to the radio stream. Start below 100% when using headphones.
Install `fonts-noto-cjk` if Chinese station names appear as boxes.

#### Radio after logout

1. Open **Settings → Panel → Radio after logout**. Check whether account
   lingering is already on. To keep your user services running after the last
   logout, choose **Enable…** and confirm. This is an immediate account-wide
   login manager setting. It can also start other user services at boot.
   Your system may ask for authorization. **Apply** does not change lingering.
2. Select a direct station. PickleDE starts one audio-only `mpv` user service
   on demand. No station starts automatically at login or boot. You can switch
   workspaces, restart the panel or sign out while it plays. Other people
   may hear the audio at the login screen.
3. Sign back into PickleDE as the same user. The panel reconnects to the
   playing station and reads its volume. Use **Stop** or right-click Radio.
   Hiding the widget from a connected panel also stops playback.
   Without a panel, run `systemctl --user stop picklede-radio.service` as
   the same user. The player exits and the temporary unit is collected.

Use **Disable…** to turn off account lingering only if your other user services
do not need it. Stopping Radio leaves that setting alone. If the user manager
is absent, the panel can play locally until the panel closes. A working source,
network and audio output are still needed. Some sound devices lose access at logout,
especially if another user takes the seat. PickleDE does not override device permissions.

**Web ↗** opens the broadcaster's website. Commercial Radio uses its own web player.
The website also opens if local playback cannot start because `mpv` is missing.
If a stream fails, select the station to retry or right-click it for the website.
Browser playback uses the browser's own controls.

Opening the menu requests programme information from [RTHK](https://www.rthk.hk/radio),
[Metro](https://www.metroradio.com.hk/superhome/) and [Commercial Radio](https://www.881903.com/live/881). The panel uses Hong Kong time and drops expired titles.
The menu shows station names alone when schedules are unavailable.
After the menu closes, only the current station's schedule can refresh.
Startup and panel previews make no radio requests.

### Calendar

Click the clock to show the current month. The circle marks today in the clock's local time zone.
Use **‹** and **›** to browse months. **Today** returns to the current month.
The calendar follows the panel palette and leaves typing in the focused application.
Press **Esc**, click outside, click the clock again or change workspaces to close it.

![PickleDE clock and calendar](screenshots/calendar.png)

### Hong Kong public holidays

Open **Settings → Panel**, turn on **Hong Kong holidays** and press **Apply**.
The switch starts off. The panel contacts [1823](https://www.1823.gov.hk/en/hong-kong-public-holidays-ical) only when you open the calendar.
It checks the [English iCal feed](https://www.1823.gov.hk/common/ical/en.ics) at most once every 24 hours, including failed attempts.
The panel reads the feed in the background. The calendar needs no separate service.

A dot marks each holiday in the selected month. Click a marked day to read its English name.
**Today** also resets your selection. **Saved** identifies older dates when a refresh is due or fails.
An unavailable year has a different message from a month without holidays.

![December calendar with the holiday on 26 December selected](screenshots/hong-kong-holidays.png)

The switch stores `hk_holidays` at the top level of `desktop.json`.
The panel keeps the last valid `en.ics` and a `last-check` timestamp under `$XDG_CACHE_HOME/picklede/1823/`.
The default cache root is `~/.cache`. Turning the switch off stops future checks and hides the dates.
Isolated previews can use cached dates without making requests.

### Optional monitors

**System monitors** includes Tibo, Codex, network I/O, disk I/O, GPU and CPU details.
It also offers temperature, memory details, ping, volume and weather.
**Load Sway layout** stages an optional compact preset with all eleven monitors. It does not import or run another desktop.
Review the choices before pressing **Apply**. A personal layout stays in `desktop.json`.
Existing widget identifiers remain readable. The native panel draws the widgets and handles input.

The Tibo, Codex and weather feeds require an optional provider.
The panel checks for `picklede-monitor` and then the standalone `waybar-sysmon` in `~/.local/bin` and PATH.
These feeds and ping can use the network. Codex may access your account through the selected provider.
A missing provider leaves those readings unavailable. Core CPU and RAM indicators work independently.
Weather uses native icons for supported provider symbols and reserves space for decimal temperatures and humidity.
Dense layouts shorten monitor text and keep details in tooltips.
Numeric indicators reserve space for typical readings. A single digit uses the same space as two digits.
CPU usage at 100% appears as **100** in the alert color. Its tooltip keeps the percentage.
Ping measures the selected interface's IPv4 gateway. A missing route or unanswered probe displays **— ms**.
When the system denies unprivileged ICMP sockets, the panel tries one bounded probe using `/usr/bin/ping`.
Use **Default route** for automatic network selection, or choose an interface from the list.

## Notifications

The native notification service handles desktop notifications. In **Notifications**, choose one of six positions.
Adjust text size, width and corner radius. **Hide after** defaults to five seconds and overrides application timeout requests.
Choose three, eight or twelve seconds, or **Until dismissed**.
A new banner leaves the current app focused, even when it appears under a stationary pointer.
Move into a banner to interact with it. Leaving or closing it returns input to the desktop.
Open **Settings → Notifications → Notification Center** and press **Refresh** to list active messages.
Choose an available action or **Dismiss**. Expired messages leave the list on refresh.

The small header icon identifies the sender. App images appear beside the title and message.
Firefox can supply a site image through Linux desktop notifications. Websites choose which image to send.

![Firefox notification from a local test page](screenshots/notification-firefox.png)

Saved [screenshots](guide.md#screenshots) have a ten-second notification.
In Notification Center, choose **Copy to Clipboard** to copy the original PNG. A **Copied ✓** message confirms success.
**Open** uses the default PNG viewer. **Markup** starts [Pickle Pic](pic.md) in drawing mode.
**Folder** opens the screenshot directory. The packaged shortcut for direct markup is
**Ctrl + Shift + Print**. Remap it in **Shortcuts → Tools** if the profile offers it.
Closing the notification leaves the saved file in place. Clipboard-only captures show a confirmation.
If a default app rejects **Open**, **Folder** or the panel's **Files** shortcut,
a message identifies what could not open. Check **Settings → Default Apps**
for the PNG or folder handler. The screenshot stays in `~/Pictures/Screenshots`.
The service accepts RGB or RGBA pixel data and local PNG or JPEG files. It never downloads remote image URLs.
The attachment limit is 8 MiB, with 8,192 pixels per side and 8,847,360 pixels overall.
Unsupported images leave the notification text and controls available within the message size limit.

![PickleDE screenshot preview](screenshots/screenshot-actions.png)

### Hard boundaries

- Screenshot **Copy**, **Open**, **Markup**, **Folder** and **Delete** remain available after the toast expires through persistent **Screenshot Actions**.
- Showing or updating a banner cannot claim input. Deliberate pointer entry routes the keyboard and mouse to the banner.
- **Dismiss** closes only the notification. It never removes the screenshot file.
- **Delete** requires confirmation and moves only the matching saved screenshot to the user's Trash.
- Screenshot actions accept only verified files in `~/Pictures/Screenshots`. They never act on an arbitrary notification path.
- Screenshot Actions shows up to 64 recent verified captures from disk on request, independently of active notifications. No screenshot images or notification history are retained in memory for this list.
- A changed, replaced or invalid screenshot is rejected when an action is invoked. The list is refreshed after each action, and after a confirmed Trash operation.

Run the isolated screenshot acceptance with
`python3 -B rust/preferences/tests/headless.py target/debug/picklede --only screenshot-actions`
through `scripts/low-priority`. It waits for a real notification to expire,
copies the exact PNG through the focused Wayland client's clipboard, switches
between two distinct captures, cancels and confirms Trash, and checks that
the other capture remains intact. The notification unit suite also rejects
invalid filenames, symlinks, non-PNG files and replaced file identities.

## Sound

Click the volume indicator or run `picklede-preferences --sound`.
Under **Output device**, select your speakers, headphones or HDMI receiver.
Output, volume and mute changes take effect immediately. The slider preserves the channel balance.
The page follows changes from other mixers while visible. Closing it releases the mixer connection.
An existing application stream can retain an earlier output even after the default changes.

Open **Sound → Microphones** to choose the default input, mute a microphone or set its volume.
**Set volume** uses 0–100% and preserves channel balance where possible. Input changes take effect
immediately. Use **Refresh** after connecting a device or changing settings in another mixer.
The page skips playback monitors and never starts a recording. It uses `pactl` from `pulseaudio-utils`
with PipeWire's PulseAudio service or PulseAudio. No client stays running for this page.

Choose **Sound → Audio Profiles** for the current profile and available alternatives for each card.
Finish any calls or recordings before selecting **Use profile**. This changes the card immediately
and may disconnect both playback and capture devices. Refresh when a headset or card changes.

Enable **Follow system output for all apps** and press **Apply** to route ordinary playback to the system default.
The Rust settings bridge listens for output changes, reconnections and new playback through PulseAudio compatibility.
It preserves stream volumes and microphone routing. It skips filters, virtual monitor streams, passthrough formats and streams marked immovable.
Changing the default again follows that choice. Disable the option for independent per-app routing.
Disabling it stops future corrections and leaves current routes in place.

**Sound → Volume step** and **Panel → Volume step** share one setting.
Choose 1%, 2%, 5% or 10%. The default is 5%. Remap Volume Up, Volume Down and Mute under **Shortcuts**.
The supplied key commands use `wpctl`. The session expects PipeWire, pipewire-pulse and WirePlumber.

## Color and tablets

**Color & Tablets** reads the display inventory and profile counts from a running colord service on demand.
Refresh after unplugging a device or changing a profile in the optional external editor. Registration does
not enable output correction. PickleDE currently cannot apply ICC curves to outputs or map pens to monitors.
It also lacks tablet pressure and pad button handling. Ordinary pointer settings remain available for a device
that exposes a mouse. GNOME tablet settings do not change PickleDE mapping.

## Search

**Search** controls which local desktop entries appear in the application and placement pickers.
Names and desktop IDs remain searchable. Turn off description or keyword matches to narrow results.
Choose an application and switch off **Show in launcher** to hide it from both lists. **Show all
applications** clears that list. Apply, then reopen the picker. File associations, shortcuts and installed
applications stay intact. No indexing service or network search runs.

## Online accounts

**Online Accounts** shows account labels, sign-in warnings and supported services reported by a running
GNOME Online Accounts provider. It only reads metadata on request. PickleDE never asks the provider for
credentials and never starts an account daemon at login. Use **Open editor** for sign-in, account removal
and synchronization settings when the optional system editor is installed.

## Sharing

Open **Sharing** to check whether the compositor permits screen copies by the configured screencast
backend. This permission alone does not establish a stream. With the backend running, confirm that you
trust it and select **Allow sharing**. The grant is independent of individual application prompts.
Choose **Stop sharing** to revoke permission and end backend streams. The panel, default Super + Shift + P
shortcut, screen lock and changes to desktop dimensions can also revoke it. Use **Refresh** to update
the status. Remote desktop hosting and file sharing depend on separate optional services.

## Accessibility

Open **Accessibility** to adjust assistive technology support, high contrast, the text caret and cursor
blinking for compatible toolkits. Apply changes and restart affected applications when necessary.
Follow the links to **GTK & GNOME** for text scaling, pointer size and animations, **Keyboard** for repeat
timing or **Mouse & Touchpad** for pointing controls. Refresh to read AT-SPI status if the accessibility bus
is running. A screen reader preference does not confirm that a reader is running. **Start Orca** is optional.
Shell magnification and overlays are unavailable.

## Privacy and application permissions

**Privacy** stages preferences for camera, microphone, speakers, recent files and application usage.
Press **Apply** to save. Applications and portals decide which shared preferences they honor.
These preferences cannot block programs that access a device directly.

Open **App Permissions** to inspect named decisions from the desktop portal permission store. The page
covers camera, microphone, speakers, location, background, notifications, screenshots and wallpaper.
Check the application ID and resource, select **Confirm** and choose **Reset**. This immediately forgets
that single decision. The portal may prompt again, including after a denial. Resetting a permission
cannot terminate an active stream. Missing or unsupported permission stores leave other pages available.

## Users

Open **Users** or `picklede-tools settings users` to manage your display name and cached local accounts.
The page uses AccountsService and polkit. A missing service leaves this page unavailable. A directory
of every login on the network is outside its scope. **Save name** and the account buttons take effect
immediately.

For another account, confirm the role or access change first. Locking an account does not end an existing
session. PickleDE prevents removal of the last known enabled administrator's access and prevents changing
your own role or lock state. **Add a standard local account** creates a standard account only.
Use the system account tool to set a password before sign-in. PickleDE Settings never asks for passwords or
deletes home directories. The optional external account editor remains available where installed.

## Region and language

Open **Region & Language** or `picklede-tools settings region`. Select installed UTF-8 locales for the
application language and for dates, currency and measurements. Choose **Apply** and sign in to PickleDE
again. **Inherit language and formats** clears both overrides after you apply. The page can show the
system language through systemd-localed. It leaves system locale files, other desktops and keyboard layouts
unchanged. Use **Keyboard** for input sources.

The login launcher checks each locale is still installed before applying it to PickleDE and its children.
An existing `LC_ALL` takes precedence. Applications activated independently by the bus can inherit the
service manager's environment. Language packs and individual application translations are separate.

## Printers

Open **Printers** or `picklede-tools settings printers` to query CUPS. Install `cups-client` and configure
a CUPS print service. The page shows queue status, the default destination and your pending jobs.
Use **Refresh** after changes. **Use as default** sets the destination for your account through
`lpoptions`. Environment overrides such as `LPDEST` or `PRINTER` can take precedence. To cancel a job,
check its queue and number, select **Confirm**, then choose **Cancel job**. Pages already sent to
the printer may still print.

**Add or remove a local print queue** uses `cups-pk-helper` and may ask for polkit authorization.
It changes the local CUPS service for every user. Enter a new queue name and the address of a trusted
IPP Everywhere printer, for example `ipps://printer.local/ipp/print`. Prefer encrypted IPPS.
The page rejects credentials in the address and existing queue names. If activation fails after creation,
check the queue before retrying. To remove a queue, type its exact name. Pending jobs block removal.
Use the remote server's own administration tool for remote CUPS servers.

## Network, Bluetooth and input method

Open **Network** for device status, active profiles, IP addresses, gateways and DNS servers.
**Refresh** reads the current NetworkManager device information through `nmcli`.
Choose **Connect** or **Disconnect** under **Saved connections**. Changes take effect immediately.
PickleDE uses each profile's identifier. It requires no particular network interface name.
PickleDE requests no connection secrets. It runs no background network checks for this page.
On a managed Ethernet adapter, expand **New wired profile**. Choose a unique name
and **Save profile**, or **Cancel** to discard it. This creates a profile for the current
account, tied to the named interface. IPv4, IPv6 and DNS start in automatic mode.
Autoconnect is off. Review it under **Saved connections** or edit **IP & DNS**
before choosing **Connect**. A saved profile does not switch the active link.

Saving requires NetworkManager to confirm the same managed device and hardware address.
If a request times out or the saved settings cannot be verified, use **Refresh** and check
the saved profiles before retrying. Authorization is controlled by NetworkManager.
For enterprise credentials, VLANs and other advanced options, use an external editor.

**Network** and **Wi-Fi** open the corresponding system editors when available.
**Edit connections** opens `nm-connection-editor` for wired, wireless and VPN profiles.
Ubuntu supplies this editor in `network-manager-gnome`. Some VPN types need extra NetworkManager plugins.
The external editors save their own changes. Opening this page leaves your connections unchanged.

Open **Wi-Fi** or **Network → Available Wi-Fi**. **Refresh** reads NetworkManager's current access points.
**Turn off Wi-Fi** disconnects wireless links on this computer immediately. **Turn on Wi-Fi**
can reconnect saved networks automatically. PickleDE checks the state again before and after changing it.
If NetworkManager has disabled networking or a hardware switch blocks Wi-Fi, address that first and refresh.
Opening the page does not toggle any switch or request a scan.
**Scan** explicitly requests a new scan. Select a network and enter its password if necessary.
**Connect once** requests a volatile profile without autoconnect. It can interrupt the current connection.
The profile is removed on disconnect. Credentials are sent to NetworkManager through the system bus.
They are never included in command arguments or saved by PickleDE. Use **Network** for saved connections.
For an unlisted network choose **Hidden** for the correct adapter, even when the list is empty.
Enter the exact name (1–32 UTF-8 bytes, including spaces). Select **WPA2 personal**, **WPA3 personal**
or **Open, unencrypted**. Changing the name or security clears any password. Connecting to a hidden
network can broadcast its name to nearby devices. The temporary profile uses a generic label.
PickleDE checks that NetworkManager still manages the adapter and reports activation on that device.
Use a system editor to set up enterprise authentication or specialist security types.
The preview does not contact wireless devices.

Use **IP & DNS** or `picklede-tools settings ip` to edit an existing NetworkManager profile.
Each row starts with the IP version. In a long list, search for `IPv6`
or part of a profile name. The heading below the selector shows the
chosen profile, type and first eight characters of its UUID.
For manual addresses include the prefix, for example `192.0.2.9/24`
or `2001:db8::9/64`. Separate multiple addresses and DNS servers with commas. Automatic addressing
allows additional static addresses. **Ignore automatically supplied DNS servers** replaces the automatic
list with your entries. Keep it off to supplement that list.

**Save profile** checks for changes made elsewhere, writes only the edited fields and verifies them
with NetworkManager. It leaves the current link alone. Use **Network** to reconnect when ready.
Unsubmitted edits stay in this window until you discard them, refresh the IP list or close Settings.
For specialized methods, routes and DNS options, use **Edit connections**.

Open **Network → Desktop proxy** or `picklede-tools settings proxy`. Choose **Off**, **Automatic** with
a trusted HTTP or HTTPS configuration URL, or **Manual** with at least one host and port. Use bare
host names or IPs. Exceptions accept comma-separated hosts, wildcard domains and IP networks.
**Apply** saves these shared preferences. **Discard proxy edits** leaves other pending changes intact.
Applications decide whether to honor desktop proxy settings. This page never tests the URL or requests
credentials. Configure an authenticated HTTP endpoint in a dedicated proxy editor.

Open **VPN & Mobile** or `picklede-tools settings vpn` for saved VPN, WireGuard and mobile profiles.
Use **Browse** to choose a trusted local `.ovpn` file and **Import profile** to add it through the
NetworkManager OpenVPN plugin. Only import files from a trusted source. The plugin can store certificates,
credentials and other settings from the file. Use **Edit connections** for other VPN types and authentication.

For a new mobile data profile, enter the APN from your carrier and choose **Create profile**. The profile
uses metered data, disables automatic connection and limits use to your home network. Connecting requires
a supported modem, ModemManager and service from your carrier. Check data charges before choosing
**Connect**. Use **Disconnect** to stop an active connection.

Open **Bluetooth → Paired devices** to connect or disconnect a device through BlueZ.
Disconnecting a keyboard or mouse can interrupt input. Use **Bluetooth Devices** to check adapters
and scan for nearby devices. PickleDE stops discovery after eight seconds or when you leave the page.
Turn the adapter off only after disconnecting its devices. Select **Remove pairing**, then **Forget**
to remove a disconnected device. Refresh if a device changes elsewhere. Preview mode leaves devices alone.

Choose **Pair** beside a nearby device. Check the device address and match any code on both devices
before confirming. A device may ask for a PIN, passkey or service authorization. Reject an unexpected
request. Choose **Stop and refresh** or leave the page to cancel. The temporary agent handles only the
selected device and never claims the system default. Return to **Bluetooth** to connect after pairing.

Open **Displays** or run `picklede-tools settings display`. With two to four displays in connector order,
choose **Preview row** or **Preview column**. The first display stays primary. **Keep** saves this
arrangement to `picklede/outputs.json` before the next sign-in. This confirmation is separate from **Apply**.
**Revert**, changing pages, closing Settings or locking the desktop cancels the preview.
If Settings stops responding, the compositor restores the previous arrangement after 15 seconds.
A new output configuration supersedes the preview. Stop screen sharing before starting a preview.
Use **Refresh** after connecting displays. Set the next login resolution in **Layout**.
Mirroring, rotation and independent scale changes are unavailable.

Open **Mouse & Touchpad** or run `picklede-tools settings mouse` or `picklede-tools settings touchpad`.
Choose a separate speed and scrolling direction for each device type. The touchpad can follow the mouse
button layout or use its own. Enable tapping to click without pressing down.
Changes stay pending across pages until **Apply**. A rejected reload leaves the shared preferences alone.
If another editor changes a pending key, reopen Settings to see the new value before editing it again.
Missing or locked preferences are unavailable. A preview only changes its private preferences.
In a direct session the settings bridge applies the account's shared preferences to supported libinput devices.
After Apply or hotplug, select **Check devices** to read what connected devices support. Unsupported controls
are disabled when no connected device of that type supports them. With no matching device you can still
save preferences for later. A preview cannot report physical device status. `picklede --ctl input-status`
reports the compositor's accepted values separately from device readback. A null device list means no
direct readback is available. A null field on a listed device means that feature is unsupported.
Use `picklede-tools system-panel mouse` for the optional external editor.

Open **Keyboard** or run `picklede-tools settings layouts`. Search the installed XKB layout and variant list.
PickleDE edits the first keyboard layout at or after the current input source, wrapping at the end.
Selecting a layout already in the list swaps the two keyboard positions. With no XKB source, US is the default.
Choosing a different layout adds it. The input method entries, XKB options and desktop shortcuts stay intact.
**Initial delay** and **Repeat interval** use milliseconds. Switch **Repeat keys** off to disable repetition.
Press **Apply**. Use `picklede-tools system-panel keyboard` for the optional external editor.
The existing `picklede-tools settings keyboard` shortcut still opens the shortcut list.

Open **Input Method** to review the default Fcitx5 input method and its first trigger key.
**Automatic** follows an existing Fcitx5 profile or the Fcitx environment at login.
**Fcitx5** requests the service explicitly. **Off** stops the PickleDE-managed service.
Select **Apply** after changing the service. A custom plugin retains control of its own command.
PickleDE checks for an existing Fcitx5 service on the login bus before starting another copy.
**Configure** opens `fcitx5-configtool`. Choose **Keyboard** for system keyboard settings.
The typing field keeps test text out of PickleDE preferences.
For a Cangjie 3 profile with Ctrl + Space, press Ctrl + Space, then A and Space.
Press Ctrl + Space again to return to English. Your Fcitx5 shortcuts and dictionaries stay intact.
Optional Ubuntu packages include `fcitx5`, `fcitx5-config-qt`, `fcitx5-table-cangjie3` and `fcitx5-frontend-all`.

## Default applications

Open **Default Apps** or run `picklede-tools settings defaults` in a PickleDE login session.
Select a format, choose one of its installed handlers, then press **Use for this format**.
**Current** shows the application GIO resolves for this format. If it skips
the first entry in your PickleDE list, the page shows that entry separately
as **Saved choice not in use**. You can select the working fallback explicitly.
Review any Wine warning first. The change takes effect independently of **Apply**.
**Restore previous choice** returns that format to its original PickleDE association or to the inherited choice.
Use **Refresh** if another tool changed the file. Previews cannot change handlers.

PickleDE uses the desktop-specific `picklede-mimeapps.list` under the configuration root.
The `X-PickleDE Restore` section preserves prior choices across restarts. The global `mimeapps.list`
is left untouched. PDF, text, folders, PNG, JPEG, WebP, GIF, BMP, ZIP, TAR and TAR.GZ have separate entries.
Already running programs may need to refresh their application list.

### Calculator

Press **Super + D** and type the installed program's name, for example **MATE Calculator**.
The packaged profile also binds the Calculator media key to `picklede-tools calculator`.
In **Default Apps → Calculator**, choose a provider and press **Apply**. This setting controls the
key and command. It leaves provider-specific desktop entries and file associations alone.
If a chosen program is removed, select **Automatic** or another installed provider. Automatic checks
MATE Calculator, GNOME Calculator, Qalculate! GTK and Galculator in that order.

MATE Calculator [met the everyday checks](performance.md#calculator-comparison) with the smallest
measured idle PSS. It uses the standard GTK palette, including the optional **Follow PickleDE** theme.
Type an expression and press **Enter**. Use **Alt + Up** and **Alt + Down** to browse history.
Press **Ctrl + A**, then **Ctrl + C** to copy the result. Choose **Mode → Advanced** for additional buttons.
Closing the app ends its process. GNOME Calculator remains a compatible option without GNOME Shell.

## System, date and time

Open **System** or run `picklede-tools settings system` to check the desktop version, system architecture,
operating system, renderer and backend. The hostname service supplies the computer name, model and kernel release when available.

Open **Date & Time** or run `picklede-tools settings date-time`. These actions request immediate changes
through systemd-timedated. The system can ask for authorization. Use **Refresh** for an updated reading.
Choose a time zone and press **Set zone**. For manual time, turn off automatic time first. Enter a valid
local date and time in the active zone using `YYYY-MM-DD HH:MM:SS`, then press **Set time**.
In previews the system clock cannot be edited. The existing `picklede-tools settings datetime` action still opens Panel.

### Fan speeds

Open **Settings → System** for a snapshot or use **Refresh** to read it again. For regular
updates, press **Ctrl + Shift + Escape** and select **Performance** in Task Manager. It checks
the fans at most once every five seconds on the existing timer. **Pause** stops automatic samples.
**F5** requests one reading, including while paused. Hover over the line to see all readings in a
narrow window. If **Temperature** is enabled in **Panel → System monitors**, hovering over the
temperature shows fan speeds too. The optional monitor reuses its slower sampling cycle.

Each row shows the Linux hwmon driver, channel, optional hardware label and RPM. Without a label,
a channel number does not identify the physical fan. A reported **0 RPM** is a real zero.
A missing, unreadable, disconnected or invalid sensor never supplies a substitute value. Sleeping
and transitioning devices are skipped when runtime power information is available. The reader
does not adjust fan speeds, change permissions, load modules or start a monitoring service.

Run `bash scripts/headless applications fans 1` on a staged build to check synthetic channels,
suspend, pause, manual refresh, automatic updates and removal on a private software seat.

## Power and screen lock

Open **Power & Lock** or run `picklede-tools settings power-settings`. **Apply** saves the idle timeout,
automatic lock switch and additional lock delay as shared preferences. With an idle timeout of 360 seconds
and a 60-second delay, the bridge requests locking after seven minutes and blanking 30 seconds later.
A zero idle timeout or disabled automatic lock prevents both automatic requests. Manual locking remains available.
The session's lock service and previews have separate limits.

**Refresh** reads the UPower display battery and the profiles offered by power-profiles-daemon.
**Use now** requests the selected profile immediately and checks the service's active profile.
A missing service or a permission denial leaves the other controls available. Profiles and battery readings
are unavailable in previews. The power menu and `picklede-tools settings power` keep their existing actions.

## Session menu

Press **Super + Shift + Escape**, click Power or run `picklede-tools power`.
The login session checks logind permissions for **Suspend**, **Restart** and **Shut Down**.
Each action opens a confirmation with **Cancel** selected. Save your work before restarting or shutting down.
Suspend requires a confirmed lock. PickleDE leaves the computer awake if it cannot secure the session.
The preview offers **Close Preview** and cannot power off the host.

View the [session menu](screenshots/session.png) and the [shutdown confirmation](screenshots/confirm.png) from an isolated test session.

## GNOME Control Center integration

Press **Super + comma** to open PickleDE Settings. Right-click the gear to open **Session health**.
`picklede-tools settings sound` opens PickleDE's own Sound page.
Use `picklede-tools system-panel sound` to request an external editor such as GNOME Control Center.
The helper supplies the GNOME desktop identifier only to that process.
PickleDE retains its own desktop identifier and [portal selection](../session/picklede-portals.conf).

Without GNOME Control Center, the tools use `nm-connection-editor` for network and Wi-Fi settings when available.
Sound can use `pavucontrol` and Bluetooth can use `blueman-manager`. Remaining actions return to PickleDE Settings.
These editors depend on installed system services. Installing the desktop does not install every optional editor.

| Area | Native integration and limits |
| --- | --- |
| Displays | The settings bridge exposes a limited `org.gnome.Mutter.DisplayConfig` interface. It represents outputs as virtual connectors. |
| Output arrangement | Choose a contiguous row or column in connector order. The first output stays primary. No mirroring, rotation or independent scale controls. |
| Resolution | Use PickleDE **Layout** for the next login mode. The bridge reports the shared logical workspace size. |
| Keyboard | XKB sources, options, repeat settings and custom GNOME shortcuts feed the compositor. |
| Mouse and touchpad | The direct backend applies supported libinput preferences, including speed, handedness, natural scrolling and tapping. |
| Network and Bluetooth | NetworkManager and BlueZ provide devices. Radio switches and mobile data can require additional services. |
| Appearance | Shared GTK choices affect this account. Apps decide which settings they support. |
| Sound | PipeWire and its PulseAudio compatibility layer supply playback and device control. |
| Idle lock | Idle delay plus the screensaver lock delay determines locking when enabled. A zero idle delay disables it. |
| Blanking | With managed lock settings, the bridge requests blanking 30 seconds after the lock delay. Physical power behavior depends on the backend. |
| Suspend | The bridge requests a lock and waits for `lock_confirmed` before releasing its logind delay inhibitor. Logind controls the final deadline. |

The [panel inventory](../session/panels.json) lists GNOME panel entry points and suggested dependencies.
See [system panel coverage](panels.md) for native pages, optional providers and unsupported hardware controls.
Run `picklede-tools doctor` to inspect missing commands, schemas and D-Bus names.
Use `picklede-tools doctor system users` for an individual panel.
An activatable name only indicates service availability. Some GNOME panels need GNOME Shell or distribution-specific extensions.

## Login services and applets

The packaged profile starts the native panel, notifications, settings bridge and polkit agent.
It also enables XWayland and configures a screencast portal and automatic input method selection.
A running portal does not grant capture access. See [locking and capture](guide.md#layers-locking-and-capture).

In **Startup apps**, search by name or desktop file ID and select up to 64 applications.
**Applets** lists common tray utilities and up to 32 additional desktop entries.
PickleDE skips missing and hidden entries. An application on both lists starts once.
Remove it from both lists to stop automatic launches. These changes leave running programs alone.
The tray supports StatusNotifierItem icons. Applications without tray support do not gain an icon by joining this list.

| Applet | Ubuntu package | Login command |
| --- | --- | --- |
| NetworkManager | `network-manager-gnome` | `nm-applet --indicator` |
| Blueman | `blueman` | `blueman-applet` |
| Volume | `pasystray` | `pasystray` |

A missing applet can still be deselected. If the tray is hidden, use **Applets → Show tray**, then **Apply**.
When applets need the tray, startup waits up to three seconds for its watcher.
The preview skips both startup lists.

Use **Layout → Wayland only** to disable XWayland at the next login.
The switch appears when the active profile allows XWayland. Older applications or X11 tray utilities can require it.
Inspect `xwayland` and `xwayland_next_login` in `picklede --ctl query` for the current and requested state.

Accelerated XWayland inherits the session’s nonempty `LD_LIBRARY_PATH`, `LIBGL_DRIVERS_PATH`, `GBM_BACKENDS_PATH`,
`__EGL_VENDOR_LIBRARY_FILENAMES` and `__GLX_VENDOR_LIBRARY_NAME` values.
Keep these paths compatible with the system XWayland executable and its dependencies.
Software fallback keeps its existing driver selection. PickleDE leaves Steam and Vulkan client settings unchanged.

## Clipboard and launcher

Press **Super + C** for history. Filter previews or press **Ctrl + F** to search full text.
Press **Enter** to restore a selected entry. Escape exits without changing the selection.
**Clipboard → Keep images** controls image history. The memory limit accepts 0–16 MiB. Zero disables history.
**Clear history… → Clear now** discards saved entries immediately. The current selection can remain available.
See [clipboard limits](guide.md#clipboard-and-input-methods) for compatible formats and X11 behavior.

Open **Super + D** for applications or **Super + Tab** for windows.
Type to search. Arrow keys move the selection. **Enter** chooses it and **Escape** closes the picker.
**Super + Shift + D** opens the placement menu. Choose a workspace, display, position and grouping rule.
Use **Back** to revisit an earlier step. Apps offering only D-Bus activation can launch without placement.

## Task Manager

Open **Task Manager** from the launcher or press **Ctrl + Shift + Escape**.
You can also click a CPU or RAM indicator on the managed panel.
Custom bindings can run `picklede-tools tasks`. Task Manager uses an ordinary tiled or tabbed window by default.
It can float manually. Opening it again focuses the existing window.
Closing Task Manager stops its process. Only the End task confirmation interrupts the action.

| Control | Action |
| --- | --- |
| **Processes** | Search by process name, PID or user. Select **My processes** to filter by owner. |
| Column heading | Sort by that column. Click again to reverse the order. |
| **Performance** | View up to 60 system samples. This page skips per-process polling. |
| **Startup apps** | Open the login list in Settings. Apply changes for the next login. |
| Update interval | Choose one, two or five seconds. The default is two seconds. |
| **Pause** and **Resume** | Stop or restart automatic updates on both pages. |
| **Ctrl + F** | Switch to Processes and focus the search field. |
| **F5** | Take one sample, including while paused. |
| **Ctrl + W** | Close the window. |

CPU use is a percentage of total processor capacity. Process memory shows resident memory (RSS), including shared pages.
System memory uses the kernel's available-memory estimate. Process names come from Linux and may be abbreviated.
Disk totals cover underlying block devices. Network totals include all interfaces except loopback.
Virtual interfaces can count the same traffic twice. The two charts separate the incoming and outgoing rates.
A dash indicates a missing reading. Rates need two samples and average the time between them.

**End task** sends a termination request (SIGTERM) after confirmation. Save your work first.
An application can ignore this request. Task Manager never escalates to a forced kill.
Only eligible processes under your own non-root account can receive the request.
The manager checks the process identity again and uses a Linux process descriptor to avoid targeting a reused PID.
Preview mode disables **End task**. The manager never reads process arguments or environments.

## Renderer and updates

**Layout → Renderer → Automatic · GPU first** requests hardware composition in the direct login session.
The compositor uses GBM, EGL and OpenGL ES when available. Compatible applications can submit DMA-BUF buffers.
**CPU · Pixman** requests software rendering. A renderer change takes effect at the next login.
**Session health** shows the active renderer, graphics driver and X11 acceleration status.
Use [the performance guide](performance.md) to interpret these values.

| Change | When it takes effect |
| --- | --- |
| Layout, theme, panel, notifications and keyboard shortcuts | Press **Apply**. Occupied workspaces retain their existing layout. |
| Manual profile or `desktop.json` edit | Run `picklede --ctl reload`. The original profile path remains selected. |
| Updated Settings, launcher or Task Manager executable | Close the affected tool and reopen it. |
| Updated panel, notifications or settings bridge executable | Use **Session health → Restart** for the affected component. |
| Login resolution, renderer, X11 compatibility, applets and startup list | At the next sign-in |
| Updated compositor, login wrapper or active session architecture | Save work and start a new login. |

A reload keeps the current compositor process. Killing it disconnects its Wayland clients.
Restarting notifications clears the current popups. Restarting the panel can briefly remove the tray and its reserved space.
After an upgrade from a hosted session, use the new login entry to start the direct backend.

### Recovering after a crash

Install the updated package from a working session. Save your work and choose **PickleDE** at the login screen.
The login entry discards obsolete display names. Manual launches still reject an active desktop.
Startup checks ownership and connection status before replacing a stale control socket.
Leave the runtime directory intact. A running session may still use its sockets.
If login fails again, check the session journal before retrying.

```bash
journalctl -b --since "10 minutes ago" --grep='picklede|PickleDE|amdgpu'
```

## Session health

Open **Session health** and press **Refresh** to update service states and missing tools.
**Running** means a process exists. It cannot confirm device access, authentication or service responses.
Service actions apply immediately. They do not save pending preference changes.

| State | Action |
| --- | --- |
| Running | The managed panel, notifications and settings bridge support **Restart**. |
| Starting or waiting | Let the start or scheduled retry complete, then refresh. |
| Stopped or failed | Choose **Retry** where available. |
| Missing | Restore the executable or dependency and refresh. |
| Disabled | Check the active profile. X11 compatibility changes require another login. |

The compositor supervises the managed panel, notifications and settings bridge.
After an unexpected failure, it schedules retries after 1, 2 and 4 seconds.
The next idle check runs each retry.
Running for 60 seconds resets the count. Manual recovery also starts a new sequence.
Clean exits, SIGINT, SIGTERM and missing executables do not schedule retries.
Removing a plugin cancels pending work. Preview sessions disable automatic recovery.
Locking pauses scheduled retries and blocks health queries and manual retries.

After an XWayland disconnect, select **Retry** beside **XWayland** and reopen affected applications.
Native windows remain open. Disconnected X11 clients can lose unsaved work.
An old terminal may retain a stale `DISPLAY` value. Start a fresh terminal from the launcher.

Use `picklede-tools doctor session` for installed tools and `picklede --ctl health` for running service details.
Run `picklede --ctl restart bar` for a running managed panel, or `picklede --ctl retry bar` after a failure.
Other service names include `notifications`, `settings`, `xwayland`, `authentication`, `screencast` and `input-method`.
Check `can_restart` and `can_retry` in the response. Locked sessions restrict these actions.

### Authentication and locking

The native `picklede-auth` service registers for the current login through the system [polkit listener](https://www.freedesktop.org/software/polkit/docs/latest/PolkitAgentListener.html).
It uses [PolkitAgentSession](https://www.freedesktop.org/software/polkit/docs/latest/PolkitAgentSession.html) for the authentication conversation.
The prompt shows the requested action and offered account. Cancel a request you do not recognize.
`picklede-auth --check` checks the library interface without starting an authentication exchange.
It cannot verify login registration or an actual grant.

The separate `picklede-lock` client checks the login account through PAM.
An interrupted locker can leave the session locked. Keep a recovery login available during hardware evaluation.

### Before using PickleDE as your main desktop

Keep your current desktop available in the login manager. Use a separate test account or device for these checks.

1. Sign in twice. Confirm the welcome guide appears only once and your shortcuts survive the second login.
2. Check **Session health** and test an actual notification, a safe authentication prompt and an audio device change.
3. Lock and unlock with the real account. Check suspend and resume with the screen locked.
4. Reconnect an external display. Check placement, pointer alignment and reachability on each physical output.
5. Verify screen sharing starts only after consent. Stop sharing and confirm the application loses access.
6. Test your normal Wayland and X11 applications. Check fullscreen menu clicks in any games you use.

Login prefers GPU composition. Check the renderer in Session health after signing in.
Virtual outputs and software XWayland tests cannot establish physical GPU or game compatibility.
Keep an alternative session available until the checks relevant to your hardware pass.

### Login Screen

The optional native greeter candidate adds **Login Screen** in a direct desktop login.
Use **Save Login Screen…** to publish a greeting, clock format, session, palette, background and optional Radio controls.
See [Native login screen](greeter.md) for authorization, seat requirements and automated acceptance.
