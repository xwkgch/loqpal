#!/usr/bin/env bash
# Exercise the actual release binary without a session bus, GPU, model or network.
set -euo pipefail
cd "$(dirname "$0")/.."
binary=$(realpath "${1:-target/release/loqpal}")
test -x "$binary"
root=$(mktemp -d)
trap 'rm -rf -- "$root"' EXIT
export HOME="$root" XDG_CONFIG_HOME="$root/config" XDG_DATA_HOME="$root/data"
export XDG_STATE_HOME="$root/state" XDG_RUNTIME_DIR="$root/runtime"
export PATH="$root/tools:$PATH" DBUS_SESSION_BUS_ADDRESS="unix:path=$root/absent"
mkdir -m700 "$XDG_RUNTIME_DIR" "$root/tools"
printf '#!/bin/sh\nexit 1\n' >"$root/tools/systemctl"
printf '#!/bin/sh\necho "cannot read netlink" >&2\nexit 0\n' >"$root/tools/ss"
chmod +x "$root/tools/"*
./install.sh --binary "$binary" --no-reload --with-plasma --with-translation --with-quickshell --with-dms
bin="$HOME/.local/bin/loqpal"
cmp "$bin" "$binary"
code=0
"$bin" use --json >"$root/error" || code=$?
test "$code" = 2
jq -e '.code=="INVALID_ARGUMENTS" and .ok==false' "$root/error" >/dev/null
cfg="$XDG_CONFIG_HOME/loqpal"
XDG_CONFIG_HOME="$root/fresh" "$bin" init --json | jq -e '
    .changed and .server.allow_lan and .server.host=="0.0.0.0" and (.translation.enabled|not)' >/dev/null
XDG_CONFIG_HOME="$root/fresh" "$bin" validate --json | jq -e '.ok and .models==1' >/dev/null
init=("$bin" init --with-strata --with-translation --json)
"${init[@]}" --dry-run | jq -e '.ok and (.changed|not) and .models==3' >/dev/null
test ! -e "$cfg"
"${init[@]}" >"$root/first"
jq -e '.changed and .server.host=="0.0.0.0" and .server.allow_lan and .server.port==8571
    and .translation.enabled and .translation.host=="0.0.0.0" and .translation.port==30002' "$root/first" >/dev/null
key="$cfg/apikey"
test "$(stat -c %a "$key")" = 600
test "$(stat -c %a "$cfg")" = 700
grep -Eq '^[0-9a-f]{64}$' "$key"
cp "$key" "$root/expected"
"${init[@]}" >"$root/again"
jq -e '.changed==false' "$root/again" >/dev/null
cmp "$key" "$root/expected"
if grep -Fq -f "$key" "$root/first" "$root/again" "$cfg"/*.{json,toml}; then exit 1; fi
XDG_CONFIG_HOME="$root/local" "$bin" init --local-only --json |
    jq -e '(.server.allow_lan|not) and .server.host=="127.0.0.1" and .translation.host=="127.0.0.1"' >/dev/null
if cmp -s "$key" "$root/local/loqpal/apikey"; then exit 1; fi
if "$bin" init --json >"$root/error"; then exit 1; fi
jq -e '.code=="TARGET_NOT_EMPTY"' "$root/error" >/dev/null
jq --arg root "$root" '
    .frameworks[].executable="/bin/true" | .frameworks[].cwd=$root |
    .models[0].config=($root+"/cfg.json") | .models[1].pack=($root+"/m.basalt") |
    .models[2].pack=($root+"/n.basalt")' "$cfg/registry.json" >"$root/registry"
mv "$root/registry" "$cfg/registry.json"
touch "$root/m.basalt" "$root/n.basalt"
printf '{"model_name":"fixture","args":["--max-context","0"]}\n' >"$root/cfg.json"
"$bin" validate --json | jq -e '.ok and .models==3' >/dev/null
"$bin" doctor --json | jq -e '.portOwner=="unknown" and .proxyPortOwner=="unknown"
    and .proxyLinked==null' >/dev/null
"$bin" status --offline --json | jq -e '.source=="offline" and .phase=="unknown" and .selected.context=="1M"' >/dev/null
"$bin" list --json | jq -e '.source=="offline" and (.models|length)==3' >/dev/null
"$bin" model scan "$root" --json | jq -e 'length==3' >/dev/null
# Exercise the public settings syntax with the controller offline.
cfgfile="$cfg/settings.toml"
sed -i '/^port = 8571$/s/$/ # keep this comment/' "$cfgfile"
cp "$cfgfile" "$root/before"
"$bin" set --json | jq -e '.server.remote and .translation.remote and .apiKeyConfigured and .active==null' >/dev/null
for old in apikey api-key; do
    if "$bin" "$old" --json </dev/null >"$root/error"; then exit 1; fi
    jq -e '.code=="INVALID_ARGUMENTS"' "$root/error" >/dev/null
done
if "$bin" set api-key accidental-secret --json >"$root/error" 2>&1; then exit 1; fi
if grep -q accidental-secret "$root/error"; then exit 1; fi
for args in 'port 0' 'port 65536' 'mt-port -3' 'port 30002' 'mt-port 8571' 'remote other' 'port 9999 --apply'; do
    if "$bin" set $args --json >"$root/error"; then exit 1; fi
    jq -e '.ok==false' "$root/error" >/dev/null
    cmp "$cfgfile" "$root/before"
done
"$bin" set port 9000 --json | jq -e '.changed and .status=="saved_offline" and .server.port==9000 and .translation.port==30002' >/dev/null
test "$(stat -c %a "$cfgfile")" = 600
grep -q '^port = 9000 # keep this comment$' "$cfgfile"
inode=$(stat -c %i "$cfgfile")
"$bin" set port 9000 --json | jq -e '.changed==false' >/dev/null
test "$(stat -c %i "$cfgfile")" = "$inode"
"$bin" set mt-port 65535 --json | jq -e '.server.port==9000 and .translation.port==65535' >/dev/null
"$bin" set mt-remote off --json | jq -e '.server.remote and (.translation.remote|not)' >/dev/null
"$bin" set server-remote off --json | jq -e '(.server.remote or .translation.remote)|not' >/dev/null
grep -qx "allow_lan = false" "$cfgfile"
"$bin" set mt-remote on --json | jq -e '(.server.remote|not) and .translation.remote' >/dev/null
if "$bin" set api-key --clear --json >"$root/error"; then exit 1; fi
jq -e '.code=="LAN_AUTH_REQUIRED"' "$root/error" >/dev/null
"$bin" set remote on --json | jq -e '.server.remote and .translation.remote' >/dev/null
"$bin" set port 8571 --json >/dev/null
"$bin" set mt-port 30002 --json >/dev/null
cmp "$cfgfile" "$root/before"
sed -i 's/enabled = true/enabled = false/' "$cfg/settings.toml"
"$bin" doctor --json | jq -e '.portOwner=="unknown" and .proxyPortOwner==null
    and (.slots|length)==4 and all(.slots[]; .error==null)' >/dev/null
if "${init[@]}" >"$root/error"; then exit 1; fi
jq -e '.code=="TARGET_NOT_EMPTY"' "$root/error" >/dev/null
before=$(stat -c %i "$key")
printf 'rotated-fixture\n' | "$bin" set api-key --json >"$root/rotation"
jq -e '.ok and .apiKeyRequired' "$root/rotation" >/dev/null
if grep -q 'rotated-fixture' "$root/rotation"; then exit 1; fi
grep -qx 'rotated-fixture' "$key"
test "$(stat -c %i "$key")" != "$before"
test "$(stat -c %a "$key")" = 600
if printf 'broken\ninput\n' | "$bin" set api-key --json >"$root/error"; then exit 1; fi
if "$bin" set api-key --json </dev/null >"$root/error"; then exit 1; fi
grep -qx 'rotated-fixture' "$key"
if "$bin" set api-key --clear --json >"$root/error"; then exit 1; fi
jq -e '.code=="LAN_AUTH_REQUIRED"' "$root/error" >/dev/null
"$bin" set remote off --json | jq -e '.server.host=="127.0.0.1" and .translation.host=="127.0.0.1" and (.translation.enabled|not)' >/dev/null
"$bin" set api-key --clear --json | jq -e '.ok and .apiKeyRequired==false' >/dev/null
test -f "$key" && test ! -s "$key"
for value in key NoNe CHANGEME ''; do
    printf '%s' "$value" >"$key"
    "$bin" doctor --json | jq -e '(.slots|length)==4 and all(.slots[]; .error==null)' >/dev/null
done
if "$bin" set remote on --json >"$root/error"; then exit 1; fi
jq -e '.code=="LAN_AUTH_REQUIRED"' "$root/error" >/dev/null
grep -qx "allow_lan = false" "$cfgfile"
sed -i '/^\[server\]/,/^\[translation\]/ {s/host = "127.0.0.1"/host = "0.0.0.0"/;s/allow_lan = false/allow_lan = true/;}' "$cfg/settings.toml"
"$bin" doctor --json | jq -e '(.slots|length)==4 and all(.slots[]; .error=="LAN_AUTH_REQUIRED")' >/dev/null
printf 'LAN-test' | "$bin" set apikey --json | jq -e '.ok and .apiKeyRequired' >/dev/null
if "$bin" set api-key --clear --json >"$root/error"; then exit 1; fi
grep -qx LAN-test "$key"
test ! -e "$XDG_STATE_HOME/loqpal/control.json"
./uninstall.sh --no-reload
test -e "$cfg/settings.toml"
test ! -e "$bin"
echo 'Release CLI checks passed'
