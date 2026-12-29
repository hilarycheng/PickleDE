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
