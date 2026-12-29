# Application checks on PickleDE

## Reproduce the private session

The checks on 2026-12-29 used the virtual seat in `scripts/test-apps` with the development
compositor and the package entry points under a disposable root. Start from the
`applications` mode in `scripts/headless`. Add read-only bindings for each tested program,
its data and desktop file inside that sandbox. Use the existing test keyboard, pointer,
compositor queries and screenshots. Generate the input files under the temporary home.
Keep the session bus, PID and mount namespaces, network isolation and software renderer.
The seat is 1920 × 1080, pinned to one CPU at nice 19. Neither DISPLAY nor a physical
device is available. XWayland is disabled. The desktop runs without GNOME Shell, GNOME
Session, Mutter, GNOME Settings Daemon or GNOME Control Center.

Each pair below is the first launch in a fresh home followed by another launch there.
Filesystem caches can already be warm. Timings include the readiness probe and scheduling
delays. Idle PSS follows a settling interval. Peak is sampled about every 40 ms. All memory
values are KiB. Do not compare these small samples directly with optimized release runs.
See [desktop and app benchmarks](performance.md) for the baseline and
[validation](validation.md) for the tested revisions.

| Provider and readiness condition | Map ms | Usable ms | Idle PSS | Sampled peak PSS | Exit ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| gedit 46.2, Python keywords painted | 652 / 647 | 974 / 929 | 50,373 / 54,514 | 58,508 / 62,786 | 122 / 120 |
| Evince 46.3.1, first PDF page painted | 1,034 / 635 | 1,423 / 1,658 | 55,843 / 55,644 | 68,178 / 68,252 | 67 / 224 |
| LibreOffice Writer 25.2.2.2, copied saved paragraph | 2,989 / 2,013 | 4,995 / 4,026 | 372,552 / 364,992 | 396,024 / 388,791 | 442 / 298 |
| LibreOffice Calc 25.2.2.2, copied first cell as PNG | 847 / 1,843 | 4,193 / 5,398 | 321,389 / 319,193 | 340,645 / 342,253 | 345 / 305 |
| mpv 0.37.0, red first frame painted | 592 / 591 | 650 / 620 | 129,372 / 117,223 | 151,230 / 138,277 | 86 / 89 |

## Text editing and input

Keep gedit 46.2 as an editor option. Use GTK 3.24.41, libgedit-gtksourceview 299.0.4 and
Fcitx5 5.1.7 with the Cangjie 3 table. Configure the private seat's `input-method` plugin
as `auto`, select `fcitx5` in the disposable preferences, then reload. The GTK client used
`GTK_IM_MODULE=wayland`. No X input method was needed.

1. Open a Python file with a function returning the string `daffodil`. Use Ctrl + F,
   enter that word, press Enter and copy. Both runs produced exactly the selected word.
2. At the end of the document, enter `x`, Ctrl + Space, `a`, Space, Ctrl + Space and `x`.
   Save, reopen and inspect the bytes. Each save added `x日x`. The selected engine changed
   from `keyboard-us` to `cangjie3` and back.
3. Change only `org.gnome.gedit.preferences.editor scheme` from `cobalt` to `classic`.
   Cobalt painted the background, keyword and string as `#001b33`, `#ff9d00` and
   `#3ad900`. Classic restored a white background. PickleDE's Cinder profile stayed
   byte-for-byte identical.
4. Ctrl + W closed the document and left the editor window open. Ctrl + Q closed it and
   gedit exited. Fcitx5 used 27,297 / 27,301 KiB separately after editing. Switching
   input methods off and reloading restored the same four desktop processes.

The private bus intentionally lacked the settings portal. Fcitx5 logged the missing
service. GTK also logged a widget-event diagnostic during an initial search trial.
Use the saved file and clipboard checks above to verify actual input.

## Documents and printing

Keep Evince 46.3.1. Create a two-page PDF with Cairo, a 500 × 680 point page and a
`#135987` rectangle over the first 235 points on both pages. Put “First page” and
“daffodil” on separate pages. Run `evince report.pdf` and check the native app ID, page
pixels and page indicator. Ctrl + plus enlarged the marker from 1,333 to 1,600 pixels.
Ctrl + F found “daffodil” on page 2. Select All and Copy returned text from both pages.

For printing, expose only CUPS 2.4.7 and its clients inside the private app sandbox.
Run `cupsd -f` with custom `-s` and `-c` files. Put ServerRoot, StateDir, RequestRoot,
TempDir and CacheDir under the disposable home. Listen only on a Unix socket there,
point CUPS_SERVER at that socket and retain job files for the duration of the check.
With no host sockets, devices or network available, use a temporary raw queue named
OfficeTest with a null sink. Raw queues are deprecated. They serve only to examine a
print job here. In Evince choose Ctrl + P, OfficeTest, All Pages, then Print. The scheduler
logged completion and `lpstat -W completed -o OfficeTest` listed the job. `pdftotext`
read both expected pages from the spooled PDF. No physical print, device discovery,
color profile or printer-specific filter was exercised.

**Preview remains partially verified.** `evince-previewer report.pdf` opened a native
window and painted a 1,333-pixel marker. The Print dialog’s Preview button closed the
dialog without displaying a preview. A diagnostic run of the packaged helper reported
`EPERM` during child launch under isolation. No security restrictions were relaxed.
Recheck the button in a separate test login. The private bus lacked the optional
Evince document registration daemon and colord. These warnings did not prevent search,
copy or spooling.

## Open With

From Pickle FM, press Ctrl + O on a PDF and on a text file. Select Document Viewer
and gedit respectively. Both opened the chosen files and copied their actual contents.
Both exited on closing the final window. Neither MIME list changed.

The PDF handler used its desktop command. gedit's desktop entry instead requests D-Bus
activation. The activation test exposed just the packaged `org.gnome.gedit.service` file
to the private bus. PickleDE's settings bridge published the Wayland display there.
Removing that service entry while retaining the desktop file produced a visible
“Could not start the application” message. No second launch was attempted.

## Office documents

Retain the user's preferred office suite. The versioned `libreoffice25.2` launcher found
its GTK front end with the private Wayland environment. Start with a separate
`-env:UserInstallation=file:///…` under the temporary home, no restore, splash screen,
first-start wizard or tip of the day. Alternate Writer, Calc, Writer, Calc. Only the
first Writer launch creates the suite profile. The readiness probes allow 1.9 s for
painting after mapping. They include keyboard delays and clipboard transfer. The memory
columns cover `soffice.bin` after the edit. Its launcher used roughly another 0.8 MiB.
The suite logged a Python prefix warning. Macros and scripting were outside the check.

* In an ODT containing “PickleDE office test”, select all and copy. Move to the end,
  append “ edited” and save. Close with Ctrl + Q, open again and copy the first edit.
  Repeat the edit. The saved paragraph retained the original text with two additions.
* In an ODS with 25 in A1 and 17 in B1, move to C1 and type `=A1+B1`. Reopen and
  change C1 to `=A1+B1+1`. After each Ctrl + S, inspect `content.xml` in the new ZIP.
  The formulas referenced both cells and the cached results were 42 and 43. Both
  programs mapped native windows and left the original four desktop processes on exit.

**Spreadsheet clipboard.** With Keep images enabled, copying A1 put a 465-byte PNG
in history. While Calc still owned the selection, Ctrl + V in a second, native GTK 3
text entry pasted `25`. Turning off Keep images in the temporary desktop settings and
reloading removed the stored image. Copy B1 and close Calc. The history retained `17`.
Do not infer a lost text transfer solely from the history's image preview.

## Web browser

Firefox 162.0.2 mapped a native `firefox` window without an X display. Use a fresh
profile, `--offline --no-remote --profile`, `MOZ_ENABLE_WAYLAND=1` and a local HTML
file titled “PickleDE Local” with a solid blue background. Disable the default-browser
prompt and first-run welcome tabs in the disposable profile. The title appeared after
4,779 ms. Nine Firefox processes used 447,500 KiB four seconds later. The first-run
terms dialog covered the page. No terms were accepted. Escape and Alt + F4 did not
exit that prompt in an earlier trial. PickleDE's `close` command exited Firefox with
status 0 in 703 ms and left no browser process. Check page rendering, links, copy and
Back in a permitted test profile before treating this as a full browser pass.

For an independent engine check, run the packaged WebKitGTK 6.0 MiniBrowser 2.52.6
with its nested sandbox, xdg-dbus-proxy and empty private sysfs directories. Open
a blue local HTML document with an autofocus link to a red second page. Both launches
painted the first page, copied “Paper Birch” with Ctrl + A then Ctrl + C and activated
the link with Enter. Alt + Left did not return to the first page. Clicking Back did.
The two windows mapped in 2,278 / 515 ms and painted in 4,218 / 1,145 ms. Combined
PSS across MiniBrowser, WebKit workers, proxy and sandbox processes was 351,767 / 338,684 KiB
0.8 s after painting. Exit took 107 / 111 ms and left no workers. The accessibility
bus was absent. This is an engine check. It does not set a default browser.

## Portal file opening

Expose the packaged D-Bus service entries for xdg-desktop-portal 1.18.4, its permission
store and the GTK backend 1.15.1 to the private session bus. Include the PickleDE
portal configuration and only `gtk.portal`. Use the installed private prefix in the
bus's PATH and XDG_DATA_DIRS. None of these three names had an owner after login.
Reading `org.freedesktop.appearance/color-scheme` via the Settings portal activated
all three and returned 0 in 176 ms.

Set `image/png=org.picklede.Pic.desktop;` in the temporary PickleDE MIME list. Pass an
open, read-only file descriptor for a 420 × 240 PNG named `test picture.png` to
`org.freedesktop.portal.OpenURI.OpenFile` with `ask=false`. Both Response codes were 0.
Pickle Pic painted the expected center color in 261 / 253 ms. Ctrl + Shift + C returned
the exact path. The picture and the MIME list stayed byte-identical after both exits.
After the viewer closed, the shared desktop portal, store and GTK backend used 4,365,
657 and 10,153 KiB. The viewer left no process. A separate check with three manually
started private services also opened a full 1080p screenshot twice.

The private desktop had no system bus, RealtimeKit or PipeWire server. GTK logged a
Wayland disconnect when the seat ended. This checks local file opening. Document
exports for confined apps and the screencast protocol need separate tests.

## Media

mpv 0.37.0 selected its native `wlshm` output after software OpenGL and DRM probes
found no usable GPU. Encode a silent 320 × 180 H.264 MP4 at 10 fps, four seconds of
red followed by four seconds of blue, YUV420p and a keyframe every second. Open with
`mpv --no-config --no-audio --pause --keep-open -- "test video.mp4"`. Right sought to
5 s and changed the center pixel from `#fe0000` to `#0100ff`. F filled 1920 × 1080.
Left returned to red, Space played through the color change, and Space, F and Q paused,
restored and exited. Both trials returned to the original desktop processes.
An initial stream with no second keyframe sought to the end. Use the stated GOP for
reproduction. The memory measurement is for paused video. Hardware acceleration,
audio routing, remote streams and sustained playback at larger sizes need separate checks.

## Scanner

Use only SANE 1.2.1's virtual scanner in a private `SANE_CONFIG_DIR`, with `test`
as the sole entry in `dll.conf` and `number_of_devices 1` in `test.conf`. `scanimage -L`
listed only `test:0`. Scan a 25 mm square at 75 dpi using Color and the “Color pattern”
test picture. PNG output took 7 ms, decoded to 73 × 73 pixels, opened in Pickle Pic and
remained byte-identical. An empty backend list gave “no SANE devices found”, exit 1
and no image data. The GUI scanner front end and physical devices remain unverified.

## Remote desktop clients

Remmina 1.4.43 with RDP and VNC plugins opened from the application picker via
`remmina-file-wrapper`. Run `remmina --new`, inspect the empty editor, cancel and
verify no connection file was created. With the default tray icon, closing the window
left Remmina and its shell wrapper running in both trials. The desktop entry’s Quit
action (`remmina --quit`) returned 1 even though both processes exited. The private
session had no secret service. GTK and libsecret logged warnings.

In a fresh home, set `disable_tray_icon=true` in the `[remmina_pref]` group under
`$XDG_CONFIG_HOME/remmina/remmina.pref`. Repeat twice. Native windows mapped in
420 / 461 ms, Remmina used 43,990 / 43,805 KiB idle, and both closures returned to
the same four desktop processes in 277 / 294 ms including a 200 ms wait. Leave this
choice with the user. Do not autostart the client or change existing profiles.

The installed `wlfreerdp3 /version` reported 3.33.1 and warned that this client is
deprecated. It is an optional candidate. No credentials, host, connection, remote
display window or remote-desktop server were used.
