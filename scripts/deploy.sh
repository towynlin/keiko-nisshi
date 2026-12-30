#!/usr/bin/env bash
# Deploy to Fly with the image tagged by `git describe` (v0.2.2, or
# v0.2.2-1-g7591991; "-dirty" if tracked files have uncommitted changes).
# See what's deployed with: fly releases --image
#
# Usage: scripts/deploy.sh [fly deploy options]
set -euo pipefail
cd "$(dirname "$0")/.."

version="$(git describe --tags --always --dirty)"
echo "Deploying $version"
exec fly deploy --image-label "$version" \
  --label "org.opencontainers.image.version=$version" \
  --label "org.opencontainers.image.revision=$(git rev-parse HEAD)" "$@"
