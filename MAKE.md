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

Local stacks and ports: [local development](DEVELOPMENT.md).
**`make docker-run` ≠ `make docker-run-dev`.**

## Hybrid data (SQL + PostgREST)

| Command                 | Effect                                                     | Ports / notes                                                     |
| ----------------------- | ---------------------------------------------------------- | ----------------------------------------------------------------- |
| `make docker-build-sql` | Build the Hybrid Postgres image (`open-trading-sql:local`) | Image only; run after `docker/init.sql` or SQL Dockerfile changes |
| `make docker-run-sql`   | Start Postgres (foreground Compose)                        | `open-trading-sql` on **:5433**                                   |
| `make docker-stop-sql`  | Stop the SQL Compose project                               | —                                                                 |
| `make docker-clean-sql` | Stop SQL and **delete** its volume                         | Destructive; next start re-applies `init.sql`                     |
| `make docker-run-rest`  | Start PostgREST (foreground; needs SQL ready)              | `open-trading-postgrest-dev` on **:2345**                         |
| `make docker-stop-rest` | Stop PostgREST                                             | —                                                                 |
| `make docker-run`       | Recreate SQL detached, wait, then PostgREST detached       | **:5433** + **:2345**; not the workstation UI                     |
| `make docker-stop`      | Stop REST then SQL (keeps volumes)                         | Hybrid data pause                                                 |
| `make docker-run-log`   | Same recreate path; PostgREST stays foreground             | Used by `npm run start:backend`                                   |

Anonymous SQL volume warning: `make docker-run` recreates the SQL container
without automatically reattaching the previous volume. Back up or manage data
before recreating. See [Database](DATABASE.md).

## Complete Docker (all-in-one app)

| Command                                          | Effect                                                | Ports / notes                           |
| ------------------------------------------------ | ----------------------------------------------------- | --------------------------------------- |
| `make docker-run-dev`                            | Build and run the complete app container (foreground) | UI **:8080**; MCP HTTP `127.0.0.1:8181` |
| `make docker-run-dev-detached`                   | Same stack in the background                          | Same ports                              |
| `make docker-stop-dev`                           | Stop/remove app containers; keep named data volume    | —                                       |
| `make docker-clean-dev`                          | Stop/remove and **delete** the app data volume        | Destructive                             |
| `make docker-run-prod` / `make docker-stop-prod` | Same app Compose on host ports 80 / MCP 81            | Rare local “prod ports”                 |

## Host apps and MCP

| Command                            | Effect                                       | Ports / notes                              |
| ---------------------------------- | -------------------------------------------- | ------------------------------------------ |
| `make run`                         | Build MCP binary, then run the Rust API      | Host **:2000**; needs Hybrid Postgres      |
| `make run-mcp`                     | Run MCP over stdio (Cursor / Claude Desktop) | No listen port; talks to `:2000` / `:3000` |
| `make run-mcp-http`                | Run MCP with HTTP transport                  | Host **:8181**                             |
| `cd frontend && npm run start:api` | NestJS (not a Make target)                   | Host **:3000**                             |
| `cd frontend && npm run start:www` | Angular workstation (not a Make target)      | Host **:4200**                             |

Preferred Cursor MCP entry: bash
[`make/mcp/open-trading-mcp.sh`](../make/mcp/open-trading-mcp.sh)
from the product repo root (see the MCP crate README).

## Images, desktop, WASM

| Command                                                           | Effect                                                            |
| ----------------------------------------------------------------- | ----------------------------------------------------------------- |
| `make docker-build`                                               | Build the application image; `REGISTRY` and `TAG` select its name |
| `make docker-push`                                                | Push that image; requires registry authentication                 |
| `make docker-help`                                                | List tip-image targets (`:pre-release`)                           |
| `make docker-build-dev`                                           | Build tip image and tag Hub + GHCR namespaces                     |
| `make docker-push-dev-ghcr-ot`                                    | Push tip to `ghcr.io/open-trading-ai/open-trading` (hosted demo)  |
| `make docker-push-dev-hub`                                        | Push tip to Docker Hub (needs Hub login)                          |
| `make docker-push-dev-ghcr-personal` / `docker-push-dev-ghcr-itc` | Push tip to mirror GHCR namespaces                                |
| `make desktop-dev` / `make tauri-dev`                             | Build assets and start a desktop shell; start Hybrid data first   |
| `make desktop-electron` / `make desktop-tauri`                    | Package the corresponding desktop application                     |
| `make pack`                                                       | Rebuild `wasm/pkg/`; requires `wasm-pack` and the WASM target     |

See [Electron](../desktop/electron/README.md) and
[Tauri](../desktop/tauri/README.md) for desktop prerequisites.

## Database and data safety

The development schema comes from [Database initialization](DATABASE.md).
Existing data volumes are not automatically updated when the schema changes.

**Destructive commands:** `make docker-clean-dev` deletes the Complete Docker
data volume; `make docker-clean-sql` deletes the Hybrid SQL volume.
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
`make doc` builds Rust rustdoc into `docs/api-rust/`, NestJS TypeDoc into
`docs/api-nest/` (`make doc-api-nest`), and WASM TypeDoc into `docs/api-wasm/`
(`make doc-api-wasm`). TypeDoc is a pinned `npx typedoc@…` from Make (not a
frontend dependency); Nest docs need `frontend/node_modules` already installed.
`make doc-check` (used by `make ci-backend`) runs rustdoc only, so Rust CI does
not require a frontend install. Rustdoc warnings are denied; Nest TypeDoc treats
warnings as errors. `make doc-open` opens [`docs/index.html`](index.html);
`make doc-clean` removes the generated trees and restores README stubs. Hosted
API docs: [open-trading-ai.github.io/OpenTrading](https://open-trading-ai.github.io/OpenTrading/).
Details and audits are in [Contributing](CONTRIBUTING.md).

`make version-show`, `make version-set VERSION=x.y.z` and the version bump
targets synchronize project versions and may resolve Cargo dependencies.
See [Releasing](RELEASING.md) before changing versions or publishing.
