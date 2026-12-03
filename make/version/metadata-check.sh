#!/usr/bin/env bash
# Copyright (c) 2026 Interchouette-ITC
# SPDX-License-Identifier: BUSL-1.1

# Verify product description/keywords match legal/product-metadata.json (CI + local).

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
META_JSON="${REPO_ROOT}/legal/product-metadata.json"

if ! command -v jq >/dev/null 2>&1; then
  echo "❌ jq is required for metadata-check" >&2
  exit 1
fi

if [[ ! -f "${META_JSON}" ]]; then
  echo "❌ Missing ${META_JSON}" >&2
  exit 1
fi

DESCRIPTION="$(jq -r '.description' "${META_JSON}")"
TAGLINE="$(jq -r '.tagline' "${META_JSON}")"
WASM_DESCRIPTION="$(jq -r '.wasmDescription' "${META_JSON}")"
HOMEPAGE="$(jq -r '.homepage' "${META_JSON}")"
KEYWORDS_CSV="$(jq -r '.keywords | join(", ")' "${META_JSON}")"

fail=0

check_contains() {
  local label="$1"
  local file="$2"
  local needle="$3"
  if [[ ! -f "${file}" ]]; then
    echo "❌ ${label}: missing file ${file}" >&2
    fail=1
    return
  fi
  if ! grep -Fq "${needle}" "${file}"; then
    echo "❌ ${label}: expected text not found in ${file}" >&2
    echo "   needle: ${needle}" >&2
    fail=1
    return
  fi
  echo "✅ ${label}"
}

check_keyword() {
  local label="$1"
  local file="$2"
  local keyword="$3"
  if [[ ! -f "${file}" ]]; then
    echo "❌ ${label}: missing file ${file}" >&2
    fail=1
    return
  fi
  if ! grep -Fq "${keyword}" "${file}"; then
    echo "❌ ${label}: keyword '${keyword}' not found in ${file}" >&2
    fail=1
    return
  fi
}

echo "Product metadata check"
echo "======================"
echo ""

check_contains "backend/Cargo.toml description" \
  "${REPO_ROOT}/backend/Cargo.toml" "${DESCRIPTION}"

while IFS= read -r keyword; do
  check_keyword "backend/Cargo.toml keyword" \
    "${REPO_ROOT}/backend/Cargo.toml" "${keyword}"
done < <(jq -r '.keywords[]' "${META_JSON}")

check_contains "wasm/Cargo.toml description" \
  "${REPO_ROOT}/wasm/Cargo.toml" "${WASM_DESCRIPTION}"

check_contains "frontend/package.json description" \
  "${REPO_ROOT}/frontend/package.json" "${DESCRIPTION}"

while IFS= read -r keyword; do
  check_keyword "frontend/package.json keyword" \
    "${REPO_ROOT}/frontend/package.json" "${keyword}"
done < <(jq -r '.keywords[]' "${META_JSON}")

check_contains "frontend/package.json homepage" \
  "${REPO_ROOT}/frontend/package.json" "${HOMEPAGE}"

REPOSITORY="$(jq -r '.repository' "${META_JSON}")"
check_contains "frontend/package.json repository" \
  "${REPO_ROOT}/frontend/package.json" "${REPOSITORY}.git"
check_contains "desktop/electron/package.json homepage" \
  "${REPO_ROOT}/desktop/electron/package.json" "${HOMEPAGE}"
check_contains "desktop/electron/package.json repository" \
  "${REPO_ROOT}/desktop/electron/package.json" "${REPOSITORY}.git"
check_contains "backend/Cargo.toml homepage" \
  "${REPO_ROOT}/backend/Cargo.toml" "${HOMEPAGE}"
check_contains "backend/Cargo.toml repository" \
  "${REPO_ROOT}/backend/Cargo.toml" "${REPOSITORY}"

check_contains "desktop/electron/package.json description" \
  "${REPO_ROOT}/desktop/electron/package.json" "${DESCRIPTION}"

while IFS= read -r keyword; do
  check_keyword "desktop/electron/package.json keyword" \
    "${REPO_ROOT}/desktop/electron/package.json" "${keyword}"
done < <(jq -r '.keywords[]' "${META_JSON}")

check_contains "desktop/electron deb Comment" \
  "${REPO_ROOT}/desktop/electron/package.json" "${TAGLINE}"

check_contains "docker/Dockerfile OCI description" \
  "${REPO_ROOT}/docker/Dockerfile" "${TAGLINE}"

check_contains "docker/Dockerfile-sql OCI description" \
  "${REPO_ROOT}/docker/Dockerfile-sql" "${TAGLINE}"

echo ""
echo "Version alignment (backend/Cargo.toml is canonical):"
node "${REPO_ROOT}/make/version/version-check.mjs" || fail=1

echo ""
if [[ "${fail}" -ne 0 ]]; then
  echo "❌ Metadata check failed. Sync surfaces from legal/product-metadata.json" >&2
  exit 1
fi

echo "✅ All metadata checks passed"
echo "   keywords: ${KEYWORDS_CSV}"
