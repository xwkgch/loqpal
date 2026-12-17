#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
export HOME="$tmp/home" XDG_CONFIG_HOME="$tmp/custom configs" XDG_DATA_HOME="$tmp/data"
mkdir -p "$HOME/.local/bin" "$XDG_CONFIG_HOME/loqpal"
printf 'existing\n' >"$XDG_CONFIG_HOME/loqpal/settings.toml"
printf '#!/bin/sh\necho "loqpal 2.0.0"\n' >"$tmp/program"
chmod +x "$tmp/program"
printf 'external\n' >"$HOME/.local/bin/loqpal"
if ./install.sh --binary "$tmp/program" --no-reload; then exit 1; fi
grep -q external "$HOME/.local/bin/loqpal"
rm "$HOME/.local/bin/loqpal"
./install.sh --binary "$tmp/program" --no-reload --with-plasma --with-translation
cmp "$XDG_DATA_HOME/plasma/plasmoids/io.github.gch.loqpal/contents/ui/shared/FramePlayer.qml" qml/shared/FramePlayer.qml
test -f "$XDG_CONFIG_HOME/systemd/user/loqpal-server.service.d/translation.conf"
sed -i 's/2.0.0/2.0.1/' "$tmp/program"
./install.sh --binary "$tmp/program" --no-reload --with-quickshell --with-dms
grep -q 2.0.1 "$HOME/.local/bin/loqpal"
test -f "$XDG_CONFIG_HOME/dms/plugins/loqpal/bridge/Backend.qml"
test -f "$XDG_CONFIG_HOME/quickshell/loqpal/shared/PetSurface.qml"
./install.sh --rollback --no-reload
grep -q 2.0.0 "$HOME/.local/bin/loqpal"
test ! -e "$XDG_CONFIG_HOME/dms/plugins/loqpal"
./uninstall.sh --no-reload
test ! -e "$HOME/.local/bin/loqpal"
grep -q existing "$XDG_CONFIG_HOME/loqpal/settings.toml"
echo 'install tests OK'
