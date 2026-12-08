#!/bin/bash
# Build Chaptercast, install it to ~/.cargo/bin, and add it to the desktop's app launcher.
set -euo pipefail
cd "$(dirname "$0")"
cargo install --path .
BIN="${CARGO_HOME:-$HOME/.cargo}/bin/chaptercast"
APPS="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
ICONS="${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/scalable/apps"
mkdir -p "$APPS" "$ICONS"
install -m644 assets/chaptercast.svg "$ICONS/chaptercast.svg"
# Launchers don't read your shell's PATH, so point at the binary directly.
sed "s|^Exec=.*|Exec=$BIN %F|; s|^Icon=.*|Icon=chaptercast|" chaptercast.desktop > "$APPS/chaptercast.desktop"
command -v update-desktop-database >/dev/null && update-desktop-database "$APPS" 2>/dev/null || true
command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q "${ICONS%/scalable/apps}" 2>/dev/null || true
echo "Installed $BIN and added Chaptercast to the app launcher."
