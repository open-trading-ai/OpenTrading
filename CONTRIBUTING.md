<!-- Copyright (c) 2026 Interchouette-ITC -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Contributing and CI

Read the [license](../LICENSE) and [risk disclaimer](../legal/RISK_DISCLAIMER.md)
before contributing or deploying. The documentation entry point is
[README.md](README.md); start services with the
[local development guide](DEVELOPMENT.md) and browse commands in
[Make command guide](MAKE.md).

## Prerequisites

- Rust via rustup. The backend selects nightly in
  [`rust-toolchain.toml`](../backend/rust-toolchain.toml); its declared minimum
  is Rust 1.100. Install `rustfmt`, `clippy`, and the
  `wasm32-unknown-unknown` target.
- Node.js 24 and npm for the frontend, desktop tooling and license checks.
- PostgreSQL and PostgREST, or Docker with Compose, for features needing a
  database. Configure environment files for your deployment.
- Tauri's OS-specific prerequisites for Tauri checks and packaging; see the
  [Tauri guide](../desktop/tauri/README.md).
- `jq` for metadata validation. The advisory checks additionally need
  `cargo-audit` and `cargo-deny`.

The Rust projects have separate manifests and lockfiles: `backend/`, `wasm/`
and `desktop/tauri/src-tauri/`. Do not assume a Cargo workspace at the
repository root.

## Checks

From the repository root:

```sh
make metadata-check check-license-headers test-license-headers test-release test-docs
make ci-backend
make msrv
make ci-wasm
make ci-tauri
cd frontend && npm ci && cd ..
make lint-frontend test-frontend
make audit audit-wasm audit-tauri deny
```

The [CI entry point](../.github/workflows/ci.yml) calls separate Rust, frontend,
container, and repository-quality workflows. Container CI builds the image
without publishing, checks its packaged files, and starts an isolated
container to check the API and Rust health endpoints. It does not exercise
complete user workflows. Backend checks include
formatting, locked workspace check, Clippy, tests and rustdoc. WASM checks
compile and lint the browser target and run host tests; host tests alone do not
prove browser execution. Tauri checks use the host system libraries. The
backend audit and deny policy is in [`backend/deny.toml`](../backend/deny.toml).
CI also generates an LCOV coverage artifact without imposing a threshold.
WASM and Tauri lockfiles are audited separately. The backend deny policy is
not yet a Tauri policy: applying it to Tauri currently reports unmaintained
transitive dependencies. Audit reports also include non-fatal Tauri
unmaintained/unsound warnings that need dependency review.
The container smoke test also checks the freshly initialized database schema.

`make format` modifies backend files; `make format-check` only checks.
`make doc` builds generated API documentation under `docs/api-rust/`,
`docs/api-nest/`, and `docs/api-wasm/` (HTML ignored; README stubs tracked).
Open [`docs/index.html`](index.html) locally, or the hosted Pages site at
[open-trading-ai.github.io/OpenTrading](https://open-trading-ai.github.io/OpenTrading/)
after Pages is enabled. `make clean` removes build outputs and those generated
API trees, not authored documentation or the committed `wasm/pkg/`.

For frontend-specific commands, consult
[`frontend/package.json`](../frontend/package.json); some E2E and scenario
tests require running services and browsers and are not part of the current
default CI workflow.

## Make and versions

The root [Makefile](../Makefile) includes focused files under [`make/`](../make/).
`make help` lists common entry points. The canonical product version is
`[workspace.package].version` in [`backend/Cargo.toml`](../backend/Cargo.toml).
Use `make version-show`, `make version-set VERSION=x.y.z`, or the bump targets;
version synchronization resolves the three Cargo lockfiles and can require
network access. Run `make metadata-check` afterwards.

Generated files, vendored code, assets, and formats that cannot contain
comments must not be blindly given project copyright notices. See
[`legal/README.md`](../legal/README.md) for the current header-check scope.
