<!-- Copyright (c) 2026 Interchouette-ITC -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Releases

OpenTrading publishes one product SemVer across backend, frontend, desktop, and
images. The container image / GHCR package is **`open-trading`** (Docker requires
lowercase; never `opentrading` or mixed-case). Product/repo name remains
OpenTrading.

| Channel       | How                                                   | GitHub Release                | Images                     | Assets                             |
| ------------- | ----------------------------------------------------- | ----------------------------- | -------------------------- | ---------------------------------- |
| Tip image     | **dispatch** `docker-build-push-dev` on `dev` only    | moves `pre-release`           | `open-trading:pre-release` | notes only                         |
| Tip artefacts | **dispatch** `release-pre-release` on `dev` only      | replaces `pre-release` assets | refreshes `:pre-release`   | Electron, Tauri, MCP, `SHA256SUMS` |
| Stable        | publish non-prerelease Release on signed tag `vX.Y.Z` | `vX.Y.Z`                      | `:X.Y.Z` + `:latest`       | same set (SemVer in MCP filename)  |

Immutable releases must stay **disabled** so the movable `pre-release` tag can update.

## Version commands

Canonical version: `backend/Cargo.toml` → `[workspace.package].version`.

```sh
make version-show
make version-set VERSION=x.y.z
make version-bump-patch   # or minor / major
make version-check
make release-check        # version-check + CHANGELOG ## [x.y.z]
make release-tag          # signed annotated tag vX.Y.Z
make release-tag-verify
```

## Credentials

| Destination           | Image                                    | Auth                                                           |
| --------------------- | ---------------------------------------- | -------------------------------------------------------------- |
| Docker Hub            | `interchouette/open-trading`             | `DOCKER_USERNAME` / `DOCKER_PASSWORD`                          |
| Product org GHCR      | `ghcr.io/open-trading-ai/open-trading`   | Actions `GITHUB_TOKEN`                                         |
| OpenTradingAI         | `ghcr.io/opentradingai/open-trading`     | `GHCR_USERNAME_OT` / `GHCR_PAT_OT`                             |
| Interchouette-ITC org | `ghcr.io/interchouette-itc/open-trading` | same `GHCR_*_OT` (authorize the PAT for Interchouette-ITC SSO) |
| Personal GHCR         | `ghcr.io/groussac/open-trading`          | `GHCR_USERNAME` / `GHCR_PAT`                                   |

Hub Overview: [`docker/DOCKERHUB.md`](../docker/DOCKERHUB.md) via `make docker-hub-desc`
after Hub push. Tip/stable GHCR jobs push personal, OpenTradingAI, and ITC
**before** the product org image so GHCR does not deny cross-package mounts
(`Mounted from open-trading-ai/…`).

Stable tag verification uses `git verify-tag`. For SSH-signed tags, set secret
`RELEASE_ALLOWED_SIGNERS` to an allowed-signers file body.

## Stable release

1. `make version-set VERSION=x.y.z` (or bump), update [CHANGELOG.md](CHANGELOG.md)
   with `## [x.y.z]`, run `make release-check`.
2. `make release-tag` then `git push origin vX.Y.Z`.
3. Create and **publish** a non-prerelease GitHub Release for that tag.
4. Watch the Release workflow: CI → desktop → MCP → upload assets → images.

## Rolling tip image

Dispatch `docker-build-push-dev` from the `dev` branch (does **not** run on
merge). Product org GHCR always pushes; Hub, personal, and OpenTradingAI/ITC
push when their secrets are present.

## Rolling tip artefacts

On `dev`, dispatch **release-pre-release**. After CI and builds, it replaces
assets on the `pre-release` GitHub Release and refreshes `:pre-release` images.
Asset names are stable (no SemVer in tip filenames). Packages are unsigned.

## Assets

| Desktop | Runner | Packages                              |
| ------- | ------ | ------------------------------------- |
| Linux   | x64    | Electron and Tauri AppImage, deb, rpm |
| Windows | x64    | Electron NSIS; Tauri NSIS and MSI     |
| macOS   | ARM64  | Electron dmg and zip; Tauri dmg       |

Also uploaded: Electron updater `latest*.yml`, Linux MCP tarball, `SHA256SUMS`,
and build-provenance attestations when the repository is public.

Images are **linux/amd64**. Publishing to several registries is not atomic; fix
the failed destination and re-run for the same commit.
