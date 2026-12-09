#!/usr/bin/env bash
# Copyright (c) 2026 Interchouette-ITC
# SPDX-License-Identifier: BUSL-1.1

# Builds a pre-initialized PostgreSQL data directory tarball for packaged Electron first launch.
set -euo pipefail

POSTGRES_USER="open_trading"
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"
PG_BIN_DIR="${SCRIPT_DIR}/../electron/binaries/postgres"
OUT_ARCHIVE="${SCRIPT_DIR}/../electron/binaries/postgres-template.tar.gz"
INIT_SQL="${REPO_ROOT}/docker/init.sql"
BOOTSTRAP_SQL="${REPO_ROOT}/docker/bootstrap-roles.sql"
POSTGRES_PASSWORD_API="${POSTGRES_PASSWORD_API:-dev-secret-rust-api}"
POSTGRES_PASSWORD_REST="${POSTGRES_PASSWORD_REST:-dev-secret-postgrest}"

WORK_DIR="$(mktemp -d)"
PGDATA="${WORK_DIR}/pgdata"
LOG_FILE="${WORK_DIR}/postgres-build.log"

bin_name() {
  if [[ "$(uname -s)" == MINGW* || "$(uname -s)" == MSYS* || "$(uname -s)" == CYGWIN* ]]; then
    echo "$1.exe"
  else
    echo "$1"
  fi
}

cleanup() {
  # Stop the temp server before deleting PGDATA (Windows: Device or resource busy).
  if [[ -n "${PGDATA:-}" && -d "${PGDATA}" && -x "${PG_BIN_DIR}/bin/$(bin_name pg_ctl)" ]]; then
    setup_env
    "$(pg_bin pg_ctl)" -D "${PGDATA}" -m immediate stop >/dev/null 2>&1 || true
    sleep 1
  fi
  if [[ -n "${WORK_DIR:-}" && -d "${WORK_DIR}" ]]; then
    rm -rf "${WORK_DIR}" 2>/dev/null || true
  fi
}
trap cleanup EXIT

pg_bin() {
  echo "${PG_BIN_DIR}/bin/$(bin_name "$1")"
}

setup_env() {
  export PGDATA="${PGDATA}"
  local bin_dir="${PG_BIN_DIR}/bin"
  local lib_dir="${PG_BIN_DIR}/lib"
  export PATH="${bin_dir}:${PATH:-}"
  if [[ "$(uname -s)" != MINGW* && "$(uname -s)" != MSYS* && "$(uname -s)" != CYGWIN* ]]; then
    export LD_LIBRARY_PATH="${lib_dir}${LD_LIBRARY_PATH:+:${LD_LIBRARY_PATH}}"
  fi
}

run_pg() {
  setup_env
  "$@"
}

require_binary() {
  if [[ ! -x "$(pg_bin "$1")" ]]; then
    echo "Missing PostgreSQL binary: $(pg_bin "$1")" >&2
    echo "Run: make desktop-download-postgres" >&2
    exit 1
  fi
}

# theseus-rs Linux archives link libxml2.so.2 (and friends) from the host.
ensure_linux_host_libs() {
  [[ "$(uname -s)" == "Linux" ]] || return 0
  local postgres_bin
  postgres_bin="$(pg_bin postgres)"
  [[ -x "$postgres_bin" ]] || return 0
  setup_env
  if "$postgres_bin" -V >/dev/null 2>&1; then
    return 0
  fi
  if command -v apt-get >/dev/null 2>&1 && { [[ "${CI:-}" == "true" ]] || [[ "$(id -u)" -eq 0 ]]; }; then
    echo "Installing host libs for bundled PostgreSQL (libxml2)..." >&2
    sudo apt-get update -qq
    sudo apt-get install -y libxml2 liblz4-1 libzstd1
  fi
  if ! "$postgres_bin" -V >/dev/null 2>&1; then
    echo "Bundled postgres cannot start (missing shared libs, often libxml2.so.2)." >&2
    echo "Install: sudo apt-get install -y libxml2" >&2
    ldd "$postgres_bin" >&2 || true
    exit 1
  fi
}

port_in_use() {
  local port="$1"
  if command -v ss >/dev/null 2>&1; then
    ss -tlnH "sport = :${port}" 2>/dev/null | grep -q .
    return $?
  fi
  if command -v netstat >/dev/null 2>&1; then
    netstat -tln 2>/dev/null | grep -qE ":${port}([^0-9]|$)"
    return $?
  fi
  return 1
}

pick_build_port() {
  local port
  if [[ -n "${BUILD_PORT:-}" ]]; then
    if ! port_in_use "${BUILD_PORT}"; then
      echo "${BUILD_PORT}"
      return 0
    fi
    echo "Port ${BUILD_PORT} is in use (is the Electron app running?). Trying another port…" >&2
  fi
  for port in $(seq 15433 15533); do
    if ! port_in_use "${port}"; then
      echo "${port}"
      return 0
    fi
  done
  echo "No free TCP port found for postgres template build (15433–15533)" >&2
  return 1
}

BUILD_PORT="$(pick_build_port)"

wait_ready() {
  local deadline=$((SECONDS + 120))
  local isready
  isready="$(pg_bin pg_isready)"
  while (( SECONDS < deadline )); do
    # Unix socket (auth-local=trust). TCP -h 127.0.0.1 can fail while the server is up.
    if run_pg "${isready}" -p "${BUILD_PORT}" -U "${POSTGRES_USER}" >/dev/null 2>&1; then
      return 0
    fi
    if run_pg "${isready}" -h localhost -p "${BUILD_PORT}" -U "${POSTGRES_USER}" >/dev/null 2>&1; then
      return 0
    fi
    sleep 0.25
  done
  echo "PostgreSQL did not become ready on port ${BUILD_PORT}" >&2
  if [[ -f "${LOG_FILE}" ]]; then
    echo "--- postgres log (tail) ---" >&2
    tail -n 40 "${LOG_FILE}" >&2 || true
  fi
  echo "--- pg_isready (diagnostic) ---" >&2
  run_pg "${isready}" -p "${BUILD_PORT}" -U "${POSTGRES_USER}" >&2 || true
  run_pg "${isready}" -h localhost -p "${BUILD_PORT}" -U "${POSTGRES_USER}" >&2 || true
  return 1
}

start_postgres() {
  local attempt
  for attempt in 1 2 3; do
    rm -f "${PGDATA}/postmaster.pid" "${PGDATA}/postmaster.opts"
    if run_pg "$(pg_bin pg_ctl)" \
      -D "${PGDATA}" \
      -l "${LOG_FILE}" \
      -o "-p ${BUILD_PORT}" \
      -w \
      -t 120 \
      start; then
      return 0
    fi
    echo "pg_ctl start attempt ${attempt}/3 failed on port ${BUILD_PORT}" >&2
    if [[ -f "${LOG_FILE}" ]]; then
      echo "--- postgres log (tail) ---" >&2
      tail -n 30 "${LOG_FILE}" >&2 || true
    fi
    run_pg "$(pg_bin pg_ctl)" -D "${PGDATA}" -m immediate stop 2>/dev/null || true
    sleep 1
  done
  return 1
}

require_binary pg_ctl
require_binary postgres
require_binary initdb
require_binary psql
require_binary pg_isready
ensure_linux_host_libs

if [[ ! -f "${INIT_SQL}" ]]; then
  echo "init.sql not found: ${INIT_SQL}" >&2
  exit 1
fi
if [[ ! -f "${BOOTSTRAP_SQL}" ]]; then
  echo "bootstrap-roles.sql not found: ${BOOTSTRAP_SQL}" >&2
  exit 1
fi

mkdir -p "${PGDATA}"

# Windows clients have no Unix sockets: they hit TCP localhost. Use host trust
# for the throwaway build cluster, then rewrite pg_hba to scram before packaging
# so the shipped template matches Linux.
echo "Running initdb..."
run_pg "$(pg_bin initdb)" \
  -D "${PGDATA}" \
  -U "${POSTGRES_USER}" \
  --auth-local=trust \
  --auth-host=trust \
  -E UTF8 \
  --locale=C

echo "Starting temporary PostgreSQL on port ${BUILD_PORT}..."
if ! start_postgres; then
  echo "Failed to start PostgreSQL for template build." >&2
  echo "Tip: quit the Electron app if it is running (it uses port 15433)." >&2
  exit 1
fi

wait_ready

# Prefer TCP loopback so Windows and Linux take the same path.
echo "Creating application database..."
run_pg "$(pg_bin createdb)" \
  -h 127.0.0.1 \
  -p "${BUILD_PORT}" \
  -U "${POSTGRES_USER}" \
  "${POSTGRES_USER}"

echo "Applying schema..."
run_pg "$(pg_bin psql)" \
  -h 127.0.0.1 \
  -p "${BUILD_PORT}" \
  -U "${POSTGRES_USER}" \
  -d "${POSTGRES_USER}" \
  -v ON_ERROR_STOP=1 \
  -f "${INIT_SQL}"

run_pg "$(pg_bin psql)" \
  -h 127.0.0.1 \
  -p "${BUILD_PORT}" \
  -U "${POSTGRES_USER}" \
  -d "${POSTGRES_USER}" \
  -v ON_ERROR_STOP=1 \
  -v password_api="${POSTGRES_PASSWORD_API}" \
  -v password_rest="${POSTGRES_PASSWORD_REST}" \
  -f "${BOOTSTRAP_SQL}"

echo "Stopping temporary PostgreSQL..."
run_pg "$(pg_bin pg_ctl)" -D "${PGDATA}" -m fast -w stop

rm -f "${PGDATA}/postmaster.pid" "${PGDATA}/postmaster.opts"

# Ship the same host auth policy as before (scram); build used trust only.
cat > "${PGDATA}/pg_hba.conf" <<'EOF'
# TYPE  DATABASE        USER            ADDRESS                 METHOD
local   all             all                                     trust
host    all             all             127.0.0.1/32            scram-sha-256
host    all             all             ::1/128                 scram-sha-256
EOF

if [[ ! -f "${PGDATA}/PG_VERSION" ]]; then
  echo "PG_VERSION missing after template build" >&2
  exit 1
fi

mkdir -p "$(dirname "${OUT_ARCHIVE}")"
echo "Creating ${OUT_ARCHIVE}..."
tar -czf "${OUT_ARCHIVE}" -C "${PGDATA}" .

echo "Built postgres template: ${OUT_ARCHIVE}"
