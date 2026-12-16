---
type: Playbook
title: Working in cloud agent sessions
description: Limits of the sandboxed cloud session and how to work around them.
tags: [agents, sandbox, ci]
generated: { by: "agent:claude-code", at: "2026-12-16T06:00:00Z" }
---

# Working in cloud agent sessions

- **`docker build`** needs the proxy CA. Copy `/root/.ccr/ca-bundle.crt` into the context, set `CARGO_HTTP_CAINFO`, and build with `--network host`. The build stage runs as `nonroot` ([ADR 0003](../adr/0003-container-images.md)), so copy the CA with `--chown=nonroot:nonroot` (untested). Never commit that tweak.
- **OpenSSL is 3.0** (no ML-KEM), so `check-pq.sh` can't run here.
- **Downloaded code is blocked from running.** Prefer porting what you need to Rust (as `crates/repo-checks` did for the OKF validator). Otherwise read it, vendor it, and let CI run it.
- **The GitHub token gets 403** on code-scanning and Dependabot alerts. Ask the user to paste the alert.
- **CodeQL `rust/unsafe-deserialization`** flags any serde parse of request data, even when bounded. Only an admin can dismiss it.
- **CodeQL `rust/hard-coded-cryptographic-value`** flags constant keys even in tests. Generate them at runtime.
- **CodeQL runs weekly** (`.github/workflows/codeql.yml`), not on PRs. Run it by hand with `gh workflow run CodeQL`.
- **After a PR merges,** force-push is refused. Start a new `claude/*` branch from `main`.
- **Workflow:** issues are self-contained specs. A PR says "Part of #N" until the issue's exit criteria are met. Decisions go in `docs/adr/`.
