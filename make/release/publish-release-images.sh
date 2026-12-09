#!/usr/bin/env bash
# Copyright (c) 2026 Interchouette-ITC
# SPDX-License-Identifier: BUSL-1.1
#
# Build the all-in-one image and tag/push open-trading to Hub + product GHCR +
# OpenTradingAI + Interchouette-ITC org + personal groussac.
# Usage: publish-release-images.sh [all|build|push-hub|push-ghcr-ot|push-ghcr-ot-worker|push-ghcr-personal]
#   all (default): build, tag, and push every destination (tests / single-login).
#   build: build and tag only.
#   push-*: push tags for that destination (login first in CI).
set -euo pipefail

DOCKER_USERNAME="${DOCKER_USERNAME:-interchouette}"
: "${VERSION:?VERSION is required}"
: "${CHANNEL:?CHANNEL is required}"
IMAGE_NAME="${IMAGE_NAME:-open-trading}"
ACTION="${1:-all}"
[[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "Invalid version: $VERSION" >&2; exit 1; }
case "$CHANNEL" in
  stable) tags=("$VERSION" latest) ;;
  pre-release) tags=(pre-release) ;;
  *) echo "Invalid release channel: $CHANNEL (stable|pre-release)" >&2; exit 1 ;;
esac

hub_image="${DOCKER_USERNAME}/${IMAGE_NAME}"
ot_image="ghcr.io/open-trading-ai/${IMAGE_NAME}"
ot_worker_image="ghcr.io/opentradingai/${IMAGE_NAME}"
itc_org_image="ghcr.io/interchouette-itc/${IMAGE_NAME}"
personal_image="ghcr.io/groussac/${IMAGE_NAME}"
local_tag=open-trading-release:local

tag_destinations() {
  local image=$1
  local tag
  for tag in "${tags[@]}"; do
    docker tag "$local_tag" "${image}:${tag}"
  done
}

push_destination() {
  local image=$1
  local tag
  for tag in "${tags[@]}"; do
    docker push "${image}:${tag}"
  done
}

build_and_tag() {
  docker buildx build --platform linux/amd64 --load \
    --build-arg "APP_VERSION=$VERSION" -t "$local_tag" -f docker/Dockerfile .
  tag_destinations "$hub_image"
  tag_destinations "$ot_image"
  tag_destinations "$ot_worker_image"
  tag_destinations "$itc_org_image"
  tag_destinations "$personal_image"
}

case "$ACTION" in
  build)
    build_and_tag
    ;;
  push-hub)
    push_destination "$hub_image"
    ;;
  push-ghcr-ot)
    push_destination "$ot_image"
    ;;
  push-ghcr-ot-worker)
    push_destination "$ot_worker_image"
    push_destination "$itc_org_image"
    ;;
  push-ghcr-personal)
    push_destination "$personal_image"
    ;;
  all)
    build_and_tag
    push_destination "$hub_image"
    push_destination "$ot_image"
    push_destination "$ot_worker_image"
    push_destination "$itc_org_image"
    push_destination "$personal_image"
    ;;
  *)
    echo "Usage: $0 [all|build|push-hub|push-ghcr-ot|push-ghcr-ot-worker|push-ghcr-personal]" >&2
    exit 1
    ;;
esac
