#!/usr/bin/env bash
# Exercise the packaged Plasma applet with local frames. All service controls are isolated.
set -euo pipefail
umask 077
cd "$(dirname "$0")/.."
mode=${1:---session}
case "$mode" in --offline|--render|--session|--preview) ;; *) echo 'usage: tests/desktop.sh [--offline|--render|--session|--preview]' >&2; exit 2;; esac
bin=$PWD/target/release/loqpal
if [[ ! -f Cargo.toml ]]; then bin=$PWD/bin/loqpal; fi
test -x "$bin"
qt=${QT_BIN_DIR:-/usr/lib/qt6/bin}
test -x "$qt/qmltestrunner"
cache=$PWD/target/desktop-data
echo '=== Check local P1 frames in target/desktop-data ==='
XDG_DATA_HOME="$cache" "$bin" acts build --phase p1 --json | jq -ce 'select(.ok)'
version=$(jq -er '.version' "$cache/loqpal/current")
frames=$cache/loqpal/releases/$version
jq -ce '{actions:(.actions|length), frames:([.actions[].count]|add), bytes}' "$frames/manifest.json"

tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
mkdir -p "$tmp"/{home,runtime,tools}
if [[ -n ${WAYLAND_DISPLAY:-} && $WAYLAND_DISPLAY != /* ]]; then
    export WAYLAND_DISPLAY="$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY"
fi
export XAUTHORITY=${XAUTHORITY:-$HOME/.Xauthority}
export HOME="$tmp/home" XDG_RUNTIME_DIR="$tmp/runtime" XDG_CONFIG_HOME="$tmp/config"
export XDG_DATA_HOME="$tmp/data" XDG_STATE_HOME="$tmp/state" XDG_CACHE_HOME="$tmp/cache"
export DBUS_SESSION_BUS_ADDRESS="unix:path=$tmp/no-host-bus" QML_DISABLE_DISK_CACHE=1
export PATH="$tmp/tools:$PATH"
cat >"$tmp/tools/systemctl" <<'MOCK'
#!/bin/sh
if [ "$1" = --user ] && [ "$2" = show ]; then
    printf 'LoadState=loaded\nActiveState=inactive\nSubState=dead\nMainPID=0\nResult=success\n'
    exit 0
fi
touch "$XDG_RUNTIME_DIR/unexpected-job"
exit 1
MOCK
printf '#!/bin/sh\nexit 0\n' >"$tmp/tools/ss"
printf '#!/bin/sh\nexit 1\n' >"$tmp/tools/nvidia-smi"
chmod 700 "$tmp"/tools/*
./install.sh --binary "$bin" --no-reload --with-plasma >/dev/null
bin=$HOME/.local/bin/loqpal
"$bin" init --with-strata --local-only --json >/dev/null
"$bin" validate --json | jq -ce 'select(.ok)'
ln -s "$cache/loqpal/releases" "$XDG_DATA_HOME/loqpal/releases"
ln -s "$cache/loqpal/current" "$XDG_DATA_HOME/loqpal/current"
package=$XDG_DATA_HOME/plasma/plasmoids/io.github.gch.loqpal
kpackagetool6 --type Plasma/Applet --show io.github.gch.loqpal >/dev/null
ln -s "$package/contents/ui" "$tmp/ui"
ln -s "$frames" "$tmp/frames"
jq -c '"var manifest = " + tojson' -r "$frames/manifest.json" >"$tmp/scene.js"
cp tests/plasma/tst_*.qml "$tmp/"
echo '=== Installed Plasma component and real animation frames ==='
QT_QPA_PLATFORM=offscreen QSG_RHI_BACKEND=software "$qt/qmltestrunner" -input "$tmp/tst_frames.qml"
if [[ $mode == --offline ]]; then echo 'PASS offline Plasma frames'; exit; fi
if [[ $mode == --render ]]; then
    # Load the installed applet with libplasma and render offscreen, without a bus or display.
    ulimit -c 0
    unset DISPLAY WAYLAND_DISPLAY
    export QT_QPA_PLATFORM=offscreen QSG_RHI_BACKEND=software QT_SCALE_FACTOR=2
    export QT_QUICK_CONTROLS_STYLE=org.kde.desktop QT_FORCE_STDERR_LOGGING=1
    # Verify the exact terminal arguments and the UI fallback without opening a window.
    cat >"$tmp/tools/konsole" <<'MOCK'
#!/bin/sh
printf '%s\n' "$@" >"$XDG_RUNTIME_DIR/log-args"
exit 1
MOCK
    chmod 700 "$tmp/tools/konsole"
    export LOQPAL_PREVIEW_LOG_STUB=1
    out=$PWD/target/desktop-preview
    read -ra flags <<<"$(pkg-config --cflags --libs Qt6Widgets Qt6Quick Qt6Test)"
    "${CXX:-c++}" -std=c++20 -fPIC -I/usr/include/Plasma -I/usr/include/PlasmaQuick \
        -I/usr/include/KF6/{KConfig,KConfigCore,KCoreAddons} tests/plasma/render.cpp \
        -o "$tmp/render" -lPlasma -lPlasmaQuick "${flags[@]}"
    if ! timeout 40 "$tmp/render" "$XDG_CONFIG_HOME/loqpal/registry.json" "$frames/manifest.json" "$out" \
        >"$tmp/render.log" 2>&1 || grep -Eq 'TypeError|ReferenceError|Binding loop|Unable to assign' "$tmp/render.log"; then
        cat "$tmp/render.log" >&2
        exit 1
    fi
    if [[ -f "$XDG_RUNTIME_DIR/log-args" ]]; then
        diff -u <(printf '%s\n' -e loqpal log) "$XDG_RUNTIME_DIR/log-args"
        echo 'PASS log terminal arguments'
    fi
    grep '^PASS ' "$tmp/render.log"
    python3 -I tests/plasma/gallery.py "$out"
    exit
fi

export qt mode bin tmp
echo '=== Plasma D-Bus and selection on a private bus ==='
dbus-run-session -- bash -eu -o pipefail <<'BUS'
[[ $DBUS_SESSION_BUS_ADDRESS != "unix:path=$tmp/no-host-bus" ]]
"$bin" serve --no-tray >"$tmp/backend.log" 2>&1 &
daemon=$!
cleanup() {
    kill "$daemon" 2>/dev/null || :
    wait "$daemon" || :
}
trap cleanup EXIT
for i in {1..60}; do
    kill -0 "$daemon" 2>/dev/null || break
    if "$bin" status --json | jq -e '.phase=="stopped" and .sceneVersion!=null' >/dev/null; then break; fi
    sleep .2
done
if ! "$bin" status --json | jq -ce 'select(.phase=="stopped" and .sceneVersion!=null) | {phase,selected,sceneVersion}'; then
    tail -5 "$tmp/backend.log"
    exit 1
fi
QT_QPA_PLATFORM=offscreen QSG_RHI_BACKEND=software "$qt/qmltestrunner" -input "$tmp/tst_session.qml"
jq -e '[.entries[].request | [.command,.id]]==[["use","strata"],["use","256K"],["use","basalt"]]' \
    "$XDG_STATE_HOME/loqpal/control.json" >/dev/null
test ! -e "$XDG_RUNTIME_DIR/unexpected-job"
echo 'PASS isolated Plasma D-Bus, animation and selection'
if [[ $mode == --preview ]]; then
    echo '预览窗口使用隔离配置。可点击动画、切换选档。关闭窗口结束，启动推理已禁用。'
    plasmawindowed io.github.gch.loqpal
fi
BUS
