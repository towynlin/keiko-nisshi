---
type: Playbook
title: Deploying keiko-server to Fly
description: Gotchas when deploying, checking, and querying the PQ-only server on Fly.
tags: [fly, deploy, acme]
generated: { by: "agent:claude-code", at: "2026-12-16T06:00:00Z" }
---

# Deploying keiko-server to Fly

- TLS terminates in the app, PQ-only (`X25519MLKEM768`), behind Fly TCP passthrough ([ADR 0001](../adr/0001-hosting.md)). `scripts/check-fly-policy.py` (run by `scripts/check.sh`) keeps `fly.toml` that way. iOS 27.2.1 Shortcuts and the Let's Encrypt validators both negotiate it.
- After `fly deploy` or switching `ACME_PROD`, wait about a minute for issuance. Until then, handshakes fail with alert 49 (`access_denied`): no certificate is loaded yet. That's not a TLS-policy problem.
- The runtime image is distroless, with no shell. Use `fly ssh sftp get /data/keiko.db`, not `fly ssh console`. There's no `-wal` file, because sqlx leaves the default rollback journal.
- The deployment is IPv6-only, so IPv4-only networks can't reach it.
- `scripts/check-pq.sh` needs OpenSSL 3.5 or later.
- Redeploy after merging dependency or security fixes.
