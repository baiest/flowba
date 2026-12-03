#!/usr/bin/env bash
# Builds Flowba.app (universal: Apple Silicon + Intel) and a .dmg.
#
# Expects release builds for both targets:
#   cargo build --release --locked --target aarch64-apple-darwin
#   cargo build --release --locked --target x86_64-apple-darwin
# Usage: packaging/macos/bundle.sh <version> [out-dir]
#
# The app is ad-hoc signed only (no Apple Developer ID yet), so macOS asks
# the user to confirm the first launch; see README.
set -euo pipefail

VERSION="${1:?usage: bundle.sh <version> [out-dir]}"
OUT="${2:-dist}"
SHORT_VERSION="${VERSION%%-*}"   # 0.0.1-beta.1 -> 0.0.1 (Info.plist wants numbers)
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"

STAGE="$(mktemp -d)"
APP="$STAGE/Flowba.app"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources" "$OUT"

for bin in flowba flowba-hook; do
  lipo -create \
    "target/aarch64-apple-darwin/release/$bin" \
    "target/x86_64-apple-darwin/release/$bin" \
    -output "$APP/Contents/MacOS/$bin"
  chmod +x "$APP/Contents/MacOS/$bin"
done

sed -e "s/@VERSION@/$VERSION/g" -e "s/@SHORT_VERSION@/$SHORT_VERSION/g" \
  packaging/macos/Info.plist > "$APP/Contents/Info.plist"
cp assets/icons/flowba.icns "$APP/Contents/Resources/flowba.icns"
cp LICENSE "$APP/Contents/Resources/LICENSE"

# Ad-hoc signature: required for Apple Silicon to run the binaries at all.
codesign --force --deep --sign - "$APP"
codesign --verify --deep --strict "$APP"
lipo -info "$APP/Contents/MacOS/flowba"

# Disk image with the usual "drag to Applications" layout.
DMG_ROOT="$STAGE/dmg"
mkdir -p "$DMG_ROOT"
cp -R "$APP" "$DMG_ROOT/"
ln -s /Applications "$DMG_ROOT/Applications"
DMG="$OUT/Flowba-$VERSION-macos-universal.dmg"
hdiutil create -volname "Flowba $VERSION" -srcfolder "$DMG_ROOT" -ov -format UDZO "$DMG"
echo "built $DMG"
