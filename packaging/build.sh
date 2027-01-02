#!/bin/bash
# Builds the packages in target/.
# Usage: packaging/build.sh [deb] [rpm] [tar]   (all of them by default)
set -euo pipefail
cd "$(dirname "$0")/.."

readonly NAME=clipboardman
readonly DESKTOP_FILE=dev.clipboardman.Clipboardman.desktop
readonly OUTPUT_DIR=target
readonly BUILD_DIR="${CARGO_TARGET_DIR:-target}"

formats=("$@")
[ ${#formats[@]} -gt 0 ] || formats=(deb rpm tar)
for format in "${formats[@]}"; do
    case "$format" in
        deb | rpm | tar) ;;
        *) echo "Unknown format: $format (use deb, rpm or tar)" >&2; exit 2 ;;
    esac
done

machine=$(uname -m)
case "$machine" in
    x86_64) deb_arch=amd64 ;;
    aarch64) deb_arch=arm64 ;;
    *) echo "Unsupported architecture: $machine" >&2; exit 1 ;;
esac

cargo build --release --locked

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
binary="$BUILD_DIR/release/$NAME"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$OUTPUT_DIR"

# Puts the files of the application under a prefix.
install_files() {
    install -Dm755 "$binary" "$1/bin/$NAME"
    install -Dm644 "packaging/$DESKTOP_FILE" "$1/share/applications/$DESKTOP_FILE"
    install -Dm644 packaging/copyright "$1/share/doc/$NAME/copyright"
}

build_deb() {
    local root="$work/deb" glibc
    glibc=$(objdump -T "$binary" | grep -oP 'GLIBC_\K[0-9.]+' | sort -uV | tail -1)
    install_files "$root/usr"
    install -d "$root/DEBIAN"
    cat > "$root/DEBIAN/control" <<CONTROL
Package: $NAME
Version: $version
Architecture: $deb_arch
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
    dpkg-deb --root-owner-group --build "$root" "$OUTPUT_DIR/${NAME}_${version}_${deb_arch}.deb"
}

build_rpm() {
    install_files "$work/rpm-files/usr"
    rpmbuild -bb packaging/clipboardman.spec \
        --target "$machine" \
        --define "_topdir $work/rpmbuild" \
        --define "_rpmdir $PWD/$OUTPUT_DIR" \
        --define "_rpmfilename %{name}-%{version}-%{release}.%{_target_cpu}.rpm" \
        --define "app_version $version" \
        --define "app_files $work/rpm-files"
}

build_tar() {
    local root="$NAME-$version-linux-$machine"
    install_files "$work/$root"
    # Only the files are listed, so that extracting over /usr/local does not
    # change the permissions of the folders that are already there.
    (cd "$work" && find "$root" -type f | sort) |
        tar --create --xz --owner=0 --group=0 --numeric-owner \
            --directory "$work" --files-from - --file "$OUTPUT_DIR/$root.tar.xz"
    echo "Wrote: $OUTPUT_DIR/$root.tar.xz"
}

for format in "${formats[@]}"; do
    "build_$format"
done
