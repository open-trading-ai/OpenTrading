# Copyright (c) 2026 Interchouette-ITC
# SPDX-License-Identifier: BUSL-1.1

DESKTOP_DIR = desktop/electron
DESKTOP_BINARIES = $(DESKTOP_DIR)/binaries
TAURI_DIR = desktop/tauri
POSTGRES_VERSION ?= 16.6.0
DESKTOP_PG_TEMPLATE_STAMP = $(DESKTOP_BINARIES)/.postgres-template.stamp
RUST_DEBUG = backend/target/debug
RUST_RELEASE = backend/target/release

SQL_NAME=open-trading-sql
REGISTRY ?= gregoshop
TAG ?= latest
APP_IMAGE = $(REGISTRY)/open-trading
# Rolling tip (hosted demo). Stable SemVer / :latest come from the Release workflow.
TIP_TAG ?= pre-release
GHCR_OT_IMAGE ?= ghcr.io/open-trading-ai/open-trading
HUB_OT_IMAGE ?= $(REGISTRY)/open-trading
APP_VERSION = $(shell awk '/^\[workspace\.package\]/{found=1; next} found && /^version = /{gsub(/version = "/, ""); gsub(/"/, ""); print; exit}' backend/Cargo.toml)
POSTGRES_PASSWORD ?= open_trading
POSTGRES_PASSWORD_API ?= dev-secret-rust-api
POSTGRES_PASSWORD_REST ?= dev-secret-postgrest

COMPOSE_SQL = docker compose -f ./docker/docker-compose-sql.yml --project-directory .
COMPOSE_REST_HOST = docker compose -f ./docker/docker-compose.rest.host.yml --project-directory .
COMPOSE_APP = docker compose -f ./docker/docker-compose.app.yml --project-directory .

