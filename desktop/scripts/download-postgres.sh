#!/usr/bin/env bash
# Copyright (c) 2026 Interchouette-ITC
# SPDX-License-Identifier: BUSL-1.1

# Downloads portable PostgreSQL binaries into desktop/electron/binaries/postgres/ (not committed).
set -euo pipefail

POSTGRES_VERSION="${POSTGRES_VERSION:-18.7.0}"
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=download-common.sh
source "${SCRIPT_DIR}/download-common.sh"
OUT_DIR="${1:-${SCRIPT_DIR}/../electron/binaries/postgres}"
TMP_DIR="$(mktemp -d)"
BASE_URL="https://github.com/theseus-rs/postgresql-binaries/releases/download/${POSTGRES_VERSION}"

cleanup() {
  rm -rf "${TMP_DIR}"
}
trap cleanup EXIT

mkdir -p "$(dirname "${OUT_DIR}")"

postgres_is_installed() {
  local dir="$1"
  [[ -x "${dir}/bin/pg_ctl" && -x "${dir}/bin/initdb" ]]
}

install_tree() {
  local src="$1"
  rm -rf "${OUT_DIR}"
  mv "${src}" "${OUT_DIR}"
  echo "Installed ${OUT_DIR}"
}

download_failed() {
  if postgres_is_installed "${OUT_DIR}"; then
    echo "WARNING: PostgreSQL download failed or timed out; using existing install at ${OUT_DIR}" >&2
    echo "Set POSTGRES_FORCE_DOWNLOAD=1 to require a fresh download." >&2
    return 0
  fi
  echo "PostgreSQL download failed and no existing install found at ${OUT_DIR}" >&2
  return 1
}

download_linux() {
  local archive="postgresql-${POSTGRES_VERSION}-x86_64-unknown-linux-gnu.tar.gz"
  if ! curl_download "${BASE_URL}/${archive}" "${TMP_DIR}/${archive}"; then
    download_failed
    return $?
  fi
  tar --no-same-owner -xzf "${TMP_DIR}/${archive}" -C "${TMP_DIR}"
  install_tree "${TMP_DIR}/postgresql-${POSTGRES_VERSION}-x86_64-unknown-linux-gnu"
}

download_windows() {
  local archive="postgresql-${POSTGRES_VERSION}-x86_64-pc-windows-msvc.zip"
  if ! curl_download "${BASE_URL}/${archive}" "${TMP_DIR}/${archive}"; then
    download_failed
    return $?
  fi
  unzip -q "${TMP_DIR}/${archive}" -d "${TMP_DIR}"
  install_tree "${TMP_DIR}/postgresql-${POSTGRES_VERSION}-x86_64-pc-windows-msvc"
}

download_macos() {
  local arch suffix
  arch="$(uname -m)"
  case "${arch}" in
    arm64) suffix="aarch64-apple-darwin" ;;
    x86_64) suffix="x86_64-apple-darwin" ;;
    *)
      echo "Unsupported macOS architecture: ${arch}" >&2
      exit 1
      ;;
  esac
  local archive="postgresql-${POSTGRES_VERSION}-${suffix}.tar.gz"
  if ! curl_download "${BASE_URL}/${archive}" "${TMP_DIR}/${archive}"; then
    download_failed
    return $?
  fi
  tar --no-same-owner -xzf "${TMP_DIR}/${archive}" -C "${TMP_DIR}"
  install_tree "${TMP_DIR}/postgresql-${POSTGRES_VERSION}-${suffix}"
}

if postgres_is_installed "${OUT_DIR}" && [[ "${POSTGRES_FORCE_DOWNLOAD:-0}" != "1" ]]; then
  echo "Using existing PostgreSQL at ${OUT_DIR} (set POSTGRES_FORCE_DOWNLOAD=1 to re-download)"
  exit 0
fi

case "${POSTGRES_TARGETS:-host}" in
  all)
    echo "POSTGRES_TARGETS=all is not supported (one tree per platform). Use host." >&2
    exit 1
    ;;
  host)
    case "$(uname -s)" in
      Linux) download_linux ;;
      Darwin) download_macos ;;
      MINGW* | MSYS* | CYGWIN*)
        download_windows
        ;;
      *)
        echo "Unsupported host OS for PostgreSQL download: $(uname -s)" >&2
        exit 1
        ;;
    esac
    ;;
  *)
    echo "Unknown POSTGRES_TARGETS=${POSTGRES_TARGETS} (use host)" >&2
    exit 1
    ;;
esac
