---
type: Playbook
title: Deploying keiko-server to Fly
description: Gotchas when deploying, checking, and querying the PQ-only server on Fly.
tags: [fly, deploy, acme]
generated: { by: "agent:claude-code", at: "2026-12-16T06:00:00Z" }
---

# Deploying keiko-server to Fly

- Deploy with `scripts/deploy.sh`, not bare `fly deploy`: it tags the image with `git describe`. `fly releases --image` then shows which version each release runs.
- TLS terminates in the app, PQ-only (`X25519MLKEM768`), behind Fly TCP passthrough ([ADR 0001](../adr/0001-hosting.md)). `crates/repo-checks` (run by `cargo test`) keeps `fly.toml` that way. iOS 27.2.1 Shortcuts and the Let's Encrypt validators both negotiate it.
- After deploying or switching `ACME_PROD`, wait about a minute for issuance. Until then, handshakes fail with alert 49 (`access_denied`): no certificate is loaded yet. That's not a TLS-policy problem.
- The server refuses to start if a required variable is missing or malformed. The [server README](../../crates/keiko-server/README.md#configuration) lists them all; `repo-checks` fails if one is missing there. Set new ones with `fly secrets set --stage`, then deploy, so the running machine never restarts half-configured. Steps are in the [server README](../../crates/keiko-server/README.md#deploy-to-fly).
- After deploying, set up the phone: [Shortcuts and Safari sign-in](../../shortcuts/README.md).
- The runtime image has no shell. Copy the database with `scripts/fetch-db-copy.sh`, not `fly ssh console`. There's no `-wal` file, because sqlx leaves the default rollback journal.
- The machine stops itself when idle (`IDLE_EXIT`, exit code 0) and Fly starts it on the next connection. Keep `auto_stop_machines = 'off'`: Fly's auto-stop would drop pending pushes ([ADR 0005](../adr/0005-web-push.md)); `repo-checks` enforces it.
- The deployment is IPv6-only, so IPv4-only networks can't reach it.
- `scripts/check-pq.sh` needs OpenSSL 3.5 or later.
- Releases: the one version is `[workspace.package] version` in the root `Cargo.toml`; every crate inherits it (`repo-checks` enforces this). Bump it in a PR, then tag the merge commit `vX.Y.Z` and deploy that tag.
- Redeploy after merging dependency or security fixes.
