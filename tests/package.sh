#!/usr/bin/env bash
# Verify the archive and exercise installation without Cargo or a running session.
set -euo pipefail
cd "$(dirname "$0")/.."
archive=$(./package.sh | tail -1)
(cd dist && sha256sum -c "$(basename "$archive").sha256")
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
tar -C "$tmp" -xzf "$archive"
bundle="$tmp/$(basename "$archive" .tar.gz)"
test -x "$bundle/bin/loqpal"
test ! -e "$bundle/Cargo.toml"
test ! -e "$bundle/tests"
test -z "$(find "$bundle" \( -name apikey -o -name '*.log' -o -name '*.pyc' -o -xtype l \) -print -quit)"
python3 -B tests/check_docs.py "$bundle"
cd "$bundle"
export HOME="$tmp/home" XDG_CONFIG_HOME="$tmp/config" XDG_DATA_HOME="$tmp/data"
export XDG_STATE_HOME="$tmp/state" XDG_RUNTIME_DIR="$tmp/runtime"
export DBUS_SESSION_BUS_ADDRESS="unix:path=$tmp/absent"
mkdir -m700 "$HOME" "$XDG_RUNTIME_DIR"
./install.sh --no-reload --with-plasma --with-translation --with-quickshell --with-dms
bin="$HOME/.local/bin/loqpal"
cmp "$bin" bin/loqpal
"$bin" init --with-strata --with-translation --json | jq -e '.changed and .models==3' >/dev/null
"$bin" validate --json | jq -e '.ok and .models==3' >/dev/null
"$bin" set --json | jq -e '.apiKeyConfigured and .server.port==8571 and .translation.port==30002' >/dev/null
cp -a "$XDG_CONFIG_HOME/loqpal" "$tmp/saved"
./install.sh --no-reload
test -f "$XDG_CONFIG_HOME/systemd/user/loqpal-server.service.d/translation.conf"
test -f "$XDG_DATA_HOME/plasma/plasmoids/io.github.gch.loqpal/contents/ui/shared/PetSurface.qml"
./uninstall.sh --no-reload
test ! -e "$bin"
diff -qr "$tmp/saved" "$XDG_CONFIG_HOME/loqpal"
echo 'PASS release installation, update and removal preserve configuration and key'
