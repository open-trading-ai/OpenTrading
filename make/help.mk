# Copyright (c) 2026 Interchouette-ITC
# SPDX-License-Identifier: BUSL-1.1

.PHONY: help
help:
	@printf '%s\n' \
	  'OpenTrading: run from the repository root' \
	  '' \
	  'Application (containerized)' \
	  '  docker-run-dev             Build and run the complete app in the foreground' \
	  '  docker-run-dev-detached    Start the complete app in the background' \
	  '  docker-stop-dev            Stop the app; retain its data volume' \
	  '  docker-clean-dev           Stop the app AND delete its data volume' \
	  '' \
	  'Local development' \
	  '  docker-run / docker-stop   Recreate / stop local data services; see volume warning' \
	  '  run                        Build MCP and run the Rust API' \
	  '  desktop-dev / tauri-dev    Build and start a desktop development shell' \
	  '  pack                       Rebuild the committed browser WASM package' \
	  '' \
	  'Checks and maintenance' \
	  '  ci-backend / ci-wasm / ci-tauri   Check each Rust project' \
	  '  lint-frontend / test-frontend     Frontend lint and unit tests' \
	  '  metadata-check / version-check    Check metadata and versions' \
	  '  check-license-headers / test-docs Check notices and documentation links' \
	  '  doc / doc-open / doc-clean        API docs (rust+nest+wasm) / open / wipe' \
	  '  clean                             Clean Cargo outputs and generated API docs' \
	  '' \
	  'Packaging and releases' \
	  '  desktop-electron / desktop-tauri  Build installers for this host' \
	  '  docker-help                       List tip-image Make targets' \
	  '  docker-build / docker-push        Build / push REGISTRY/TAG' \
	  '  docker-build-dev                  Build tip (:pre-release) for all registries' \
	  '  docker-push-dev-hub / -ghcr-ot / -ghcr-ot-worker / -ghcr-itc-org / -ghcr-personal' \
	  '  docker-hub-desc                   Sync Hub Overview from docker/DOCKERHUB.md' \
	  '  version-show / version-set VERSION=x.y.z / version-bump-*' \
	  '  release-check / release-tag / release-tag-verify / test-release' \
	  '' \
	  'Guides: docs/README.md, docs/DEVELOPMENT.md, docs/MAKE.md, docs/RELEASING.md'
