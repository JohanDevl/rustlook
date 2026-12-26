#!/usr/bin/env bash
# Builds Rustlook for Linux (x86_64) and packages it: an AppImage, a .deb and a .tar.gz with
# the developer tool. Run it on the oldest distribution to support: the binaries need the
# glibc they were built against (the release workflow uses Ubuntu 22.04).
#
#   scripts/package/linux.sh [version [name]]
#
# version defaults to the one of Cargo.toml. name is what the file names carry, the version by
# default: a nightly passes nightly-<date>-<time>, which is no valid package version.
#
# Needs dpkg-deb and curl. appimagetool and its runtime are downloaded at pinned versions
# and checked against their SHA-256.
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
version="${1:-$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -1)}"
version="${version#v}"
name="${2:-$version}"
# Debian orders 0.2.0~rc.1 before 0.2.0, as a pre-release should be.
deb_version="$(printf '%s' "$version" | tr '-' '~')"
target_dir="${CARGO_TARGET_DIR:-$root/target}"
dist="$root/dist"
mkdir -p "$dist"

APPIMAGETOOL_URL=https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage
APPIMAGETOOL_SHA256=ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0
RUNTIME_URL=https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64
RUNTIME_SHA256=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d

(cd "$root" && cargo build --release --locked -p rustlook-ui -p rustlook-dev)
built="$target_dir/release"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# The files of a desktop install, under a prefix: binary, desktop entry, icons.
install_tree() {
  local prefix="$1"
  install -Dm755 "$built/rustlook" "$prefix/bin/rustlook"
  install -Dm644 "$root/packaging/linux/rustlook.desktop" \
    "$prefix/share/applications/rustlook.desktop"
  for size in 16 32 64 128 256 512; do
    install -Dm644 "$root/assets/logo/rustlook-$size.png" \
      "$prefix/share/icons/hicolor/${size}x${size}/apps/rustlook.png"
  done
  install -Dm644 "$root/assets/logo/rustlook.svg" \
    "$prefix/share/icons/hicolor/scalable/apps/rustlook.svg"
}

# .deb
deb="$work/deb"
install_tree "$deb/usr"
mkdir -p "$deb/DEBIAN"
size_kb="$(du -sk "$deb/usr" | cut -f1)"
cat > "$deb/DEBIAN/control" <<CONTROL
Package: rustlook
Version: $deb_version
Architecture: amd64
Maintainer: Rustlook <https://github.com/JohanDevl/rustlook>
Installed-Size: $size_kb
Depends: libc6 (>= 2.35), libfontconfig1, libxkbcommon0, libxkbcommon-x11-0, libwayland-client0, libx11-xcb1, libvulkan1
Recommends: chromium | chromium-browser | google-chrome-stable | microsoft-edge-stable | brave-browser
Section: mail
Priority: optional
Homepage: https://github.com/JohanDevl/rustlook
Description: Native, keyboard-first client for Outlook (Microsoft 365)
 Rustlook reads, searches and writes mail through Outlook on the web, in a
 Chromium browser of its own, without any app registration in the tenant.
CONTROL
dpkg-deb --root-owner-group --build "$deb" "$dist/rustlook_${name}_amd64.deb" >/dev/null

# AppImage
curl -fsSL -o "$work/appimagetool" "$APPIMAGETOOL_URL"
echo "$APPIMAGETOOL_SHA256  $work/appimagetool" | sha256sum -c - >/dev/null
curl -fsSL -o "$work/runtime" "$RUNTIME_URL"
echo "$RUNTIME_SHA256  $work/runtime" | sha256sum -c - >/dev/null
chmod +x "$work/appimagetool"
appdir="$work/Rustlook.AppDir"
install_tree "$appdir/usr"
cp "$root/packaging/linux/rustlook.desktop" "$appdir/rustlook.desktop"
cp "$root/assets/logo/rustlook-256.png" "$appdir/rustlook.png"
cat > "$appdir/AppRun" <<'APPRUN'
#!/bin/sh
here="$(dirname "$(readlink -f "$0")")"
exec "$here/usr/bin/rustlook" "$@"
APPRUN
chmod +x "$appdir/AppRun"
# appimagetool is an AppImage itself: extracting it avoids needing FUSE on the build machine.
APPIMAGE_EXTRACT_AND_RUN=1 ARCH=x86_64 "$work/appimagetool" --no-appstream \
  --runtime-file "$work/runtime" "$appdir" "$dist/rustlook-$name-linux-x86_64.AppImage" >/dev/null

# .tar.gz: the app, the developer tool, the desktop entry and icons.
tree="$work/rustlook-$name"
install_tree "$tree"
install -Dm755 "$built/rustlook-dev" "$tree/bin/rustlook-dev"
tar -czf "$dist/rustlook-$name-linux-x86_64.tar.gz" -C "$work" "rustlook-$name"

ls -la "$dist"/*"$name"*
