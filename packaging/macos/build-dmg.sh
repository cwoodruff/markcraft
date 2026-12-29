#!/bin/bash
# Builds MarkCraft.app (one app for both Apple Silicon and Intel Macs) and a
# MarkCraft-<version>-macOS.dmg disk image in the dist folder.
#
#   bash packaging/macos/build-dmg.sh
set -euo pipefail
cd "$(dirname "$0")/../.."
VERSION=$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)
mkdir -p dist

# GitHub's build passes on its signing secrets (see INSTALLERS.md, section 5).
# With all five, the build is signed and notarized. With none, nothing is asked
# for. With only some, it stops here, before anything is built, and names what's
# missing, never a value.
developer_id() {
    security find-identity -v -p codesigning 2>/dev/null \
        | sed -n 's/.*"\(Developer ID Application:[^"]*\)".*/\1/p' | head -1
}
check_secrets() {
    local name missing="" set=0
    for name in MACOS_CERT_P12 MACOS_CERT_PASSWORD APPLE_ID APPLE_TEAM_ID APPLE_APP_PASSWORD; do
        if [ -n "${!name:-}" ]; then set=$((set + 1)); else missing="$missing $name"; fi
    done
    if [ "$set" -gt 0 ] && [ -n "$missing" ]; then
        echo "Can't sign: only some of the five signing secrets are set. Missing:$missing (see INSTALLERS.md, section 5)" >&2
        return 1
    fi
}
check_signing() {
    # Not in `check_secrets`: GitHub's build step has no certificate (it's
    # loaded already), and a build on your own Mac may have only some of these.
    [ -n "${MACOS_CERT_P12:-}" ] || return 0
    check_secrets || return 1
    if [ -z "$(developer_id)" ]; then
        echo "Can't sign: MACOS_CERT_P12 is set, but it has no usable \"Developer ID Application\" certificate (see INSTALLERS.md, section 5)" >&2
        return 1
    fi
}
case "${1:-}" in
    --check-secrets) check_secrets; exit ;;
    --check-signing) check_signing; exit ;;
esac
check_signing

# The oldest macOS the app runs on, as in Info.plist. Without it, the C code
# (QuickJS) is compiled for the macOS of the computer that builds it.
export MACOSX_DEPLOYMENT_TARGET=11.0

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

# CI runners have little free disk; the build output is no longer needed and
# hdiutil fails with "No space left on device" otherwise.
if [ -n "${CI:-}" ]; then
    rm -rf target
fi

# The icon, in every size macOS uses.
ICONSET="$STAGE/MarkCraft.iconset"
mkdir -p "$ICONSET"
for s in 16 32 128 256 512; do
    sips -z "$s" "$s" assets/icon.png --out "$ICONSET/icon_${s}x${s}.png" >/dev/null
    d=$((s * 2))
    sips -z "$d" "$d" assets/icon.png --out "$ICONSET/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/MarkCraft.icns"

# Signing. With an Apple "Developer ID Application" certificate the app is
# signed for real (and notarized below), so Macs open it without warnings.
# Without one it's signed "ad-hoc" for this Mac, and other Macs ask you to
# confirm the first time (see INSTALLERS.md, "The first-open warning").
#   MARKCRAFT_SIGN_ID   the certificate to use; found automatically if unset
SIGN_ID="${MARKCRAFT_SIGN_ID:-}"
if [ -z "$SIGN_ID" ]; then
    SIGN_ID=$(developer_id)
fi
if [ -n "$SIGN_ID" ]; then
    echo "==> Signing with: $SIGN_ID"
    codesign --force --options runtime --timestamp \
        --entitlements packaging/macos/entitlements.plist \
        --sign "$SIGN_ID" "$APP"
    codesign --verify --strict --verbose=1 "$APP"
else
    echo "==> Signing for this Mac only (no Developer ID certificate found)"
    codesign --force --deep --sign - "$APP"
fi

echo "==> Making the disk image"
DMG_DIR="$STAGE/dmg"
mkdir -p "$DMG_DIR"
cp -R "$APP" "$DMG_DIR/"
# A shortcut to Applications so you can drag the app across.
ln -s /Applications "$DMG_DIR/Applications"
DMG="dist/MarkCraft-$VERSION-macOS.dmg"
# Allow room for filesystem metadata and file allocation inside the image.
SOURCE_KB=$(du -sk "$DMG_DIR" | awk '{print $1}')
IMAGE_KB=$((SOURCE_KB * 2 + 262144))
echo "Disk image capacity: ${IMAGE_KB} KiB (source: ${SOURCE_KB} KiB)"
df -h "$DMG_DIR" dist
hdiutil create -volname "MarkCraft" -srcfolder "$DMG_DIR" \
    -size "${IMAGE_KB}k" -fs HFS+ -ov -format UDZO "$DMG"

# Notarization: Apple checks the signed app, and the "ticket" it returns is
# stapled to the disk image so Macs trust it even offline. Needs either
#   MARKCRAFT_NOTARY_PROFILE  a saved login (xcrun notarytool store-credentials), or
#   APPLE_ID, APPLE_TEAM_ID, APPLE_APP_PASSWORD  (an app-specific password)
NOTARIZED=0
if [ -n "$SIGN_ID" ]; then
    codesign --force --timestamp --sign "$SIGN_ID" "$DMG"
    NOTARY_ARGS=()
    if [ -n "${MARKCRAFT_NOTARY_PROFILE:-}" ]; then
        NOTARY_ARGS=(--keychain-profile "$MARKCRAFT_NOTARY_PROFILE")
    elif [ -n "${APPLE_ID:-}" ] && [ -n "${APPLE_TEAM_ID:-}" ] && [ -n "${APPLE_APP_PASSWORD:-}" ]; then
        NOTARY_ARGS=(--apple-id "$APPLE_ID" --team-id "$APPLE_TEAM_ID" --password "$APPLE_APP_PASSWORD")
    fi
    if [ ${#NOTARY_ARGS[@]} -gt 0 ]; then
        echo "==> Sending to Apple for notarization (usually a few minutes)"
        xcrun notarytool submit "$DMG" "${NOTARY_ARGS[@]}" --wait
        xcrun stapler staple "$DMG"
        xcrun stapler staple "$APP"
        echo "==> Checking them the way another Mac does"
        xcrun stapler validate "$DMG"
        xcrun stapler validate "$APP"
        spctl --assess --type open --context context:primary-signature --verbose=2 "$DMG"
        spctl --assess --type execute --verbose=2 "$APP"
        NOTARIZED=1
    else
        echo "(Signed but not notarized: set MARKCRAFT_NOTARY_PROFILE to notarize; see INSTALLERS.md)"
    fi
fi
ditto "$APP" dist/MarkCraft.app

echo "Done:"
echo "  dist/MarkCraft.app"
echo "  $DMG"
if [ "$NOTARIZED" = 1 ]; then
    echo "  Signed and notarized: Macs open it without any warning."
else
    echo "  Not notarized: other Macs show a first-open warning (see INSTALLERS.md)."
fi
