#!/usr/bin/env bash
# Start an isolated 1920x1080 PickleDE preview on the current Wayland session.
set -euo pipefail
umask 077

repo=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
binary="$repo/target/release/picklede"
parent_display=${WAYLAND_DISPLAY:?Run this script from a Wayland session}
host_runtime=${XDG_RUNTIME_DIR:?XDG_RUNTIME_DIR is required}
case "$parent_display" in
  /*) ;;
  *) parent_display="$host_runtime/$parent_display" ;;
esac
[ -S "$parent_display" ] || { printf 'Parent Wayland socket unavailable\n' >&2; exit 1; }
[ -x "$binary" ] || { printf 'Build the release binary first: cargo build --release --locked\n' >&2; exit 1; }
for command in dbus-run-session waybar fuzzel weston-terminal gedit python3 setpriv timeout; do
  command -v "$command" >/dev/null || { printf 'Required command unavailable: %s\n' "$command" >&2; exit 1; }
done
waybar_bin=$(command -v waybar)
private=0
if [[ ${1:-} == --private-session ]]; then private=1; shift; fi
fullscreen=0
desktop=0
for option in "$@"; do
  case "$option" in
    --fullscreen) fullscreen=1 ;;
    --desktop) desktop=1 ;;
    *) printf 'Usage: %s [--desktop] [--fullscreen]\n' "$0" >&2; exit 2 ;;
  esac
done
# Keep the initial clients and programs launched from Waybar on one private bus.
if (( !private )); then
  exec dbus-run-session --config-file="$repo/tests/session-bus.conf" -- \
    bash "$repo/scripts/picklede-preview-1080p.sh" --private-session "$@"
fi

live=$(mktemp -d /tmp/picklede-interactive.XXXXXXXX)
chmod 700 "$live"
mkdir -p "$live"/{runtime,tmp,home/config/picklede,home/.local/share,home/.cache,home/.local/state,share/bin}
runtime="$live/runtime"
bin="$live/share/bin"
config="$live/home/config/picklede"
children=()
session_pid=
cleanup() {
  trap - EXIT INT TERM HUP
  if [ -n "$session_pid" ]; then
    kill -TERM "$session_pid" 2>/dev/null || true
    for _ in {1..30}; do
      kill -0 "$session_pid" 2>/dev/null || break
      sleep 0.1
    done
  fi
  for pid in "${children[@]}"; do
    kill -TERM "$pid" 2>/dev/null || true
  done
  for pid in "${children[@]}"; do
    wait "$pid" 2>/dev/null || true
  done
  [ -z "$session_pid" ] || wait "$session_pid" 2>/dev/null || true
  rm -rf -- "$live"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM HUP

ln -s "$repo/target/release/picklede" "$bin/picklede"
ln -s "$repo/session/picklede-tools" "$bin/picklede-tools"
ln -s "$repo/session/picklede-preferences" "$bin/picklede-preferences"
if [[ -f "$repo/session/waybar-tooltips.c" ]]; then
  sh "$repo/scripts/build-waybar-module" "$live/share"
fi
if [[ -f "$repo/session/task-manager.c" ]]; then
  sh "$repo/scripts/build-task-manager" "$live/share"
fi
cp "$repo/session/style.css" "$config/style.css"
cp "$repo/session/fuzzel.ini" "$config/fuzzel.ini"
cp "$repo/session/waybar.json" "$config/waybar.json"
cat > "$live/welcome-shell" <<'EOF'
#!/bin/sh
printf '\nPickleDE 1920x1080 preview\n'
printf 'Click a tile to focus it. Use the Waybar gear for layouts, themes and applets.\n'
printf 'Use Super+D to launch an app. Press Super+Shift+Q to close the preview.\n\n'
exec /bin/bash --noprofile --norc -i
EOF
cat > "$bin/picklede-terminal" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
live=${PICKLEDE_PREVIEW_DIR:?}
shell=
trap '[ -z "$shell" ] || rm -f -- "$shell"' EXIT
if [[ ${1:-} == -e ]]; then
  shift
  (( $# > 0 )) || exit 2
  shell=$(mktemp "$live/terminal-shell.XXXXXXXX")
  {
    printf '#!/usr/bin/env bash\nexec'
    printf ' %q' "$@"
    printf '\n'
  } > "$shell"
  chmod 700 "$shell"
  /usr/bin/weston-terminal --shell="$shell"
else
  exec /usr/bin/weston-terminal --shell="$live/welcome-shell"
fi
EOF
chmod 700 "$live/welcome-shell" "$bin/picklede-terminal"
export PICKLEDE_PREVIEW_DIR="$live"
sed -i "s|^terminal=.*$|terminal=$bin/picklede-terminal -e|" "$config/fuzzel.ini"
mkdir -p "$live/home/.local/share/applications"
cp "$repo/session/org.picklede.Preferences.desktop" "$live/home/.local/share/applications/"
if [[ -x "$bin/picklede-task-manager" ]]; then
  cp "$repo/session/org.picklede.TaskManager.desktop" "$live/home/.local/share/applications/"
fi
cat > "$live/home/.local/share/applications/picklede-terminal.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=Terminal
Exec=/usr/bin/weston-terminal
Icon=utilities-terminal
Categories=System;TerminalEmulator;
EOF
cat > "$live/home/.local/share/applications/picklede-editor.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=Text Editor
Exec=/usr/bin/gedit --standalone
Icon=accessories-text-editor
Categories=Utility;TextEditor;
EOF
cat > "$live/home/Welcome.md" <<'EOF'
PickleDE · Wayland preview
=========================

Super + D              Open the Fuzzel application launcher
Super + Tab            Find an open window on any workspace
Super + Shift + D      Choose a workspace and placement before launch
Super + Return         Open a terminal
Super + Alt + Space    Open PickleDE Settings
Super + Ctrl + Shift + Space    Choose a theme
Super + Space          Switch to the next window
Super + W / E          Use tabs / horizontal tiles
Super + Shift + Escape Open the preview menu
Super + Shift + Q      Close this preview

This private preview uses one virtual 1920×1080 output.
Applications and settings are stored in a temporary HOME.
EOF
cat > "$live/stop-preview" <<'EOF'
#!/bin/sh
[ "${PICKLEDE_PREVIEW_PID:-}" ] || exit 1
exec /bin/kill -TERM "$PICKLEDE_PREVIEW_PID"
EOF
chmod 700 "$live/stop-preview"
cat > "$bin/picklede-preview-power" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
choice=$(printf 'Close this preview\nKeep running\n' |
  fuzzel --config="${PICKLEDE_FUZZEL_CONFIG:-$XDG_CONFIG_HOME/picklede/fuzzel.ini}" --dmenu --prompt='Preview > ')
if [[ $choice == 'Close this preview' ]]; then
  exec "$PICKLEDE_PREVIEW_DIR/stop-preview"
fi
EOF
chmod 700 "$bin/picklede-preview-power"

/usr/bin/python3 -B - "$config" "$live/stop-preview" "$bin" "$waybar_bin" <<'PY'
import json, pathlib, shlex, sys
config, stop, bin_dir = map(pathlib.Path, sys.argv[1:4])
waybar_bin = pathlib.Path(sys.argv[4])
text = 'default_layout = "horizontal"\ntab_height = 20\nfocus_on_map = true\nxwayland = false\nhalf_screen_regions = true\n'
bindings = {
    "Super+Return": f"exec {bin_dir / 'picklede-terminal'}",
    "Super+d": "launcher",
    "Super+Tab": "exec picklede-tools windows",
    "Alt+Tab": "switch next",
    "Alt+Shift+Tab": "switch previous",
    "Super+Shift+d": "exec picklede-tools place",
    "Super+c": "exec picklede-tools clipboard",
    "Super+comma": "exec picklede-tools settings",
    "Super+Alt+space": "preferences",
    "Super+Ctrl+space": "preferences",
    "Super+Ctrl+Shift+space": "exec picklede-preferences --theme",
    "Super+Shift+Escape": "exec picklede-preview-power",
    "Super+Shift+q": f"exec {stop}",
    "Print": "exec picklede-tools screen",
    "Shift+Print": "exec picklede-tools region",
}
if (bin_dir / 'picklede-task-manager').is_file():
    text += '\n[[rules]]\napp_id = "org.picklede.TaskManager"\nfloating = true\nfloating_size = [1040, 680]\n'
    bindings["Ctrl+Shift+Escape"] = "exec picklede-tools tasks"
text += '\n[[rules]]\napp_id = "org.picklede.Welcome"\nfloating = true\nfloating_size = [800, 560]\n'
text += '\n[bindings]\n'
for key, value in bindings.items():
    text += f'{json.dumps(key)} = {json.dumps(value)}\n'
waybar = json.loads((config / "waybar.json").read_text())
waybar["modules-right"] = [m for m in waybar["modules-right"] if m not in ("network", "bluetooth", "pulseaudio")]
waybar["custom/start"]["tooltip"] = False
waybar["custom/power"]["on-click"] = "picklede-preview-power"
command = " ".join(map(shlex.quote, (str(waybar_bin), "-c", str(config / "waybar.json"),
                                     "-s", str(config / "style.css"))))
text += "\n[plugins]\nbar = " + json.dumps(command) + "\n"
text += 'wallpaper = "picklede-preferences --wallpaper"\n'
(config / "config.toml").write_text(text)
(config / "waybar.json").write_text(json.dumps(waybar, indent=2) + "\n")
PY

export HOME="$live/home"
export TMPDIR="$live/tmp"
export XDG_RUNTIME_DIR="$runtime"
export XDG_CONFIG_HOME="$live/home/config"
export XDG_CACHE_HOME="$live/home/.cache"
export XDG_DATA_HOME="$live/home/.local/share"
export XDG_STATE_HOME="$live/home/.local/state"
export XDG_DATA_DIRS="$live/share:/usr/local/share:/usr/share"
export XDG_CURRENT_DESKTOP=PickleDE XDG_SESSION_DESKTOP=PickleDE XDG_SESSION_TYPE=wayland
export DESKTOP_SESSION=PickleDE
export WAYLAND_DISPLAY="$parent_display"
unset I3SOCK XAUTHORITY DESKTOP_STARTUP_ID XDG_ACTIVATION_TOKEN
unset DISPLAY WAYLAND_SOCKET SWAYSOCK PICKLEDE_AUTOSTART PICKLEDE_FUZZEL_CONFIG
export DBUS_SYSTEM_BUS_ADDRESS="unix:path=$live/no-system-bus"
unset GTK_THEME XCURSOR_THEME XCURSOR_SIZE
export GDK_BACKEND=wayland GDK_DEBUG=no-portals GSETTINGS_BACKEND=keyfile
export GIO_USE_VFS=local GSK_RENDERER=cairo GTK_A11Y=none NO_AT_BRIDGE=1
export GIO_USE_VOLUME_MONITOR=unix
export QT_QPA_PLATFORM=wayland LIBGL_ALWAYS_SOFTWARE=1
export LANG=C.UTF-8 TZ=Asia/Hong_Kong
export PICKLEDE_OUTPUT_SIZE=1920x1080
export PATH="$bin:/usr/local/bin:/usr/bin:/bin"
cd -- "$HOME"

if (( desktop )); then
  bash "$repo/scripts/low-priority" /usr/bin/python3 -B - "$bin/picklede-preferences" <<'PY'
import os, pathlib, runpy, sys
prefs = runpy.run_path(sys.argv[1])
if prefs["ROOT"].resolve() != pathlib.Path(os.environ["PICKLEDE_PREVIEW_DIR"]) / "home/config/picklede":
    raise SystemExit("Expected a private preview profile")
prefs["write_options"]({"theme": "Cinder", "panel": {"height": 40, "font_size": 14, "icon_size": 18,
                        "icons": "both", "launcher_icon": "diamond", "shortcuts": "color"}})
PY
fi

printf 'Starting PickleDE on the current Wayland display. Press Super+Shift+Q to exit.\n'
export PICKLEDE_SESSION=0
(
  export PICKLEDE_PREVIEW_PID=$BASHPID
  export PICKLEDE_PREVIEW_FULLSCREEN=$fullscreen
  exec bash "$repo/scripts/low-priority" "$binary" --serve --nested --config "$config/config.toml"
) &
session_pid=$!

for _ in {1..120}; do
  kill -0 "$session_pid" 2>/dev/null || { wait "$session_pid"; exit 1; }
  if compgen -G "$runtime/picklede-*.ctl" >/dev/null; then
    break
  fi
  sleep 0.1
done
control=$(compgen -G "$runtime/picklede-*.ctl" | head -n 1 || true)
[ -S "$control" ] || { printf 'PickleDE control socket did not appear\n' >&2; exit 1; }
socket_name=${control##*/}
socket_name=${socket_name%.ctl}

export WAYLAND_DISPLAY="$socket_name"
if (( desktop )); then
  wait "$session_pid"
  session_pid=
  exit 0
fi
spawn() {
  bash "$repo/scripts/low-priority" /usr/bin/setpriv --pdeathsig TERM -- "$@" &
  children+=("$!")
}
spawn /usr/bin/gedit --standalone "$live/home/Welcome.md"
# GTK can finish mapping after Weston Terminal and steal its initial focus.
# Wait for the welcome tile, but still provide a terminal if the editor fails.
if ! bash "$repo/scripts/low-priority" timeout --kill-after=1s 8s /usr/bin/python3 -B - <<'PY'
import json
import subprocess

with subprocess.Popen(["picklede", "--ctl", "watch"], stdout=subprocess.PIPE) as watcher:
    try:
        for line in watcher.stdout:
            windows = json.loads(line)["windows"]
            if any(window["rect"] and "Welcome.md" in window["title"] for window in windows):
                break
        else:
            raise SystemExit(1)
    finally:
        watcher.terminate()
PY
then
  printf 'Welcome tile unavailable. Continuing with the terminal.\n' >&2
fi
kill -0 "$session_pid" 2>/dev/null || { wait "$session_pid"; exit 1; }
spawn /usr/bin/weston-terminal --shell="$live/welcome-shell" --font-size=14

while kill -0 "$session_pid" 2>/dev/null; do
  sleep 0.5
done
wait "$session_pid"
