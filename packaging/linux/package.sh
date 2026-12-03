#!/bin/sh
set -eu

binary=$1
version=$2
output=$3
root=$(CDPATH='' cd -- "$(dirname -- "$0")/../.." && pwd)
if ! printf '%s\n' "$version" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z][0-9A-Za-z.-]*)?$'; then
    printf 'Invalid package version: %s\n' "$version" >&2
    exit 1
fi
debian_version=$(printf '%s' "$version" | sed 's/-/~/')

mkdir -p -- "$output"
stage=$(mktemp -d)
trap 'rm -rf -- "$stage"' EXIT

portable="$stage/monitor-rs"
install -Dm755 "$binary" "$portable/monitor-rs"
install -m644 "$root/LICENSE" "$root/README.md" "$portable/"
tar -C "$stage" --owner=0 --group=0 -czf "$output/monitor-rs_${version}_linux_x64.tar.gz" monitor-rs

deb="$stage/deb"
install -Dm755 "$binary" "$deb/usr/bin/monitor-rs"
install -Dm644 "$root/packaging/linux/monitor-rs.desktop" "$deb/usr/share/applications/monitor-rs.desktop"
install -Dm644 "$root/crates/monitor-ui/assets/monitor-rs.png" "$deb/usr/share/icons/hicolor/256x256/apps/monitor-rs.png"
install -Dm644 "$root/LICENSE" "$deb/usr/share/doc/monitor-rs/copyright"
mkdir -p -- "$deb/DEBIAN"
cat > "$deb/DEBIAN/control" <<EOF
Package: monitor-rs
Version: $debian_version
Section: utils
Priority: optional
Architecture: amd64
Maintainer: monitor-rs contributors <lyj404@users.noreply.github.com>
Depends: libc6 (>= 2.35), libgcc-s1, libfontconfig1, libwayland-client0, libx11-6, libx11-xcb1, libxcb1, libxcb-render0, libxcb-shape0, libxcb-xfixes0, libxkbcommon0, libxkbcommon-x11-0
Homepage: https://github.com/lyj404/monitor-rs
Description: desktop resource monitor for KDE Plasma
 Displays CPU, memory, disk, network and GPU metrics in an overlay.
EOF

desktop-file-validate "$deb/usr/share/applications/monitor-rs.desktop"
dpkg-deb --root-owner-group --build "$deb" "$output/monitor-rs_${version}_amd64.deb"
