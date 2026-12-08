<!-- Copyright (c) 2026 Interchouette-ITC -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Changelog

## Unreleased

- Split Make commands into focused includes and protect authored documentation
  and the committed WASM package from `make clean`.
- Expand Cargo CI to cover the backend, WASM and Tauri Rust projects.
- Add mutable development previews and versioned release publishing to Docker
  Hub and the configured GHCR namespaces, with desktop checksums.
- Fix container build dependencies and startup defaults, and add an isolated
  container health smoke test.
- Add development, release and security documentation.
