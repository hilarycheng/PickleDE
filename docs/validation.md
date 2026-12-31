# Headless validation

Use the commands below from the repository root. They avoid the operator's display, input devices and system bus.
For a released package, check `dist/Verification.md` beside the archive. Compare its checksum with `sha256sum`.
Record each pass, failure and skipped dependency separately. The procedures here describe intended test coverage.

## Local amd64 package 0.1.0-34 on 2026-12-30

Revision `26a41a0` includes `ca2d7e9`. SHA-256 for the 11,819,958-byte
package is
`c1330bb712e6ee1aada9d77cacedd96c641c9c5af3e74919170a4dc1e90ae32a`.
Only `picklede` changed among the 32 files from -33. The stripped candidate
matched the extracted compositor. All 14 programs resolved their libraries.
The file modes, dependencies, MIME handlers, session and portal entries
matched the previous release.

```bash
bash scripts/low-priority cargo test --offline --locked --features standalone --bin picklede wallpaper::tests:: -- --test-threads=1
archive=dist/picklede_0.1.0-34_amd64.deb
sha256sum "$archive"
bash scripts/headless package "$archive"
root=$(mktemp -d)
dpkg-deb -x "$archive" "$root"
bash scripts/headless gpu "$root/opt/PickleDE/bin/picklede"
```

Six existing wallpaper tests passed, covering placement, cropping,
software fallback, queue bounds, rendering and blank or locked frames.
The package passed 17 session cases and nine interactive checks with
the X11 popup helper run separately. Software GLES on llvmpipe, auto,
Pixman and missing-driver fallback passed full and cropped frame tests.

### Local wallpaper from File Manager and Pic

Use the [wallpaper memory workload](performance.md#local-wallpaper-memory-in-010-34).
Start File Manager on a folder with a 3840 × 2160 PNG. Use Space, wait
for Pic to show the expected title and pixels, press Ctrl+B, and click
**Set Wallpaper**. Only a private GSettings keyfile was in use.

- Both the light and dark URIs matched the escaped local file name with
  a space, # and 圖. The desktop used zoom mode. The original bytes
  were unchanged. Closing both apps returned the original four processes.
- In separate prompts change the private placement to centered, set a
  desktop override or replace the file before confirmation. Each action
  stopped with a visible reason. Both URIs and the newer setting survived.
- Launch `picklede-tools settings background`. Select **Solid theme color**
  and press Escape. The original wallpaper stayed visible. Select it again
  and apply with Ctrl+Enter, then reopen Settings, choose **Use system
  wallpaper** and apply. Closing Settings exposed the expected pixels each
  time and left no extra workers.

- With an explicit empty `GLIBC_TUNABLES` in a fresh test session, four
  processes retained 102,980 KiB after three cycles and a final solid
  color. Both large anonymous mappings returned. An explicit allocator
  preference therefore kept the earlier behavior on this system.

Ten package workloads passed. In addition to the wallpaper checks, repeat
[the transfer cases](#file-manager-transfer-prompts) for 1,000 cut files
and cancel, rapid A → B drag, Escape and conflict cancellation. Use a
700-file folder for Pic markup, Save As and return to the scrolled File
Manager list. Restore an earlier PNG from clipboard history and compare
every pixel after pasting into a private GTK window. Repeat the
[10,000-entry preview timings](performance.md#pickle-pic-folder-navigation-in-010-32).
All used synthetic files, the private session bus and software rendering.
No live installation, physical GPU, direct-seat VM rerun or hardware login.

## Local amd64 package 0.1.0-33 on 2026-12-30

Revision `ee9e432` includes the File Manager change in `1ac1625`.
SHA-256 for the 11,819,598-byte package is
`946ed070f3d2eadd55fb757e9a258d60b864f7328aa9a009b53bbcb28ae70b2a`.
Only `picklede-fm` changed among 32 files from -32. All 14 ELF programs
resolved their libraries. File modes, dependencies, session and portal
configuration, desktop entries and MIME registration matched.

```bash
bash scripts/low-priority cargo test --offline --locked --manifest-path rust/files/Cargo.toml -- --test-threads=1
archive=dist/picklede_0.1.0-33_amd64.deb
sha256sum "$archive"
bash scripts/headless package "$archive"
```

Eight File Manager tests, 17 session cases and nine interactive checks
passed. The X11 popup helper ran separately. See [transfer timing and
memory](performance.md#file-manager-transfer-prompts-in-010-33). This
application-only revision did not repeat the VM or renderer suites.
No live installation, real user files, network mount or physical seat.

### File Manager transfer prompts

Use the private software seat from `tests/applications.py` with a
1920 × 1080 virtual output and XWayland disabled. Launch two processes
with `picklede-fm -- FOLDER`. In the first window, select a synthetic
`Item 00000.txt` and press Ctrl+C or Ctrl+X. In the other, press Ctrl+V.

1. For Cut, replace the source by renaming a different file over it
   while **Move Here** is open. Also try rewriting the same inode.
   In separate runs, start with a same-named destination with distinct
   bytes and replace the source while **Keep Both** is open. Test Copy,
   Cut and a pointer drag between two horizontally tiled windows.
   On -32 a replacement could be copied or moved after confirmation.
   On -33 the transfer stopped with a selection change. The replacement
   stayed in place, the existing destination was intact and no numbered
   copy or staging file appeared.
2. With two files cut, modify only the second during confirmation.
   The first moved, the second stayed and the result reported one
   completion. Remove the second before pasting in another trial.
   The missing path was reported before any move or confirmation.
3. With unchanged sources, confirm a move, cancel the first prompt
   and try **Keep Both**, **Skip** and **Cancel** in separate conflicts.
   Check source and destination bytes including the numbered copy.
   Only an explicit move removed the source. Repeat a move and copy
   back with F3, F6 and the clipboard in one window.
4. In a source and two target folders, drag over A, cross to B, release
   and compare the **Copy to** cue with the destination. Only B received
   a copy, including an immediate motion and release in one input burst.
   In the sampled crossing the B cue appeared in 58 ms. The destination
   with spaces, #, % and 圖 resolved exactly. Repeat with 香港甲 in A and
   圖 香港文件相片圖 in B. Both the highlighted folder and the **Copy to**
   cue displayed the full names. Using PangoCairo on the same seat with
   Sans Bold 10, `get_unknown_glyphs_count()` returned zero for 圖 and
   香港文件相片圖, and one for the unsupported control U+10FFFD.
   Escape before release survived further motion, conflict cancellation
   left all bytes unchanged and the cue cleared. A new drag worked.
5. Select a photo alongside 700 text files, scroll, press Space, draw in
   Pic and save a new PNG. Its pixels changed, the source bytes did not.
   Closing Pic preserved the selection and visible rows in File Manager.

A clipboard from another process supplies paths. For a cut the receiving
window checks device, inode and change time on a worker before asking for
confirmation, within the existing five-second clipboard budget. A conflict
retry reuses the first identity. A single-file move shows the file name
and destination. The check cannot cover changes before the first snapshot
or exclude all concurrent writes. Completed items are not rolled back.

## Local amd64 package 0.1.0-32 on 2026-12-30

Revision `bb53995` includes the Pickle Pic fix in `8b6e13f`.
SHA-256 for the 11,815,620-byte package is
`8dc19303f926b1dfae250bf9cd9989003b66212f987c9e42c8de77e2852ed2af`.
Only `picklede-pic` changed across the 32 files from -31. All 14 ELF
binaries resolved their libraries. File modes, dependencies, desktop and
MIME registration, session discovery and portal configuration matched.

```bash
bash scripts/low-priority cargo test --offline --locked --manifest-path rust/pic/Cargo.toml -- --test-threads=1
archive=dist/picklede_0.1.0-32_amd64.deb
sha256sum "$archive"
bash scripts/headless package "$archive"
root=$(mktemp -d)
dpkg-deb -x "$archive" "$root"
PICKLEDE_RELEASE_DIR="$root/opt/PickleDE/bin" bash scripts/headless applications pic 1
```

Ten Pic tests, 17 session cases, nine interactive checks and the packaged
editor workload passed. The latter includes launcher discovery, MIME
activation, theme changes, fullscreen, markup, clipboard and file actions.
See the [performance comparison](performance.md#pickle-pic-folder-navigation-in-010-32).
This viewer-only revision did not repeat the compositor VM or renderer
suites. There was no live installation, hardware or user-library test.

### Editing while a folder is being indexed

Use the private software application seat from `tests/applications.py` at
1920 × 1080 with XWayland disabled. Create a blue 740 × 340 `0001.png`
and an orange 700 × 340 `0002.png` in a fresh temporary directory.
Keep the source bytes for comparison. Add numbered hard links to the
orange fixture under names starting with `image-` or `test-`. Use a second
copy outside the directory for half the links at 90,000. This tests
enumeration and input ordering without writing thousands of photo copies.
The delay depends on scheduling. Confirm the first photo remains visible
when the second action begins.

1. Launch `picklede-pic -- /path/to/0001.png` and verify the blue pixels.
   With 32,000 extra entries, press Right and about 9 ms later press
   **Ctrl + Shift + S**. On -31 the chooser proposed `0001-marked.png`
   while the title changed to `0002.png`. Accepting produced the orange
   700 × 340 image under the blue photo's name. In -32, accepting produced
   a single 740 × 340 PNG matching every source pixel. Repeat with the two
   commands delivered consecutively. Right still opened the second photo.
2. With 90,000 extra entries, press Right followed by **R** after about
   16 ms. On -31 a sample at 77 ms showed the rotated first image. At
   264 ms the second image had replaced it without confirmation. In -32
   the rotation remained. Press Right, cancel the discard prompt, compare
   pixels, undo and navigate again. Repeat with Rotate, Undo, Right and
   immediate Redo. On another run send Right and Left together, then
   Right, Right, Left and Page Up / Down. Check the title and copied path.
3. Launch File Manager into the folder with 30,000 extra entries. Select
   the first image and press **Space**, **M**, then Right. Begin drawing
   a circle about 9 ms later. While holding the button, press Right again.
   Finish the stroke, cancel the next navigation and compare canvas pixels.
   Undo and Redo removed and restored the circle. Done and Copy produced
   an image offer. Right then opened the second file. Closing returned
   to the first selection. Also repeat the [Save As and folder refresh](#folder-changes-and-drag-cancellation)
   and [failed image](#leaving-edit-after-a-failed-image) workflows.
4. Replace the test source with a different image while Save As is open.
   No marked file appeared. Copy also failed with an empty clipboard. Both
   actions now explain that the source must be reopened. In every other
   case the original bytes stayed intact. Closing returned to the starting
   set of processes. The tests used generated images and tmpfs, with no
   physical photo library, slow network share or removable media.

## Local amd64 package 0.1.0-31 on 2026-12-30

Revision `a628bfb` includes the Settings fix at `3157aac`.
The 11,814,814-byte amd64 package has SHA-256
`f1685969c3a711276976c100e48ccfd2ae1eee267d15d9b2b5f4c1bc1c7b1d03`.
Among 32 files only `picklede-preferences` differs from -30. All 14 ELF
programs resolved their libraries. File modes, dependencies, session
discovery, portal configuration and MIME registration were unchanged.

```bash
archive=dist/picklede_0.1.0-31_amd64.deb
sha256sum "$archive"
bash scripts/headless package "$archive"
root=$(mktemp -d)
dpkg-deb -x "$archive" "$root"
for group in unit settings devices defaults providers sound
do
    bash scripts/low-priority /usr/bin/python3 -IB rust/preferences/tests/headless.py \
        --only "$group" "$root/opt/PickleDE/bin/picklede"
done
```

The archive passed 17 session and nine interactive checks. The source
passed 42 unit tests and 12 selected isolated tests, including real GTK
controls, simulated devices, private default handlers, provider failure
and null audio devices. The compositor is unchanged. This round did not
repeat the direct VM or renderer matrix, install the package or touch
a live session.

### Settings search and saved connections

Use the application seat from `tests/applications.py` with temporary
preferences, private D-Bus, XWayland disabled, Cinder and GTK 4.14.5.
Allow only synthetic devices. At 700 × 800 open
`picklede-tools settings layout`, press **Ctrl + F** and type
`clipboard`. On -30, unrelated choices including Layout remained.
On -31, only Clipboard remained. Repeat with `ipbo`, press the down
arrow and Enter, then compare the page heading to a fresh
`picklede-tools settings clipboard` launch. The pixels matched and
the desktop JSON was byte-identical. GTK 4.10 was not run separately.

At 1920 × 1080, add the real `nmcli` and libnm 1.46.0 to the isolated
seat. Point the simulated system bus only at a private
`org.freedesktop.NetworkManager` with an ObjectManager, Settings
and five in-memory connection objects. Omit the host bus, devices and
network. Publish one Wi-Fi, Ethernet, GSM, VPN and WireGuard profile
with automatic IPv4 and IPv6, unique UUIDs, autoconnect off and no
secrets. Use the name `AP:Guest 圖` for Wi-Fi and `Mobile lab` for GSM.
Log reads, secret requests and updates. Run `picklede-tools settings ip`.

- On -30 even `zzzzz` still displayed profiles. Four of five pairs
  hid the version in the popup. On -31 every row started with IPv4 or
  IPv6. Searching for `vpn`, `ipv6` and `zzzzz` showed two, five and
  zero entries respectively. Searching alone did not save anything.
- Select the second match for `ile la`. Save `2001:db8::3` as IPv6 DNS.
  Confirm one update to the mobile UUID and compare both address families
  via `nmcli -t -e no -m multiline -f ipv6.method,ipv6.addresses,ipv6.gateway,ipv6.dns,ipv6.ignore-auto-dns connection show uuid UUID`
  and the equivalent IPv4 query. Only the selected DNS field changed.
  Repeat for Ethernet and VPN IPv4 and for WireGuard IPv6 by UUID prefix.
- Switch between Wi-Fi address families before saving. The unsaved IPv4
  and IPv6 drafts survived and saving IPv6 left IPv4 unchanged. In a fresh
  session verify two Wi-Fi IPv4 DNS values and ignore-auto-dns. With
  AccessDenied on Ethernet, Settings showed the permission error, one
  write was attempted and both original families remained intact. There
  were no requests for secrets in these saves.

These checks exercise the packaged Settings client, filtering and profile
selection. They do not establish connectivity, physical adapter behavior,
VPN negotiation or authorization by a real system policy. See
[launch cost and idle memory](performance.md#settings-search-in-010-31).

## Local amd64 package 0.1.0-30 on 2026-12-30

Revision `8950b95` contains the launch feedback changes at `520a2dc`.
The 11,813,622-byte archive has SHA-256
`79be86dac209aad0f28afa4fd664616c1b7a62dae9c844392f5e4d8b19cb6859`.
Only `picklede-notifications` and `picklede-tools` changed among the 32
files compared with -29. All 14 binaries resolved their libraries. File
modes, dependency declarations, portal configuration and MIME registration
matched. The existing GIO crate now exposes the launch API available since
GLib 2.60. This test used Ubuntu's GLib 2.80.0.

```bash
bash scripts/low-priority cargo test --locked --offline --manifest-path rust/notifications/Cargo.toml -- --test-threads=1
bash scripts/low-priority cargo test --locked --offline --manifest-path rust/tools/Cargo.toml --bin picklede-tools -- --test-threads=1
archive=dist/picklede_0.1.0-30_amd64.deb
sha256sum "$archive"
bash scripts/headless package "$archive"
root=$(mktemp -d)
dpkg-deb -x "$archive" "$root"
```

All 19 ordinary notification tests, two tools tests, 17 session checks
and nine interactive cases passed. Run `display::tests::headless` alone with
`--exact --ignored --test-threads=1` on the notification test binary inside
the private application seat. With `HOME`, `PICKLEDE_PREVIEW_DIR` and
`XDG_RUNTIME_DIR` set to its private `/tmp/seat`, a temporary session bus
and `WAYLAND_DISPLAY=picklede-0`, this case also passed.

### Failed file and folder activation

Use the [private desktop](#default-handler-fallback) with binaries from
`$root/opt/PickleDE/bin`, XWayland off and the panel's symbolic shortcut bar.
Set the temporary PNG and directory defaults to a desktop entry with
`DBusActivatable=true` and a separate Exec that only records arguments. Run
a private `org.freedesktop.Application` service matching the desktop ID. Record
Open calls and return `org.freedesktop.DBus.Error.Failed`.

1. Select **Shift + Print** and drag from (180, 130) to (530, 350).
   In separate runs, select **Open** or **Folder**. Locate the action
   row from the card's bottom. Wrapping the generated PNG name moved the
   row from y=337 to y=357. A fixed-coordinate click can miss the target.
2. Click **Files** on the shortcut bar. Also run `picklede-tools files`.
   On -29 all these actions lost the rejection. The command exited 0.
   On -30 each request delivered exactly one URI for the PNG, its parent
   directory or Home. The Exec fallback never ran. The notification
   reported the failed target. The Home command exited 1 and the shortcut
   suggested **Settings → Default Apps**.
3. Delay the response to **Open**. While the service waits, show another
   notification, dismiss it, open the **Print** picker and cancel. The
   error appeared only after rejection. A successful reply produced no
   error. Replacing the PNG with a symbolic link before clicking Open
   produced an error without invoking the handler.
4. Restore Pic and File Manager with a missing desktop ID first for
   directories. Both the shortcut and command opened exactly one native
   File Manager window. **Ctrl + L**, Select All and Copy returned the test
   home. Waiting for the command PID took 19 ms on both builds. A reader
   waiting for EOF on captured output pipes can wait until the launched
   app closes because it inherits them on both builds.
5. With Pic and File Manager selected, open a saved region via Folder
   and Enter, then try Open, Markup and Copy separately. Open showed the
   picture and Markup displayed the drawing controls. After copying the PNG,
   copy a text path. Open **Super + C**, filter by `png` and press Escape.
   The text remained current. Reopen the list, filter again, press Enter
   and paste into the GTK target in `tests/paste.py`.
   All 350 × 220 pixels matched. Original bytes and MIME files stayed
   unchanged. The test returned to its original processes after each close.

See [resource usage and lock limits](performance.md#on-demand-desktop-actions-in-010-30).
No host login, real polkit transaction, private desktop image or live
installation was used. An application can still report successful
activation and then exit without displaying a window.

## Local amd64 package 0.1.0-29 on 2026-12-30

Revision `d6eea27` includes File Manager launch handling in `e42f0dc`
and scrollbars in `ee39143`. The 11,803,012-byte archive has SHA-256
`d8739f807490b3f127860a1f0900d83da166fce4d7e893f0a21bf46e265d957b`.
Compared with -28, only `opt/PickleDE/bin/picklede-fm` changed among the
32 files. Modes, dependency fields, desktop entries, MIME cache, session
and portal configuration matched. All 14 binaries resolved their libraries.

```bash
bash scripts/low-priority cargo test --offline --locked --manifest-path rust/files/Cargo.toml -- --test-threads=1
archive=dist/picklede_0.1.0-29_amd64.deb
sha256sum "$archive"
bash scripts/headless package "$archive"
root=$(mktemp -d)
dpkg-deb -x "$archive" "$root"
desktop-file-validate "$root/opt/PickleDE/share/picklede/applications/org.picklede.Files.desktop"
```

Eight File Manager unit tests, 17 session checks and nine interactive cases
passed. Use the extracted binaries at `$root/opt/PickleDE/bin` with the
private seat in `scripts/test-apps` for the following checks, then discard
the temporary extraction.

### File Manager child placement and scrolling

Use the [private software seat](#folder-changes-and-drag-cancellation) with
XWayland disabled. Keep all associations in the temporary profile. Set
`org.picklede.Files` to 3, `org.picklede.Pic` to 8 and `image/png` to
`org.picklede.Pic.desktop`. Launch **File Manager** with **Super + D** and
open a folder with `case #20% 圖.png`. In -28, Space followed the owner,
but Enter and Open With placed the viewer on 8.

1. On 3, select the PNG and press **Space**, then close Pic and repeat with
   **Enter**. Move File Manager to 5 with **Super + Shift + 5** and repeat.
   Also choose Pic in **Ctrl + O** and try a double-click. Each new viewer
   used File Manager's workspace and group. Copy Path returned the source.
   Starting Pic independently from 2 with the same file used a separate
   group on 8.
2. Move only the child from 3 to 6. Its **Ctrl + O** chooser followed to 6.
   Close both and open a sibling from File Manager. It used 3. On 5, close
   the owner while the viewer remains open. The viewer retained its file,
   window ID and workspace.
3. Put a missing desktop ID before a temporary handler in the PNG default
   list. Record a quoted two-word argument and `%f` for a name containing
   spaces, CJK, parentheses, a dollar sign, # and %. Five launches each
   delivered the two arguments once with File Manager as parent. All five
   processes were reaped. The source and association files were unchanged.
4. With `DBusActivatable=true`, a private `org.freedesktop.Application`
   received one Open with the correct URI. The Exec fallback did not run.
   With `GIO_USE_PORTALS=1` the ordinary GIO path retained its detached
   activation. Testing a real document portal remains open.
5. With 700 files, drag the scrollbar near 70% and check the visible name
   by copying its path. The first visible index was 500. Test Home, End,
   Details, Icons and independent F3 panes with F6. At 424 × 620, check both
   themes, split the folder, switch views and use the wheel. The first and
   last names were 00000 and 00179. The scroll thumb and selection were
   visible in both Cinder and Paper.
6. Repeat the [target change, cancellation and annotated PNG checks](#folder-changes-and-drag-cancellation).
   The cue and copied file agreed on target B. Escape and cancelling a name
   conflict left the folders unchanged. Saving from Pic preserved the source,
   selection and File Manager viewport. The private process set returned to
   its baseline after closing the apps.

See the [paired launch and scrolling measurements](performance.md#file-manager-launches-and-scrollbars-in-010-29).
The change preserves desktop entry expansion through GIO. Only local files
launched via ordinary Exec entries in PickleDE use direct parentage. A
service reusing an existing window may have no new child to place. No live
installation, remote mount or physical desktop was used.

## Local amd64 package 0.1.0-28 on 2026-12-30

Revision `6c229ca` includes the Pickle Pic correction in `1aff923`.
The 11,801,064-byte archive has SHA-256
`bbeaf750d3e8353702309e90a1a443cfb84c8688ac1ac7cbd363f6d147dd7020`.
Only `opt/PickleDE/bin/picklede-pic` changed across 32 files compared with
-27. Modes, dependencies, MIME cache, session entry and portal configuration
matched. All 14 executables resolved their libraries.

```bash
bash scripts/low-priority cargo test --offline --locked --manifest-path rust/pic/Cargo.toml -- --test-threads=1
archive=dist/picklede_0.1.0-28_amd64.deb
bash scripts/headless package "$archive"
root=$(mktemp -d)
dpkg-deb -x "$archive" "$root"
PICKLEDE_RELEASE_DIR="$root/opt/PickleDE/bin" bash scripts/headless applications pic 1
```

All ten Pic unit tests, the Pic editor workload, 17 packaged session tests
and nine interactive cases passed. The editor workload measured 39,166 KiB
before editing, 540 KiB more after opening the tools and another 334 KiB
after 100 edits. Keep the temporary extraction for the following checks and remove it afterwards.

The compositor and session binaries are identical in -27 and -28. The source
at this revision passed `bash scripts/headless standalone` with 181 unit tests,
one smoke test and 43 Wayland tests. `bash scripts/headless default` passed
165 unit, nine interactive, one session harness, one smoke and 43 Wayland
tests. The private seat driver and X11 helper are run by their parent cases.
Run `bash scripts/headless gpu "$root/opt/PickleDE/bin/picklede"` on the
extraction. GLES on llvmpipe, automatic and explicit Pixman and missing
driver fallback all passed full, cropped and host colour checks.

For [direct input in a virtual seat](guide.md#virtual-native-seat-acceptance),
use the Ubuntu guest image `linux-image-6.8.0-155-generic` version
`6.8.0-155.155`, SHA-256
`eab1d540837a2c00ef51d32292eeaebff4513356c8de77de90889c989b1723fd`
and matching VKMS module. Export `PICKLEDE_KERNEL` and `PICKLEDE_VKMS`
for that guest. Set `PICKLEDE_LOGIN_BIN` and `PICKLEDE_BIN` to the
extracted `picklede-session` and `picklede`. The single-vCPU offline
`scripts/headless-vkms --direct` run passed login, confirmed logout,
page flips, retained updates, four-corner colours and clicks, pointer
lock, relative motion, keyboard and cursor alignment. No host kernel
change, hardware passthrough or physical input was involved.

### Leaving Edit after a failed image

Use the same private software Wayland seat as the [folder change check](#folder-changes-and-drag-cancellation).
Create `A10.png` and `C12.png` with distinct colours. Put invalid bytes in
`B11.png`. Select A in File Manager, press Space, M and Right. In -27 the
viewer correctly cleared the previous image, but **Done**, M and even
repeated Escape could no longer hide the tools. The same click on a valid
image worked.

1. In -28 click **Done** on B. Repeat with M. Both returned to viewing the
   error. Pressing M again could not start a new edit on an empty canvas.
2. While editing, reach B, press **F11** and then **Esc**. The first Escape
   left fullscreen. The second hid the tools. Right opened C and copying its
   path returned the correct file. A final Escape from view returned to File Manager.
3. Clear the private clipboard before arriving at B. Try Copy, Copy Path,
   Save As, Delete and Set as Wallpaper while the tools are visible and
   again after hiding them. No dialog opened. The clipboard stayed empty
   and all three files remained byte-identical. Direct `--markup` launches
   with a corrupt PNG or no document also allowed Escape.
4. On a valid image choose **Text**, type `room 1 mark 0m-r`, select and
   copy text, then delete a character. Place the label, press Right, cancel
   discarding edits and copy the annotated image. The clipboard held a PNG
   and the source files were unchanged. Closing restored the original
   process set.

See [the paired viewer measurements](performance.md#pickle-pic-editing-after-an-unreadable-file-in-010-28).
A separate workspace test found that Enter could open the default handler
on its own workspace while Space followed File Manager. It was reproduced
on -28 with File Manager assigned to 3, moved to 5 and Pic assigned to 8.
No live settings, accounts or physical devices were used.

## Local amd64 package 0.1.0-27 on 2026-12-30

Revision `d9bf466` includes File Manager `685d4f6` and Wayland input
`37f4760`. The 11,800,934-byte archive has SHA-256
`786a9f125162a6165b55ec2a9d15dfa634f22f1dc296822e71020efdc2b507cf`.
Compare SHA-256 and modes in fresh extractions of -26 and -27. Only
`picklede-fm` and `picklede` changed among 32 files. Both match the
staged builds. The other 12 executables were reused. All 14 resolved
their libraries. Dependency fields, desktop entries, MIME cache,
portal configuration and session registration stayed the same.

```bash
bash scripts/low-priority cargo test --offline --locked --manifest-path rust/files/Cargo.toml -- --test-threads=1
bash scripts/low-priority dbus-run-session --config-file=tests/session-bus.conf -- cargo test --locked --offline --features standalone --bin picklede input_tests:: -- --test-threads=1
desktop-file-validate session/org.picklede.Files.desktop
bash scripts/headless package dist/picklede_0.1.0-27_amd64.deb
```

Eight File Manager and 25 compositor input tests passed. Desktop entry
validation passed. The extracted package passed 17 session and nine
interactive tests. The X11 popup helper runs inside its parent case.

### Folder changes and drag cancellation

Use the private software Wayland seat in [the dual-pane check](#file-manager-dual-pane).
Run these cases against an extracted package in a disposable home. Capture
only the test window and compare source bytes before and after each case.

1. Select the first of 1,200 files, scroll about 40 rows down and create a
   PNG sorted last from another process. Compare the visible names, selection
   and the next click. Repeat in Details with no selection and two selected
   files, then in Icons with one. In -26 a selection pulled the view back
   to the top. In -27 all four stayed put. Also insert three earlier names
   and check right-click, left-click and Shift + Down on the visible rows.
   Changing metadata under the selection kept the next Down on the adjacent
   row. Address editing, filtering and F2 still worked. Replacing a PNG
   updated its thumbnail and Space preview. Deleting it cleared the selection.
2. In a directory with 700 text files and `A99.png`, select the PNG and
   scroll it out of view. Press Space to preview it in floating Pickle Pic.
   Use **M** to draw a mark, **M** again to finish, then **Ctrl + Shift + S**
   and Enter to save. Close Pic. In -27 the same rows remained visible
   and the original was still selected and byte-identical. The new
   `A99-marked.png` had different pixels at the original 800 × 480 size.
3. Press **F3**, open a different directory in the right pane and create
   two subfolders `A photos` and `B other #20% 圖`. Drag a file from the left
   over A and then B. The outline and **Copy to** path followed B. Releasing
   there placed one byte-identical copy inside B and none inside A, even
   when the motion and release arrived together. Every original remained.
4. Repeat with another file. While still holding the button, press **Esc**,
   cross back to A and release. In -26 the destination could still receive a
   file. In -27 the cue cleared before release. A private Wayland trace showed
   the destination leave followed by source cancellation, with no drop.
   Sending Escape, pointer motion and release together also left all bytes
   unchanged. The next drag and click worked. Cancelling a duplicate-name
   conflict left both sides intact and cleared the cue. The first check
   expected just one window immediately after cancellation. The second
   window was the **Transfer cancelled** summary with zero completed and
   zero skipped. Confirm it, press Enter and check the original listing.

See [timing and PSS](performance.md#file-manager-folder-changes-in-010-27).
No live upgrade, physical pointer, touch drag, remote volume or cold disk was
tested. The plain Escape shortcut requires the updated PickleDE compositor.

## Local amd64 package 0.1.0-26 on 2026-12-29

Revision `d7fea00` packages the File Manager change in `75a57ac`.
The 11,800,890-byte archive has SHA-256
`6e65a58ac209b37815046f2014dbc5b0a2022721f6fc45209c2ebe0a8d8a4952`.
Compare a fresh `dpkg-deb -x` extraction with -25 using content hashes and
modes. Of 32 files, only `opt/PickleDE/bin/picklede-fm` and
`opt/PickleDE/share/picklede/applications/org.picklede.Files.desktop` changed.
The other 13 executables were reused from verified -25. All 14 resolved
their libraries. The dependency fields, session entry, portal routing and
MIME cache were unchanged.

```bash
bash scripts/low-priority cargo test --offline --locked --manifest-path rust/files/Cargo.toml -- --test-threads=1
desktop-file-validate session/org.picklede.Files.desktop
bash scripts/headless package dist/picklede_0.1.0-26_amd64.deb
```

All eight File Manager tests, desktop file validation, 17 session tests
and nine interactive tests passed. The X11 popup helper is ignored as an
independent test and invoked by the popup case.

### File Manager dual pane

Use a private software seat as in `scripts/test-apps`, one low-priority CPU,
a 1920 × 1080 output, disposable home, independent bus, no XWayland, host
devices or network. Use the extracted `opt/PickleDE/bin` as
`PICKLEDE_RELEASE_DIR` with the matching desktop file. Run these checks with
synthetic local files only.

1. Press Super + D and try `file manager`, `files`, `fm`, `pickle fm` and
   `pickle file manager`. Enter opened **Home — Pickle File Manager** each time.
   Name search still worked with description and keyword matches disabled.
2. Query GIO for `inode/directory` before adding a personal default on the
   seat with one folder handler. Repeat with the PickleDE list selecting
   `org.picklede.Files.desktop` and a generic list naming a different app.
   Both resolved to the original ID and new display name. Use GIO to open
   `Photos 02 #50% 相片` by URI. Ctrl + L, Ctrl + A and Ctrl + C returned its
   exact path. Compare MIME lists and preferences before and after launch.
3. Create two folders named `source` and `target`. Start the File Manager
   in source, press F3 and use Ctrl + L to navigate the right pane to
   target. Add an ordinary file and a subfolder there. Drag a source item
   across blank space, file and subfolder twice. The address, folder
   outline and **Copy to** footer followed the real destination. The -25
   file outline had implied a regular file was itself a drop destination.
   In an early build returning from a row to the blank list lost the hint.
   The six-position repeat passed after tracking the containing list.
4. Drop on the subfolder, then test a two-file selection, crossing the
   divider and dropping in empty space. Check names and bytes in both
   folders and that the original selection is intact. In Icons (Ctrl + 2),
   drag `beta #20% 二.txt` into the subfolder, then move a different item by
   Ctrl + X, F6 and Ctrl + V. Only the explicit cut removed a source.
5. Release a drag over the toolbar. The original footer returned with no
   copy. Repeat a drop on an occupied name with different contents. The
   progress and conflict windows appeared. Press Escape and acknowledge
   the cancellation message. Both existing payloads stayed unchanged.
6. Float `org.picklede.Files` at 500 × 650. Use the compact toolbar icon
   and **File actions → View and Navigation**. Dual Pane and Switch Panes
   matched F3 and F6. Check the full label in a wide window and the
   shortcut and copy/move tooltip in both sizes. Closing the last tab
   returned to the original four desktop processes.

See the [10,000-file measurements](performance.md#file-manager-dual-pane-in-010-26).
The private tests do not cover a live upgrade, physical drag feel, third-party
file managers, mounted remote shares or spoken screen-reader output.

## Local amd64 package 0.1.0-25 on 2026-12-29

Revision `7c31ea9` packages the viewer fix in `989e021`. The 11,797,182-byte
archive has SHA-256
`7f0fd4d4cf2a2e4216f5136e9a6e9751d17dea4271227b5ce3f02fefe131ff16`.
Of 32 files, only `opt/PickleDE/bin/picklede-pic` changed from -24. The
other 13 executables came from that verified archive. All 14 resolved
their libraries. Modes, dependency declarations, the login entry, portal
routing, desktop files and MIME cache matched -24.

### Pickle Pic edit controls

Use a disposable native Wayland seat as in `scripts/test-apps`, with a
1920 × 1080 software output, private home and session bus, no network,
host devices, system bus or XWayland. Use one idle-priority CPU. Point
`PICKLEDE_RELEASE_DIR` at the extracted `opt/PickleDE/bin`.

1. In the disposable profile float `org.picklede.Pic` at 320 × 560. Press
   Super + D, enter `pickle pic`, press Enter and open a PNG with Ctrl + O.
   Click the pencil. The checkmark and **Done** replaced **Edit**. F11 then
   Escape restored the editing toolbar. Escape again returned to **Edit**.
   Check M, Done, the Cinder and Paper palettes, and `picklede-pic --markup`.
2. Resize a 960-pixel window to 320 in one step. In -24 the wide header
   clipped the right buttons. Fullscreen exit also clipped the header at
   widths 320 and 440. With -25 the top 90 pixels in editing mode matched
   byte for byte before F11 and after Escape at 160, 320, 440 and 760 pixels.
   Dragging the title moved the window by (85, 60). At 220 pixels the menu
   included Copy. At 160 the pencil and checkmark remained clickable, Close
   stayed visible and Ctrl + C worked.
3. Put `image/png=org.picklede.Pic.desktop;` in the private PickleDE MIME
   list and a different handler in the account list. Open a solid 600 × 400
   PNG named `photo 01 #50% 開啟.png` from Pickle FM. Verify the GIO handler,
   title, Ctrl + Shift + C path and center pixels. In a 960 × 560 viewer,
   click the pencil, drag a circle from (380, 250) to (578, 368), undo, redo
   and choose Crop. Drag from (280, 175) to (680, 445), then click **Done**.
   Coordinates are relative to the window. Both tooltips showed M.
4. Click Copy, check that the directory still contains only the source and
   paste into a second GTK process. Use Ctrl + Shift + S to save the proposed
   `-marked.png`. Both decoded 400 × 270 images matched in every pixel with
   2,452 opaque orange pixels. The source SHA-256, both MIME lists and
   desktop preferences stayed unchanged. Closing the apps restored the
   initial four PickleDE processes.
5. Run a temporary `at-spi2-registryd` on the private bus. Point only the
   test viewer at it with `GTK_A11Y=atspi` and `AT_SPI_BUS_ADDRESS`. At 160
   pixels check the button role, names and descriptions through AT-SPI.
   Calling `DoAction(0)` twice produced Edit → Done → Edit. Stop the registry
   and check that no worker remains.

All ten tests in `cargo test --locked --offline --manifest-path rust/pic/Cargo.toml --lib --bins`
passed. `bash scripts/headless applications pic 1` passed the five MIME
registrations, 100 edits and undo, canceled export, clipboard comparison and
damaged-image case. In that run Pic used 44,752 KiB PSS at idle, 45,094 KiB
with markup open and 45,290 KiB after 100 edits. These are single samples.

The first `bash scripts/headless package "$archive"` run timed out in
`native_desktop` while checking the clipboard after a screenshot preview
click. The same archive, tests and deadlines passed on rerun with 17
session and nine interactive checks. The X11 popup helper ran through
its driver. Four extra `native_desktop` cases in -24, -25, -25, -24 order
passed in 5.177, 5.003, 5.398 and 7.177 seconds. The cause of the first
timeout remains unknown. This preview action runs in Notifications and
the compositor. Both executables matched -24.

With the packaged apps on the private seat, select a 350 × 220 region
using Shift + Print. Click **Markup** in the saved notification. Pic
opened on that exact file with **Done** and drawing tools visible. M
twice restored the same button. Then use Print and Enter for a full
capture. Click the preview and paste in a separate GTK app. The clipboard
entry matched the saved 27,921-byte size and all 1920 × 1080 pixels
matched after decoding. Both originals stayed unchanged. No live upgrade,
physical display, hardware input or spoken screen-reader check was performed.

## Local amd64 package 0.1.0-24 on 2026-12-29

Revision `2a42628` contains the Settings change in `437fc1f`. The archive
is 11,795,714 bytes with SHA-256
`2822deda48c169c6af483d0dd8bf50c146720775be29eff523342b29d32cfe50`.
The 13 other binaries came from the verified -23 archive. All 14 resolved
their libraries. A mode and digest comparison of all 32 files found only
`opt/PickleDE/bin/picklede-preferences` changed. Dependency declarations,
the desktop entry, portal routing and MIME cache matched -23.

### Default handler fallback

Use the isolated 1920 × 1080 software Wayland seat from `scripts/test-apps`,
a private session bus and a disposable account profile. Disable XWayland,
network access and the host system bus. Use one idle-priority CPU. Point
`PICKLEDE_RELEASE_DIR` at each archive's extracted `opt/PickleDE/bin`.

1. Register an inert PNG viewer that records its single local filename
   argument. Make it the account default. In `picklede-mimeapps.list` set
   `image/png=MissingViewer.desktop;org.picklede.Pic.desktop;` under
   `[Default Applications]`. Keep an unrelated JPEG entry. Set up a local
   600 × 400 solid PNG named `photo 01 #50% 開啟.png` under `測試 & 100%`.
2. In Pickle FM search for `photo`, press Enter to select and Enter to open.
   Check the title, center pixels and Ctrl + Shift + C path. In a fresh
   process read `Gio.AppInfo.get_default_for_type("image/png", False)`.
   Both indicated Pickle Pic. Open `picklede-tools settings defaults` and
   choose PNG images. Version -23 displayed the missing program as current.
   Version -24 showed Pickle Pic and listed the skipped choice separately.
3. Keep FM open. Select the inert viewer and press **Use for this format**.
   Enter handed it the exact path. Space still opened Pic. Reopen Settings
   and restore the original list. Enter again opened Pic. Both MIME lists,
   desktop preferences and source image matched their original bytes.
   Choosing Pic explicitly while it was the fallback also worked. In FM,
   Ctrl + O and the alternative viewer opened the file once. The next Enter
   still opened Pic. Neither MIME list changed during this one-time action.
4. Remove Pic from the saved list, leaving only the missing entry. The
   account viewer took over. Select Pic and restore. The same FM process
   followed both changes. A missing PDF viewer with no provider showed
   **No default**. A Wine association still required confirmation. An
   intervening edit to the MIME list blocked a stale write, and **Refresh**
   read the new choice.
5. Use a missing folder handler followed by Pickle FM. Click Files on the
   symbolic shortcut bar and check Home with Ctrl + L. Use Shift + Print
   to capture a 350 × 220 virtual region. Click **Folder**, select the
   screenshot and press Enter. For a second capture use **Open** directly.
   Pic received both exact paths. Both PNG hashes stayed unchanged. Each
   workflow returned to the original four desktop processes.

The existing Preferences `defaults::` test passed. Run
`bash scripts/headless package "$archive"` on the trusted build. On the
first run `window_borders` timed out waiting four seconds for its X11 test
window. No files or deadlines changed before rerunning the same archive.
All 17 session and nine interactive checks passed on that run. The private
popup helper ran through its X11 driver. Four additional isolated border
checks in -23, -24, -24, -23 order passed in 4.68, 3.64, 3.75 and 3.39 s
for each full case. The compositor binaries are identical and the cause
of the first timeout remains unknown. This targeted round did not retest
physical devices, live account associations, display manager, direct
graphics or a full cold compositor build.

## Local amd64 package 0.1.0-23 on 2026-12-29

The source at `b4b5f6b` includes the workspace changes in `3e29bc0`, the
background player and Settings in `fd502a8`, and the Pic fix in `0b5693d`.
The archive has 11,794,032 bytes. Its SHA-256 is
`bd7490a0eef3fe2aec23a5276bd1d5a32c3264a3b80d901672c3abd35b4c38e4`.

Run with a disposable home, private session bus, disconnected host system bus,
one CPU at nice 19, software rendering, and no live display or audio connection.
The compositor's standalone binary tests passed 181 checks. The private seat
ran separately. The panel's `radio::` and Preferences' `config::` filters
passed nine and three tests respectively.

```sh
bash scripts/build-session
PICKLEDE_RELEASE_DIR="$PWD/target/release" scripts/package-session "$TMPDIR/picklede_0.1.0-23_amd64.deb"
bash scripts/headless package "$TMPDIR/picklede_0.1.0-23_amd64.deb"
```

The package passed 17 session checks and nine interactive checks, including
the private X11 popup helper. Extract with `dpkg-deb -x` into a new directory.
Compare file modes, hashes and control metadata with -22. The same 32 files
are present. The compositor, Settings UI, panel and Pic changed. The other
files, dependencies and MIME mappings matched and all 14 amd64 executables
resolved their libraries. No package was installed on the host.

### App workspace checks

Use the extracted `opt/PickleDE/bin` as `PICKLEDE_RELEASE_DIR` on the
1920 × 1080 software seat from `scripts/test-apps`. With XWayland off,
compare the ID, workspace and group from `picklede --ctl query` at each step.

1. Choose the running Pickle FM in **Layout → App workspaces**. Set workspace
   3. Before Apply the file was unchanged. After Apply the existing window
   remained on 1. Reopening FM placed it on 3, together with its Space preview
   and the preview's Ctrl+O dialog. Super + Shift + 5 moved FM. The next
   preview and chooser appeared on 5. A separate Pic launched on 2 stayed
   there in another group.
2. Change 3 to 10 and apply. The live window stayed on 5. Relaunching
   used 10, explicit launch on 4 used 4, and removal restored the active
   workspace (6). An existing locked floating profile on 4 still rejected
   movement until unlocked. The next preview then followed FM to 5.
3. With FM set to 3 and Pic set to 8, move only a preview to 6. Its dialog
   appeared on 6. The next preview from FM originally appeared on 6 as
   well. After the fix it appeared on 3. Independent Pic still opened on 8.
4. Reload workspaces 0 and 11, a wildcard, an empty ID, a line break in
   an ID, a Boolean destination and 129 entries. Each reload failed while
   keeping the last good settings. No extra worker or modified picture
   remained after closing the applications.
5. Repeat the [large image check](#pickle-pic-navigation-while-loading)
   with Right, Page Down, Left and Page Up immediately after Pic maps.
   The first two selections for each key matched the expected title,
   displayed pixels and copied path. Closing Pic returned to the FM selection.

### Background radio checks

- On a private D-Bus service double for `org.freedesktop.login1`, open
  **Panel → Radio after logout**. Page load, Esc and the default Return
  sent no changes. Explicit Enable and Disable requested the current UID
  and read back the setting. A denied request and a response without a
  state change did not report success. A later confirmed retry succeeded.
- On the private seat, use a service double to capture the real panel's
  `systemd-run` arguments. Redirect direct stations to silent PCM with
  networking disabled. Use a null output and a real mpv IPC socket. No
  player appeared before selection. Change the first station to the second,
  set 90%, switch to workspace 3 and restart the panel. One PID kept playing
  with the selected station and volume. No display environment or graphics
  device descriptor was present. The reconnected panel changed volume to
  95%. Stop, right-click, selecting the same station and hiding the widget
  ended playback. Showing the widget again stayed silent. A refused or stalled
  launch left no player. Cancelling during startup and retrying also passed.
  A single three-second sample of mpv with silent PCM and null output gave
  0.33% of one CPU, 32,899 KiB PSS and 68,524 KiB RSS. This quick check
  excludes the network and does not estimate compressed-stream playback.
- For a real last logout, boot an isolated single-vCPU QEMU guest with no
  network, disks, host mounts or sound hardware. Use a disposable PAM account,
  systemd 255, logind with `UserStopDelaySec=1s` and `KillUserProcesses=yes`,
  and lingering enabled only inside the guest. Start PipeWire 1.0.5,
  WirePlumber and pipewire-pulse as user services. Set a virtual null sink
  as default. Replay the panel's service request with the guest runtime path
  and a 180-second silent WAV in place of the broadcast. Verify the private
  runtime directory mode 0700 and IPC peer UID, then set volume to 90%.
- End PAM session c1. Confirm zero sessions with `loginctl list-sessions`
  before and after five seconds. A second PAM login c2 could still read
  and stop the player. The same PID 137 reported native PipeWire, 港台第一台
  and 90% at 3.646, 10.153 and 13.679 seconds of playback. After Stop, the
  service was inactive, the runtime directory disappeared and the PipeWire
  output stream count was zero. An earlier PulseAudio-only guest also
  advanced through logout (0.478, 7.066 and 9.589 seconds).
- This separates real desktop UI checks from the guest service lifecycle.
  No live account, public broadcast, physical speaker or device permissions
  were tested. Physical devices may be withdrawn when seat ownership changes.

## Pickle Pic navigation while loading

The 2026-12-29 checks compared the extracted amd64 package `0.1.0-22` with a
second staging tree where only `picklede-pic` changed (commit `0b5693d`). The installed
package and archive remain unchanged. Use the private Wayland seat and
disposable home from `scripts/test-apps`, with XWayland disabled, software
rendering, one idle-priority CPU and a 1920 × 1080 output.

1. Give `photo1.png` (5600 × 4300) and `photo2.png`, `photo3.png`, `photo4.png`
   and `photo10.png` (400 × 275) distinct solid colors. In Pickle FM, select
   `photo1.png` and press Space. As soon as Pickle Pic maps, before its title
   shows the filename, press Right or Page Down. Repeat after the picture
   appears. The package stayed on 1 and jumped to 3. The fix showed 2 then 3.
   Left and Page Up now wrap to 10 then 4. Both toolbar buttons passed too.
2. From 2, use Ctrl+O to open a large `new1.png` in a different folder.
   Press Page Down when the chooser closes. The package selected the old
   folder's `photo3.png`. The fix selected `new2.png` both immediately and
   after waiting. Check the title, center pixels and Ctrl+Shift+C path.
3. Nine early key sequences, including repeats and reversals, passed 18
   image and path checks. Navigation recovered from a corrupt first image
   and a corrupt sibling. On the failed sibling, Copy Path left the cleared
   clipboard empty and Delete opened no prompt.
   Closing Pic returned to the same FM selection. Source hashes matched
   and no test workers remained.

Run `cargo test --locked --offline --manifest-path rust/pic/Cargo.toml --lib --bins -- --test-threads=1`
in the isolated build environment. All 10 tests passed. With the updated
release staging directory in `PICKLEDE_RELEASE_DIR`, `bash scripts/headless applications pic 1`
passed the editor workflow including 100 edits, undo, copy and export.

For timings, use a 1920 × 1080 first image. Launch Pic three times per seat,
alternating package A and update B in ABBA then BAAB order. Measure to the
first matching 8 × 8 center pixels. Sample Pic PSS after 550 ms, press Right
and sample again 500 ms after the next picture appears.

| 12 launches per build | Space to picture, ms | Right to sibling, ms | Pic PSS, KiB | Sibling PSS, KiB |
| --- | ---: | ---: | ---: | ---: |
| A median / p95 | 256.72 / 388.14 | 85.85 / 116.79 | 31,896 / 31,975 | 24,241 / 24,339 |
| B median / p95 | 267.80 / 418.43 | 85.44 / 118.40 | 31,962.5 / 32,085 | 24,306 / 24,444 |

Nearest-rank p95 is the slowest sample here. Times include input and capture
polling. The small sample cannot establish a hardware startup regression or
predict physical display latency. The broader desktop launch checks remain open.

## Local amd64 package 0.1.0-22 on 2026-12-29

Source `443b89a` includes interactive floating controls in `cacdc2b` and
recorder startup recovery in `8c4fb46`. The archive
`picklede_0.1.0-22_amd64.deb` is 11,743,316 bytes.
SHA-256 `af1c53b337edf5adcd1d7ab3a286af7fa48a1c9f5c9493cf0fc326792b49720c`.
All 14 amd64 executables extracted. Only `picklede`, `picklede-tools`
and `picklede-preferences` changed from -21. Depends, Recommends and
Suggests were identical.

Build with `bash scripts/build-session`, set `PICKLEDE_RELEASE_DIR` to
the absolute release directory and run `scripts/package-session` with a fresh
temporary destination. Compare the control fields with `dpkg-deb -f`,
extract with `dpkg-deb -x` and run `bash scripts/headless package "$archive"`.
The existing suite passed 17 private session checks and nine interactive
tests. An isolated `cargo test --locked --offline --features standalone --bin picklede`
with the scripts/headless environment passed 181 tests. The private seat and
X11 popup helpers marked ignored ran separately under their harnesses.

### Floating controls

Use the same private PID, network, home, D-Bus, software display and virtual
seat setup as `scripts/test-apps`. Run both packages separately at 1920×1080.
The following measurements used one idle-priority CPU. Disposable clients,
debug logs and screenshots were removed after verification.

1. Launch MATE Calculator 1.26 through `picklede-tools calculator` or the
   Calculator key (140). Check `picklede --ctl query` for a floating
   `mate-calc` without X11. Press button 272 at (745,327), move in steps
   by (+151,+85), inspect the rectangle while held, release and move away.
   On -21, GTK sent matching press and xdg move serials (43 and 51 on two
   drags) without movement. On -22 the origin moved from (540,310) to
   (691,395) before release and stayed there afterward. Dragging by
   (−141,+83) reached (550,478).
2. Drag to the lower right and upper left. Basic mode reached (1476,785)
   and (0,30) at 444×295, respecting the panel. Open Mode → Advanced.
   The first implementation clipped this switch after an edge move.
   With the fix, GTK's new 804×370 minimum and maximum matched the displayed
   rectangle. The lower right buttons were visible and `sin(30)` returned
   `0.5`. Super + Alt + Right moved by 20 pixels. Super + Shift + Space
   toggled tiling, where the same drag left geometry unchanged. Floating
   again restored movement. Close removed the application. Also passed
   `bash scripts/headless applications mate-calc 1` using the extracted
   binary directory, including history, keypad, menu and theme checks.
3. Use an xdg-shell client with two toplevels and a minimum of 240×140.
   A stale serial, a request after release, a different window and a right
   click all failed to move a window. A duplicate resize following a valid
   move had no effect. Bottom-right and top-left resize kept the opposite
   corner anchored and cleared the resizing flag on release. Shrinking
   stopped at 240×140. A three-pixel border also accepted a corner and
   left-edge drag. Switching workspaces while held canceled movement.
4. Request a server-side decoration and drag the strip (+163,+87).
   The body moved from (480,290) to (643,377). Moving to virtual output 2
   produced (2563,377), preserving the local offset. Return to output 1,
   start another drag and lock the private seat mid-move. The lock held
   through further motion and release, with window details suppressed.
   Existing minimize, maximize, fullscreen, restore and close tests passed.
5. Start isolated XWayland with shared memory and GLX disabled. Send
   `_NET_WM_MOVERESIZE` from a normal X client on a real virtual-seat press.
   Direction 8 moved by (+127,+64). Direction 4 grew the window from
   960×540 to 1060×585. A wrong button and a tiled move were rejected.
   X11 has no Wayland press serial. This check covers the current XWM,
   owner, focus and button within the shared X server.
6. With recording off, open Calculator from key 140, compute `6*7`,
   move off the window and settle for a second. Sample the compositor's
   own process ticks, PSS and RSS over three consecutive five-second windows
   per extracted package. Median CPU was 0.2% of one logical CPU for each.
   Median PSS was 24,652 KiB on -21 and 24,639 KiB on -22. RSS was 40,888
   and 40,960 KiB. The same four PickleDE processes were present. These
   short measurements cannot resolve tiny differences or predict DRM costs.

### Recorder startup

In a private login with the saved switch enabled, replace journalctl only in
the test namespace. Return an empty first response and a valid kernel
transport JSON object on the next request. On -21 one empty response stopped
the recorder. On -22 two probes and one follower reached `tracing`. Repeating
Start kept one recorder. Feed an AMDGPU detail 59 seconds before a synthetic
reset, then a later detail. The 12,052-byte report included both details,
the reset and compositor operation counts. Its post-trigger window was ten
seconds and a private sentinel in the input was absent from the report.

Check `picklede --ctl gpu-capture status` after Stop and each new Start.
A persistent empty result gave `kernel-empty` after two attempts. A nonzero
exit gave `kernel-unavailable` after one attempt. Two hangs gave
`kernel-timeout` in 5.24 seconds. Recovery reached `tracing` again.
Stop and logout removed the worker. Closing its control pipe during a hung
probe or retry delay returned in 3.6 or 1.3 ms in separate package tests.

A read-only host check requested just the kernel transport field. The packaged
managed probe passed in 15.2 ms with storage deliberately disabled before any
journal follow or trace attachment. The installed -21 recorder remained
`tracing`. This does not establish the cause of the earlier startup failure.
Physical input, hardware scanout, actual GPU resets and a live -22 installation
remain unverified. No live settings, permissions or services changed.

## Local amd64 package 0.1.0-21 on 2026-12-29

Source `1052bec`, with graphics metadata in `71f89f1` and login management
in `3028dd3`, produced `picklede_0.1.0-21_amd64.deb` (11,735,122 bytes).
SHA-256 `7ae290491d40f4415a1f804b58f65f07da25121c6540df1870c87f2cb7978fef`.
Only `picklede`, `picklede-tools` and `picklede-preferences` changed among
the 14 executables relative to -20. Use the [activation guide](gpu-capture.md)
and [paired timings](performance.md).

1. Run `bash scripts/build-session`, stage with `scripts/package-session`
   in a new temporary directory, verify control fields and extract with
   `dpkg-deb -x`. Run `bash scripts/headless package "$archive"` with a
   separate temporary home. The package passed all 17 session checks and nine
   interactive tests. The private X11 popup helper is invoked by its parent
   test and skipped as a standalone case.
2. On the package seat in `scripts/test-apps`, use private PID, mount, bus
   and network namespaces. Supply a fresh machine ID, writable temporary
   runtime and home, no host journal, and software rendering. Feed synthetic
   journal export data to the Ubuntu 24.04 journal importer via stdin only
   with `--split-mode=none` and a private output file under the seat's
   `/run/log/journal/$machine_id`. Use the current boot's monotonic timestamps,
   a synthetic kernel transport and a harmless initial event. Verify the
   normal `journalctl` probe and follow stream in that namespace.
3. Launch `picklede-tools settings system`, enable the switch and Apply.
   A page fault, timeout and reset emitted into the synthetic journal produced
   a complete report automatically. The test filename was absent. Open folder
   reached Pickle FM. Stop for now, Resume, reload and a duplicate manual
   start left at most one managed collector and one reader. The saved option
   survived a confirmed logout. A new compositor with the same temporary
   profile started recording automatically and preserved a partial report
   on logout during a fault. Hiding the synthetic journal on a third login
   gave an unavailable status and no running recorder. Restoring it and choosing
   Retry worked. Switching off and applying left no recorder on a fourth login.
   All four logouts cleared both processes within 165 ms in this test.
4. Repeat the journal fixtures described for -20 below with the -21 tools
   binary. Missing access, historical reset suppression, eight-file rotation,
   an unrelated file and a 384/128 event flood passed. The timed report used
   1,137 bytes. The flooded partial report used 36,995 bytes, with 876 post
   events discarded. Feed a fragmented `PGT1` stream from a private socket
   using the little-endian layout in `rust/display_trace.rs`. A stream of
   72,000 records retained 65,536, counted three intentionally missing sequence
   numbers across a wrap and stored 223 samples. Unsupported handshakes failed.
5. In private Pixman and software GLES sessions with FM and Pic, capture via
   `picklede-tools gpu-capture --compositor`. Both timelines spanned a synthetic
   trigger with no gaps (443/266 and 176/152 events). A second observer was
   rejected. Stop released the reader and lock disconnected the observer.
   The matching trace implementation was also exercised on disposable
   `scripts/headless-vkms` guests with one software CPU, no network and a
   temporary socket observer. Direct VKMS paired all 19 flip submissions,
   completions and reusable slots. Software virgl paired all 37, with five
   successful DMA-BUF imports. The observer attached after initial modesetting.
   No physical reset, fault injection, ftrace, device dump read, host kernel
   change, hardware installation, PAM unlock or hardware frame timing was tested.

## Local amd64 package 0.1.0-20 on 2026-12-29

Source `33c8c7d` produced `picklede_0.1.0-20_amd64.deb`, 11,688,136 bytes.
SHA-256 `db5a195cf13bdbafdc5dc462a6aa8a395feaaf4e3c99d79f93e38f20354d6ad8`.
Build with `scripts/package-session` on Ubuntu 24.04 amd64. This run reused the
one-CPU release cache and checked the source paths in the FM, Pic and tools
dependency files. Compare the files extracted by `dpkg-deb -x` with 0.1.0-19.
Only those three executables changed. Dependencies, recommendations and
suggestions matched. No session, system configuration or installed package changed.

Run `bash scripts/headless package "$archive"` on the exact file. All 17 session and
nine interactive cases passed. The separately driven X11 popup client ran within
the popup test. Library resolution, 14 ELF executables, six MIME entries, the login
entry and the portal drop-in passed. Point `PICKLEDE_RELEASE_DIR` at the extracted
`opt/PickleDE/bin` for `bash scripts/headless applications pic 1`. Verify live themes,
100 edits, 100 undos, clipboard, saved pixels, cancellation and preservation of the
original. In a second disposable 1920 × 1080 session with `PICKLEDE_TEST_PACKAGE`,
open FM from the picker, change views, refresh, create a folder, filter for a PNG,
press Space for Pic, close it, split, copy, rename and cancel Delete. Both 50 and
10,000 entries passed, with the original and copy byte-identical. The full compositor
suites and virtual direct boots below belong to -19. This round used the unchanged
compositor and targeted the changed programs.

### AMDGPU capture checks

For `a890090` and the packaged `picklede-tools gpu-capture`, use a private mount,
PID and network namespace. Provide a temporary XDG state directory, a fake
`/usr/bin/journalctl` and a mock `/sys/class/devcoredump/devcd2` with a driver
link ending in `amdgpu`. Return one kernel entry for the probe and stream journal
JSON with `__MONOTONIC_TIMESTAMP`, `_TRANSPORT`, `_COMM`, `_PID` and `MESSAGE`.
Send an expired reset, old context, a page fault, process and permission records,
TCP, a page flip timeout, a thread trap, a gfx ring timeout, reset, recovery and a
busy scanout. Add a fault status one second later, then leave the pipe open.

- An unreadable or empty kernel probe exited with no state. A historical reset did
  not trigger a report. A second instance was rejected. The systemd 255 reader also
  accepted the follow arguments against an empty private journal.
- The timed report preserved eight context and five trigger or recovery records.
  The last reset set the deadline exactly 10,000,000 µs later. Expired context,
  unselected fields, raw messages and the dummy dump payload were absent.
  The packaged recorder sampled 1,450 and 1,466 KiB PSS with zero extra CPU ticks
  across the observation interval. These samples exclude the fake journal reader.
- Inject 1,000 process events on either side. The recorder kept 384 prior and 128
  subsequent records, reported 876 dropped later records and saved 36,995 bytes.
  SIGINT, SIGTERM and SIGHUP reaped the reader. Early stop and EOF identified partial
  reports. Ten reports rotated to eight, each below 128 KiB. The unrelated file
  survived. Directory and report modes were 0700 and 0600.
- This checks [incident recording](gpu-capture.md) with synthetic events only.
  A physical AMD reset, the original fault's cause and driver recovery remain
  unverified. No real journal, device dump or renderer trace was collected.

## Local amd64 package 0.1.0-19 on 2026-12-29

The archive is 11,648,502 bytes. Its SHA-256 is
`9bd0a26f180544a5db2206e6b394e56146d49ebd140ab541d9248ff21f001433`.
The package includes the large-folder recovery in `6e90c96` and personal wired
profiles in `f3d338e`. See the [installation guide](guide.md) for the newest version.

Run `bash scripts/headless default`, `standalone`, `gpu "$binary"` and
`package "$archive"` through `scripts/low-priority`. The default and standalone
suites passed 219 and 225 checks. The package passed 17 session and nine interactive
checks, including the X11 popup driver. GLES used llvmpipe. Automatic, Pixman and
missing-driver trials matched the expected display and crop colours. Known XKB
symbol warnings and the X11 shutdown diagnostic did not affect the results.
Every executable resolved its libraries on the test host. The only files outside
`/opt/PickleDE` were the session entry and portal selection file.

Run `scripts/headless applications` for Pic, fan fixtures, Task Manager and MATE
Calculator. Use `PICKLEDE_TEST_PACKAGE` in the private application seat and repeat
the [file handoff](#pickle-fm-and-pickle-pic-package-on-2026-12-29), large-folder
and wired controls below. Saved and restored both folder and PNG associations.
The panel and screenshot folder action opened FM. Enter on the image opened Pic.
The picker, search, preview, split copy, rename and default-cancel Delete worked in
50 and 10,000 entries. Both originals and copies matched. The wired mock passed
all seven request cases and Cancel using the archive's Settings.

For the login smoke test, extract the package in the application seat, keep the
packaged service commands and replace only the direct output with the private
nested 1920 × 1080 display. Provide a private `/tmp/.X11-unix`, Fcitx5, PipeWire,
the GTK and wlr portals and a second empty bus in place of the system bus.
Without the X11 socket directory the server correctly reported unavailable.
With it, `xdpyinfo` saw the expected mode, the public portal replied, Settings
opened and closed and logout stopped the desktop. The empty system bus cannot
provide authentication. These tests left the installed session untouched.

The [guest-only direct seat](guide.md#virtual-native-seat-acceptance) passed with the
archive's `picklede-session` and `picklede` binaries in three one-CPU QEMU
boots. Use the Ubuntu linux-image-6.8.0-155-generic 6.8.0-155.155 package
(SHA-256 `eab1d540837a2c00ef51d32292eeaebff4513356c8de77de90889c989b1723fd`)
and matching modules. Run `scripts/headless-vkms --direct` for 1024 × 768 VKMS
with Pixman, then `--virgl` at 1280 × 800 and with `PICKLEDE_VIRGL_1080P=1`.
All three passed login and confirmed logout, KMS page flips, four corner colours,
four individual and two paired updates across both buffers, pointer lock, relative
motion, four-corner clicks, cursor alignment and keyboard input. Both Virgl guests
also passed XWayland DRI3 and GLX swaps and a Vulkan XCB composited pixel check.
Virgl used host llvmpipe and Vulkan used guest software rendering. The minimal
guest contains no host disks, network or hardware passthrough. This verifies the
direct path in a VM, separate from the nested full-service run and physical use.

## Pickle FM and Pickle Pic package on 2026-12-29

The local amd64 0.1.0-18 archive contains 14 executable programs. Its SHA-256 is
`d3d94f5682794b980950988e20335d56485d60f0c1863ca482ada808bf440cab`.
Only the session entry and portal selection file are outside `/opt/PickleDE`.
Use `bash scripts/headless package "$archive"` with the trusted local archive. The package harness
ran 17 session checks and nine interactive cases. The ignored `popup_client` is the private client
run by the passing X11 popup driver. The inventory checked executable dependencies, both desktop
commands and all six advertised MIME cache entries. No package was installed.

Use the [private application seat](../scripts/test-apps) with XWayland off. For the following
integration checks the seat extracted this archive via `PICKLEDE_TEST_PACKAGE` and used
a 1920 × 1080 virtual output. No personal files, live display, host clipboard or physical devices were exposed.

1. Register two inert handlers in the disposable home and choose them for directories and PNG
   in the account MIME list. Confirm both with `gio mime`. In **Default Apps**, select
   **Folders → Pickle FM** and **PNG images → Pickle Pic** and use each choice. Close and
   reopen Settings between changes. The new handlers resolved only in this desktop's list.
2. With symbolic desktop shortcuts enabled, click Files. Home appeared. Use **Shift + Print**
   to save a 350 × 220 region, wait for the notification to finish drawing and choose **Folder**.
   Select its only file in FM and press Enter. Pic received that exact PNG. Both exited after
   **Ctrl + W**. The file bytes matched the original.
3. Use `tests/paste.py source` and leave fullscreen to allow the paste target to receive focus.
   Capture a 550 × 400 region from (680, 320). Use a fresh capture for the preview, Copy, Open,
   Markup and **Ctrl + Shift + Print**. Dismiss an earlier copy confirmation before the next
   action. The preview and Copy pasted identical pixels. A drag in Open kept the picture intact.
   In both markup paths the same drag followed by **Ctrl + C** added over 650 solid orange pixels.
   **Ctrl + V** into the GTK target kept the exact dimensions. All five original PNGs were unchanged.
4. Restore both previous choices from Settings, reopening before each. Both initial handlers
   resolved again and the account list stayed byte-identical. Every app close returned to
   the original process set. This check excludes pasting into a hidden window behind fullscreen.
5. Against the extracted programs run `bash scripts/headless applications` with `pic 1`,
   `tasks 1`, `fans 1` and `mate-calc 1` in separate runs. All passed. Fan data here came
   from the synthetic hwmon tree. The calculator used the separate MATE package.
   See the [daily workload results](performance.md#packaged-daily-apps-on-2026-12-29)
   for five launches per size, memory and remaining performance limits.

With those extracted programs, run `bash scripts/headless default` and
`bash scripts/headless standalone`. The harness passed 219 and 225 Rust test cases respectively.
It runs private client and seat fixtures through their drivers. The X11 fixtures emitted
nonfatal XKB symbol warnings and shutdown messages. `bash scripts/headless gpu "$PICKLEDE_RELEASE_DIR/picklede"`
confirmed full, cropped and host-side colors with Mesa llvmpipe, automatic selection, Pixman
and missing-driver recovery. No direct seat, display-manager boot, physical GPU or hardware
operation was tested. Keep those release requirements open.

## Independent desktop checks on 2026-12-29

These observations use one CPU, nice 19, disposable homes and private buses. See the
[desktop measurements](performance.md#independent-desktop-baseline-2026-12-29) for the original
0.1.0-17 package and input snapshot. The [panel inventory](panels.md) distinguishes working
native controls from hardware requirements, optional providers and unsupported operations.

| Local revision | Reproduction and observed result | Limit |
| --- | --- | --- |
| `61e8edc`–`90c6ba3` | Run the preferences harness with `--only persistence`. Apply natural scrolling, read the compositor request, reopen, start another private compositor and bus with the keyfile, revert and reopen. Keyboard layout and repeat also round-tripped. | Keyfiles establish persistence. Actual device response still needs a physical seat. |
| `bf0025e`–`87e44be` | Run the documented preferences suites and `bash scripts/headless interactive native_desktop`. Virtual display rollback, native navigation, optional providers, missing services and denial paths passed. | Virtual outputs, private services and local fixtures cannot qualify real radios, panels, printers or accounts. |
| `80a3ba2`, `a11a02f` | Run the companion checks below. Calculator launch, provider choice and Task Manager reuse, pause, refresh and exit passed. | The [calculator trials](performance.md#calculator-comparison) use software rendering. |
| `676ee66`, `88bf405` | Compare the [image and file workloads](performance.md#file-and-image-application-comparison). Satty and the Pic prototype delivered annotated 1080p and 4K PNGs. | Caja and GIMP failed to open on this X11-free seat. |
| `43d3219`, `5662fa7` | Run `bash scripts/headless applications pic 1` and the Pic crate tests. The picker, five MIME registrations, palette, fullscreen, 100 edits and undo, discard and save cancellation, opaque redactions and pixel-identical saved and pasted copies passed. | GTK chat receiver only. No message left the isolated seat. |
| `9e92d27` | Run `bash scripts/headless applications fans 1` and `bash scripts/headless applications tasks 1`. Read the actual System and Performance labels and hover the Temperature monitor. Pause retained 745 RPM for 6.5 s, F5 showed 911, Resume showed 1002, and disconnection removed the readings. | Private hwmon files include a zero, an invalid channel and a suspended GPU. Permission denial is an injected I/O error. |
| `4cf82de` | Repeat the [full viewer checks](performance.md#pickle-pic-editor-checks) and `bash scripts/headless applications pic 1`. The 20-image navigation burst, wallpaper redraw, Trash, Copy Path and four full-resolution pastes passed. | Only a private GSettings keyfile and a disposable Trash. The editor still exceeds the estimated idle memory targets. |
| `5fcd846` | Run `bash scripts/headless interactive native_desktop`. On the 1920×1080 private applications seat, cancel **Ctrl + Shift + Print**, then drag (180, 130) to (780, 490). Repeat with **Shift + Print** and the **Markup** button. Both opened the correct 600×360 document with drawing enabled. Circle, copy, undo and close preserved its bytes. | Preview and Copy preserved PNG size. Open used the selected handler. Markup rejected a replaced symlink. With Pic absent the CLI returned failure and preserved a full-screen PNG. A pre-existing shortcut and an unrelated remap survived reload. |
| `2075172` | Run the [file workloads](performance.md#file-and-image-application-comparison) with 50 and 10,000 files. On the 1920×1080 private seat, launch Pickle FM from the picker, type a path, use Ctrl + F and Enter, F3, F6, Back/Forward, Ctrl + wheel and Space on a PNG. Restore the changed view after reopening. All passed. | Quick Access, Trash, the local filesystem, the Files dock shortcut and the screenshot Folder button were checked with real GTK windows. Wait for the Folder button to paint before clicking. No real removable media or network share was used. |
| `4ac81ff` | Run the five file manager unit tests. On a private seat, cancel then accept Ctrl + Shift + N, use F2 on a text file, collide with a second name, then rename successfully. Enter cancelled both deletion prompts. Confirming Delete preserved the exact bytes in the temporary Trash. | Shift + Delete removed a disposable tree containing a link back to its parent without following the link. Refresh with F5 after changing the tree. Replacing a selected file during confirmation stopped the operation. Obstructing the private Trash with a regular file also preserved the original. |
| `e138338` | Run the eight Pickle FM unit tests. On an isolated GTK seat, copy and cut between F3 panes, drag a file between panes, try Cancel, Skip and Keep Both, then paste three names including spaces and CJK between two processes. All payload checks passed. | Start a folder copy with 12,000 small synthetic files, wait for the progress window and press Esc. The destination including staging was empty and all 12,000 sources remained. Mount traversal, ACL retention and cross-filesystem moves were outside this test. |
| `f86d31a` | Run `bash scripts/headless unit input_tests` (25 passed). On the private seat, press and release Shift + F10 in one batch in Files. The GTK menu stayed open after the last key-up. | The release shares the press's focus checks, one-second expiry and single use. No hardware input. |
| `781b3c6` | In an isolated native Files window, select a PNG and copy its path, right-click Properties, measure a folder with four files, then use Ctrl + O to open the PNG in Pic. The center matched `#135987` and both MIME lists were unchanged. Shift + F10 then arrows and Enter opened Properties. Ctrl + Shift + T and `pwd` matched a folder with spaces in Alacritty 0.13.2. | Missing handler and missing terminal both displayed guidance. The private session returned to its four desktop processes. Eight Files unit tests passed. |
| `545d654` | Watch 620 generated square PNGs with inotify in the private 1080p seat. Details opened 25 distinct names, F5 reopened none and kept the pixels, Icons opened 78. Six Ctrl + End / Home changes reached 50,693 KiB sample PSS, then 50,041. Replacing a blue image with red updated the tile. | On switching away during a 3072 × 3072 preview only one name opened, with no late opens or stale paint. Links and invalid data retained icons. The cache limit excludes live views and transient decoder memory. |
| `88dbc93` | In Files, select two documents with a space and CJK names. Use Compress, type a ZIP then a TAR.GZ name in File Roller 44.3. Read the members with Python zipfile and tarfile, then use Extract to New Folder. Both round trips matched each name and byte. Reusing a folder preserved its sentinel. All helpers exited. | Without File Roller both actions left the input unchanged. Without GVfs both network addresses reported the missing service. A private GVfs 1.54.4 advertised SMB and SFTP. No network connection or credentials were used. |
| `c5b4689` | In both the home Trash and a private GVfs 1.54.4 Trash, delete a file with CJK, space and percent in its name. Open Trash, press Ctrl + Shift + R, cancel, then confirm. Original bytes and name returned, metadata retired. Directories and links restored without touching link targets. | An existing destination, a name created while the confirmation was open and malformed home metadata all stopped restoration. No real account data or mounts used. |
| `25f5427` | Repeat the [gedit test](applications.md#text-editing-and-input) with Cangjie 3 and a synthetic Python document. Two successful saves, correct search selection and syntax pixels. | Fcitx5 is an optional session service. No real input configuration changed. |
| `4ff9b98` | Use File actions → Open With on PDF and text files with and without the isolated gedit service entry. Both handlers opened documents when present. Missing activation displayed the D-Bus error. Eight Files unit tests passed. | See [Evince and CUPS](applications.md#documents-and-printing) for the two-page spool check and outstanding Preview button. |
| `e7271ae` | Repeat the [office, portal and media checks](applications.md#office-documents). Four Office saves, native GTK text paste, two image handoffs, two WebKit page visits, two fullscreen videos, a virtual scan and blank Remmina profiles passed. | Firefox reached first-run terms. No consent, physical scanner, remote connection, audio device or real user profile was used. Remmina required Quit with the tray enabled. |
| `904c405` | Run preferences groups `unit` and `settings` (42 unit tests and one private GTK test), the three tools tests and `bash scripts/headless interactive native_desktop`. On the virtual seat send all 40 section flags three times to one editor. All 40 distinct heading images repeated and 12 tools aliases matched. Weak references to old contents expired. | End-of-pass PSS was 43,974 / 45,664 / 45,938 KiB in the development build. The process kept 11 descriptors and six threads. Private D-Bus match rules rose from five to six and returned to five on close. No preferences changed. |
| `225d293` | Run all ten preferences groups (61 checks including repeated persistence steps). On the private seat delay nmcli, pactl, lpstat and locale by eight seconds. Layout, Themes and Mouse launched none. Leave Network, Microphones, Printers, Audio Profiles, IP & DNS, VPN & Mobile and Region & Language in turn. Also close the editor with two Network reads pending. | Before the fix four delayed children survived closure. Afterward none remained at 400 ms after leaving or 500 ms after closing. Inert helpers and a private audio service were used. Confirmed actions run separately. |
| `8b732d7` | Repeat [ScreenCast activation and streaming](performance.md#screen-sharing-startup) on a private PipeWire graph. Five 1080p frames matched the synthetic source. Cancellation, a blocked Start, revocation, a second grant and final stream removal all passed. | Starting the managed wlr backend after the desktop portal left ScreenCast unavailable. Keep the registered child and existing permission checks. |
| `16eadcb` | Repeat the [XWayland comparison](performance.md#starting-xwayland-at-first-use) with 0.1.0-17. Twenty explicitly addressed trials painted, restored clipboard text and retained the tray item. Recheck the actual desktop command and wait past startup timeout. | A test delay alone hid DISPLAY from the launcher and lost its listening socket after 12 s. Only the unmodified launch policy is retained. No Steam, direct GPU or physical-display test. |
| `57f059c` | Run preferences groups `unit` and `devices`. On the private Wayland seat open `picklede-tools settings wireless` with a D-Bus double offering one managed adapter and no access points. Submit hidden WPA2, WPA3 and open networks. Pass each submitted settings dictionary to libnm 1.46.0 `NM.SimpleConnection.new_from_dbus`, `verify` and `verify_secrets` offline. | All three validated. The GTK fixture also preserved spaces in a Chinese SSID, rejected 33 bytes and a changed adapter, and cleared credentials. No physical scan, connection or system profile was used. |
| `2aae1b5` | Run the 42 Settings unit tests and the isolated device group. Open `picklede-preferences --network` on a private seat and select Wi-Fi. Verify that opening it sent no switch requests, then click off and on and repeat all three hidden network submissions with offline libnm. | The double received only `WirelessEnabled=false` followed by `true`. Simulated hardware and global blocks, denial, stale reads and an unchanged reply did not produce success. No real network state changed. |
| `a77133d` | Run `bash scripts/headless applications pic 1` after both Pic test suites (8 checks). In an 800 × 600 virtual session filter for an EXIF 6 phone JPEG in FM, press Space, F11, Left to an incomplete PNG, Delete, Right, Delete and Esc. The error named the PNG, cleared the canvas and left no prompt. Right restored the portrait, the visible confirmation named the JPEG and Cancel preserved it. Opening the bad file first also allowed Right to recover. | Local synthetic images and private clipboard only. |
| `84f5188` | Run the 8 FM units and the optimized app on a private Wayland seat. Type `phone` in Ctrl+F, immediately press Enter then Space twice in separate trials. Both opened phone.jpg in Pic (neither worked before). Edit `..` in Ctrl+L and add a file, then Enter navigated to Pictures instead of activating a child. With 10,000 other files replace seven filtered entries at 119 ms intervals. Enter and Ctrl+Shift+C copied the final incoming6.txt path. | Virtual keyboard and local GIO file monitor, no network mounts. |
| `0ce1f3b` | Run the Pic (9) and FM (8) unit checks. In an isolated native seat use Details and Ctrl+Shift+C on six files, open ice.png with Space and advance through phone.jpg, Zebra.png and 風景 1, 2, 10.png. Verify wrap to the long bilingual filename, reverse with Left and click both toolbar arrows. All six names matched in order. | Default ascending Name, local files. Custom order, hidden entries and search results do not define the viewer’s siblings. |
| `7985660` | Run FM's 8 units. At virtual 480, 640, 800 and 1280 × 650, open a folder of mixed Chinese and Latin names, press F3, filter, press Enter and Space, close Pic, F6, edit the other path and collapse. Both panes showed names and extensions. At 480 px click File actions → View and Navigation, all four sorts, both views, hidden files, Up, Back, Forward, Refresh, Search and Close. Verify the saved sort and view, correct target image and return to the initial processes. | Software Wayland rendering, test pointer placed inside each virtual output. |
| `5afdffd` | Run the 9 Pic checks, the 100-shape private editor case and the [normal-view profiles](performance.md#viewing-and-then-opening-markup). The 4K Markup delta fell from 30,216 KiB to 400 KiB. In a separate 1080p run the next 100 shapes cost 162 KiB. | Software-rendered, one sample at each step. Actual Size and idle PSS remain above the initial goals. |
| `6354c7f` | Alternate the optimized viewer from `5afdffd` and current Pic in A, B, B, A order on 4K. See [first zoom](performance.md#first-zoom-on-a-4k-picture). First 1:1 dropped from about 114,100 KiB to 87,650 KiB. All nine unit checks and the private editor/clipboard regression passed. | No session allocator or account setting changed. No hardware acceleration or startup win inferred. |
| `c1bc4b3` | Run 10 Pic checks, 8 FM checks and the private editor workflow. Compare a 2048 × 1024 JPEG of alternating four-pixel dark/light stripes with EXIF 6 and 8 against a pre-rotated JPEG on a 480 × 950 virtual output. At (240, 200), sample 600 vertical red-channel values after Fit. Standard deviation rose from 33.73/33.77 to 88.92/88.90, reference 88.92. | Synthetic JPEG, first-block orientation. Truncated headers and invalid marker lengths covered by unit checks. |
| `d3bff66` | Use a 360 × 650 tile to close the app by pointer and 480 × 650 for all nine tools. Toggle M on a rotated 360 × 720 photo. Fit changed from 67% to 73% without pressing 0. On a 600 × 340 four-color PNG paste each result into the GTK fixture. Erasing cleared the pen. Highlight blended, text rendered and 10,170 black pixels survived erasing, 473 × 243 crop and rotation. Next showed 5/6. The source bytes matched. | Ten unit checks and `bash scripts/headless applications pic 1` passed. The 1080p run added 500 KiB for markup and 162 KiB for 100 edits. Synthetic pointer and keyboard only. |
| `64e7d95` | Run the [0.1.0-18 package checks](#pickle-fm-and-pickle-pic-package-on-2026-12-29) and compare [all four app workloads](performance.md#packaged-daily-apps-on-2026-12-29). All five screenshot paths and the file manager handoff passed. | Software Wayland only. A 10,000-entry split left extra memory after closing. Warm launch and PSS targets remain open. |
| `dd1f927` | Compare 20 alternating pairs of headless desktop starts at 1080p and open Settings twice per session. All 80 closes left the same four residents. See the [per-process results](performance.md#packaged-desktop-comparison-on-2026-12-29). | With 0.1.0-18 the desktop appeared in 115 ms at the median. Idle PSS was 36.4 MiB including wallpaper and 31.3 MiB with a solid color after three changes. No physical login or direct GPU timings. |
| `6e90c96` | Eight file tests passed. Run the [10,000-file trace](performance.md#reusing-large-pickle-fm-folders), then launch FM from the picker on 50 and 10,000 entries. Switch views, refresh, create a folder, search, Space to Pic, copy in a split, rename, press Enter at the Delete prompt and verify both files byte for byte. All windows exited. | Optimized glibc build in a private Wayland seat. Five refreshes settled at 48,102 vs 68,119 KiB. No physical disk or network benchmark. |
| `a4dc960` | On 0.1.0-18 run the [40 Settings deep links](performance.md#settings-page-startup-and-exit) forward and backward in the private application seat. Check focused native windows, 40 distinct heading crops, unchanged configuration, PSS, exact process and listener sets after each exit. All 80 passed, median per-close desktop change 0 KiB. | Software seat and private bus. Provider readiness and direct login are separate tests. |
| `f3d338e` | Run the full private Settings suite and open --network in the application seat. Simulate nmcli metadata and the NetworkManager device, AddConnection and GetSettings methods. Click Cancel, then exercise duplicate name, replaced address, unmanaged and Wi-Fi devices, denial and wrong autoconnect. No unexpected writes. libnm 1.46 accepted the actual request, confirmed one test user, IPv4 and IPv6 auto and autoconnect off. Saved connections showed the new wired entry without activation. | Synthetic service replies and offline validation only. No real network, user account, authentication dialog or link change. |
| `a175b7a` | Eight FM tests and ten Pic tests passed. In each open native window use private keyfile settings and an empty desktop.json. Change prefer-dark → prefer-light, atomically select Forest, change back to dark, switch to light and remove the override, then select dark. Sample 430 × 250 center pixels. Both showed Cinder → Paper → Forest → Forest → Paper → Cinder and exited cleanly. | Follow-up to 0.1.0-19, which retained the old scheme until a desktop file change or reopen. No installed settings changed. |
| `818e3db` | In the 0.1.0-19 [combined workload](performance.md#whole-packaged-session-at-1080p) run two and five cycles of Settings, FM, Pic, Task Manager, launcher and calculator. All 42 closes restored the same process identities. The five-pass run settled at 49 compositor descriptors, six threads and 27,708 KiB after idle. | Two separate private 1080p sessions, software output. Total PSS varied with XWayland. No hardware graph or actual account login. |
| `0784acb` | Run the [first canvas comparison](performance.md#fit-the-first-decode-to-the-allocated-canvas). Ten unit tests, 100 real edits and 16 alternating image pairs passed. On 480 × 650 and 3840 × 2160, open an unreadable PNG, EXIF portrait and CJK filename, verify clipboard paths, toggle fullscreen, Actual Size and Fit and advance by arrow. All six windows exited. | Private seats. The first coarse preview on 0.1.0-19 arrived earlier, but the new first paint reached final detail sooner and needed only one read. |
| `88277bc` | Compare [full-width image detail](performance.md#full-width-screenshots-at-fit-and-actual-size) in 12 pairs. Rebuild the final viewer from the project manifest and verify dependency paths. All four HD and 4K PNG and JPEG checks matched the improved samples with one open through Actual Size. Ten unit tests, 100 edits and three 480 × 650 recovery and navigation runs passed. | Private software rendering. A fitted 4K sample uses about 3.4 MiB more before zoom. This change follows package 0.1.0-19. |
| `d4ed5ef` | Eight FM tests and 42 selected-path checks passed. In 400 folders filter for 317, press Enter, Esc, Down and verify 318. Return from folder 400 and press Up for 399. Repeat with Icons, Shift, multi-match search, F3, F6, tabs and a refresh while typing. Among 10,000 files, Shift after clearing 9973 selected exactly 9973–9974 in both views. A monitor insertion preserved the next range. Open FM from the picker, preview in Pic, split, copy, rename and cancel deletion at 50 and 10,000 entries. Verified original and copy bytes. | Isolated Wayland seat. Wait for the clipboard to publish and F5 to finish enumeration. The first fixed-delay probes read two empty selections and attempted New Folder while still loading. |

The fan round passed seven Task Manager, 45 panel and 42 Settings unit tests. One separately
authorized, read-only host check ran `fans::tests::local_fan_readings` in the Task Manager
test binary with `--ignored --exact --nocapture`. The active amdgpu monitor reported 0 RPM and
nct6683 channels 1–3 reported 573, 703 and 676 RPM. These are momentary observations without
channel labels. No fan role, sleeping-GPU power measurement, PWM write or fan control is implied.
No host settings or driver changes were required.

### Login handoff and optional editor

At `e7271ae`, stage the installed files under `/tmp/seat` inside the application
sandbox. Resolve `PickleDE.desktop`'s Exec path against that root. Keep the shipped
profile apart from turning XWayland off. Use a private keyfile backend, the session
bus and a second empty D-Bus daemon standing in for the system bus. Launch
`picklede-session --login` with stale display, desktop and socket names. Only at the
last handoff, verify the requested `--serve --direct --config` arguments and replace
`--direct` with `--nested` in a disposable executable wrapper. Restore the staged
binary before exec. Give it the 1920 × 1080 virtual parent. This checks login
environment handling and the desktop lifecycle. It does not exercise a display
manager, DRM, libinput or a real login seat.

1. Confirm stale socket names are gone and the three desktop identity variables
   all say PickleDE. Check the private bin and data paths have priority. Do not
   expose GNOME Shell, Mutter, GNOME Session, GNOME Settings Daemon, XWayland or
   the operator's profiles. The first login showed Welcome. Closing it recorded
   completion. The second login did not reopen it.
2. Verify Panel, Notifications and Settings bridge are running. With no logind,
   polkit session or screencast executable, Session health reported unavailable
   authentication and screen sharing. No claim of successful authentication is
   implied. Super + comma opened PickleDE Settings, the picker opened Pickle FM
   and Ctrl + Shift + Escape opened Task Manager. Each closed with the same core
   processes still running.
3. Open `picklede-tools settings mouse`, toggle mouse natural scrolling and
   verify `picklede --ctl input-status` changes only after Ctrl + Enter. Reopen,
   compare the switch and query, log out through the private socket and repeat
   with the reverse value. Off → On → On after login → Off passed. The profile
   stayed byte-identical and desktop JSON retained its existing values. Logout
   returned 0 and released the bus name and all desktop workers both times.
4. Repeat with the distribution's GNOME Control Center 46.7 and its panel files.
   `picklede-tools system-panel mouse` opened the optional editor as
   `org.gnome.Settings` with GNOME identity only in that process. Without the
   editor this command fell back to native Settings. The same independent checks
   passed in both variants. With no system bus address available at all, the
   external editor aborted during initialization. Native Settings still worked.
5. On the shared Mouse & Touchpad page in GNOME Control Center, select Right for
   Primary Button and then restore Left. The compositor reported `left_handed`
   true and then false while `natural_scroll` stayed true. With no physical
   pointer, the external page exposed only general controls.

## Companion application checks

Use a staged release. The application harness requires Bubblewrap with unprivileged user namespaces,
Python GI, GdkPixbuf, dbus-run-session, the desktop build and the chosen application. It launches the
installed desktop entry through **Super + D** on a 1920 × 1080 virtual seat. XWayland, the host home,
physical devices, networking, host buses and desktop service activation are unavailable. Only the requested
program and selected runtime binaries are exposed. Each run uses a new temporary home and system identity.

```bash
export PICKLEDE_RELEASE_DIR="$PWD/target/release"
export CARGO_TARGET_DIR="$PWD/target"
bash scripts/headless applications mate-calc 2
bash scripts/headless applications gnome-calculator 2
bash scripts/headless applications galculator 2
bash scripts/headless applications tasks
```

The Task Manager check drives **Ctrl + Shift + Escape**, the picker and the panel's CPU widget.
It compares the foreground window and PID on reuse, watches the Performance sample count across
a full paused interval, checks **F5** advances it once and verifies automatic updates resume.
Each close must remove the monitor process. No process management actions are performed.

For calculators, the count is the number of launches per session. The harness also accepts a trusted, extracted application
package under `PICKLEDE_APP_ROOT` containing its `usr/bin` and `usr/share`. For MATE Calculator merge
`mate-calc-common` into that directory and run `glib-compile-schemas` on its private `usr/share/glib-2.0/schemas`.
Do not point `PICKLEDE_APP_ROOT` at an unrelated tree.

The test compares the clipboard to expected results. It records the two unsupported keyboard expressions
in Galculator's default mode without treating them as successful calculations. MATE checks include the
keypad, history, paste, error recovery, and a private **Settings → Themes** Apply. The test verifies Cinder
pixels on a newly opened window. A check after each close requires the same resident process identities
and start times. The per-launch JSON output includes mapped, visible and first copied result times, idle
CPU, PSS and a sampled peak. See [the comparison](performance.md#calculator-comparison).

## Isolated compositor checks

The [harness](../scripts/headless) clears inherited display connections and creates a temporary home, runtime and configuration.
It starts a private D-Bus session, blocks the system bus and requests software rendering.
The default temporary Cargo target disappears at exit. Choose a dedicated `CARGO_TARGET_DIR` for repeat runs.
Cargo runs offline. Prepare the dependencies and [build tools](guide.md#build-dependencies) first.
Run feature combinations sequentially when sharing a Cargo target directory.
Wayland tests launch the current `debug/picklede` executable. Another build can replace it before those tests finish.

```bash
bash scripts/headless default
bash scripts/headless standalone
bash scripts/headless x11
bash scripts/headless measure
```

| Command | Coverage |
| --- | --- |
| `default` | Compositor, IPC, Wayland clients and available integration tests with default features |
| `standalone` | Login backend build, compositor tests, smoke tests and Wayland clients with direct seat support |
| `x11` | Private XWayland tests with shared-memory rendering when XWayland is available |
| `measure` | Selected debug workloads with captured output, described in [Performance](performance.md) |
| `suite` | Default, inherited DRM, inherited input and combined feature builds |

Compiling the direct backend alone cannot exercise a display seat. Use the guest tests below.
The default run can skip full desktop tests when it has no staged helpers.
The nine helper crates under `rust/` have separate Cargo manifests and lock files.
Check their tests separately. Keep graphical tests inside a disposable session with private XDG directories.
Avoid running ignored tests indiscriminately. Some tests expect explicit isolation markers, services or fixture data.

## Release and package checks

Build using [the package procedure](guide.md#install-a-login-session) or select a trusted local archive.
The package test runs programs from the archive. Review the source and contents first.
It extracts the payload into a temporary tree and leaves the installed session untouched.

```bash
archive="dist/picklede_0.1.0-19_$(dpkg --print-architecture).deb"
dpkg-deb --info "$archive"
dpkg-deb --contents "$archive"
bash scripts/headless package "$archive"
```

The package should keep the runtime under `/opt/PickleDE`.
Only the display manager entry and portal selection file belong outside that tree.
The session tests use private IPC, service doubles and bounded waits.
The calendar test opens the panel clock with a private pointer and compares rendered day cells across month changes.
It checks keyboard focus, dismissal, workspace changes and right-click access to Panel settings.
It also loads two synthetic holidays, clicks a marked date and checks the caption before disabling the feature.
The test never needs access to the public calendar. A separate opt-in test reads the official English feed.
The screenshot check inspects both full and region preview boundaries and clicks the close button.
The login checks inject stale display hints and terminate a disposable compositor before reconnecting.
Test drivers use Python 3.11+, PyGObject, GTK 4, Cairo and GdkPixbuf. Additional cases need the relevant optional client or service.
These test dependencies do not form part of the installed desktop.

Run the optional network test only when you want to contact the [1823 calendar service](https://www.1823.gov.hk/en/hong-kong-public-holidays-ical).

```bash
PICKLEDE_TEST_1823=1 bash scripts/low-priority cargo test --locked --offline \
  --manifest-path rust/panel/Cargo.toml holidays::tests::official_calendar -- --ignored --exact --nocapture
```

The Cargo flag keeps dependency resolution offline. The test itself sends one HTTPS request.

For an interactive regression pass, use only test windows and disposable settings.

- Map Wayland and X11 windows. Change workspaces twice and verify clicks, typing, dragging and stacking on return.
- Open Settings and Task Manager in the current layout. Toggle Settings into floating mode and back.
- Apply each border style to a mixed Wayland and X11 split with a 2 px frame and 8 px gap.
- Check both 10 px outer edges. Switch focus without resizing clients. Click a floating frame and verify keyboard delivery.
- Check that fullscreen removes the frame and gaps. Exit fullscreen and verify the original layout.
- Exercise the first login guide, keyboard editor, panel rearrangement, tooltip timing and a notification's close target.
- Test audio changes with disposable sinks and sample streams. Check routing, independent volume levels and microphone isolation.
- Use test doubles for authentication. A passing `picklede-auth --check` confirms library access only.
- Check recovery from a failed panel, notifications or settings bridge. Confirm an XWayland restart preserves native clients.

### Private component tests

Use the extracted compositor with the helper tests from the matching source revision.
These harnesses use private displays and service doubles. The sound fixture needs PulseAudio with null devices.

```bash
stage=$(mktemp -d)
dpkg-deb --extract "$archive" "$stage"
compositor="$stage/opt/PickleDE/bin/picklede"
bash scripts/low-priority /usr/bin/python3 -I -B rust/preferences/tests/headless.py "$compositor"
bash scripts/low-priority /usr/bin/python3 -I -B rust/panel/tests/headless.py "$compositor" --measure
bash scripts/low-priority /usr/bin/python3 -I -B rust/launcher/tests/headless.py "$compositor" --release
PICKLEDE_TEST_COMPOSITOR="$compositor" bash scripts/low-priority cargo test --locked --offline \
  --manifest-path rust/lock/Cargo.toml --test headless -- --ignored --test-threads=1
rm -r -- "$stage"
```

The Settings persistence group needs the matching `picklede-settings` binary beside the compositor.
Run it separately with `--only persistence` after the compositor path. Two fresh private session buses,
homes and virtual Wayland seats run the settings bridge with XWayland off. Only the temporary GSettings
keyfile transfers between them. The test changes natural scrolling, keyboard layout, variant and repeat through
the GTK window. It reads accepted compositor values through `input-status`, reopens Settings and reverses
the changes on the second seat, retaining the input method entry.
This checks persistence and bridge delivery. Physical scrolling, hotplug and mixed-device support still need hardware.

The `--only displays` Settings group checks two virtual outputs on the private compositor. It exercises
Keep, Revert, page and window closure, conflicts with another writer and a real unconfirmed timeout.
A compositor unit test also forces expiry and covers session lock, screen sharing and a new output count.
Physical modes, scale, hotplug and driver behavior require separate verification.

The `--only defaults` group uses two fixture desktop files. It verifies the effective application through a
fresh `gio mime` process for each of eleven formats after changing and restoring it from the GTK controls.
The original simulated Wine list stays byte-identical. No account associations or installed applications are changed.

The locker test terminates its own test child twice and checks that the display stays locked.
It sends no credentials. The panel benchmark separates identical readings from changing readings.

### Browser menu and clipboard checks

Use temporary profiles, an offline network namespace, a local test page and synthetic clipboard contents.
Run a Wayland browser beside an X11 browser. Use a menu wider than the Wayland tile.
Activate a control above the neighboring browser. Verify the page behavior after the menu closes.
Reverse the change. Repeat with focus changes and a nested menu.

Copy a link through the X11 context menu. Paste the URL into the Wayland browser and check the full text.
Copy plain text in both directions. Switch workspaces immediately after copying and paste on return.
Repeat after the source exits. Distinguish completed transfers from offers whose source disappears before serving the data.

## Software EGL and virtual displays

To compare a nested frame with its parent, provide an absolute path to a release executable.

```bash
bash scripts/build-session
bash scripts/headless gpu "$PWD/target/release/picklede"
```

The [graphics test](../tests/gpu.py) starts its own headless PickleDE parent.
It compares two colors in the client output and the host presentation.
It exercises explicit GLES, automatic selection, forced Pixman and missing EGL driver recovery.
The test uses software Mesa. It cannot establish physical GPU acceleration.

Follow [virtual native seat acceptance](guide.md#virtual-native-seat-acceptance) for guest preparation and commands.
The QEMU path needs a matching x86-64 kernel and VKMS module, a C compiler, cpio and compression tools.
The default guest tests inherited descriptors. `--direct` exercises seat ownership and virtual input in the guest.
Provide `PICKLEDE_LOGIN_BIN` to test the login wrapper with the direct guest's minimal profile.
The optional `--virgl` path uses a virtual graphics device and software host rendering.
Run both modes against the extracted package after setting the kernel and VKMS paths.

```bash
export PICKLEDE_BIN="$PWD/stage/opt/PickleDE/bin/picklede"
export PICKLEDE_LOGIN_BIN="$PWD/stage/opt/PickleDE/bin/picklede-session"
scripts/headless-vkms --direct
scripts/headless-vkms --virgl
PICKLEDE_VIRGL_1080P=1 scripts/headless-vkms --virgl
```

Replace `stage` with the package extraction directory.
The guest reads the active KMS buffer independently of compositor screenshots.
Virgl first transfers the rendered resource into guest memory and waits for completion.
The test checks four distinct colors and six partial updates across alternating display buffers.
It then clicks each display corner and compares the reported position with the visible cursor hotspot.
The 1080p run also checks the preferred mode reported by the virtual display.
Guest tests cannot validate physical card selection, monitor timings, suspend, PAM or a real polkit authorization.

## 0.1.0-13 memory checks

The standalone suite covers retention of a pending wallpaper revision and reconstruction of embedded images for Pixman.
The GPU suite also switches between solid, daybreak and nightfall and repeats an unchanged request.
The notification display test exercises dismissal before decode, timer cancellation on a new message and eventual reclamation.
Use a temporary home, private session bus and isolated PickleDE display for that test.
The timer requests a glibc trim. Its effect depends on allocator state, available pages and image sizes.
Physical KMS error recovery and the latency of an emergency wallpaper decode need a direct-seat test.

## Hardware acceptance

Use the [separate login checklist](settings.md#before-using-picklede-as-your-main-desktop) before adopting the session.
Test actual hardware only in an authorized environment. Keep physical results separate from mock and guest coverage.

## Historical validation records

The following reports describe earlier builds. They include hosted sessions, retired helpers, historical commands and prior package versions.
Use this archive to trace regressions and understand earlier baselines.
Use the current procedures above to validate the native session.

<details>
<summary>Earlier validation runs and their original test instructions</summary>

The suite runs without the operator's desktop, display manager, system bus, physical inputs or GPU output.
Use `bash scripts/headless` from the repository root.
Use `bash scripts/headless measure` to print measurements from the default debug build.
The separate virtual seat command and prerequisites are in the [technical guide](guide.md#virtual-native-seat-acceptance).

## GPU presentation and recovery

Run the following after the release build.

```sh
bash scripts/headless gpu target/release/picklede
```

This check needs Sway, software Mesa, GLVND, grim, Python GTK 4, GdkPixbuf and the Python Cairo bindings.
It forces an isolated headless output and a private bus. It never uses a physical output.
The check compares two colors at known coordinates in both PickleDE capture and the parent compositor.
It exercises OpenGL ES, automatic selection under software Mesa, explicit Pixman and a missing EGL driver.
It also checks that the fullscreen client can close cleanly. This is a functional check.
It cannot measure a physical GPU, hardware DMA-BUF import or latency on a capture device.

## MATE authentication agent on 2026-12-27

The amd64 package depends on `mate-polkit`. Existing custom profiles keep their chosen agent.
The extracted package passed 18 interactive tests and all 96 session tests, including the Mako notification lifecycle.
An earlier run failed to read clipboard text with xclip immediately after XWayland recovery.
Ten isolated reruns and the complete package rerun passed unchanged. The intermittent failure remains unexplained.

Two offline QEMU boots used the packaged launcher and configuration, real logind, polkitd and an unprivileged test account.
One boot enabled XWayland. The other selected Wayland only through desktop preferences.
Both used the installed MATE agent version 1.26.1-4build3 and Mako 1.8.0-2build2.
The minimal guest omitted unrelated panel, settings, radio and screen sharing services.

- Each boot opened three native Wayland prompts. One window close and two Cancel clicks dismissed them.
- After SIGTERM, Session health reported Stopped. A manual retry registered a new agent and rejected duplicate starts.
- Mako remained running. Each check found one authentication agent. Both sessions logged out cleanly.
- The agent logged GLib warnings on startup and cancellation. It also reported the unavailable GNOME session manager.
- These tests used no passwords and granted no privileges. Successful password authentication still needs verification.

Before the first prompt, the agent used 13,930 KiB PSS with XWayland enabled.
The Wayland-only sample measured 14,600 KiB PSS. These single readings depend on shared library use.

The package SHA-256 was `41a56b2e18d0ce7f66351cf26fe10bef57b478a8db9b275f1757aaa76f6e9e32`.

## Session recovery on 2026-12-27

All four configurations passed 762 Cargo test executions, including repeated tests.

| Configuration | Unit | Interactive | Session wrapper | Smoke | Wayland | Total |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Default | 130 | 18 | 1 | 1 | 37 | 187 |
| `native-drm` | 135 | 18 | 1 | 1 | 37 | 192 |
| `native-input` | 132 | 18 | 1 | 1 | 37 | 189 |
| All features | 137 | 18 | 1 | 1 | 37 | 194 |

The extracted package passed 18 interactive tests.
The session wrapper passed 94 tests and skipped one notification test without Mako.
With a private Mako executable, all 95 session tests passed.
All 28 payload files matched independent staging in content and permissions.
The amd64 package SHA-256 was `284cb95361dca736d46817ece91a0cf892375bf9ad1de27fe285f1521154cd2d`.

The headless launcher now uses a temporary home and retains offline Cargo and Rustup paths.
An earlier run hit the five-second Wayland roundtrip deadline during Alt+Tab.
A private home excluded personal fonts from these runs. The cause of the earlier timeout remains unconfirmed.
The final runs kept the original deadlines. The test for build deadlines also verifies home isolation.
Eight additional Alt+Tab runs passed in separate temporary homes with the original timeout.
A virtual QEMU guest passed its VKMS lease, page flips, buffer updates, pointer, focus and keyboard tests.

### Private login checks

The extracted session ran under a dedicated headless Sway instance with private home and runtime directories.
The guest used Pixman, software XWayland, private D-Bus daemons and an isolated PipeWire graph.
It had no physical input, GPU or network access. Real logind and authentication were unavailable.
An authentication error in the guest is expected. Running processes alone cannot confirm hardware or authentication.

- The panel, notifications and settings bridge recovered after separate forced exits.
- The panel kept its 100 ms tooltip delay, GTK module, workspace socket and generated configuration.
- The settings bridge and Mako regained their D-Bus names. Display queries and a new notification succeeded.
- Two settings bridge failures initially left two extra swaybg processes. The corrected run kept one wallpaper process.
- Without the system bus, the Bluetooth module crashed Waybar 0.9.24. Automatic recovery stopped after three retries.
- After the private bus returned, a manual retry restored the panel. A deliberate SIGTERM required manual recovery.
- Mako resumed its first retry interval after 61 seconds of uninterrupted operation.
- Losing the screen sharing backend revoked access. A manual restart left access disabled.
- Health requests and retries failed under swaylock. The replacement locker kept the private session locked.
- GTK showed missing Mako and disabled X11 separately. Refresh and Retry restored notifications after the executable became available.
- XWayland recovery kept the native client, restored X11 windows for new clients and retained complete text and PNG selections.
- The tests also covered failed startup, a closed display pipe, a stalled child and rejected duplicate retries.

The compositor kept the same native terminal across 24 forced XWayland disconnections.
An X11 event viewer opened before each failure and again after the final recovery.
Every sample recorded 47 compositor file descriptors and five threads.
See [resource measurements](performance.md#session-recovery) for memory and CPU samples.

### Login and authorization prompts

These comparisons used the previous package. The new default is `mate-polkit`.

A separate software-only QEMU guest ran systemd, logind, PAM, D-Bus, polkitd and the packaged session launcher.
The guest used a disposable account, a private action and a reduced profile with notifications and authentication.
It had no host devices, network or shared directories.
The checks requested a prompt and cancelled it. They supplied no passwords and granted no privileges.

| Agent and backend | Observation |
| --- | --- |
| Previous GNOME agent with automatic backend selection | The agent registered, then crashed on the first request. XWayland was already available. |
| GNOME agent with X11 explicitly selected after startup | Two prompts opened and cancelled. The agent needed a manual launch after X11 became available. |
| MATE agent on Wayland, separate test profile | Three window closes and three Cancel button clicks dismissed all six prompts. |

The packaged GNOME agent was `policykit-1-gnome` 0.105-7ubuntu5.
The same failure occurred with X11 disabled. Session health reported the failed process and allowed a manual retry.
Registration succeeded again. Registration alone does not confirm the next prompt will work.
The test profile used `mate-polkit` 1.26.1-4build3. It logged a GLib task warning after each dismissal.
Repeated cancellations and manual restarts still worked. The guest removed the session at logout.
The agents also reported an unavailable GNOME session manager in this minimal environment.
The tests did not verify successful authentication, real account unlock or hardware sleep.

See [Session health](settings.md#session-health) for controls and [remaining hardware checks](settings.md#before-using-picklede-as-your-main-desktop).

## Horizontal tiling and Gaming mode on 2026-12-27

The final default suite passed 185 Cargo tests.
It included 128 unit tests, 18 interactive tests, one session wrapper, one smoke test and 37 Wayland tests.
One earlier Alt+Tab test timed out during a Wayland roundtrip. Subsequent runs passed with the original timeout.
The extracted amd64 package passed all 18 interactive tests.
The packaged session wrapper passed 91 Python tests and skipped the notification check without Mako.
That check passed separately with a private Mako executable.
All 27 payload files matched an independent staging tree in content and permissions.
The package SHA-256 was `e73b4e6ecc4537df8c9cf3176f458fba17f8bcdeb369c7348077a1ed4f292442`.

Two terminal clients tiled horizontally without an explicit layout preference.
The tests exercised [Gaming mode](settings.md#gaming-mode) on fullscreen, workspace changes, region locks and multiple outputs.
They also changed the switch while the fullscreen client stayed idle.
The same pending background frame callback completed after disabling the switch.
See [callback samples](performance.md#gaming-mode-in-fullscreen), [tooltip allocations](performance.md#repeated-gtk-signal-connections) and [Win32 coordinates](#win32-fullscreen-and-menu-coordinates).

## Managed Waybar and Settings on 2026-12-26

The four Cargo configurations passed 726 test executions, including repeats.

| Configuration | Unit | Interactive | Session driver | Smoke | Wayland | Total |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Default | 122 | 17 | 1 | 1 | 37 | 178 |
| `native-drm` | 127 | 17 | 1 | 1 | 37 | 183 |
| `native-input` | 124 | 17 | 1 | 1 | 37 | 180 |
| All features | 129 | 17 | 1 | 1 | 37 | 185 |

The extracted amd64 package passed all 17 interactive checks.
The first session run skipped notification lifecycle because Mako was unavailable.
With a temporary Mako 1.8.0 build, all 87 Python session tests passed without skips.
All 24 packaged files matched an independent staged installation in content and permissions.
The archive SHA-256 was `3fdcbd3052e388b21b67bb508290bc868c1917a3cea045b3d47711a21c2a8ca5`.

A private virtual pointer opened Settings from the gear and selected Panel.
An earlier run exposed a GTK 4 dropdown that closed immediately after a click.
The client issued its popup request after the button release using the original press serial.
The compositor now accepts a recent matching press from the same parent and prevents reuse.
The pointer selected 100 ms, Off, 700 ms, 400 ms and 200 ms.
Each Apply updated the saved and running values. Reopening Settings preserved the selection.

Waybar 0.9.24 and 0.15.0 ran separately on a 1440×900 desktop with a 36 px panel.
Both builds displayed all eleven JSON monitor samples. No personal monitor commands ran.
All 256 highlight checks passed across two styles, sixteen controls and four pointer paths per build.
The driver measured 52 Settings and Session visits across the five delay options.
Moving within a control preserved its deadline. Crossing controls removed the previous popup.
Leaving before the deadline cancelled the timer. Off retained the highlight.
An empty GPU description followed by fresh data displayed the new details under a stationary pointer.
Clicking or scrolling dismissed the popup. Later updates stayed hidden until the next entry.
The interactive test also removes and restores volume details during the same visit.

The tray, Settings and Session issued all 36 expected actions with the module installed or absent.
These checks used a local tray fixture and marker files. They never performed power or account actions.
Each Waybar version switched workspaces by click and by three forward and backward scroll pairs.
Waybar 0.15.0 also requested window events and a tree snapshot during workspace initialization.

Another 80 visits measured the first captured frame after entering each icon.
The recorder requested a frame approximately every 10 ms. Delivery included input dispatch, scheduling and capture.
Median highlight time was 5.6 ms. Median dismissal time was 5.4 ms.
The slowest observations were 83.0 and 136.8 ms respectively. Both coincided with gaps in frame delivery.
These values exclude physical display refresh.

| Configured delay | Visits | Median popup | Observed range |
| --- | ---: | ---: | ---: |
| 100 ms | 16 | 112.2 ms | 104.2–116.0 ms |
| 200 ms | 16 | 212.2 ms | 204.6–222.5 ms |
| 400 ms | 16 | 414.1 ms | 411.4–416.8 ms |
| 700 ms | 16 | 710.0 ms | 704.8–735.8 ms |
| Off | 16 | No popup | All icons highlighted |

## Window controls and themes on 2026-12-26

The isolated seat exercised Standard, Compact and Thin 3D at 1440×900 with two GTK clients and a 36 px panel.
Thin 3D reserved 24 px for the title and 2 px for the top border.
Maximizing kept the panel and placed the client at (2, 62) with a 1436×836 content area.
Fullscreen placed the client at (0, 0) with a 1440×900 area.
Restoring recovered both tiles. Clicking the inactive window's close control targeted the correct client.
The in-process Wayland tests also checked unequal split widths, floating occlusion, pointer leave and lock cancellation.

The private XWayland test reloaded a 36 px title preference with Thin 3D.
It confirmed the 24 px cap, the tiled origin (18, 42) and a fullscreen origin of (0, 0).
The last resize notification matched the client geometry. Three vertical pointer translations matched their root coordinates.
Returning to tiles restored the original position and size.

The palette check captured 48 focused title bars. Every sample matched its accent and blended background.
It checked the one-pixel highlight and shadow separately.
The lowest measured title text contrast was 9.62:1 among the supplied palettes.

## Waybar and Startup apps on 2026-12-26

The four Cargo configurations passed 694 test executions, including repeats.
The default build passed 170, `native-drm` passed 175, `native-input` passed 172 and all features passed 177.
An initial `native-drm` run timed out after sending Escape to Fuzzel in the desktop shortcut test.
Five isolated repeats and the complete rerun passed with the original deadlines. The cause remains unconfirmed.
An earlier XWayland run overlapped a build. All 23 private XWayland tests passed in isolation.

The packaged checks also covered the final changes to edge scrolling, monitor fallback and status colors.
The extracted amd64 package passed 17 interactive tests.
The session driver ran 84 Python tests, skipping notification lifecycle when Mako was unavailable.
A fresh run with a temporary copy of Mako 1.8.0 passed all 84 tests without skips.
The 23 payload files matched the staged release in contents and permissions after stripping the executable.
The archive SHA-256 was `598e4c90c6adb94970bad7f6d22966543d379e7cf6e57bb3a594ac9c75514725`.

The private session exercised Waybar 0.9.24, the packaged GTK editor and disposable monitor commands.
It started all eleven monitor modes, changed the selection, then verified that the old helper processes exited.
Workspace buttons switched workspaces on click and scroll. The original picker remained available.
X11 urgency hints marked a background workspace. Withdrawing the hint or focusing the window cleared the highlight.
The Wayland test kept another application's keyboard focus while the background window requested activation.
It checked the workspace flag after focusing, replaying the request and unmapping the window.
The lock test checked the per-client limit and discarded pending requests before the lock screen appeared.
Separate X11 and Wayland clients produced identical 275×30 captures of the packaged workspace buttons.
In both captures, workspace 1 showed the red highlight while workspace 2 retained focus.
The Wayland client retried an expired request after 5.3 seconds. The button stayed clear until a fresh request arrived.
Real pointer events reached the moved Tibo and volume widgets.
The test recorded the open-post action, mixer launch, mute toggle and both volume directions.
It never ran account clients, contacted a weather provider or changed real sound settings.

The Settings test dragged widgets across sections, dropped into an empty section and reordered two adjacent widgets.
It checked the saved file before Apply and the compositor's live positions after Apply.
The keyboard checks used Alt with all four arrow keys and followed focus across sections.
The startup shortcut showed the selected count and opened the application list without launching any entries.
The session driver also checked duplicate rejection, hidden positions and recovery when helpers or mixers changed.

An additional 2,500 randomized layout operations checked visible order, uniqueness and saved configuration against the extracted package.
A 400×520 window scrolled down 368 px during the drag and restored the widget on the return trip.
Dropping outside the lanes cancelled the change and removed drag feedback.
On a 1920×1080 output, long English and Chinese sample headlines left the Settings and Session buttons visible.
The monitor contrast test covered seven text colors, both panel styles and all 48 built-in palettes.
The minimum contrast across those 672 combinations was 5.58:1. Custom themes can differ.
Captures confirmed the warning, expiry, high latency and muted colors on Paper, Harbour and Compact black panels.
The tests used sample readings. Hardware sensors, account data, actual network services and physical displays remain unverified.

## Input after switching workspaces

Run `bash scripts/headless interactive workspace_input` to check the first click, key and drag after a workspace switch.
Two GTK windows use XWayland on separate workspaces. A third uses native Wayland.
The private seat switches six times and clicks without moving the pointer first.
Each client logs its own events. The test checks that the other clients receive none of them.

The 0.1.0-4 archive missed the first click on workspace 1. The 0.1.0-5 archive passed all six switches.
An X11 window on a hidden workspace could remain above the visible window inside XWayland.
Keyboard focus alone did not identify the client receiving pointer events.
PickleDE now raises visible X11 windows in paint order when that order changes or another managed X11 window maps.

A separate Chrome probe used a temporary profile and a local text field that lost focus on workspace changes.
It opened an overlapping X11 terminal on workspace 2, then returned to the browser with **Super + 1**.
Three returns left the pointer stationary. Three included pointer motion.
The probe counted clicks, key presses inside the field and completed drags.
On 0.1.0-5 it waited for the browser to publish the updated counters before each switch.

| Browser backend | Package | First clicks | Keys in field | Drags |
| --- | --- | --- | --- | --- |
| XWayland | 0.1.0-4 | 0/6 | 0/6 | 0/6 |
| XWayland | 0.1.0-5 | 6/6 | 6/6 | 6/6 |
| Wayland | 0.1.0-5 | 6/6 | 6/6 | 6/6 |

The browser probe used software rendering. It did not exercise the user's Codex process or its existing windows.

## Fullscreen clicks and resize events

The interactive test `fullscreen_xwayland_clicks_follow_resize_events_and_restored_offsets` runs on an isolated, software-rendered Sway host.
It drives the nested 1920×1080 PickleDE output from a 1280×720 host.
The XWayland client uses shared memory and records real X11 button and structure events with `xev`.
The test requires XWayland, xev and Waybar.

The test starts tiled, enters fullscreen twice and restores the window each time.
It enables Gaming mode for the second cycle.
Each transition requires a new `ConfigureNotify` matching the expected client size.
Five positions cover the centre and both axes in each state.
Four additional clicks use the unmoved pointer immediately after each resize.
All 29 presses and releases matched the expected root and client coordinates.

| Private session | Tiled origin | Tiled size | Fullscreen origin | Fullscreen size | Maximum X or Y error |
| --- | --- | --- | --- | --- | --- |
| PickleDE, 30 px Waybar, 28 px tabs, 16 px gap, 2 px border | (18, 76) | 1884×986 | (0, 0) | 1920×1080 | 0 px |
| PickleDE, 30 px Waybar, horizontal tiles, 16 px gap, 2 px border | (18, 48) | 1884×1014 | (0, 0) | 1920×1080 | 0 px |
| Sway 1.9, 30 px Waybar, 16 px gap, 2 px border | (18, 48) | 1884×1014 | (0, 0) | 1920×1080 | 0 px |

The horizontal test used the extracted release on a 1440×900 headless host with a 1920×1080 PickleDE output.
The direct Sway control used a separate 1920×1080 headless session.
The two horizontal runs produced identical positions and coordinates for all 29 clicks.
All three tests requested fullscreen through the compositor.
An application changing its own window style can produce a different event sequence, as the Wine test below shows.
These tests use no Steam title, Proton or hardware acceleration.

## Win32 fullscreen and menu coordinates

The 64-bit test program ran under Wine 9.0 with a fresh prefix in each private environment.
The test isolated display sockets, processes, devices and networking. XWayland used shared memory with GLX disabled.
The program changed a decorated window to a 1920×1080 borderless popup with `SetWindowPos`.
The driver also tested compositor fullscreen while leaving the application windowed.
Each state used five clicks at the top, bottom, centre, left and right.
The table reports `GetCursorPos` minus the injected position during the first application popup.

| Session | Layout | Waybar | Tiled client origin | X error | Y error |
| --- | --- | ---: | --- | ---: | ---: |
| Sway 1.9 | Horizontal | Off | (18, 18) | 0 px | 0 px |
| Sway 1.9 | Horizontal | 30 px | (18, 48) | 0 px | +15 px |
| Sway 1.9 | Tabbed | Off | (2, 25) | 0 px | +11 px |
| Sway 1.9 | Tabbed | 30 px | (2, 55) | 0 px | +26 px |
| PickleDE, Gaming mode off | Horizontal | 30 px | (18, 48) | 0 px | 0 px |
| PickleDE, Gaming mode on | Horizontal | 30 px | (18, 48) | 0 px | 0 px |
| PickleDE, Gaming mode on | Tabbed | 30 px | (2, 55) | 0 px | 0 px |

All five points agreed within each row. The second popup reproduced each result.
The horizontal profile used a 16 px outer gap and a 2 px border.
The tabbed profiles started with a 1916×1023 client when Waybar reserved 30 px.

On tabbed Sway, the popup received `WM_MOVE` and `WM_SIZE` at (0, 0) for 1920×1080.
Another pair then restored (2, 55) and 1916×1023 while Sway still reported fullscreen.
A centre click at (960, 540) produced (960, 566) from `GetCursorPos`.
Both `ScreenToClient` and `WM_LBUTTONDOWN` returned (958, 511).
On PickleDE, the first popup kept its 1920×1080 size. All three readings matched (960, 540).

Windowed mode followed by compositor fullscreen avoided the offset on Sway and PickleDE.
The first return to windowed mode also preserved the correct coordinates in this sequence.
Toggling compositor fullscreen twice after a popup corrected that popup on Sway.
Restoring its original window style could then produce the opposite offset.
Starting windowed and using compositor fullscreen throughout gave the more reliable result.

The Wine prefix setup logged OLE and missing 32-bit helper warnings.
The 64-bit probe finished normally and recorded both button transitions on every measured click.
These results describe the test program and software renderer. A specific Proton title or GPU may behave differently.

## Fullscreen coordinates on 2026-12-26

A small Win32 program displayed five menu targets on a single 1920×1080 software output.
Wine 9.0 used a fresh prefix on a private XWayland display with GLX disabled.
The host was a headless Sway 1.10.1 session with the Pixman renderer.
One configuration used a 30 px Waybar and a 25 px tab header.
The input driver checked the display socket owner before injecting virtual pointer events.
It clicked (960,100), (960,540), (960,980), (200,540) and (1720,540).

The program changed from a window to a 1920×1080 borderless popup using `SetWindowPos`.
The table gives `GetCursorPos` minus the injected coordinates. Each row agreed across all five targets.

| Session or action | X error | Y error |
| --- | ---: | ---: |
| Sway, bar and tab header | +2 px | +55 px |
| Sway, tab header alone | +2 px | +25 px |
| Sway, bar alone with borders disabled | 0 px | +30 px |
| Sway, no bar, tabs or borders | 0 px | 0 px |
| Sway, compositor fullscreen on a windowed client | 0 px | 0 px |
| Sway, exit and re-enter compositor fullscreen during the popup | 0 px | 0 px |
| Nested PickleDE, bar, tab header, border, gaps and Slide up | 0 px | 0 px |

Sway reported fullscreen at (0,0). X11 sent `ConfigureNotify` for 1920×1080 at (0,0), then 1916×1023 at (2,55).
The program received `WM_WINDOWPOSCHANGED`, `WM_MOVE` and `WM_SIZE` for both sizes.
A centre click yielded (962,595) in X11 root coordinates and `GetCursorPos`.
Both `ScreenToClient` and `WM_LBUTTONDOWN` gave (960,540).
The second geometry update restored the tiled origin even though Sway still reported fullscreen.
This explains the fixed error in absolute coordinates for this test client.

Leaving compositor fullscreen, waiting 650 ms and re-entering restored correct coordinates during the popup.
The program's later return to a decorated window produced a reverse offset on Sway in this sequence.
Keeping the program windowed and using compositor fullscreen also worked, including the return to tiling.
These measurements do not establish what a particular game, Proton version or accelerated renderer will do.
The compositor does not apply a fixed pointer correction.

The separate Cargo test `private_xwayland_fullscreen_notifies_the_client_and_restores_the_tiled_origin` needs no Wine.
It checks X11 geometry, the final resize notification, coordinate translation at five points and restoration after fullscreen.
Run it with `bash scripts/headless x11`.

## Desktop controls and opening animations on 2026-12-26

`bash scripts/headless suite` passed 666 Cargo test executions, including repeats across feature sets.
The default build passed 163, `native-drm` passed 168, `native-input` passed 165 and all features passed 170.
An earlier private PipeWire test timed out waiting for ports. The isolated rerun and complete suite both passed.
The package tests below also cover the final change to Waybar's media refresh interval.

The private GTK session checked preview, Apply, Reset windows and two-way widget changes between Desktop and Panel.
The Settings window was also inspected at 980×680 and 400×520.
A private 1280×720 release session paired a native GTK window with an X11 window on software XWayland.
Both Reveal and Slide up moved the X11 frame to the configured 16 px screen margin in seven observed positions.
Switching focus moved the 2 px border without resizing either client.
Fullscreen filled the output. Closing the X11 window restored the single tile without an outer gap.
See [window effects](performance.md#window-effects-at-idle) for CPU and memory measurements.

The local amd64 package passed all 16 interactive checks and the session driver.
The driver ran 80 Python tests and skipped one notification lifecycle check because Mako was unavailable.
A second run with a temporary copy of Mako 1.8.0 passed all 80 tests, including notification updates and dismissal.
All 23 payload files matched the staged release in content and permissions after stripping the executable.
The archive SHA-256 was `00471e8f43b7a92829dd23b16618a882a2697cfce5462edc87a0368525e1836f`.

Settings displayed a dependency notice when media controls were selected without `playerctld`.
With playerctl 2.4.1 available, Waybar activated the real `playerctld` service on a private D-Bus session.
A virtual pointer sent left, middle and right clicks to the widget in a software-only Sway seat.
The test MPRIS player received PlayPause, Previous and Next.
Waybar 0.9.24 [retained the old title](https://github.com/Alexays/Waybar/issues/3107) after the last player exited with timer updates disabled.
With a five-second refresh, the bar matched its original pixels after the test player exited.

Battery and brightness checks covered generated module configuration. No physical panel, battery or backlight was tested.

## Clipboard, IPC and screenshot checks on 2026-12-19

`bash scripts/headless suite` passed 586 Cargo test executions at `b1ad57a`, including repeats across feature sets.
The default build passed 143, `native-drm` passed 148, `native-input` passed 145 and all features passed 150.
Each Python session driver counts once in Cargo. A separate release run with Mako passed all 78 Python session tests.
One earlier Alt+Tab test reached its Wayland roundtrip deadline. Ten consecutive reruns passed with the original timeout.
An earlier stacked title workload also reached its Wayland deadline.
Ten reruns with fresh cache directories passed in 1.17–2.12 seconds and produced the same frame hash.

A private release compositor served both `watch` and `watch desktop` during 800 read-only requests.
Neither subscriber received extra updates. Only the full subscriber received four changes to the default layout.
Both received all 120 workspace and sharing updates. After 80 reconnects, closing both streams restored one thread and 16 descriptors.
The previous and updated CLIs each switched workspaces against both compositor versions. All four combinations returned the expected updates.

The CLI reproduced PNGs of 16,777,215 and 16,777,216 bytes exactly.
A 16,777,217-byte reply failed with empty stdout.
The packaged `e6d7ccb` executable repeated these checks and rejected three oversized captures on a private 3840×2160 output.
After each rejection, a 64×64 crop matched the reference capture byte for byte. The compositor still held 18 descriptors.
The [screenshot measurements](performance.md#oversized-screenshots) also cover concurrent requests and revocation during encoding.

## Cold desktop suite on 2026-12-13

The clean run at `9d96a44` used the default debug profile and an empty temporary target directory.
CPU 2 ran one build job and one test thread at nice 19 with idle CPU and I/O scheduling.

```bash
env -u CARGO_TARGET_DIR -u PICKLEDE_TEST_TIMEOUT -u CARGO_PROFILE_TEST_DEBUG bash scripts/headless suite
```

All 382 Cargo test executions passed across the four configurations. No Cargo tests failed or were ignored.
Counts include repeated tests. The Python session driver counts as one Cargo test per configuration.
The build column measures the initial compilation for each feature set. Test time sums test binary durations.

| Cargo features | Build | Test time | Passed |
| --- | ---: | ---: | ---: |
| Default | 3m 26s | 85.51 s | 93 |
| `native-drm` | 53.09s | 85.88 s | 97 |
| `native-input` | 39.08s | 81.62 s | 94 |
| All features | 1m 11s | 99.23 s | 98 |

Each build finished within 600 seconds. Each test phase finished within its separate 300-second deadline.
The first build and tests together took about 292 seconds, close to the former combined limit.
See [desktop speed and memory](performance.md) for separate release measurements.

## Tabbed desktop validation on 2026-12-12

Builds and tests at `00c745d` used CPU 2, nice 19 and idle CPU and I/O scheduling.
Each build used one job. Each test binary used one test thread.
The command used a fresh temporary target directory and the default debug profile.

```bash
env -u CARGO_TARGET_DIR -u PICKLEDE_TEST_TIMEOUT -u CARGO_PROFILE_TEST_DEBUG bash scripts/headless suite
CARGO_TARGET_DIR="$PWD/target" bash scripts/headless package target/picklede-desktop_0.1.0_amd64.deb
```

All 316 Cargo test executions passed. These counts include repeated tests across configurations.
Each session driver counts as one Cargo test. Test time sums test binary durations and excludes compilation.

| Cargo features | Build | Test time | Passed | Failed | Ignored |
| --- | ---: | ---: | ---: | ---: | ---: |
| Default | 5m 09s | 136.06 s | 77 | 0 | 0 |
| `native-drm` | 1m 15s | 84.26 s | 80 | 0 | 0 |
| `native-input` | 30.91s | 81.71 s | 78 | 0 | 0 |
| All features | 48.24s | 102.27 s | 81 | 0 | 0 |

### Cold build deadlines

Previously the initial compilation and tests shared a 300-second timeout.
Two fresh targets with `CARGO_PROFILE_TEST_DEBUG=0` took about 372 and 290 seconds for the first configuration.
The longer run used 274 seconds for compilation and 98 seconds for tests.
Both runs had an explicit 900-second timeout. The previous default would have cut the longer run short.

The later check with normal debug information spent 309 seconds on its initial build alone.
That already exceeded the previous combined limit.

The default launcher now gives `cargo test --no-run` up to 600 seconds per configuration.
A successful build starts a separate 300-second test deadline. Individual service and client limits remain unchanged.
The regression check verifies that a build timeout returns status 124 without running the tests.
An explicit `PICKLEDE_TEST_TIMEOUT` still selects one combined deadline. The check used a 35-second override.
These measurements identify one timeout risk. They do not establish why every earlier run stalled.

### Package checks

The local amd64 package passed all 11 interactive checks and the session driver.
The standard driver found 61 Python tests. It skipped only the Mako check.
A second isolated run used Ubuntu Mako 1.8.0 from a temporary directory. All 61 tests passed.
The archive SHA-256 was `458bf3be1924a581807f84bb25b5d5aa8fded9752b4358164c8000661b3613bc`.
All 15 payload files matched the staged release by SHA-256 and mode after stripping the executable.
All 52 dependency, recommendation and suggestion names appeared in the local APT index.
The checks installed no packages and made no changes to a live desktop.

### Window and input checks

- Both preview modes used a 1920×1080 virtual desktop. Only `--fullscreen` requested a fullscreen parent surface.
- Delayed editor startup previously stole the terminal's initial focus. The launcher now waits for the Welcome tab.
- The private keyboard created a file in the disposable shell on startup and again after switching tabs.
- **Keep running** restored terminal input. Both **Close this preview** and Super + Shift + Q removed the temporary profile.
- The window moved to (160, 90) and resized to 960×540 on a private 1280×720 Sway output.
- Sway reported the requested rectangle before displaying the resized frame. The check waits for the launcher pixels before clicking.
- Clicking a passive Waybar clock previously redirected the next Return. The terminal now receives it.
- A separate protocol check confirms on-demand panels can still receive and release keyboard focus.
- DisplayConfig, launcher labels and default placement regions track the actual virtual output size.
- Explicit region coordinates take precedence. An odd-width output assigns the extra pixel to the right half.

### Settings and services

- The GTK check opens Settings through Waybar, Fuzzel and the shortcut. It saves changes and reopens the window.
- An early launcher check selected another application inside the private session. The fixture now restricts launches to PickleDE Settings.
- All ten palette previews changed the Settings foreground without writing preferences. Applying and resetting restored the expected colors.
- The chooser check identifies Fuzzel by its border and background. A matching Settings background alone cannot trigger input.
- The Mako check verifies notification replacement, dismissal and colors after switching to Midnight and restoring profile defaults.
- GTK also tested the default layout, tab height, indicator switches, hidden tray shortcut, applet selection and startup search.
- A test applet registered once on a delayed Waybar watcher. The test found its icon on the private display.
- Login tests used stand-ins for optional applets and startup programs. A reload never launched them again.
- Two Settings writers could not overwrite a newer edit. Rejected reloads preserved the previous file and running configuration.

The packaged binary passed the virtual DRM lease, page flip, input and shutdown checks in QEMU with Linux 6.8.0-155-generic.
A private X11 display answered xdpyinfo immediately before the compositor received SIGTERM.
XWayland reported a broken pipe only after that signal. The compositor exited successfully.
The Wayland sockets, X11 socket and display lock disappeared.

Strict all-feature Clippy, rustfmt, script syntax and desktop entry checks passed.
These checks exclude physical GPU drivers, hotplug, real login devices, suspend and resume.
GNOME Shell extensions and hardware-backed applet behavior remain outside this test coverage.

### Idle and input sample on `3e21a80`

The default debug workload ran on CPU 2 at nice 19 with idle CPU and I/O scheduling.
The standalone server stayed at 19,780 KiB RSS and 16 descriptors over two seconds.
It recorded zero CPU ticks at 100 Hz. This excludes Waybar, XWayland, other applications and nested presentation.

The client recorded 256 key pairs. Median elapsed time was 105.9 µs, p95 was 140.3 µs and maximum was 173.5 µs.
Thread CPU time had a median of 104.8 µs and p95 of 139.2 µs.
The slowest 13 pairs spent 0.8% of their elapsed time off CPU.
Listing previews from 16 MiB of clipboard data took 246.3 µs.
These are single-run measurements. They exclude physical input latency and monitor refresh.

## Earlier release checks at `7329dc7`

The headless suite passed at `7329dc7` with idle CPU and I/O scheduling.
All 276 Cargo test executions passed. Counts include repeated tests across configurations.
The suite used a fresh temporary target directory. The first build took 2 minutes and 27 seconds.

```bash
env -u CARGO_TARGET_DIR CARGO_PROFILE_TEST_DEBUG=0 PICKLEDE_TEST_TIMEOUT=900s bash scripts/headless suite
CARGO_TARGET_DIR="$PWD/target" PICKLEDE_TEST_TIMEOUT=900s bash scripts/headless package target/picklede_0.1.0_amd64.deb
bash scripts/low-priority cargo clippy --offline --locked --all-features --all-targets -j 1 -- -D warnings
```

| Cargo features | Passed | Failed | Ignored |
| --- | ---: | ---: | ---: |
| Default | 67 | 0 | 0 |
| native-drm | 70 | 0 | 0 |
| native-input | 68 | 0 | 0 |
| All features | 71 | 0 | 0 |

A separate probe checked the scheduling policy of rustc and a Rust test thread.
Both reported `SCHED_IDLE` and idle I/O priority. The parent shell kept its original policy and CPU affinity.
The launcher restricted the job to CPU 2 at nice 19. One build job and one test thread ran at a time.
Without `chrt` and `ionice`, the launcher reported both missing policies and completed the fallback check.
Actual disk scheduling depends on the device and its scheduler.

Rust 1.97.1 passed strict Clippy and formatting checks. All 21 earlier Clippy warnings were resolved.
The session scripts passed shell syntax checks. The packaged desktop entry passed `desktop-file-validate`.
The extracted package matched the stripped all-features release executable and its eleven accompanying files.
The comparison checked SHA-256 and permission bits for all twelve files.
All 45 dependency names were present in the local APT index. The host received no package installation.
The local amd64 package SHA-256 was `0b5ae9b75c1867a7f27f50cd7f4897063f45c0c8ff0f8473e22c02a41274920d`.

The packaged release passed the virtual KMS lease, page flip, input and shutdown checks in QEMU.
The package command extracted the archive separately for each private session and checked its dependency metadata.
All six interactive checks passed. Five use the packaged programs and configuration.
The sixth verifies cleanup after aborting the private test driver.
Previously a helper retained its socket after the driver stopped.
The harness now stops the private process group.
The tests covered portal selection, detached launches, clipboard search, screenshot shortcuts and Waybar workspace switching.
The portal test also exercised revocation and renewed permission through the packaged shortcuts.
A temporary package missing `picklede-tools` failed before the session tests, as expected.
Each Cargo run counts the Python session harness as one test.
Its system-only PATH lacks Mako on this host. The harness reported one skipped notification check.
A separate archive run included a temporary copy of Mako on its private PATH.
All 53 Python session tests passed without skips in that run.
Python treated deprecation warnings as errors. The shortcut test also checked captured warnings.
Ten fresh archive extractions passed both private login and portal streaming in succession.
Five further archive runs passed interactive portal selection on private Sway seats.
The private Sway test closed the nested desktop before host shutdown and verified socket and bus name cleanup.
The session exit trap previously waited for a stalled host command before starting its cleanup timer.
A private helper ignored termination and delayed the old entry by five seconds.
The entry now allows two seconds for the command and one more before forced termination.
The test checked the timeout warning and preserved the compositor's exit status of 7.

The silent parent fixture accepted a Wayland connection and read the registry request without replying.
The old nested process still waited after ten seconds. The updated process reported a registry timeout in 8.021 seconds.
It left no compositor sockets behind. The interactive harness also bounds registry, keymap and input round trips.
Another parent answered registry discovery but never configured the initial surface.
The previous release still waited after 10.55 seconds. The new release exited with an error after 8.001 seconds.
Its socket and lock files disappeared. A configured session stayed responsive while hidden for 9.16 seconds.
The test restored its workspace and captured a screenshot.
These fixtures establish independent failure modes. They cannot identify the original login timeout.

The tray fixture kept a GLib callback ready continuously. The test now checks pixels between dispatches.
A temporary Mako probe delayed the first notification sample by 4.1 seconds.
The previous check accepted that frame. The current check rejects it under a shared four-second deadline.

At `48a277e`, the native-drm portal check failed after all nine input actions completed.
During cleanup, `pw-dump` returned two consecutive JSON arrays. The second started at byte 43.
A separate private PipeWire client disconnected during each of 40 probes.
Nine replies contained multiple arrays. The updated reader found the driver node in all 40 replies.
It applies removals in order, requires the core object and rejects truncated JSON.

The same run missed a full screenshot within the five-second shortcut deadline.
The Cargo test profile now optimizes PNG filtering and DEFLATE without changing the encoder settings.
Three captures per build used two solid-color 1280×720 outputs in the native-drm test profile.
Median server CPU time fell from 0.72 to 0.38 seconds. Median elapsed time fell from 0.729 to 0.402 seconds.
All six files measured 7,118 bytes. The check compared every decoded pixel against the expected red and blue rows.
The shortcut deadline stayed at five seconds. These timings do not identify why the original request timed out.

One further native-drm run failed before Waybar showed its first frame.
A separate six-second startup delay reproduced the same failure. The previous check stopped after 5.826 seconds.
The new check allows eight seconds for tray registration before spending four seconds on the first visible frame.
The delayed fixture passed. The original run did not record how long registration took.

Tests cover incomplete pointer schemas and invalid saved output layouts, including a private login with a malformed file.
Waybar 0.9.24 logged `basic_string::_M_create` with the original XDG description, even with an empty configuration.
Appending the connector in parentheses restored its output identifier and cleared the error.
The panel test selects `PickleDE output 1` by that identifier on the private desktop.
The isolated bus lacks the desktop appearance portal and a system bus by design.
Workspace, sharing and tray rendering checks passed in five consecutive fresh environments.

During a rerun at `2fcbb7f`, the private login check failed under `native-input`.
The 45-second session deadline expired before unittest printed the traceback. The original cause remains unconfirmed.
Three isolated login runs and a separate `native-input` session run passed.
The harness now stops at the first Python failure and prints the private Sway log on failure.
After 120 seconds the harness requests termination. It allows five seconds before forcing shutdown.
Both private Python harnesses print the blocked stack on SIGTERM.
The session harness uses temporary log files so a detached child cannot delay completion by retaining stderr.
A temporary two-second deadline reproduced a 5.77-second wait when a helper inherited the error pipe.
With files, the same probe returned in 2.04 seconds and included the blocked Python call.
This reproduces a harness delay. The original login failure did not retain its stack.
The interactive chooser now uses the selection deadline described below.
Ten further runs passed before the shutdown changes.
The updated test waits for the fullscreen window and checks the session script's final exit code.
Ten consecutive runs passed with these assertions. The `native-input` session harness passed separately.
An isolated fixture reproduced a shutdown warning when socket removal followed IPC disconnection.
The session entry now waits up to 200 ms for socket removal after a failed exit request.
If the socket remains, the entry reports the error. The original intermittent failure remains unattributed.
A separate regression test observed DisplayConfig ownership while synchronous activation still blocked the settings bridge.
The bridge now acquires the name after activation and initial sleep inhibitor setup.
The private activation helper checks the bus name before returning. The test then queries and changes the layout.
An injected 3.25-second introspection delay preceded the three-second display query timeout.
The first query took 3.258 seconds with automatic introspection and 0.004 seconds without it.
Both private display clients now specify the configuration signature directly.
All fullscreen tree queries during login share one three-second mapping deadline.
Precreated empty plugin records also reproduced a test failure. The harness now waits for complete lines.
A separate regression test reproduced a delayed monitor event invalidating the current display serial.
The settings bridge now rechecks changed geometry against the compositor and ignores obsolete events.
The private login service also tests the inhibitor request without implicit introspection.
A simulated 3.1-second lock confirmation used to release the sleep inhibitor.
The initial query, lock request and confirmation now share a three-second deadline.
The bridge retains the inhibitor on a late reply. No host suspend occurred.

Regression checks include delayed duplicate clipboard reads, large text previews and cancellation during lock.
They cover PNG revocation during encoding and settings bridge reconnection without losing the sleep inhibitor.
The bridge stops retrying if a new session replaces the original control socket.
The regression test queues another lock and output event before changing the socket.
The bridge now discards those buffered changes. A four-second timer stops the test loop even without EOF.

A reload from a named pipe without a writer exceeded a three-second test deadline.
The compositor now rejects that file without blocking. The previous region remains available through IPC.
The same watcher received the following successful reload.
Private socket tests truncated a screenshot before its final chunk and again before its last byte.
The CLI now returns an error with empty stdout. The screenshot tool creates no file and sends no notification.
Incomplete query and watch lines also fail. Complete images still pass unchanged.

## Timeout probes through `7329dc7`

These Linux checks used private sockets, test processes and isolated buses at idle priority.
They reproduce individual stalls. The original login and portal timeouts lack enough evidence to identify their causes.

| Probe | Earlier result | Result after correction |
| --- | --- | --- |
| Full Unix socket queue | The control connection still waited after four seconds. | Control and nested parent connections have separate two-second limits. |
| Fragmented control command | The server accepted the command after 2.46 seconds. | It closed the stream after 2.05 seconds. |
| Slow screenshot fragments | The CLI accepted a transfer lasting 5.62 seconds. | It rejected the transfer after about five seconds with empty stdout. |
| Stalled reader of a 2 MiB snapshot | A partial write restarted the timer. The worker waited 4.08 seconds. | The three IPC tests finished together in 2.05 seconds. |
| Idle status reader closed | The watch still waited after three seconds. | It exited in under 10 ms without another event. |
| Parent registry bookkeeping | Eight consecutive nested launches failed after a display ID deletion. | All 16 reruns passed after handling transient reads. |
| Inherited logout error pipe | Session exit took 4.21 seconds. | It took 0.23 seconds and preserved exit status 7. |
| Silent system bus | Startup still waited after 4.2 seconds. | The power watch started in 2.11 seconds. The handshake socket closed. |
| Session bus paused after connection | DisplayConfig registration still waited after 4.42 seconds. | It failed in 2.01 seconds. The resumed bus had no late owner. |

The current partial-write regression uses a small socket buffer and a 30 ms budget.
It drains the peer after the first partial write. The expired message stops and a fresh message succeeds.
An idle watch remained connected for 5.5 seconds without measurable CPU ticks and then reported a workspace change.
The release compositor opened and closed 320 watches in 68 ms and returned to one thread and 15 descriptors.
With 32 simultaneous watches it rejected a further query. Closing those watches restored normal queries.
Replacing the control socket ended the settings subscription even without another notification.

Two simultaneous silent buses still produced all 27 panel reports in 2.14 seconds with a warning for each bus.
The silent system bus test reads the initial NUL separately from the D-Bus authentication line.
It accepts fragmented reads within two seconds and checks for EOF after cancellation.
The login fixture also checked a delayed session bus connection. The power watch continued without DisplayConfig.
When the bus resumed, the background attempt finished without advertising a service.
Private login and portal tests passed together in eight consecutive fresh environments.

The first clean run at `8a1bdda` stopped with status 1 when GLib dispatched an earlier bus disconnection.
Running the display name conflict test immediately before the GSettings test reproduced the exit.
A minimal dbus-python client reproduced the same exit after closing its private connection.
The bridge now disables automatic exit on disconnect. Both tests passed in the same order.
After the private session daemon stopped, the bridge delivered another power event and exited cleanly on socket removal.

The Linux drivers request a termination signal for private helpers if their spawning thread exits.
A test killed a sacrificial Python driver with a live compositor and watch connection.
The parent observed EOF and socket removal. A second test ended only the Rust thread that spawned the compositor.
The compositor previously survived the five-second check. It exited cleanly in 0.03 seconds after the change.

## Clean build on 2026-12-12

The following command used a fresh temporary target directory and the local dependency cache.
The first build took 6 minutes and 48 seconds alongside a low-priority release build.

```bash
env -u CARGO_TARGET_DIR CARGO_PROFILE_TEST_DEBUG=0 PICKLEDE_TEST_TIMEOUT=600s bash scripts/headless suite
```

| Cargo features | Passed | Failed | Ignored |
| --- | ---: | ---: | ---: |
| Default | 32 | 0 | 0 |
| native-drm | 35 | 0 | 0 |
| native-input | 33 | 0 | 0 |
| All features | 36 | 0 | 0 |

These counts include repeated tests across configurations. Each session harness counts as one Cargo test.
The local Ubuntu amd64 package was extracted into a temporary directory.
Its release executable passed the virtual seat test separately. The host received no package installation.
All 45 package names in its dependency fields existed in the local index.

## Regression run on 2026-12-12

The second run tested source commit `312d2c6` with the existing Cargo build cache.
Each profile used a private bus and ran tests serially.

```bash
CARGO_TARGET_DIR="$PWD/target" bash scripts/headless suite
```

| Cargo features | Passed | Failed | Ignored |
| --- | ---: | ---: | ---: |
| Default | 42 | 0 | 0 |
| native-drm | 45 | 0 | 0 |
| native-input | 43 | 0 | 0 |
| All features | 46 | 0 | 0 |

The 176 passes include repeated tests across profiles.
Regression coverage includes workspace pins, scratchpad transfers, surface output events and process groups after launcher exit.
The tests also cover region shortcuts, the placement menu, nested popups, tab headers and fullscreen panel visibility.
Clicking a disjoint window exits regional fullscreen while retaining the lock.

A private parent compositor hid its nested child until the lock request arrived.
The nested session withheld confirmation until the parent acknowledged its frame.
After the test locker exited, one replacement unlocked the session through the Wayland protocol.
A logind double checked inhibitor retention during a timeout. No host suspend occurred.

The all-features release was packaged as `picklede_0.1.0_amd64.deb`.
The extracted executable matched the stripped release. All three session helpers matched their sources.
The extracted executable passed the virtual seat test on Linux 6.8.0-155-generic.
The local package SHA-256 was `7c320a72b077a7763bab3b74d2cfef53ca7e2a67355909c6d4112d1d334a1640`.
Package timestamps can change this digest on another build.

Formatting and desktop entry validation passed. Clippy reported 21 warnings, including 19 collapsible conditionals.

## Workload and results

The measurements below used CPU 2, nice 19, one build job and serial tests on Linux x86-64.
They describe one run. Scheduling load, build profile and processor speed affect the results.

| Workload | Observation |
| --- | --- |
| Standalone server with one idle socket and one 1280×720 output | RSS stayed at 15,124 KiB and the open descriptor count stayed at 16. |
| Two seconds after a 180 ms startup allowance | The process accrued zero user and kernel ticks at 100 Hz. |
| Simulated key press and release through the seat to a Wayland client | Median 98.1 µs, p95 126.7 µs and maximum 200.1 µs. |

The idle test uses Linux process statistics. Zero measured ticks does not establish zero CPU use.
The input test warms up with 32 pairs and times 256 pairs with a monotonic clock.
It verifies both events after each client round trip and checks that window groups are released.
The test runs the client and server in the same process over a private socket.
It excludes physical device delays, screen refresh and application drawing.
The idle server excludes desktop services, plugins, nested presentation and XWayland.

### Repeat measurements on `312d2c6`

The same workload ran three times after the regression suite. Each row includes 256 timed input pairs.

| Run | Stable RSS (KiB) | File descriptors | CPU ticks in two seconds | Median (µs) | p95 (µs) | Maximum (µs) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 15,232 | 16 | 0 | 105.8 | 1,145.1 | 1,361.2 |
| 2 | 15,468 | 16 | 0 | 136.9 | 1,196.8 | 3,439.0 |
| 3 | 15,468 | 16 | 0 | 110.3 | 772.4 | 2,362.2 |

The p95 timings increased relative to the first sample. These runs did not control for background load.
They cannot identify the cause of the difference.

### Paired clocks on Linux

The follow-up used `CLOCK_THREAD_CPUTIME_ID` and a monotonic wall clock around each client round trip.
Both the client and server dispatch on the measured thread. Clock calls add some measurement overhead.
Each run uses 32 warmup pairs and 256 timed pairs on CPU 2 at nice 19.
The final column covers the 13 slowest elapsed times in each run.
It divides the sum of elapsed time outside the thread CPU clock by the sum of those elapsed times.

| Run | Wall median (µs) | Wall p95 (µs) | Thread median (µs) | Thread p95 (µs) | Off CPU in slowest pairs |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1 | 108.7 | 151.4 | 107.5 | 145.8 | 35.5% |
| 2 | 105.2 | 1,140.6 | 104.0 | 155.4 | 86.4% |
| 3 | 106.9 | 1,131.7 | 105.8 | 152.0 | 85.1% |

Thread CPU time stayed relatively stable across these three runs.
Time off CPU accounted for most of the slowest samples in runs 2 and 3.
The clocks cannot distinguish scheduler delays from blocking I/O or explain earlier runs without paired clocks.
The test keeps its low priority and has no timing threshold.

### Repeat measurements on `7329dc7`

Three serial runs used `bash scripts/headless measure` with the default debug profile and a cached target directory.
Each idle sample lasted 2.001 seconds. RSS stayed constant within each sample, with 16 descriptors and zero measured CPU ticks.
Each input run measured 256 pairs. The slowest 13 pairs spent 82.6% to 84.2% of their elapsed time off CPU.

| Run | RSS (KiB) | Wall median (µs) | Wall p95 (µs) | Thread p95 (µs) | Clipboard list (µs) |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1 | 15,260 | 150.3 | 1,212.4 | 211.4 | 250.8 |
| 2 | 15,448 | 113.5 | 1,185.5 | 190.8 | 1,291.4 |
| 3 | 15,496 | 139.7 | 1,187.9 | 200.7 | 254.5 |

### Clipboard preview workload

The debug workload creates four 4 MiB entries in a private compositor.
Each entry starts with 120 four-byte characters and ends in a distinct search marker.
Listing the four previews took 103.32 ms before limiting decoding and 0.25 ms afterward in two individual runs.
The timer covers listing and JSON encoding. It excludes IPC, data generation and the separate full-text search check.
The test verifies the last marker remains searchable and checks the full byte count.
It uses synthetic data and has no timing threshold.

## Capacity limits

- The nested presenter reuses two SHM buffers. It defers another submission if both are busy.
- A parent dispatch accepts at most 1,024 input events. Overflow closes the nested session to avoid stuck keys.
- Pointer routing tracks up to 32 simultaneous buttons. Releasing a grab clears held state.
- The native presenter uses two scanout buffers and waits for page flip confirmation.
- IPC accepts 32 concurrent connections, 32 queued messages and four pending replies per connection.
- A command occupies at most 8,192 bytes. A slow subscriber can reconnect for a fresh snapshot.
- Each capture session can retain four images. Pending Wayland frame requests do not occupy image slots.
- The compositor and CLI each limit one encoded screenshot to 16 MiB, including the final PNG chunk.
- A raw snapshot uses four bytes per pixel until encoding finishes or the worker cancels the request.
- Four virtual outputs can request frames together. Revocation invalidates old requests even after sharing restarts.
- Clipboard history retains at most 32 entries, 4 MiB each and 16 MiB overall.
- On Linux with glibc, removing at least 4 MiB through clear or stricter settings requests heap trimming.
  Library tracing confirmed three requests across a limit reduction, a clear and a switch to text only.
  Automatic eviction made no requests. The test checks that the active selection survives.
- X11 clipboard exports use at most four transfers. Large pastes wait for each 64 KiB chunk to be consumed.
- Destroying four waiting X11 windows closes all four Wayland writers within the test's one-second deadline.
- The next paste succeeds. A stalled X11 save also expires without adding a partial history entry.
- The clipboard handles 64 X11 events per dispatch. A 257-request test checks that the final reply arrives without further input.
- `bash scripts/headless x11` tests Wayland text, images, restored entries, focus loss, disabled history and separate primary selection.
- Each new X11 copy replaces the previous request window. Stale replies cannot complete a later transfer.
- X11 imports check the 4 MiB limit even without an incremental size hint. Truncated transfers never enter history.
- Private session-lock tests interrupt incoming and outgoing X11 transfers. They check access during lock and recovery after unlock.
- Old Wayland offers for X11 and restored copies cannot read bytes after focus loss, replacement or unlock.
- Switching windows within one client preserves its offer. An empty workspace denies requests from both sides.
- XWayland can associate a window before its first buffer arrives. A remap test verifies automatic focus after drawing.
- The same test switches to Wayland before drawing and checks that the late frame cannot reclaim clipboard access.
- The full-size workload retains six old Wayland offers through eviction and clearing to measure compositor memory use.
- Changing the X11 owner in the background cannot replace the saved foreground selection across a lock.
- The X11 manager waits for the final chunk before acknowledging a save. Canceled transfers and unsupported targets fail.
- The UTF-8 test checks both charset capitalizations with and without a space after the semicolon.
- Restoring identical text from those X11 targets offers all four spellings and keeps one history entry.
- With history disabled, disconnecting the Wayland source releases the X11 selection after pending pastes finish.
- A live 4 MiB Wayland paste into X11 matches every byte and leaves history empty.
- Private `wl-copy` and `xclip` checks covered one byte below, at and above 64 KiB and 4 MiB.
  Both 4 MiB plus one byte attempts failed without delivering partial data. The next valid paste succeeded each time.
- A private Xlib check paused a 4 MiB paste at the first chunk and stopped `wl-copy`.
  The receiver got every byte. Later `xclip` requests for `TARGETS` and `UTF8_STRING` failed as expected.
- Four concurrent IPC searches can share stored bytes. Each snapshot stays alive only during its search.
- A lock cancels pending history results and compositor clipboard transfers. Previously delivered bytes cannot be recalled.
- Configuration limits plugins to 16. The compositor tracks at most 256 direct application children and 256 launch groups.
- Linux keeps up to 256 empty stdin pipes for 30 seconds to match Wayland clients after launcher exit.
- Output count is bounded at four. These limits do not cap memory allocated by client applications.

## What the tests establish

The virtual seat test booted Linux 6.8.0-155-generic with vkms in a headless QEMU guest.
A real DRM lease, page flip, guest evdev devices, Wayland input and CRTC teardown passed.
The guest checks both inherited evdev descriptors for close-on-exec and nonblocking mode.
An additional test plugin counted its own evdev descriptors after launch.
It inherited two descriptors at `c11a14d` and none after the fix. Keyboard and pointer events still reached the Wayland client.
The tests do not establish physical GPU behavior, external lease provisioning, hotplug, VT switching or real device compatibility.

The private login test uses Sway's headless backend, Pixman and the packaged settings bridge.
It calls the display service over an isolated bus and checks a change from one to two outputs.
Another test saves two vertical outputs, switches temporarily to one and restarts the private desktop.
The settings service restores both outputs from the original file with mode 0600.
Waybar and Fuzzel render on a virtual output with hardware-dependent modules excluded.
Another package check drove Fuzzel 1.9.2 through its four placement menus on a private headless Sway seat.
The temporary application directory contained one entry for a wrapped `weston-simple-shm` client.
Escape cancelled launch. A second run preserved an argument containing spaces and placed the client on workspace 3.
The right half measured 640×720 at (640, 0).
Selecting `notes&docs` kept the fullscreen client at (430, 75) with size 610×480.
Unlocking expanded it to 1280×720. The right-half check used a temporary fixture.
The Linux interactive suite now repeats the custom-region check after the original launcher exits.
It waits for the launcher to be reaped before opening the Wayland connection.
Only the isolated test process adopts the detached client. No external desktop applications appear in its menu.
Waybar runs the packaged workspace helper against the private IPC socket.
The test checks panel pixels across workspace switches and sharing changes, including restoration of the original display.
A private StatusNotifierItem registers a tray icon and disconnects. The tray returns to its original pixels.
The virtual pointer clicks Waybar's workspace label. Fuzzel selects workspace 3 using the private keyboard.
Super+0 selects workspace 10. Super+1 restores the initial label pixels and active workspace.
Service doubles cover radio, audio, authentication, suspend sequencing and missing services.
The notification test ran with Ubuntu's Mako 1.8.0 extracted under a temporary directory.
It checked the shipped plugin command, replacement by notification ID and removal from the virtual display.
The private notification bus name disappeared when the test desktop exited.
The harness allows the bus to finish processing disconnects. It retries a missing portal owner during backend replacement.
The screenshot helper saved a 2560×720 desktop and a 4×1 selection spanning the two outputs.
The test validates PNG dimensions and private file permissions with scripted selection and notification helpers.
The real slurp client also selected a 200×80 region across two differently colored outputs.
The PNG matched the original pixels after the selection overlay closed.
Escape returned no coordinates. Both paths released the pointer and restored keyboard focus.
An application menu kept its grab below the selector and accepted pointer input again after selection.
Clicking outside the menu then dismissed it.
The private Sway suite also sends the packaged Print and Shift+Print shortcuts through the nested seat.
Dragging from (600, 100) to (700, 180) in the parent saved a 201×81 region across two virtual screens.
The region and full-screen PNG files matched direct captures. Escape produced no file or notification.
Cancellation and invalid regions produced no files or success notices.
Simulated disk exhaustion left the previous screenshot intact and removed the partial file.
Display settings tests cover failed writes, rejected configurations and failure to replace the saved layout.

The X11 shortcut test uses the login profile's layout, initial focus settings and Super+C binding.
It waits for XTerm to gain focus automatically and copies UTF-8 text followed by a PNG.
It sends Super+C through the virtual seat and waits for Fuzzel to appear.
Selecting the older entry replaces the image owner. An independent xclip request verifies the original text bytes.
When installed, wl-paste verifies the same bytes after its Wayland window gains focus.
The `e6d7ccb` package passed six consecutive runs with both clients.

The package passed all 14 interactive tests and all 78 session checks with a temporary Mako executable.
A separate harness ran all 22 private XWayland tests against the extracted executable.
Two additional tabbed sessions checked 32 text and PNG transfers with automatic focus and no IPC focus commands.
GTK 3, GTK 4, Qt 5 and Qt 6 X11 clients exchanged text and PNG images with wl-clipboard.
GTK stored text and images immediately before exiting. Both remained available after exit.
The GTK 4 client offered a `GdkTexture` so X11 clients could request `image/png`.
The test verified text and three images after the client completed `store_async` and exited.
An additional 538,655-byte JPEG matched in both directions and after restoration.
Stopping the private XWayland server removed its windows. Wayland could paste the imported text and make another copy.

The wl-clipboard test uses a separate runtime directory. It explicitly focuses each temporary helper window via IPC.
It copies, searches, restores and pastes multiline UTF-8 text and a PNG from the test compositor.
After restoration it requests the original UTF-8 type, plain text and `UTF8_STRING` and compares the bytes.
The interactive test opens the clipboard menu while the active selection contains a PNG.
The private keyboard sends Super+C and Escape before the search test. The PNG remains unchanged.
The sample contains an embedded NUL byte. Fuzzel displays a visible symbol in its place.
The test compares the restored bytes with the original, including the NUL.
Cancelling full-text search preserves the PNG. A second search finds a suffix beyond the visible preview.
The test selects that match and checks the complete text with wl-paste.
Interactive authentication, actual suspend, physical power management and a login-manager installation require separate testing.
A lock inside a nested window only protects PickleDE content.

The stream test uses a private PipeWire daemon with no hardware providers, a portal frontend double and the wlr backend.
A GStreamer receiver checks every pixel of a 1280×720 raw frame.
With swaybg installed, the first output is red and the selected second output is blue.
Without swaybg the test checks a black frame on the only output.
The test revokes access while the receiver runs. It checks node removal and replacement of the backend bus owner.
On Ubuntu, xdg-desktop-portal-wlr 0.7.1-1build2 sent success followed by an extra `UnknownMethod` reply.
A private bus trace showed identical reply serials for each pair during `CreateSession`, `SelectSources` and `Start`.
The bus rejected the duplicate replies. The successful calls returned a working stream.
The backend sends its output list to a scripted chooser. A declined request leaves the private graph unchanged.
The next request checks the selected output's position, dimensions and pixels.
After the receiver exits, the test verifies that only the original nodes remain.
A new stream survives an unchanged output configuration and a rejected output count.
Changing the display dimensions removes the stream, replaces the backend and clears the sharing indicator.
When installed, the real desktop portal then takes over the frontend name on the same isolated bus.
It reads the packaged ScreenCast selection and uses the wlr backend for a new request.
The test checks the public response signals and the peer of the file descriptor returned by `OpenPipeWireRemote`.
The public session requests process-lifetime selection only. Closing the session removes its stream node.
The installed portal 1.18.4 also received duplicate replies from wlr 0.7.1. The private bus rejected those duplicates.
The private bus has no RealtimeKit service. The scripted cancellation can produce a missing-output diagnostic.
An isolated test runs the default chooser command `slurp -f %o -or` with a virtual pointer and keyboard.
Clicking the second monitor returns `HEADLESS-2`. Escape cancels without selecting a monitor.
A fresh chooser also accepted a second click at the same location without any intervening pointer motion.
A separate package check replaced the scripted chooser with the wlr backend's default command.
It ran nested under headless Sway with Pixman. A temporary helper used only the private host's verified socket.
Escape declined the first request without creating a PipeWire node. A right click selected an output in this version.
Selecting the second output delivered the expected blue frame. Revocation and resizing removed the nodes.
The public portal also returned the selected monitor position and a connection to the private PipeWire instance.
This manual headless check used temporary test code outside the regular suite.
Two runs timed out during output selection before resizing. The exact cause remains unknown.
An isolated chooser that exited immediately reproduced a misleading wait for a missing overlay.
The interactive harness now processes D-Bus replies while checking the overlay on each display.
It gives the request, input, dismissal and response one four-second deadline.
An early response reports its code and stage before the test sends any input.
The final fixture kept the same virtual input devices and monitored an image strip across both displays.
It checked that the chooser disappeared after each selection. Five consecutive runs passed with the packaged executable.
The Linux suite now includes an automated run with the real chooser under a private headless Sway host.
It uses the packaged Super+Shift+P binding during active capture.
The test waits for the permission flag to clear, the stream node to disappear and the backend to restart.
It cancels the session menu once and verifies that sharing stays disabled.
It opens the menu again and selects Allow sharing before the next request.

At `83b4cee`, the native-input run failed during private Sway startup and again during session menu dismissal.
The first failure lacked a child status. The second followed Escape, before the next SelectSources request.
All five interactive checks passed on an isolated rerun before further changes.
These failures did not establish the cause of the earlier selection timeouts.
The host check now probes the socket on waking and distinguishes child exit from socket timeout.
On failure, the harness reports the longest poll gap or the timing of each input round trip.
The menu check rejects transient blank frames and requires a row from the packaged Fuzzel palette.
The test confirms both original backgrounds before opening the menu and after dismissal.
Each readiness poll passes the remaining time to its commands and rejects late success.
A simulated 4.1-second response previously passed the four-second check.
After the full suite, two more native-input runs passed all five interactive tests each.

The test submits the backend request asynchronously and checks a strip on each output before sending input.
Both halves now come from a single 2560-pixel scanline to prevent combining different frames.
Alternating one-sided changes do not trigger input. Five consecutive private chooser runs passed with this check.
The test checks that both strips return to their original pixels after the chooser closes.
It also removes and restores the second output without moving the pointer.
Before the fix, the pointer stayed at x=1279 and selected the first output after restoration.
The nested host now retains the original pointer position and scales it to the current desktop.
This wrong-output regression was reproducible. The earlier timeouts did not include enough information to attribute them to it.
Two Wayland clients also reproduced a lost first click after pointer leave without a button release.
The nested compositor now cancels the stale grab and keeps keyboard focus until a new click.
Browser prompts remain unverified.
The SHM-only backend supplies both format identifiers for [the xdpw 0.7.1 startup check](https://github.com/emersion/xdg-desktop-portal-wlr/blob/v0.7.1/src/screencast/screencast.c#L176-L193).
It exposes no DMA-BUF allocator. Only the configured portal process sees screencopy.

XWayland tests exercise a synthetic Steam launcher, transient dialog and game identifier.
XKB may warn about unavailable multimedia key names. The child can report a closed connection during compositor shutdown.
A temporary launcher started a separate process session and exited before the Wayland client connected.
The private keyboard opens both packaged launch menus with Super+D and Super+Shift+D.
Escape dismisses each menu without starting the test application.
Originally the window appeared unlocked on workspace 1. The updated build restored the lock on workspace 3.
The fullscreen client stayed within its 610×480 region until explicitly unlocked.
Regression tests cover output removal while waiting and a second client after unlocking and moving the group.
One check keeps the output lock between windows from a running launch despite a conflicting rule.
Another follows a live launcher above a nested process group without stopping at its leader.
Actual Steam, GPU-accelerated games and detached clients that replace stdin remain unverified.
See [settings integration](settings.md) for GNOME panel coverage and limitations.

All 27 panel launch entries on the Ubuntu 24.04 test host matched the packaged inventory.
All 25 external panel provider packages were present in the local APT index.
The package test checks dependency metadata. It does not install providers or assert full GNOME Shell compatibility.

</details>

## Native greeter acceptance

Run `scripts/verify-greeter --fixture --all` on the private Wayland seat.
See [the greeter verification contract](greeter.md#automated-acceptance) for evidence, candidate staging and physical gates.
