# Copyright (c) 2026 Interchouette-ITC
# SPDX-License-Identifier: BUSL-1.1

DESKTOP_DIR = desktop/electron
DESKTOP_BINARIES = $(DESKTOP_DIR)/binaries
TAURI_DIR = desktop/tauri
POSTGRES_VERSION ?= 18.7.0
DESKTOP_PG_TEMPLATE_STAMP = $(DESKTOP_BINARIES)/.postgres-template.stamp
RUST_DEBUG = backend/target/debug
RUST_RELEASE = backend/target/release

SQL_NAME=open-trading-sql
# Local / ad-hoc REGISTRY override (compose, ci-container). Hub publish uses HUB_IMAGE.
REGISTRY ?= gregoshop
TAG ?= latest
# Container image repository (Docker requires lowercase). Product/repo name stays OpenTrading.
IMAGE_NAME ?= open-trading
APP_IMAGE = $(REGISTRY)/$(IMAGE_NAME)
# Rolling tip image (hosted demo). Stable SemVer + `:latest` come from the Release workflow.
TIP_TAG ?= pre-release
HUB_IMAGE ?= interchouette/$(IMAGE_NAME)
GHCR_OT_IMAGE ?= ghcr.io/open-trading-ai/$(IMAGE_NAME)
GHCR_OT_WORKER_IMAGE ?= ghcr.io/opentradingai/$(IMAGE_NAME)
GHCR_ITC_ORG_IMAGE ?= ghcr.io/interchouette-itc/$(IMAGE_NAME)
GHCR_PERSONAL_IMAGE ?= ghcr.io/groussac/$(IMAGE_NAME)
APP_VERSION = $(shell awk '/^\[workspace\.package\]/{found=1; next} found && /^version = /{gsub(/version = "/, ""); gsub(/"/, ""); print; exit}' backend/Cargo.toml)
POSTGRES_PASSWORD ?= open_trading
POSTGRES_PASSWORD_API ?= dev-secret-rust-api
POSTGRES_PASSWORD_REST ?= dev-secret-postgrest

COMPOSE_SQL = docker compose -f ./docker/docker-compose-sql.yml --project-directory .
COMPOSE_REST_HOST = docker compose -f ./docker/docker-compose.rest.host.yml --project-directory .
COMPOSE_APP = docker compose -f ./docker/docker-compose.app.yml --project-directory .
