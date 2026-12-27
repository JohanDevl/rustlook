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
# MACOS_STEP=build only compiles, MACOS_STEP=package only packages what was compiled: CI adds
# the signing key between the two, so that no build script runs while it is there.
#
# With MACOS_CODESIGN_IDENTITY ("Developer ID Application: ...", or its fingerprint) everything
# is signed with it, and with MACOS_NOTARY_PROFILE too (from `notarytool store-credentials`, in
# MACOS_NOTARY_KEYCHAIN if it is not the login keychain) it is notarized. Otherwise it is signed
# ad hoc, and macOS refuses the first opening until it is allowed in System Settings > Privacy &
# Security. See packaging/macos/SIGNING.md.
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
step="${MACOS_STEP:-all}"
case "$step" in
  all | build | package) ;;
  *) echo "MACOS_STEP=$step: expected build or package" >&2; exit 1 ;;
esac

if [ "$step" != package ]; then
  rustup target add "$target" >/dev/null
  (cd "$root" && cargo build --release --locked --target "$target" -p rustlook-ui -p rustlook-dev)
fi
if [ "$step" = build ]; then exit 0; fi
built="$target_dir/$target/release"

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

identity="${MACOS_CODESIGN_IDENTITY:-}"
notary=()
if [ -n "$identity" ] && [ -n "${MACOS_NOTARY_PROFILE:-}" ]; then
  notary=(--keychain-profile "$MACOS_NOTARY_PROFILE")
  if [ -n "${MACOS_NOTARY_KEYCHAIN:-}" ]; then notary+=(--keychain "$MACOS_NOTARY_KEYCHAIN"); fi
fi

# Signs a program or a bundle, with more options for codesign after it if any. Notarization
# requires the hardened runtime and the timestamp.
sign() {
  if [ -n "$identity" ]; then
    codesign --force --options runtime --timestamp --sign "$identity" "${@:2}" "$1"
  else
    codesign --force --sign - "$1"
  fi
}

# Has Apple check a .zip or a .dmg, and everything in it. Fails unless Apple accepts it.
notarize() {
  local answer id status
  echo "notarizing $(basename "$1")"
  answer="$(xcrun notarytool submit "$1" "${notary[@]}" --wait --timeout 30m --output-format json)" || true
  id="$(plutil -extract id raw -o - - <<< "$answer" 2>/dev/null)" || id=""
  status="$(plutil -extract status raw -o - - <<< "$answer" 2>/dev/null)" || status=""
  if [ "$status" = Accepted ]; then return; fi
  echo "error: Apple did not notarize $(basename "$1"): ${status:-no answer}" >&2
  echo "$answer" >&2
  # Says which file is refused, and why.
  if [ -n "$id" ]; then xcrun notarytool log "$id" "${notary[@]}" >&2 || true; fi
  exit 1
}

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

sign "$app" --entitlements "$root/packaging/macos/entitlements.plist"
codesign --verify --deep --strict "$app"
# The developer tool (read-check, write-check, engine-check), on its own.
tool="$work/rustlook-dev"
cp "$built/rustlook-dev" "$tool"
sign "$tool"

file="rustlook-$name-macos-$arch"
if [ "${#notary[@]}" -gt 0 ]; then
  # Both in one request. The app then carries the answer of Apple, to open offline too; a
  # program alone cannot carry it, macOS asks Apple when it first runs.
  submitted="$work/submitted"
  mkdir "$submitted"
  ditto "$app" "$submitted/Rustlook.app"
  cp "$tool" "$submitted/"
  ditto -c -k "$submitted" "$work/submitted.zip"
  notarize "$work/submitted.zip"
  xcrun stapler staple "$app"
fi
ditto -c -k --keepParent "$app" "$dist/$file.zip"
ditto -c -k "$tool" "$dist/rustlook-dev-$name-macos-$arch.zip"

# The disk image: the app beside a link to Applications, to drag it there.
stage="$work/dmg"
mkdir -p "$stage"
cp -R "$app" "$stage/"
ln -s /Applications "$stage/Applications"
rm -f "$dist/$file.dmg"
hdiutil create -quiet -volname "Rustlook $name" -srcfolder "$stage" -fs HFS+ \
  -format UDZO "$dist/$file.dmg"

if [ -n "$identity" ]; then codesign --timestamp --sign "$identity" "$dist/$file.dmg"; fi
if [ "${#notary[@]}" -gt 0 ]; then
  notarize "$dist/$file.dmg"
  xcrun stapler staple "$dist/$file.dmg"
fi

ls -la "$dist"/*"$name"-macos-"$arch"*
