#!/usr/bin/env bash
set -euo pipefail

# Installs Keepsh for the current user under ~/.local without requiring sudo.
SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
PREFIX="${HOME}/.local"

install -Dm755 "${SCRIPT_DIR}/keepsh" "${PREFIX}/bin/keepsh"
install -Dm644 "${SCRIPT_DIR}/com.keepsh.App.desktop" "${PREFIX}/share/applications/com.keepsh.App.desktop"
install -Dm644 "${SCRIPT_DIR}/com.keepsh.App.svg" "${PREFIX}/share/icons/hicolor/scalable/apps/com.keepsh.App.svg"
install -Dm644 "${SCRIPT_DIR}/com.keepsh.App.metainfo.xml" "${PREFIX}/share/metainfo/com.keepsh.App.metainfo.xml"

if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "${PREFIX}/share/applications" >/dev/null 2>&1 || true
fi

echo "Installed Keepsh to ${PREFIX}/bin/keepsh"
echo "Make sure ${PREFIX}/bin is in your PATH."
