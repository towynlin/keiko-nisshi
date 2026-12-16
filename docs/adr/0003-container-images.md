---
type: Decision Record
title: "ADR 0003 — Build and run on public Chainguard images"
description: Use public cgr.dev/chainguard rust and glibc-dynamic images, pinned by digest, rather than distroless or an authenticated org registry.
tags: [adr, container, supply-chain]
status: stable
generated: { by: "agent:claude-code", at: "2026-12-16T08:16:00Z" }
---

# ADR 0003 — Build and run on public Chainguard images

**Decided:** 2026-12-16 (issue #21, PR #24).

## Decision

- **Build:** `cgr.dev/chainguard/rust`. **Runtime:** `cgr.dev/chainguard/glibc-dynamic`. Both run on Wolfi, so glibc matches, and both are pinned by digest and verified with cosign (commands in the server README).
- **Public images only**, with no org registry. They need no credentials, so Fly's remote builder and cloud sessions work unchanged.
- **Root:** the runtime stage sets `USER root` so the server can chown the root-owned Fly volume, then drop to 65532.

## Consequences

- **Measured at the switch:** the runtime image went from 42.4 MB with 41 grype matches (distroless `cc-debian13`) to 25.5 MB with 0.
- **Tags:** only `latest` and `latest-dev` are public, so bumping a digest picks up whatever is current. Bump deliberately.
- **Build user:** the build stage runs as `nonroot`. Files copied into it, such as a proxy CA in cloud sessions, need `--chown=nonroot:nonroot`.
- **Revisit** using the account's org registry only if a pinned version tag is needed. It would need registry auth for Fly builds, and a new ADR.
