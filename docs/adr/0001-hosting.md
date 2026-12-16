---
type: Decision Record
title: "ADR 0001 — Host the server on a Fly Machine, not Sprites"
description: Run keiko-server on a Fly Machine with TCP passthrough, because Sprites terminate TLS in Fly's proxy and break the post-quantum-only policy.
tags: [adr, hosting, fly, pqc]
status: stable
generated: { by: "agent:claude-code", at: "2026-12-16T00:00:00Z" }
sources:
  - id: design-pq
    resource: ../DESIGN.md
    title: DESIGN §8 — post-quantum policy
  - id: fly-blog
    resource: https://fly.io/blog/sprites-2/
    title: Sprites 2.0 (Fly blog)
    author: "team:fly.io"
  - id: sprites-docs
    resource: https://docs.sprites.dev/working-with-sprites/
    title: Working with Sprites
    author: "team:fly.io"
  - id: sprites-services
    resource: https://docs.sprites.dev/concepts/services/
    title: Sprites services
    author: "team:fly.io"
  - id: http-only
    resource: https://community.fly.io/t/can-sprite-urls-do-non-http-traffic/26783
    title: "Community: Can sprite URLs do non-HTTP traffic?"
  - id: custom-domains
    resource: https://community.fly.io/t/cloudflare-to-sprite-ssl-tls-is-broken-preventing-custom-domains-therefore-prod-use-cases/27512
    title: "Community: Cloudflare to Sprite TLS breaks custom domains"
  - id: runtimewire
    resource: https://runtimewire.com/article/fly-io-s-sprites-2-forks-one-agent-sandbox-into-many-copies-for-now-only-in
    title: "Runtime Wire: Sprites 2 … for now only in Virginia"
---

# ADR 0001 — Host the server on a Fly Machine, not Sprites

**Decided:** 2026-12-16 · **Related:** [DESIGN §8 — post-quantum policy](../DESIGN.md#8-cryptography-and-auth--post-quantum-policy)

## Context

Fly launched Sprites 2.0 on 2026-12-15: persistent-filesystem VMs that sleep when idle and wake on an HTTP request.[^fly-blog][^sprites-docs] They're an alternative to a Fly Machine for running `keiko-server`.

The deciding constraint is §8: TLS 1.3 is terminated in the app by rustls, the server offers only `X25519MLKEM768`, and certificates come from ACME for our own domain.[^design-pq] That requires raw TCP passthrough on 443.

Inbound traffic reaches a Sprite only as HTTP via Fly's proxy, which terminates TLS for `*.sprites.app`.[^http-only] There's no TCP passthrough and no native custom domain.[^custom-domains]

## Decision

Run the server on a Fly Machine with TCP passthrough on 443, a volume for SQLite, and Litestream backups.

## Consequences

**Kept:** in-app PQ-only TLS. The server can refuse classical-only clients, log the negotiated group per request, and use its own domain and certificates. The §8 CI and post-deploy checks remain testable.

**Given up:**
- A persistent disk for SQLite with zero setup. A volume plus Litestream covers most of this.
- Checkpoints in about a second before migrations. Volume snapshots are slower.
- Developing by `ssh` into the running VM.

**Also weighed:** Sprites 2.0 is a day old, reportedly single-region at launch,[^runtimewire] and aimed at agent sandboxes rather than production services. A cold wake takes about 1–2 s.[^sprites-services]

**Rejected hybrid:** a Machine passing TLS through to a Sprite over the Fly connector. It needs two compute units and puts plaintext on Fly's internal network, with no gain over running the app on the Machine.

**Where Sprites may fit later:**
- The M5 requirement-discovery agent, as a disposable sandbox that reaches the Machine privately via the connector.
- A staging copy for rehearsing migrations.

## Revisit if

Sprites gain raw TCP passthrough on 443 and custom domains.

## Confidence

Based on community threads and search summaries. The 2.0 announcement and current Sprites docs weren't read directly, so this record is unverified. Verify before relying on it. This is tracked in DESIGN §12.

[^design-pq]: DESIGN §8 — post-quantum policy
[^fly-blog]: Sprites 2.0 (Fly blog)
[^sprites-docs]: Working with Sprites
[^sprites-services]: Sprites services
[^http-only]: Community: Can sprite URLs do non-HTTP traffic?
[^custom-domains]: Community: Cloudflare to Sprite TLS breaks custom domains
[^runtimewire]: Runtime Wire: Sprites 2 … for now only in Virginia
