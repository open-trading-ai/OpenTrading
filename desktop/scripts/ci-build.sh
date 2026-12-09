#!/usr/bin/env bash
# Copyright (c) 2026 Interchouette-ITC
# SPDX-License-Identifier: BUSL-1.1

# Builds the Electron desktop app for the current host OS (CI and local single-platform).
set -euo pipefail

# Opt out of @scarf/scarf install telemetry.
export SCARF_ANALYTICS=false

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"
ELECTRON_DIR="${REPO_ROOT}/desktop/electron"
RUST_RELEASE="${REPO_ROOT}/backend/target/release"

if [[ "${CI_RELEASE:-0}" == "1" && -f "${REPO_ROOT}/backend/.env" ]]; then
  echo "Refusing to package backend/.env in a release build" >&2
  exit 1
fi

PUBLISH_FLAG="never"
if [[ "${1:-}" == "--publish" && -n "${2:-}" ]]; then
  PUBLISH_FLAG="$2"
  shift 2
elif [[ "${1:-}" == "--publish" ]]; then
  echo "Usage: ci-build.sh [--publish always|onTag|never]" >&2
  exit 1
fi

cd "${REPO_ROOT}"

echo "==> Building WASM"
rustup target add wasm32-unknown-unknown
wasm-pack build --target web --release --out-dir pkg "${REPO_ROOT}/wasm" -- --locked
rm -f "${REPO_ROOT}/wasm/pkg/.gitignore"

echo "==> Building frontend"
cd "${REPO_ROOT}/frontend"
npm ci
npx nx build www --configuration=electron
npm run build:api
bash "${SCRIPT_DIR}/install-nest-dist-deps.sh"

echo "==> Building Rust API and MCP"
cd "${REPO_ROOT}/backend"
cargo build --release --locked --bin open-trading-api --bin open-trading-mcp

echo "==> Downloading PostgREST"
POSTGREST_TARGETS=host bash "${SCRIPT_DIR}/download-postgrest.sh"

echo "==> Downloading PostgreSQL"
POSTGRES_TARGETS=host bash "${SCRIPT_DIR}/download-postgres.sh"

echo "==> Building PostgreSQL template"
make -C "${REPO_ROOT}" desktop-build-postgres-template POSTGRES_VERSION="${POSTGRES_VERSION:-18.7.0}"

echo "==> Staging backend.env for Electron sidecar"
if [[ -f "${REPO_ROOT}/backend/.env" ]]; then
  cp "${REPO_ROOT}/backend/.env" "${ELECTRON_DIR}/backend.env"
  echo "    Copied backend/.env -> desktop/electron/backend.env (LLM + Slack feedback vars)"
else
  echo "    Warning: ${REPO_ROOT}/backend/.env not found; LLM demo keys and Slack feedback will be unset in packaged app" >&2
  printf '# LLM and Slack feedback keys unset — copy backend/.env before packaging\n' > "${ELECTRON_DIR}/backend.env"
fi

echo "==> Staging Rust API and MCP binaries"
mkdir -p "${ELECTRON_DIR}/binaries"
if [[ -f "${RUST_RELEASE}/open-trading-api.exe" ]]; then
  cp "${RUST_RELEASE}/open-trading-api.exe" "${ELECTRON_DIR}/binaries/"
  cp "${RUST_RELEASE}/open-trading-mcp.exe" "${ELECTRON_DIR}/binaries/"
else
  cp "${RUST_RELEASE}/open-trading-api" "${ELECTRON_DIR}/binaries/"
  cp "${RUST_RELEASE}/open-trading-mcp" "${ELECTRON_DIR}/binaries/"
fi

echo "==> Packaging Electron app (publish=${PUBLISH_FLAG})"
cd "${ELECTRON_DIR}"
npm ci
case "$(uname -s)" in
  Linux)
    npx electron-builder --linux -p "${PUBLISH_FLAG}"
    ;;
  MINGW* | MSYS* | CYGWIN*)
    npx electron-builder --win -p "${PUBLISH_FLAG}"
    ;;
  Darwin)
    npx electron-builder --mac -p "${PUBLISH_FLAG}"
    ;;
  *)
    echo "Unsupported host OS for desktop CI build: $(uname -s)" >&2
    exit 1
    ;;
esac

if [[ "$(uname -s)" == "Linux" ]]; then
  echo "==> Verifying Linux release artifacts (AppImage + deb + rpm)"
  shopt -s nullglob
  appimages=(release/OpenTrading-*.AppImage)
  debs=(release/OpenTrading-*.deb)
  rpms=(release/OpenTrading-*.rpm)
  if [[ ${#appimages[@]} -eq 0 ]]; then
    echo "Missing AppImage in release/" >&2
    exit 1
  fi
  if [[ ${#debs[@]} -eq 0 ]]; then
    echo "Missing .deb in release/" >&2
    exit 1
  fi
  if [[ ${#rpms[@]} -eq 0 ]]; then
    echo "Missing .rpm in release/ (install rpm/rpmbuild: sudo apt install rpm)" >&2
    exit 1
  fi
  dpkg-deb --info "${debs[0]}"
  # Avoid SIGPIPE under `set -o pipefail` when head closes early.
  dpkg-deb --contents "${debs[0]}" | head -20 || true
  ls -lh "${appimages[0]}" "${debs[0]}" "${rpms[0]}"
fi

echo "==> Desktop build complete"
ls -la "${ELECTRON_DIR}/release/"
