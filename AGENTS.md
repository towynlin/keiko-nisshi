# Agent notes

## Style
- Be brief: replies, commits, PR bodies, docs. Lead with the result; skip restating context.
- No AI model names or IDs in anything committed.

## Repo
- Rust workspace; `crates/keiko-server` is the PQ-TLS check-in spike (#1). Design: `docs/DESIGN.md`; decisions: `docs/adr/`.
- `docs/` is an OKF v0.3 bundle. New concept files need frontmatter `type:`, an entry in their directory's `index.md`, and a line in `docs/log.md` (newest date first). CI runs `scripts/okf/validate.py docs --strict` (vendored upstream validator, unmodified; see `scripts/okf/UPSTREAM`) and `scripts/okf/index_check.py`.
- CI (`.github/workflows/ci.yml`): fmt, clippy `-D warnings`, test, release build, OKF checks, shellcheck. Run the same locally before pushing.

## Deploy lessons (Fly)
- TLS is in-app, PQ-only (`X25519MLKEM768`), Fly TCP passthrough. Verified: iOS 27.2.1 Shortcuts and Let's Encrypt validators both negotiate it.
- After `fly deploy` or switching `ACME_PROD`, wait ~1 min for issuance. Until then handshakes fail with alert 49 (`access_denied`): no cert loaded, not a TLS-policy problem.
- Runtime image is distroless (no shell): use `fly ssh sftp get /data/keiko.db`, not `fly ssh console`. No WAL file exists (sqlx leaves the default rollback journal).
- Deployment is IPv6-only; IPv4-only networks can't reach it.

## Sandbox lessons (cloud sessions)
- `docker build` needs the proxy CA: copy `/root/.ccr/ca-bundle.crt` into the context, set `CARGO_HTTP_CAINFO`, build with `--network host`. Don't commit that tweak.
- System OpenSSL is 3.0 (no ML-KEM); `scripts/check-pq.sh` needs ≥ 3.5.
