<!-- Copyright (c) 2026 Interchouette-ITC -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Make command guide

Run these commands from the repository root. `make help` summarizes the most
common commands. The [Makefile](../Makefile) includes the files in
[`make/`](../make/); `make` without a target runs backend workspace tests.
Automation lives with its domain: [Docker](../make/docker/),
[versions and metadata](../make/version/), [releases](../make/release/),
[quality checks](../make/quality/), [documentation checks](../make/docs/),
and [MCP smoke tests](../make/mcp/).

## Running and building

| Command                                                           | Effect                                                                           |
| ----------------------------------------------------------------- | -------------------------------------------------------------------------------- |
| `make docker-run-dev`                                             | Build and run the complete container stack in the foreground                     |
| `make docker-run-dev-detached`                                    | Build and run the same stack in the background                                   |
| `make docker-stop-dev`                                            | Stop and remove app containers, preserving the data volume                       |
| `make docker-run` / `make docker-stop`                            | Recreate / stop PostgreSQL and PostgREST; see the anonymous-volume warning below |
| `make docker-build`                                               | Build the application image; `REGISTRY` and `TAG` select its name                |
| `make docker-push`                                                | Push that image; requires registry authentication                                |
| `make docker-help`                                                | List tip-image targets (`:pre-release`)                                          |
| `make docker-build-dev`                                           | Build tip image and tag Hub + GHCR namespaces                                    |
| `make docker-push-dev-ghcr-ot`                                    | Push tip to `ghcr.io/open-trading-ai/open-trading` (hosted demo)                 |
| `make docker-push-dev-hub`                                        | Push tip to Docker Hub (needs Hub login)                                         |
| `make docker-push-dev-ghcr-personal` / `docker-push-dev-ghcr-itc` | Push tip to mirror GHCR namespaces                                               |
| `make run`                                                        | Build MCP and run the Rust API; requires configured PostgreSQL                   |
| `make desktop-dev` / `make tauri-dev`                             | Build assets and start a desktop shell; start data services first                |
| `make desktop-electron` / `make desktop-tauri`                    | Package the corresponding desktop application for the host                       |
| `make pack`                                                       | Rebuild `wasm/pkg/`; requires `wasm-pack` and the WASM target                    |

See [local development](DEVELOPMENT.md), [Electron](../desktop/electron/README.md),
and [Tauri](../desktop/tauri/README.md) for prerequisites.

## Database and data safety

The development schema comes from [Database initialization](DATABASE.md).
Existing data volumes are not automatically updated when the schema changes.

**Destructive commands:** `make docker-clean-dev` deletes the app's data
volume; `make docker-clean-sql` deletes the separate SQL volume. The separate
SQL service uses an anonymous volume: `make docker-run` recreates its
container without automatically reattaching the old volume, so back up or
explicitly manage the data before running it again.
`make desktop-clean` removes staged desktop binaries and release output.
`make clean` removes Cargo outputs and generated Rust documentation, but keeps
authored docs and the committed WASM package. `make -C wasm clean` also deletes
the WASM package. Back up data before any volume cleanup.

## Checks and maintenance

`make test` tests the backend workspace; `make lint-frontend` and
`make test-frontend` check frontend code. `make ci-backend`, `make ci-wasm`
and `make ci-tauri` run the Rust project-specific CI checks and have distinct
toolchain and OS prerequisites. `make metadata-check`,
`make check-license-headers`, `make test-license-headers`, `make test-docs`
and `make test-release` check repository metadata and tooling.
`make doc` generates Rust API docs in `docs/api-rust/`. Details and optional
audits are in [Contributing](CONTRIBUTING.md).

`make version-show`, `make version-set VERSION=x.y.z` and the version bump
targets synchronize project versions and may resolve Cargo dependencies.
See [Releasing](RELEASING.md) before changing versions or publishing.
