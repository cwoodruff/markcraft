#!/bin/bash
# Builds MarkCraft.app (one app for both Apple Silicon and Intel Macs) and a
# MarkCraft-<version>-macOS.dmg disk image in the dist folder.
#
#   bash packaging/macos/build-dmg.sh
set -euo pipefail
cd "$(dirname "$0")/../.."
VERSION=$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)
mkdir -p dist

echo "==> Building for Apple Silicon"
cargo build --release --target aarch64-apple-darwin
BINS=("target/aarch64-apple-darwin/release/MarkCraft")
if rustup target list --installed 2>/dev/null | grep -q x86_64-apple-darwin; then
    echo "==> Building for Intel"
    cargo build --release --target x86_64-apple-darwin
    BINS+=("target/x86_64-apple-darwin/release/MarkCraft")
else
    echo "(Intel build skipped: run 'rustup target add x86_64-apple-darwin' to include it)"
fi

STAGE=$(mktemp -d)
APP="$STAGE/MarkCraft.app"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"

echo "==> Making the app"
lipo -create -output "$APP/Contents/MacOS/MarkCraft" "${BINS[@]}"
# Leave out debugging symbols for a smaller download.
strip -x "$APP/Contents/MacOS/MarkCraft" 2>/dev/null || true
sed "s/@VERSION@/$VERSION/g" packaging/macos/Info.plist > "$APP/Contents/Info.plist"

# The icon, in every size macOS uses.
ICONSET="$STAGE/MarkCraft.iconset"
mkdir -p "$ICONSET"
for s in 16 32 128 256 512; do
    sips -z "$s" "$s" assets/icon.png --out "$ICONSET/icon_${s}x${s}.png" >/dev/null
    d=$((s * 2))
    sips -z "$d" "$d" assets/icon.png --out "$ICONSET/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/MarkCraft.icns"

# Sign it for this Mac ("ad-hoc"). Without an Apple Developer ID, other Macs
# ask you to confirm the first time you open it (see INSTALLERS.md).
codesign --force --deep --sign - "$APP"

echo "==> Making the disk image"
DMG_DIR="$STAGE/dmg"
mkdir -p "$DMG_DIR"
cp -R "$APP" "$DMG_DIR/"
# A shortcut to Applications so you can drag the app across.
ln -s /Applications "$DMG_DIR/Applications"
hdiutil create -volname "MarkCraft" -srcfolder "$DMG_DIR" -ov -format UDZO "dist/MarkCraft-$VERSION-macOS.dmg" >/dev/null
ditto "$APP" dist/MarkCraft.app

echo "Done:"
echo "  dist/MarkCraft.app"
echo "  dist/MarkCraft-$VERSION-macOS.dmg"
