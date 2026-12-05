#!/bin/sh
# Installs MarkCraft for the current user (no sudo needed):
#   ~/.local/bin/markcraft, a menu entry and the icon.
# Run it from the unpacked folder:   ./install.sh
# To remove MarkCraft later:          ./install.sh --uninstall
set -e
cd "$(dirname "$0")"
BIN="$HOME/.local/bin"
APPS="$HOME/.local/share/applications"
ICONS="$HOME/.local/share/icons/hicolor"

if [ "${1:-}" = "--uninstall" ]; then
    rm -f "$BIN/markcraft" "$APPS/markcraft.desktop"
    for s in 64 128 256 512; do rm -f "$ICONS/${s}x${s}/apps/markcraft.png"; done
    echo "MarkCraft removed."
    exit 0
fi

mkdir -p "$BIN" "$APPS"
install -m 755 markcraft "$BIN/markcraft"
install -m 644 markcraft.desktop "$APPS/markcraft.desktop"
for s in 64 128 256 512; do
    mkdir -p "$ICONS/${s}x${s}/apps"
    install -m 644 "icons/${s}.png" "$ICONS/${s}x${s}/apps/markcraft.png"
done
command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "$APPS" || true
command -v gtk-update-icon-cache >/dev/null 2>&1 && gtk-update-icon-cache -q "$HOME/.local/share/icons/hicolor" || true
# Open Markdown files with MarkCraft.
if command -v xdg-mime >/dev/null 2>&1; then
    xdg-mime default markcraft.desktop text/markdown text/x-markdown || true
    echo "Markdown (.md) files now open in MarkCraft."
fi

echo "MarkCraft is installed. Find it in your applications menu, or run: markcraft"
case ":$PATH:" in
    *":$BIN:"*) ;;
    *) echo "(Tip: add $BIN to your PATH to start it from a terminal.)" ;;
esac
