#!/usr/bin/env bash
# Every pre-commit check CI runs except the release build. Stops at the first failure.
set -euo pipefail
cd "$(dirname "$0")/.."

run() { echo "==> $*"; "$@"; }

run cargo fmt --check
run cargo clippy --all-targets --locked -- -D warnings
run cargo test --locked
run cargo deny check
run python3 scripts/check-fly-policy.py fly.toml
run python3 scripts/okf/validate.py docs --strict
run python3 scripts/okf/index_check.py docs
run shellcheck scripts/*.sh
echo "All checks passed."
