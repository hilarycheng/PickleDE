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
