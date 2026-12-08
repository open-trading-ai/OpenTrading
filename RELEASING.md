<!-- Copyright (c) 2026 Interchouette-ITC -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Releases

The [release workflow](../.github/workflows/release.yml) builds from one
commit, runs CI, builds desktop assets, uploads them to a GitHub Release, and
publishes Docker images. Releases are currently **mutable**: uploaded assets
can be replaced. CI and all desktop jobs must pass before publishing begins.

## Setup

Configure these Actions credentials in the repository or a suitably protected
environment:

| Name              | Type     | Purpose                                                               |
| ----------------- | -------- | --------------------------------------------------------------------- |
| `DOCKER_USERNAME` | Secret   | Docker Hub account and image namespace                                |
| `DOCKER_PASSWORD` | Secret   | Docker Hub access token                                               |
| `GHCR_USERNAME`   | Variable | GitHub account used to authenticate to GHCR                           |
| `GHCR_TOKEN`      | Secret   | Token with package-write access to **all four** GHCR namespaces below |

The account must be granted package-creation/write access by each organization
and personal namespace, and any organizational SSO requirements must be met.
Package visibility and Actions permissions are configured separately by each
owner. Never put tokens in the repository or release notes.

## Stable release

1. Set the intended version with `make version-set VERSION=x.y.z`, review all
   changed manifests and lockfiles, update [CHANGELOG.md](CHANGELOG.md), and
   run the checks in [CONTRIBUTING.md](CONTRIBUTING.md).
2. Create and publish a non-prerelease GitHub Release for the existing
   `release-vx.y.z` tag pointing at the prepared commit. Publishing triggers
   the workflow. Alternatively dispatch the workflow with `stable` while
   selecting that tag; the published release must already exist.
3. Check all jobs, attached assets, checksums and image pushes. Re-running a
   mutable release replaces assets with matching names. Stable release notes
   are not overwritten by the workflow.

The tag must match the canonical version and all checked product version
sources. Packaging does not change version files on the runner.

## Rolling tip image (`pre-release`)

For the hosted demo and day-to-day image pulls, dispatch
[docker-build-push-dev](../.github/workflows/docker-build-push-dev.yml) on
`dev`. It builds the all-in-one image, pushes
`ghcr.io/open-trading-ai/open-trading:pre-release`, and moves the mutable
GitHub Release / tag `pre-release`. No Docker Hub secrets are required for the
org GHCR push (`GITHUB_TOKEN`). Local: `make docker-build-dev` then
`make docker-push-dev-ghcr-ot`.

## Rolling development preview (desktop + images)

Dispatch the Release workflow on `dev`, choosing `preview`. After CI and builds
pass, the workflow moves the mutable `dev-preview` tag to that commit, replaces
the preview release's assets, and publishes the `dev-preview` image tag.
Preview never pushes `latest`. Immutable-release repository settings are
incompatible with replacing a rolling preview tag and its assets.

Preview assets use the product version on the selected commit; the release
notes identify the commit. They are experimental and may change at any time.
Preview packages are not code-signed. The preview tag and asset replacement is
not atomic: if publication fails, inspect the release before using it.

## Assets and images

| Desktop | Current runner architecture | Expected packages                     |
| ------- | --------------------------- | ------------------------------------- |
| Linux   | x64                         | Electron and Tauri AppImage, deb, rpm |
| Windows | x64                         | Electron NSIS; Tauri NSIS and MSI     |
| macOS   | ARM64                       | Electron dmg and zip; Tauri dmg       |

Electron updater metadata is also uploaded. Windows and macOS installers are
currently **unsigned**; operating systems may warn. Tauri's updater is not
configured for signed automatic updates. CI produces build-provenance
attestations for desktop assets when the repository is public and attaches a `SHA256SUMS` file. Verify
downloads with `sha256sum -c SHA256SUMS` after downloading the files.

Images currently target **linux/amd64**, because the Dockerfile downloads an
x64 PostgREST binary. Each namespace receives `x.y.z` and `latest` for stable
or `dev-preview` for preview:

- `<DOCKER_USERNAME>/open-trading` on Docker Hub
- `ghcr.io/groussac/open-trading`
- `ghcr.io/open-trading-ai/open-trading`
- `ghcr.io/interchouette-itc/open-trading`
- `ghcr.io/opentradingai/open-trading`

Publishing to several registries is not atomic. A failed push can leave some
destinations updated and others unchanged; fix the permission or service
failure and re-run the workflow for the same commit. A source change requires
a new tested commit and, for stable releases, an appropriate version.
