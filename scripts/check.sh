#!/usr/bin/env bash
# Every pre-commit check CI runs except the release build. Stops at the first failure.
set -euo pipefail
cd "$(dirname "$0")/.."

run() { echo "==> $*"; "$@"; }

run cargo fmt --check
run cargo clippy --all-targets --locked -- -D warnings
run cargo test --locked  # includes crates/repo-checks: OKF docs bundle, fly.toml policy
run cargo check -p keiko-core --target wasm32-unknown-unknown --locked
# keiko-web is wasm-only (not a default member). CI also runs `trunk build --release`.
run cargo clippy -p keiko-web --target wasm32-unknown-unknown --locked -- -D warnings
run cargo deny check
run shellcheck scripts/*.sh
echo "All checks passed."
