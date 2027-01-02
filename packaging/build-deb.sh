#!/bin/bash
# Builds an installable package in target/.
set -euo pipefail
cd "$(dirname "$0")/.."

readonly NAME=clipboardman
readonly DESKTOP_FILE=dev.clipboardman.Clipboardman.desktop
readonly OUTPUT_DIR=target
readonly BUILD_DIR="${CARGO_TARGET_DIR:-target}"

cargo build --release --locked

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
arch=$(dpkg --print-architecture)
binary="$BUILD_DIR/release/$NAME"
glibc=$(objdump -T "$binary" | grep -oP 'GLIBC_\K[0-9.]+' | sort -uV | tail -1)
root=$(mktemp -d)
trap 'rm -rf "$root"' EXIT

install -Dm755 "$binary" "$root/usr/bin/$NAME"
install -Dm644 "packaging/$DESKTOP_FILE" "$root/usr/share/applications/$DESKTOP_FILE"
install -Dm644 packaging/copyright "$root/usr/share/doc/$NAME/copyright"
install -d "$root/DEBIAN"
cat > "$root/DEBIAN/control" <<CONTROL
Package: $NAME
Version: $version
Architecture: $arch
Maintainer: $NAME
Section: utils
Priority: optional
Installed-Size: $(du -sk "$root/usr" | cut -f1)
Depends: libc6 (>= $glibc), libgtk-4-1 (>= 4.6)
Recommends: gnome-keyring | kwalletmanager | keepassxc
Suggests: gnome-shell-extension-appindicator
Description: Clipboard history for the desktop
 Keeps text, images and files that were copied, with search, pinned
 entries, a tray icon and a keyboard shortcut.
CONTROL
chmod 755 "$root"
mkdir -p "$OUTPUT_DIR"
dpkg-deb --root-owner-group --build "$root" "$OUTPUT_DIR/${NAME}_${version}_${arch}.deb"
