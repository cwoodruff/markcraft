#!/bin/sh
# Packs the Linux build into MarkCraft-<version>-Linux-x86_64.tar.gz in dist/,
# with install.sh, the menu entry and icons. Run after `cargo build --release`.
set -e
cd "$(dirname "$0")/../.."
VERSION=$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)
ARCH=$(uname -m)
NAME="MarkCraft-$VERSION-Linux-$ARCH"
STAGE=$(mktemp -d)
DIR="$STAGE/$NAME"
mkdir -p "$DIR/icons" dist
install -m 755 target/release/MarkCraft "$DIR/markcraft"
install -m 755 packaging/linux/install.sh "$DIR/install.sh"
install -m 644 packaging/linux/markcraft.desktop "$DIR/markcraft.desktop"
for s in 64 128 256 512; do install -m 644 "assets/icons/$s.png" "$DIR/icons/$s.png"; done
tar -C "$STAGE" -czf "dist/$NAME.tar.gz" "$NAME"
echo "Done: dist/$NAME.tar.gz"
