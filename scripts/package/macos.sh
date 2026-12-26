#!/usr/bin/env bash
# Builds Rustlook for macOS and packages it: Rustlook.app in a .dmg and a .zip, and the
# developer tool in a .zip of its own. Needs the Xcode command line tools only.
#
#   scripts/package/macos.sh [version [name]]
#
# version defaults to the one of Cargo.toml. name is what the file names carry, the version by
# default: a nightly passes nightly-<date>-<time>, which is no valid package version.
#
# MACOS_TARGET=x86_64-apple-darwin builds for Intel Macs (aarch64-apple-darwin by default).
# With MACOS_CODESIGN_IDENTITY ("Developer ID Application: ...") the app is signed with it,
# and with MACOS_NOTARY_PROFILE too it is notarized; otherwise it is signed ad hoc, and
# macOS asks to confirm the first opening (right click, Open).
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
version="${1:-$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -1)}"
version="${version#v}"
name="${2:-$version}"
target="${MACOS_TARGET:-aarch64-apple-darwin}"
case "$target" in
  aarch64-apple-darwin) arch=arm64 ;;
  x86_64-apple-darwin) arch=x86_64 ;;
  *) echo "MACOS_TARGET=$target: expected aarch64-apple-darwin or x86_64-apple-darwin" >&2; exit 1 ;;
esac
export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-13.0}"
target_dir="${CARGO_TARGET_DIR:-$root/target}"
dist="$root/dist"
mkdir -p "$dist"

rustup target add "$target" >/dev/null
(cd "$root" && cargo build --release --locked --target "$target" -p rustlook-ui -p rustlook-dev)
built="$target_dir/$target/release"

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
app="$work/Rustlook.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$built/rustlook" "$app/Contents/MacOS/rustlook"
cp "$root/assets/logo/rustlook.icns" "$app/Contents/Resources/rustlook.icns"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key>
    <string>Rustlook</string>
    <key>CFBundleDisplayName</key>
    <string>Rustlook</string>
    <key>CFBundleIdentifier</key>
    <string>io.github.johandevl.rustlook</string>
    <key>CFBundleExecutable</key>
    <string>rustlook</string>
    <key>CFBundleIconFile</key>
    <string>rustlook</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>$version</string>
    <key>CFBundleVersion</key>
    <string>$version</string>
    <key>LSMinimumSystemVersion</key>
    <string>$MACOSX_DEPLOYMENT_TARGET</string>
    <key>LSApplicationCategoryType</key>
    <string>public.app-category.productivity</string>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>NSBluetoothAlwaysUsageDescription</key>
    <string>The Microsoft sign-in may reach your phone over Bluetooth when you sign in with a passkey.</string>
</dict>
</plist>
PLIST

if [ -n "${MACOS_CODESIGN_IDENTITY:-}" ]; then
  codesign --force --options runtime --timestamp --sign "$MACOS_CODESIGN_IDENTITY" "$app"
else
  # Ad hoc: the signature is bound to the bundle and its Info.plist.
  codesign --force --sign - "$app"
fi
codesign --verify --deep --strict "$app"

file="rustlook-$name-macos-$arch"
ditto -c -k --keepParent "$app" "$dist/$file.zip"
if [ -n "${MACOS_CODESIGN_IDENTITY:-}" ] && [ -n "${MACOS_NOTARY_PROFILE:-}" ]; then
  xcrun notarytool submit "$dist/$file.zip" --keychain-profile "$MACOS_NOTARY_PROFILE" --wait
  xcrun stapler staple "$app"
  ditto -c -k --keepParent "$app" "$dist/$file.zip"
fi

# The disk image: the app beside a link to Applications, to drag it there.
stage="$work/dmg"
mkdir -p "$stage"
cp -R "$app" "$stage/"
ln -s /Applications "$stage/Applications"
rm -f "$dist/$file.dmg"
hdiutil create -quiet -volname "Rustlook $name" -srcfolder "$stage" -fs HFS+ \
  -format UDZO "$dist/$file.dmg"

# The developer tool (read-check, write-check, engine-check), on its own.
codesign --force --sign - "$built/rustlook-dev" 2>/dev/null || true
ditto -c -k "$built/rustlook-dev" "$dist/rustlook-dev-$name-macos-$arch.zip"

ls -la "$dist"/*"$name"-macos-"$arch"*
