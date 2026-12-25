#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
BIN_SRC="$ROOT_DIR/target/release/enki"
if [ -x "$ROOT_DIR/enki" ]; then
    BIN_SRC="$ROOT_DIR/enki"
fi
BIN_DIR="${XDG_BIN_HOME:-$HOME/.local/bin}"
DATA_DIR="${XDG_DATA_HOME:-$HOME/.local/share}"
APP_DIR="$DATA_DIR/applications"
ICON_DIR="$DATA_DIR/icons/hicolor/scalable/apps"

if [ ! -x "$BIN_SRC" ] || [ "${1:-}" = "--rebuild" ]; then
    echo "Building enki (release)..."
    cargo build --release -p enki-app --manifest-path "$ROOT_DIR/Cargo.toml"
fi

mkdir -p "$BIN_DIR" "$APP_DIR" "$ICON_DIR"
install -Dm755 "$BIN_SRC" "$BIN_DIR/enki"
install -Dm644 "$ROOT_DIR/packaging/linux/enki.desktop" "$APP_DIR/enki.desktop"
install -Dm644 "$ROOT_DIR/assets/icon.svg" "$ICON_DIR/enki.svg"

if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$APP_DIR" >/dev/null 2>&1 || true
fi

if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -f -t "$DATA_DIR/icons/hicolor" >/dev/null 2>&1 || true
fi

echo "Installed:"
echo "  binary:  $BIN_DIR/enki"
echo "  desktop: $APP_DIR/enki.desktop"
echo "  icon:    $ICON_DIR/enki.svg"
echo ""
echo "Optional: make Enki Darkroom the default app for camera RAW files:"
echo "  xdg-mime default enki.desktop image/x-adobe-dng image/x-canon-cr2 image/x-canon-cr3 image/x-nikon-nef image/x-sony-arw image/x-fuji-raf"
