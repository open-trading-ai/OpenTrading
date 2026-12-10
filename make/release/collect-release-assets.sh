#!/usr/bin/env bash
# Copyright (c) 2026 Interchouette-ITC
# SPDX-License-Identifier: BUSL-1.1
#
# Collect only product installers / updater metadata from the desktop build
# output. Never ship unpacked app trees, postgres tools, or linuxdeploy helpers.
set -euo pipefail

: "${DESKTOP_SHELL:?DESKTOP_SHELL is required}"
: "${PLATFORM:?PLATFORM is required}"
mkdir -p release-assets

case "$DESKTOP_SHELL" in
  electron) source_dir=desktop/electron/release ;;
  tauri) source_dir=desktop/tauri/src-tauri/target/release/bundle ;;
  *) echo "Unsupported desktop shell: $DESKTOP_SHELL" >&2; exit 1 ;;
esac
[[ -d "$source_dir" ]] || { echo "Missing bundle directory: $source_dir" >&2; exit 1; }

is_product_asset() {
  local name=$1
  case "$name" in
    *linuxdeploy*) return 1 ;;
    OpenTrading.exe) return 1 ;;
    latest*.yml) return 0 ;;
    OpenTrading-Setup-*.exe | OpenTrading-Setup-*.exe.blockmap) return 0 ;;
    OpenTrading*.AppImage | OpenTrading*.deb | OpenTrading*.rpm) return 0 ;;
    OpenTrading*.dmg | OpenTrading*.dmg.blockmap) return 0 ;;
    OpenTrading*.zip | OpenTrading*.zip.blockmap) return 0 ;;
    OpenTrading*_x64-setup.exe | OpenTrading*_en-US.msi | OpenTrading*.msi) return 0 ;;
    *) return 1 ;;
  esac
}

while IFS= read -r -d '' file; do
  # Skip unpacked Electron trees (postgres / node / sidecar .exe noise).
  case "$file" in
    */win-unpacked/* | */linux-unpacked/* | */mac/* | */mac-arm64/*) continue ;;
  esac
  name="$(basename "$file")"
  is_product_asset "$name" || continue
  if [[ "$DESKTOP_SHELL" == tauri && "$name" != OpenTrading-Tauri-* ]]; then
    name="OpenTrading-Tauri-$name"
  fi
  [[ ! -e "release-assets/$name" ]] || { echo "Duplicate asset: $name" >&2; exit 1; }
  cp "$file" "release-assets/$name"
done < <(find "$source_dir" -type f -print0)

require_asset() {
  local pattern="$1"
  compgen -G "release-assets/$pattern" > /dev/null || {
    echo "Missing $DESKTOP_SHELL $PLATFORM asset matching $pattern" >&2
    exit 1
  }
}
case "$PLATFORM" in
  linux-x64)
    require_asset '*.AppImage'
    require_asset '*.deb'
    require_asset '*.rpm'
    ;;
  windows-x64)
    if [[ "$DESKTOP_SHELL" == electron ]]; then
      require_asset 'OpenTrading-Setup-*.exe'
    else
      require_asset '*_x64-setup.exe'
      require_asset '*.msi'
    fi
    ;;
  macos-arm64)
    require_asset '*.dmg'
    if [[ "$DESKTOP_SHELL" == electron ]]; then require_asset '*.zip'; fi
    ;;
  *) echo "Unsupported platform: $PLATFORM" >&2; exit 1 ;;
esac
if [[ "$DESKTOP_SHELL" == electron ]]; then
  case "$PLATFORM" in
    linux-x64) require_asset 'latest-linux.yml' ;;
    windows-x64) require_asset 'latest.yml' ;;
    macos-arm64) require_asset 'latest-mac.yml' ;;
  esac
fi
