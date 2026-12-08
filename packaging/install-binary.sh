#!/bin/bash
# Install a downloaded Chaptercast build for this user: the program goes in ~/.local/bin,
# and it's added, with an icon, to the desktop's app launcher.
set -euo pipefail
cd "$(dirname "$0")"
BIN_DIR="$HOME/.local/bin"
APPS="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
ICONS="${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/scalable/apps"
mkdir -p "$BIN_DIR" "$APPS" "$ICONS"
install -m755 chaptercast "$BIN_DIR/chaptercast"
install -m644 assets/chaptercast.svg "$ICONS/chaptercast.svg"
sed "s|^Exec=.*|Exec=$BIN_DIR/chaptercast %F|; s|^Icon=.*|Icon=chaptercast|" chaptercast.desktop > "$APPS/chaptercast.desktop"
command -v update-desktop-database >/dev/null && update-desktop-database "$APPS" 2>/dev/null || true
command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q "${ICONS%/scalable/apps}" 2>/dev/null || true
echo "Installed $BIN_DIR/chaptercast and added Chaptercast to the app launcher."
command -v ffmpeg >/dev/null || echo "note: Chaptercast needs ffmpeg; install it with your package manager." >&2
