---
type: Decision Record
title: "ADR 0005 — Empty web pushes, sent 30 minutes after Leave"
description: Prompt for the journal with a content-free web push from the server, so the question never crosses classical web push encryption, and let the server decide when to idle out.
tags: [adr, push, pqc, fly]
status: stable
generated: { by: "agent:claude-code", at: "2026-12-22T00:00:00Z" }
---

# ADR 0005 — Empty web pushes, sent 30 minutes after Leave

**Decided:** 2026-12-22 · **Amended:** 2026-12-30: per-session questions are gone; the notice carries only the session, and the notification text is fixed · **Amended:** 2027-01-01: a missing subscription is no longer silent · **Related:** [DESIGN §5](../DESIGN.md#5-triggers), [§8](../DESIGN.md#8-cryptography-and-auth--post-quantum-policy)

## Context

The Leave Shortcut opened the write page. On first real use it failed: Leave fires while driving away, and iOS won't open an app while the phone is locked. A form while driving is unwanted anyway.

Web push can prompt later and opens the page on tap. But its payload encryption (RFC 8291) is P-256 ECDH only, so a payload would be harvestable, against §8. And Fly stops an idle machine within minutes, which loses any timer.

## Decision

- **Empty pushes.** The push carries no payload. The service worker fetches the question from `GET /api/push/notice` over our own PQ-only TLS. The push service (Apple) learns only that a push happened, and when.
- **30 minutes after Leave**, the same as the reopen window, so stepping out between classes never pushes. At most one per session, and none if the reflection is already written or the push is over 6 hours late. If a temporary failure keeps it from every device, the server retries until then.
- **The server decides when to stop.** `IDLE_EXIT=true` with Fly's `auto_stop_machines = 'off'`: it exits with code 0 after 5 idle minutes, unless a push is pending or a handshake is in progress. Sending a push restarts the 5 minutes, so the server is up when the phone fetches the question. Fly starts it on the next connection. Pending pushes are in SQLite, so a restart keeps them.
- **Subscriptions are kept current.** The service worker registers a changed subscription, and the app checks on every load, subscribing again if the browser dropped it or the VAPID key changed. Turning notifications off on the device sticks.
- **No silent gap.** With no device subscribed, nothing is scheduled. Leave's `message` and the log say so, and Home offers to turn reminders on until that's done or declined. It can't check with the server while signed out, which the app shows separately. A push that no device could ever get is forgotten, so a later Leave can schedule another.
- **The VAPID key** is generated at first start and kept in SQLite: nothing to configure.

## Consequences

- **Classical exception:** VAPID (RFC 8292) requires ES256. It authenticates us to the push service and protects no content.
- The question needs a valid login cookie. Without one, or offline, the notification is generic and opens Home.
- On iPhone it works only from the Home Screen app.
- Losing the database loses the VAPID key; each device gets no pushes until the app is next opened there, signed in.

**Rejected:** iOS Reminders from the Shortcut (one more chore), encrypted payloads (P-256), an always-on machine (cost).

## Confidence

Not yet checked on a real iPhone: that Apple accepts empty pushes, and which key-exchange group its endpoint negotiates (logged as `kx_group` on each `push` line).
