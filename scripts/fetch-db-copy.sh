#!/usr/bin/env bash
# Download a copy of the production database to the repo root, named by UTC
# time: keiko-20261230-2024z.db (gitignored). Never overwrites a file.
#
# Usage: scripts/fetch-db-copy.sh [fly ssh sftp get options]
set -euo pipefail
cd "$(dirname "$0")/.."

umask 077 # it's a private journal
file="keiko-$(date -u +%Y%m%d-%H%Mz).db"
fly ssh sftp get /data/keiko.db "$file" "$@"
echo "Saved $file"
