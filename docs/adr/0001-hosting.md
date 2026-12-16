# ADR 0001 — Host the server on a Fly Machine, not Sprites

- **Status:** Accepted
- **Date:** 2026-12-16
- **Related:** [DESIGN §8 — post-quantum policy](../DESIGN.md#8-cryptography-and-auth--post-quantum-policy)

## Context

Fly launched Sprites 2.0 on 2026-12-15: persistent-filesystem VMs that sleep when idle and wake on an HTTP request. They're an alternative to a Fly Machine for running `keiko-server`.

The deciding constraint is §8: TLS 1.3 is terminated in the app by rustls, the server offers only `X25519MLKEM768`, and certificates come from ACME for our own domain. That requires raw TCP passthrough on 443.

Inbound traffic reaches a Sprite only as HTTP via Fly's proxy, which terminates TLS for `*.sprites.app`. There's no TCP passthrough and no native custom domain.

## Decision

Run the server on a Fly Machine with TCP passthrough on 443, a volume for SQLite, and Litestream backups.

## Consequences

**Kept:** in-app PQ-only TLS. The server can refuse classical-only clients, log the negotiated group per request, and use its own domain and certificates. The §8 CI and post-deploy checks remain testable.

**Given up:**
- A persistent disk for SQLite with zero setup. A volume plus Litestream covers most of this.
- Checkpoints in about a second before migrations. Volume snapshots are slower.
- Developing by `ssh` into the running VM.

**Also weighed:** Sprites 2.0 is a day old, reportedly single-region at launch, and aimed at agent sandboxes rather than production services.

**Rejected hybrid:** a Machine passing TLS through to a Sprite over the Fly connector. It needs two compute units and puts plaintext on Fly's internal network, with no gain over running the app on the Machine.

**Where Sprites may fit later:**
- The M5 requirement-discovery agent, as a disposable sandbox that reaches the Machine privately via the connector.
- A staging copy for rehearsing migrations.

## Revisit if

Sprites gain raw TCP passthrough on 443 and custom domains.

## Confidence

Based on community threads and search summaries. The 2.0 announcement and current Sprites docs weren't read directly. Verify before relying on this. This is tracked in DESIGN §12.
