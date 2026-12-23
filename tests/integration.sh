#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ "${1:-}" != --inside ]]; then
    export BIN="$(realpath "${1:-target/debug/loqpal}")"
    test -x "$BIN"
    export TEST_ROOT=$(mktemp -d)
    trap 'rm -rf -- "$TEST_ROOT"' EXIT
    export HOME=$TEST_ROOT XDG_CONFIG_HOME=$TEST_ROOT/config XDG_DATA_HOME=$TEST_ROOT/data
    export XDG_RUNTIME_DIR=$TEST_ROOT/runtime XDG_STATE_HOME=$TEST_ROOT/state
    mkdir -m700 "$XDG_RUNTIME_DIR"
    timeout -k 5 100 dbus-run-session -- bash "$0" --inside
    exit
fi
[[ -n "$TEST_ROOT" && "$HOME" == "$TEST_ROOT" && -x "$BIN" ]]
export PATH="$TEST_ROOT/bin:$PATH"
mkdir -p "$TEST_ROOT/bin" "$TEST_ROOT/serve"
cp tests/mock/systemctl "$TEST_ROOT/bin/"
printf '#!/bin/sh\nexit 1\n' >"$TEST_ROOT/bin/nvidia-smi"
chmod +x "$TEST_ROOT/bin/nvidia-smi"
cfg="$XDG_CONFIG_HOME/loqpal"
"$BIN" init --local-only --with-strata --json | jq -e '.changed and .models==3'
printf 'fixture-secret-924\n' | "$BIN" set api-key --json | jq -e .apiKeyRequired
tmp="$TEST_ROOT"
cp tests/mock/engine.py "$tmp/serve/server.py"
printf 'from .server import make_handler\n' > "$tmp/serve/handler.py"
printf '#!/usr/bin/env python3\n' >"$tmp/engine"
cat tests/mock/engine.py >>"$tmp/engine"
chmod +x "$tmp/engine"
touch "$tmp/m.basalt" "$tmp/n.basalt" "$tmp/serve/__init__.py"
printf '{"model_name":"strata-model","args":["--max-context","0"]}\n' >"$tmp/cfg.json"
jq --arg root "$tmp" --arg py "$(command -v python3)" '
    .frameworks[0].executable=$py | .frameworks[1].executable=($root+"/engine") |
    .frameworks[].cwd=$root | .models[0].config=($root+"/cfg.json") |
    .models[1].pack=($root+"/m.basalt") | .models[2].pack=($root+"/n.basalt")' "$cfg/registry.json" >"$tmp/registry.json"
mv "$tmp/registry.json" "$cfg/registry.json"
port=$(python3 -c 'import socket;s=socket.socket();s.bind(("127.0.0.1",0));print(s.getsockname()[1])')
"$BIN" set port "$port" --json | jq -e .ok
sed -i "s/interval_ms = 2500/interval_ms = 600/;s/timeout_ms = 1500/timeout_ms = 450/" "$XDG_CONFIG_HOME/loqpal/settings.toml"
"$BIN" validate
daemon=
occupant=
cleanup() {
    if [[ "${1:-0}" != 0 ]]; then
        echo "Last test stage: $stage"
        if [[ -n "$daemon" ]]; then
            "$BIN" status --json | jq -c '{phase,owner,revision,operation,degraded}' || :
        fi
        for f in backend.log engine.log jobs last.json; do
            if [[ -f "$tmp/$f" ]]; then echo "=== $f ==="; tail -10 "$tmp/$f"; fi
        done
    fi
    if [[ -n "$daemon" ]]; then kill "$daemon" 2>/dev/null || :; fi
    if [[ -n "$occupant" ]]; then kill "$occupant" 2>/dev/null || :; fi
    if [[ -f "$tmp/pid" ]]; then "$tmp/bin/systemctl" --user stop loqpal-server.service || :; fi
}
stage=bootstrap
trap 'cleanup $?' EXIT
start_backend() {
    "$BIN" serve --no-tray >>"$tmp/backend.log" 2>&1 &
    daemon=$!
}
stop_backend() {
    kill "$daemon"
    wait "$daemon" || :
    daemon=
}
wait_for() {
    for i in {1..100}; do
        if "$BIN" status --json >"$tmp/last.json" && jq -e "$1" "$tmp/last.json" >/dev/null; then return; fi
        sleep .1
    done
    echo "Timed out waiting for $1"
    return 1
}
check() {
    local condition=$1
    shift
    "$BIN" "$@" --json >"$tmp/last.json"
    jq -e "$condition" "$tmp/last.json" >/dev/null
}
reject() {
    local expected=$1
    shift
    if "$BIN" "$@" --json >"$tmp/last.json"; then return 1; fi
    jq -e --arg expected "$expected" '.code==$expected and .ok==false' "$tmp/last.json" >/dev/null
}
stage=port-conflict
# A listener outside the simulated unit must survive both on and off.
python3 - "$port" "$tmp/bound" <<'PY' &
import pathlib, socket, sys, time
with socket.socket() as listener:
    listener.bind(("127.0.0.1", int(sys.argv[1])))
    listener.listen()
    pathlib.Path(sys.argv[2]).touch()
    time.sleep(90)
PY
occupant=$!
for i in {1..50}; do if [[ -f "$tmp/bound" ]]; then break; fi; sleep .05; done
test -f "$tmp/bound"
start_backend
wait_for '.phase=="conflict" and .owner=="external"'
reject PORT_CONFLICT on
reject PORT_CONFLICT off
kill -0 "$occupant"
test ! -f "$tmp/jobs"
kill "$occupant"
wait "$occupant" || :
occupant=
wait_for '.phase=="stopped"'
echo 'PASS external listener was left alone'
check_rotation() {
    local run
    run=$(cat "$tmp/invocation")
    check '.apiKeyRequired==false' set api-key --clear
    wait_for '.running.apiKeyRequired==false and .phase=="ready" and .pendingApply==false and .metrics.decodeTokS==9.5'
    printf 'NoNe\n' | check '.apiKeyRequired==true' set api-key
    wait_for '.running.apiKeyRequired==true and .phase=="ready" and .pendingApply==false and .metrics.decodeTokS==9.5'
    test "$run" = "$(cat "$tmp/invocation")"
    echo 'PASS key rotation without restarting the engine'
}
stage=basalt
check '.status=="applied"' on
check '.running.framework=="basalt" and .metrics.decodeTokS==9.5' status
check_rotation
touch "$tmp/busy"
reject BUSY use fw strata
rm "$tmp/busy"
mv "$tmp/cfg.json" "$tmp/moved"
reject PREFLIGHT_FAILED use fw strata
test "$(wc -l <"$tmp/jobs")" = 1
mv "$tmp/moved" "$tmp/cfg.json"
echo 'PASS Basalt startup, busy and missing input'
stage=sleep-wake-basalt
touch "$tmp/busy"
reject BUSY sleep
reject BUSY sleep --interrupt
rm "$tmp/busy"
touch "$tmp/reject-501"
reject ENGINE_UNSUPPORTED sleep
rm "$tmp/reject-501"
touch "$tmp/reject-503"
reject 'ENGINE_REFUSED: 8192 MiB floor' sleep
rm "$tmp/reject-503"
check '.status=="applied"' sleep
wait_for '.phase=="asleep" and .running.sleepKind=="checkpoint" and .busy==false'
check '.status=="unchanged"' sleep
check '.status=="unchanged"' unload
check '.status=="applied"' wake
wait_for '.phase=="ready" and .running.context=="1M"'
check '.status=="unchanged"' wake
echo 'PASS Basalt sleep/wake checkpoint cycle'
stage=switch-to-strata
touch "$tmp/hold-next"
check '.status=="accepted"' use model qwen38-flash-udq4k --no-wait
op=$(jq -r .operationId "$tmp/last.json")
wait_for '.phase=="starting" and .operation.stage=="starting" and .owner=="managed"'
stage=recovery
run=$(cat "$tmp/invocation")
test -f "$tmp/loading-$run"
stop_backend
start_backend
wait_for '.phase=="starting" and .operation.stage=="starting"'
test "$run" = "$(cat "$tmp/invocation")"
rm "$tmp/loading-$run"
wait_for '.phase=="ready" and .running.context=="512K" and .operation==null and .metrics.decodeTokS==9.5'
check '.status=="applied"' op "$op"
test "$(wc -l <"$tmp/jobs")" = 3
echo 'PASS Strata 512K after backend restart, no duplicate start'
stage=sleep-wake-strata
check '.status=="applied"' unload
wait_for '.phase=="asleep" and .running.sleepKind=="process"'
check '.status=="applied"' load
wait_for '.phase=="ready" and .running.context=="512K"'
check '.status=="unchanged"' load
echo 'PASS Strata unload/load cycle'
stage=context
check_rotation
rev=$("$BIN" status --json | jq -r .revision)
for i in 1 2; do
    check '.status=="applied"' use ctx 256K --expected-revision "$rev" --request-id same
done
check '.running.context=="256K" and .busy==false' status
reject INCOMPATIBLE_CONTEXT use ctx 128K
reject STALE_REVISION use ctx 512K --expected-revision "$rev"
test "$(wc -l <"$tmp/jobs")" = 5
echo 'PASS Strata 256K, idempotent replay and stale request rejection'
stage=cancel
touch "$tmp/hold-next"
check '.status=="accepted"' restart --no-wait
op=$(jq -r .operationId "$tmp/last.json")
wait_for '.phase=="starting" and .owner=="managed"'
check '.status=="applied"' off
reject STOP_REQUESTED op "$op"
wait_for '.phase=="stopped" and .operation==null'
test ! -f "$tmp/pid"
test "$(wc -l <"$tmp/jobs")" = 8
if grep -Rq 'fixture-secret-924' "$XDG_STATE_HOME" "$XDG_RUNTIME_DIR/loqpal" "$tmp/backend.log" "$tmp/engine.log"; then
    echo 'Unexpected credential in non-secret output'
    exit 1
fi
stop_backend
echo 'PASS off cancelled the pending start and removed derived credentials'
echo 'Integration passed'
