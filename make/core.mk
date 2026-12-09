# Copyright (c) 2026 Interchouette-ITC
# SPDX-License-Identifier: BUSL-1.1

# Opt out of @scarf/scarf install telemetry (transitive via swagger-ui-dist).
export SCARF_ANALYTICS := false

test:
	cd backend && cargo test --workspace --locked

test-frontend:
	cd frontend && npm run test:www && npm run test:api

ci-backend: format-check check clippy-backend test doc-check

run:
	cd backend && cargo build --bin open-trading-mcp && cargo run --bin open-trading-api

llm-dump-models:
	cd backend && cargo run --bin open-trading-api -- llm-dump-models

run-mcp:
	cd backend && cargo run --bin open-trading-mcp

run-mcp-http:
	cd backend && cargo run --bin open-trading-mcp -- --http

build:
	cd backend && cargo build --release

clean:
	@echo "Cleaning backend (cargo)..."
	@cd backend && cargo clean
	@echo "Cleaning wasm (cargo; keeping the committed pkg)..."
	@cd wasm && cargo clean
	@if [ -d docs/api-rust ] || [ -d docs/api-nest ] || [ -d docs/api-wasm ]; then \
		echo "Removing generated API docs..."; \
		rm -rf docs/api-rust docs/api-nest docs/api-wasm; \
	fi
	@echo "Done. Build artifacts removed."


.PHONY: test run run-mcp run-mcp-http build clean lint lint-frontend clippy clippy-backend clippy-wasm format \
	desktop-dev desktop-build-frontend desktop-download-postgrest desktop-download-postgres \
	desktop-build-postgres-template desktop-stage-binaries desktop-clean docker-wait-sql docker-run-postgres \
	llm-dump-models check-license-headers apply-license-headers metadata-check test-frontend ci-backend \
	docker-help docker-build docker-build-dev docker-push \
	docker-push-dev-hub docker-push-dev-ghcr-ot docker-push-dev-ghcr-ot-worker docker-push-dev-ghcr-itc-org \
	docker-push-dev-ghcr-personal \
	docker-run-dev docker-run-dev-detached docker-stop-dev docker-clean-dev docker-run-prod docker-stop-prod \
	tauri-build-frontend tauri-spike tauri-dev \
	desktop-electron desktop-tauri desktop-stage-node
