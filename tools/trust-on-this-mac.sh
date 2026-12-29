#!/bin/bash
# Tells this Mac that you trust MarkCraft, so it opens without the
# "Apple could not verify…" / "unidentified developer" warning.
#
# Use it on your own Macs when MarkCraft isn't signed with an Apple Developer
# ID (1.2.6 isn't), and again for each new version you download. It removes the
# "downloaded from the internet" mark (quarantine) that macOS puts on files
# copied by browser, AirDrop, Mail or Messages. It changes nothing else.
#
#   bash trust-on-this-mac.sh                       # /Applications/MarkCraft.app
#   bash trust-on-this-mac.sh ~/Downloads/MarkCraft-1.2.6-macOS.dmg
set -euo pipefail
TARGET="${1:-/Applications/MarkCraft.app}"

if [ ! -e "$TARGET" ]; then
    echo "Couldn't find $TARGET."
    echo "Drag MarkCraft into Applications first, or give the path to the app or .dmg."
    exit 1
fi

if xattr -r -d com.apple.quarantine "$TARGET" 2>/dev/null || [ -z "$(xattr -r "$TARGET" 2>/dev/null | grep quarantine)" ]; then
    echo "Done: $TARGET is trusted on this Mac. Open MarkCraft as usual."
else
    echo "macOS didn't allow the change. Try again with:"
    echo "  sudo xattr -r -d com.apple.quarantine \"$TARGET\""
    exit 1
fi
