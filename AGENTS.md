# Agent notes

- Be brief everywhere: replies, commits, PR bodies, docs.
- No AI model names or IDs in anything committed.
- Before committing, run all of these, chained with `&&`: `cargo fmt --check && cargo clippy --all-targets --locked -- -D warnings && cargo test --locked && cargo deny check`. CI also runs the `docs` and `policy` jobs in `.github/workflows/ci.yml`.
- Read more only when the task needs it. Start from `docs/index.md`: design, ADRs, and playbooks for deploying and for working in cloud sessions.
- Docs edits: `docs/` is an OKF v0.3 bundle. Give every concept a `type:`, list it in its directory's `index.md`, and add a line to `docs/log.md`.
