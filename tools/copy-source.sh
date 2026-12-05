#!/bin/bash
# Copies MarkCraft's source code into a folder of your choice, ready to open,
# build and put in Git. Build output (target, dist) and test pictures (shots)
# are left out. Nothing in the destination is deleted; files are added or
# updated, so it is safe to run again later to bring the copy up to date.
#
#   bash tools/copy-source.sh                 # copies to ~/Git/markcraft
#   bash tools/copy-source.sh /some/folder    # or anywhere you like
set -euo pipefail
SRC="$(cd "$(dirname "$0")/.." && pwd)"
DEST="${1:-$HOME/Git/markcraft}"

mkdir -p "$DEST"
rsync -a \
    --exclude '/target/' \
    --exclude '/dist/' \
    --exclude '/shots/' \
    --exclude '/.claude/' \
    --exclude '.DS_Store' \
    "$SRC/" "$DEST/"

echo "MarkCraft's source code is now in: $DEST"
echo
echo "To build and run it there:"
echo "  cd \"$DEST\""
echo "  cargo run --release"
