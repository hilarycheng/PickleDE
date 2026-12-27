#!/usr/bin/env bash
# Preview the packaged Rust clients inside a private 1080p nested session.
set -euo pipefail
set +m
umask 077
desktop=0
fullscreen=0
for option in "$@"; do
    case "$option" in
        --desktop) desktop=1 ;;
        --fullscreen) fullscreen=1 ;;
        *) printf 'Usage: %s [--desktop] [--fullscreen]\n' "$0" >&2; exit 2 ;;
    esac
done
parent=${WAYLAND_DISPLAY:?Use a Wayland display for the preview}
[[ $parent == /* ]] || parent="${XDG_RUNTIME_DIR:?Missing runtime directory}/$parent"
[[ $parent == /* && -S $parent ]] || { echo 'Missing parent Wayland socket' >&2; exit 1; }
repo=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
release=${PICKLEDE_RELEASE_DIR:-${CARGO_TARGET_DIR:-"$repo/target"}/release}
if [[ ! -x $release/picklede ]]; then
    echo 'Run bash scripts/build-session first or set PICKLEDE_RELEASE_DIR.' >&2
    exit 1
fi
for program in dbus-run-session setsid setpriv pkill pgrep; do
    command -v "$program" >/dev/null || { printf 'Missing %s\n' "$program" >&2; exit 1; }
done

dir=$(mktemp -d /tmp/picklede-preview.XXXXXXXX)
sid=
cleanup() {
    trap - EXIT
    trap '' HUP INT TERM
    if [[ -n $sid ]]; then
        # On interruption let the compositor stop its services before D-Bus goes away.
        if kill -0 "$sid" 2>/dev/null && env -i PICKLEDE_SESSION=0 PICKLEDE_PREVIEW_DIR="$dir" \
            XDG_RUNTIME_DIR="$dir/runtime" "$root/bin/picklede-launcher" --close-preview 2>/dev/null; then
            for _ in {1..20}; do
                kill -0 "$sid" 2>/dev/null || break
                sleep 0.1
            done
        fi
        # The private session includes client process groups created by the compositor.
        pkill -TERM --session "$sid" 2>/dev/null || :
        for _ in {1..30}; do
            pgrep --session "$sid" --runstates RSDTtI >/dev/null || break
            sleep 0.1
        done
        pkill -KILL --session "$sid" 2>/dev/null || :
        wait "$sid" 2>/dev/null || :
    fi
    rm -rf -- "$dir"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' HUP TERM
DESTDIR="$dir" PICKLEDE_RELEASE_DIR="$release" sh "$repo/scripts/install-session"
root="$dir/opt/PickleDE"
home="$dir/home"
config="$home/config/picklede"
mkdir -p "$dir"/{runtime,tmp,share,bin} "$home"/{cache,data,state} "$config"
mkfifo "$dir/runtime/close-preview"
# Restrict the app catalog and executable lookup to the demo clients and their tooling.
for entry in glib-2.0 icons mime; do
    ln -s "/usr/share/$entry" "$dir/share/$entry"
done
for name in picklede picklede-{tools,panel,notifications,settings,preferences,launcher,task-manager,terminal}; do
    ln -s "$root/bin/$name" "$dir/bin/$name"
done
if [[ -x /usr/bin/alacritty ]]; then
    ln -s /usr/bin/alacritty "$dir/bin/alacritty"
fi
sed -e 's/^xwayland = true$/xwayland = false/' \
    -e '/^idle_lock =/d; /^idle_blank =/d; /^"XF86Audio/d' \
    -e '/^authentication =/d; /^screencast =/d; /^input-method =/d' \
    -e '/^\[bindings\]$/a "Super+Shift+q" = "exec picklede-launcher --close-preview"\n"Ctrl+Shift+l" = "disabled"' \
    "$root/config/config.toml" > "$config/config.toml"
cat > "$config/desktop.json" <<'PROFILE'
{"theme":"Cinder","wallpaper":"nightfall","panel":{"style":"studio","workspace_buttons":true,"height":40,"font_size":14,"icon_size":18}}
PROFILE

printf 'PickleDE Preview · 1920×1080\nUse the power menu or Super+Shift+Q to close this preview.\n'
# Let GTK select its normal renderer. Forced Cairo in GTK 4.14.5 can retain a pool on every resize.
# Start a new session even when this script runs from another desktop or a test harness.
setsid --wait env -i PATH=/usr/bin:/bin LANG=C.UTF-8 HOME="$home" TMPDIR="$dir/tmp" \
    WAYLAND_DISPLAY="$parent" XDG_RUNTIME_DIR="$dir/runtime" XDG_CONFIG_HOME="$home/config" \
    XDG_CACHE_HOME="$home/cache" XDG_DATA_HOME="$home/data" XDG_STATE_HOME="$home/state" \
    XDG_DATA_DIRS="$root/share/picklede:$dir/share" XDG_CONFIG_DIRS="$home/config" \
    XDG_CURRENT_DESKTOP=PickleDE XDG_SESSION_DESKTOP=PickleDE XDG_SESSION_TYPE=wayland \
    DBUS_SYSTEM_BUS_ADDRESS="unix:path=$dir/no-system-bus" PULSE_SERVER="unix:$dir/no-sound" \
    GDK_BACKEND=wayland GDK_DEBUG=no-portals GSETTINGS_BACKEND=keyfile \
    GIO_USE_VFS=local GIO_USE_VOLUME_MONITOR=unix GTK_A11Y=none NO_AT_BRIDGE=1 \
    LIBGL_ALWAYS_SOFTWARE=1 LP_NUM_THREADS=2 PICKLEDE_OUTPUT_SIZE=1920x1080 \
    PICKLEDE_SESSION=0 PICKLEDE_PREVIEW_DIR="$dir" PICKLEDE_PREVIEW_FULLSCREEN="$fullscreen" \
    PICKLEDE_CPU="${PICKLEDE_CPU:-2}" \
    bash "$repo/scripts/low-priority" dbus-run-session --config-file="$repo/tests/session-bus.conf" -- \
    bash -seu -- "$desktop" <<'SESSION' &
cd -- "$HOME"
export PATH="$PICKLEDE_PREVIEW_DIR/bin"
# A private FIFO lets the launcher request exit without polling or signaling a process.
exec 3<>"$XDG_RUNTIME_DIR/close-preview"
(IFS= read -r <&3) &
gate=$!
exec 3>&-
/usr/bin/setpriv --pdeathsig TERM -- picklede --serve --nested --config "$XDG_CONFIG_HOME/picklede/config.toml" </dev/null &
preview=$!
export WAYLAND_DISPLAY=picklede-0
for _ in {1..150}; do
    kill -0 "$preview" 2>/dev/null || { wait "$preview"; exit 1; }
    [[ ! -S $XDG_RUNTIME_DIR/picklede-0.ctl ]] || break
    /bin/sleep 0.1
done
[[ -S $XDG_RUNTIME_DIR/picklede-0.ctl ]] || { echo 'Preview startup timed out' >&2; exit 1; }
if (( !$1 )); then
    picklede --ctl exec picklede-task-manager >/dev/null
    picklede --ctl exec picklede-preferences --welcome >/dev/null
fi
wait -n -p first "$preview" "$gate"
if [[ $first == "$gate" ]]; then
    # Give the demo clients a chance to close their windows while the display still exists.
    for _ in {1..4}; do
        /usr/bin/timeout --kill-after=0.1s 0.25s picklede --ctl close >/dev/null 2>&1 || break
        /bin/sleep 0.06
    done
    kill -TERM "$preview" 2>/dev/null || :
    for _ in {1..20}; do
        kill -0 "$preview" 2>/dev/null || break
        /bin/sleep 0.05
    done
    kill -KILL "$preview" 2>/dev/null || :
    wait "$preview"
fi
SESSION
sid=$!
wait "$sid"
