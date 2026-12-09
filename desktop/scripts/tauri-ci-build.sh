#!/usr/bin/env bash
# SPDX-License-Identifier: BUSL-1.1
# Builds the Tauri desktop app for the current host OS (CI and local single-platform).
set -euo pipefail

# Opt out of @scarf/scarf install telemetry.
export SCARF_ANALYTICS=false

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"
TAURI_DIR="${REPO_ROOT}/desktop/tauri"
TAURI_RESOURCES="${TAURI_DIR}/src-tauri/resources"
ELECTRON_BINARIES="${REPO_ROOT}/desktop/electron/binaries"
RUST_RELEASE="${REPO_ROOT}/backend/target/release"

if [[ "${CI_RELEASE:-0}" == "1" && -f "${REPO_ROOT}/backend/.env" ]]; then
  echo "Refusing to package backend/.env in a release build" >&2
  exit 1
fi

cd "${REPO_ROOT}"

echo "==> Building WASM"
rustup target add wasm32-unknown-unknown
wasm-pack build --target web --release --out-dir pkg "${REPO_ROOT}/wasm" -- --locked
rm -f "${REPO_ROOT}/wasm/pkg/.gitignore"

echo "==> Building frontend (electron config)"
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

echo "==> Staging Node.js from PATH"
bash "${SCRIPT_DIR}/stage-node.sh"

echo "==> Staging resources into src-tauri/resources/"
mkdir -p "${TAURI_RESOURCES}/binaries"
mkdir -p "${TAURI_RESOURCES}/postgres"

# backend.env
if [[ -f "${REPO_ROOT}/backend/.env" ]]; then
  cp "${REPO_ROOT}/backend/.env" "${TAURI_RESOURCES}/backend.env"
  echo "    Copied backend/.env -> src-tauri/resources/backend.env"
else
  echo "    Warning: ${REPO_ROOT}/backend/.env not found; LLM keys will be unset in packaged app" >&2
  printf '# LLM keys unset — copy backend/.env before packaging\n' > "${TAURI_RESOURCES}/backend.env"
fi

# Nest API dist (with production node_modules)
echo "    Staging nest-api/"
rm -rf "${TAURI_RESOURCES}/nest-api"
cp -r "${REPO_ROOT}/frontend/dist/apps/api" "${TAURI_RESOURCES}/nest-api"
# Keep placeholder tracked by git (contents of nest-api/ are gitignored).
touch "${TAURI_RESOURCES}/nest-api/.gitkeep"

# Rust binaries
echo "    Staging Rust binaries"
if [[ -f "${RUST_RELEASE}/open-trading-api.exe" ]]; then
  cp "${RUST_RELEASE}/open-trading-api.exe" "${TAURI_RESOURCES}/binaries/"
  cp "${RUST_RELEASE}/open-trading-mcp.exe"  "${TAURI_RESOURCES}/binaries/"
else
  cp "${RUST_RELEASE}/open-trading-api" "${TAURI_RESOURCES}/binaries/"
  cp "${RUST_RELEASE}/open-trading-mcp" "${TAURI_RESOURCES}/binaries/"
fi

# PostgREST
echo "    Staging PostgREST"
case "$(uname -s)" in
  MINGW* | MSYS* | CYGWIN*)
    cp "${ELECTRON_BINARIES}/postgrest.exe" "${TAURI_RESOURCES}/binaries/"
    ;;
  *)
    cp "${ELECTRON_BINARIES}/postgrest" "${TAURI_RESOURCES}/binaries/"
    ;;
esac

# PostgreSQL directory tree
echo "    Staging PostgreSQL"
cp -r "${ELECTRON_BINARIES}/postgres/." "${TAURI_RESOURCES}/postgres/"

# Node binary
echo "    Staging Node.js"
case "$(uname -s)" in
  MINGW* | MSYS* | CYGWIN*)
    cp "${ELECTRON_BINARIES}/node.exe" "${TAURI_RESOURCES}/binaries/"
    ;;
  *)
    cp "${ELECTRON_BINARIES}/node" "${TAURI_RESOURCES}/binaries/"
    ;;
esac

# PostgreSQL template archive
echo "    Staging postgres-template.tar.gz"
PG_TEMPLATE="${ELECTRON_BINARIES}/postgres-template.tar.gz"
if [[ -f "${PG_TEMPLATE}" ]]; then
  cp "${PG_TEMPLATE}" "${TAURI_RESOURCES}/postgres-template.tar.gz"
else
  echo "    Warning: postgres-template.tar.gz not found in ${ELECTRON_BINARIES}" >&2
fi

# Optional: sync VERSION into Tauri manifests
if [[ -n "${VERSION:-}" ]]; then
  echo "==> Syncing version ${VERSION} into Tauri manifests"
  # package.json
  PKG_JSON="${TAURI_DIR}/package.json"
  if [[ -f "${PKG_JSON}" ]]; then
    tmp_pkg="$(mktemp)"
    node -e "
      const fs = require('fs');
      const p = JSON.parse(fs.readFileSync('${PKG_JSON}', 'utf8'));
      p.version = '${VERSION}';
      fs.writeFileSync('${tmp_pkg}', JSON.stringify(p, null, 2) + '\n');
    "
    mv "${tmp_pkg}" "${PKG_JSON}"
    echo "    Updated ${PKG_JSON}"
  fi
  # tauri.conf.json
  TAURI_CONF="${TAURI_DIR}/src-tauri/tauri.conf.json"
  if [[ -f "${TAURI_CONF}" ]]; then
    tmp_conf="$(mktemp)"
    node -e "
      const fs = require('fs');
      const c = JSON.parse(fs.readFileSync('${TAURI_CONF}', 'utf8'));
      if (c.package) c.package.version = '${VERSION}';
      if (c.version !== undefined) c.version = '${VERSION}';
      fs.writeFileSync('${tmp_conf}', JSON.stringify(c, null, 2) + '\n');
    "
    mv "${tmp_conf}" "${TAURI_CONF}"
    echo "    Updated ${TAURI_CONF}"
  fi
  # src-tauri/Cargo.toml
  CARGO_TOML="${TAURI_DIR}/src-tauri/Cargo.toml"
  if [[ -f "${CARGO_TOML}" ]]; then
    sed -i "s/^version = \".*\"/version = \"${VERSION}\"/" "${CARGO_TOML}"
    echo "    Updated ${CARGO_TOML}"
  fi
fi

echo "==> Packaging Tauri app"
cd "${TAURI_DIR}"
npm ci
env -u CARGO_TARGET_DIR npx tauri build

if [[ "$(uname -s)" == "Linux" ]]; then
  echo "==> Verifying Linux release artifacts (AppImage + deb + rpm)"
  shopt -s nullglob
  appimages=("${TAURI_DIR}/src-tauri/target/release/bundle/appimage/"*.AppImage)
  debs=("${TAURI_DIR}/src-tauri/target/release/bundle/deb/"*.deb)
  rpms=("${TAURI_DIR}/src-tauri/target/release/bundle/rpm/"*.rpm)
  if [[ ${#appimages[@]} -eq 0 ]]; then
    echo "Missing AppImage in src-tauri/target/release/bundle/appimage/" >&2
    exit 1
  fi
  if [[ ${#debs[@]} -eq 0 ]]; then
    echo "Missing .deb in src-tauri/target/release/bundle/deb/" >&2
    exit 1
  fi
  if [[ ${#rpms[@]} -eq 0 ]]; then
    echo "Missing .rpm in src-tauri/target/release/bundle/rpm/ (install rpm/rpmbuild: sudo apt install rpm)" >&2
    exit 1
  fi

  echo "==> Renaming Tauri artifacts (distinct from Electron OpenTrading-*)"
  rename_tauri() {
    local f="$1"
    local base dir dest
    base="$(basename "${f}")"
    dir="$(dirname "${f}")"
    if [[ "${base}" == OpenTrading-Tauri* ]]; then
      echo "    ${f}"
      ls -lh "${f}"
      return 0
    fi
    dest="${dir}/OpenTrading-Tauri-${base}"
    mv -f "${f}" "${dest}"
    echo "    ${dest}"
    ls -lh "${dest}"
  }
  for f in "${appimages[@]}" "${debs[@]}" "${rpms[@]}"; do
    [[ -f "${f}" ]] || continue
    rename_tauri "${f}"
  done
fi

echo "==> Tauri build complete"
echo "    Resources staged: ${TAURI_RESOURCES}"
echo "    Bundle output:    ${TAURI_DIR}/src-tauri/target/release/bundle/"
