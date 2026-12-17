#!/usr/bin/env bash
# Build a local, offline installer for the current Linux architecture.
set -euo pipefail
cd "$(dirname "$0")"
cargo build --release --locked --package loqpal
binary=${CARGO_TARGET_DIR:-target}/release/loqpal
version=$("$binary" --version)
[[ $version = 'loqpal '* ]]
name="loqpal-${version#loqpal }-linux-$(uname -m)"
mkdir -p dist
tmp=$(mktemp -d dist/.package.XXXXXXXX)
trap 'rm -rf -- "$tmp"' EXIT
bundle="$tmp/$name"
mkdir -p "$bundle/bin"
install -m755 "$binary" "$bundle/bin/loqpal"
cp -a README.md README.en.md install.sh uninstall.sh qml frontends systemd defaults docs "$bundle/"
tar --sort=name --mtime="@${SOURCE_DATE_EPOCH:-0}" --owner=0 --group=0 --numeric-owner \
    -C "$tmp" -cf - "$name" | gzip -n >"$tmp/$name.tar.gz"
mv "$tmp/$name.tar.gz" dist/
(cd dist && sha256sum "$name.tar.gz" >"$name.tar.gz.sha256")
echo "dist/$name.tar.gz"
