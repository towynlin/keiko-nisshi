---
type: Decision Record
title: "ADR 0005 — Declarative web push, 30 minutes after Leave"
description: Prompt for the journal with a fixed-text Declarative Web Push that iOS shows without waking the app, keep anything private out of classical web push encryption, and let the server decide when to idle out.
tags: [adr, push, pqc, fly]
status: stable
generated: { by: "agent:claude-code", at: "2026-12-22T00:00:00Z" }
---

# ADR 0005 — Declarative web push, 30 minutes after Leave

**Decided:** 2026-12-22 · **Amended:** 2026-12-30: per-session questions are gone; the notice carries only the session, and the notification text is fixed · **Amended:** 2027-01-01: a missing subscription is no longer silent · **Amended:** 2027-01-01: Declarative Web Push with fixed text and a badge replaces empty pushes · **Amended:** 2027-01-02: the app opens on a waiting reminder, whether or not the tap follows the link · **Related:** [DESIGN §5](../DESIGN.md#5-triggers), [§8](../DESIGN.md#8-cryptography-and-auth--post-quantum-policy)

## Context

The Leave Shortcut opened the write page. On first real use it failed: Leave fires while driving away, and iOS won't open an app while the phone is locked. A form while driving is unwanted anyway.

Web push can prompt later and opens the page on tap. But its payload encryption (RFC 8291) is P-256 ECDH only, so a payload with anything private in it would be harvestable, against §8. And Fly stops an idle machine within minutes, which loses any timer.

The first version sent empty pushes, and the service worker fetched what to show. On 2026-12-31 (v0.5.0) Apple accepted one (`201`), but the phone, locked in Do Not Disturb for hours, never contacted the server and showed nothing (issue #66). In WebKit's source, an ordinary push makes iOS launch the web app in the background to run its service worker, which iOS may put off. A Declarative Web Push is shown by the system's push daemon without that. So the worker not running is the likely cause, though not proven.

## Decision

- **[Declarative Web Push](https://w3c.github.io/push-api/#declarative-push-message).** The push carries a JSON message that iOS 18.4 or later shows by itself. Without `mutable`, no service worker is involved. Browsers without support get the same message through the service worker.
- **Fixed text.** Every reminder is the same: title, "How did class go?", and the link `/app/write/latest`. That page asks `GET /api/push/notice` for the session over our own PQ-only TLS. Breaking the push's encryption reveals only that text; the push service (Apple) learns only that a push happened, and when. Keep it so: nothing about a session goes in a push.
- **A badge.** The push sets `app_badge` to 1, so a reminder silenced by Do Not Disturb still shows on the icon. The app clears it whenever it's opened, comes back or is left, even offline, in `boot.js` before the WASM loads. WebKit reads `app_badge` beside `notification`, not inside it.
- **Don't rely on the tap.** On a real iPhone (v0.6.0) a tap opened Home. Reports say iOS may bring a running app to the front without loading the link, which would explain it (unproven). So when the app opens or comes back on a page with nothing to lose, it asks the notice and goes to the session, once per device, if the reminder was sent within 12 hours and nothing is written yet.
- **30 minutes after Leave**, the same as the reopen window, so stepping out between classes never pushes. At most one per session, and none if the reflection is already written or the push is over 6 hours late. If a temporary failure keeps it from every device, the server retries until then.
- **The server decides when to stop.** `IDLE_EXIT=true` with Fly's `auto_stop_machines = 'off'`: it exits with code 0 after 5 idle minutes, unless a push is pending or a handshake is in progress. Sending a push restarts the 5 minutes, so the server is up for a prompt tap. Fly starts it on the next connection. Pending pushes are in SQLite, so a restart keeps them.
- **Subscriptions are kept current**, with the keys pushes are encrypted to. The service worker registers a changed subscription, and the app checks on every load, subscribing again if the browser dropped it or the VAPID key changed. Turning notifications off on the device sticks.
- **No silent gap.** With no device subscribed, nothing is scheduled. Leave's `message` and the log say so, and Home offers to turn reminders on until that's done or declined. It can't check with the server while signed out, which the app shows separately. A push that no device could ever get is forgotten, so a later Leave can schedule another.
- **The VAPID key** is generated at first start and kept in SQLite: nothing to configure.

## Consequences

- **Classical exception:** VAPID (RFC 8292) requires ES256. It authenticates us to the push service and protects no content. The message encryption (RFC 8291) is P-256 too, and protects only the fixed text.
- Finding the session needs a valid login cookie. Without one, or offline, a tap opens Home.
- A badge stays until the app is opened on that device, even if the entry was written on another.
- Do Not Disturb still silences the alert. Web push has no way to break through a Focus; the user can allow the app in the Focus settings.
- On iPhone it works only from the Home Screen app.
- Losing the database loses the VAPID key; each device gets no pushes until the app is next opened there, signed in.

**Rejected:** iOS Reminders from the Shortcut (one more chore), private content in the payload (P-256), resending until the phone responds (works around the worker instead of avoiding it), an always-on machine (cost).

## Confidence

- **Checked:** Apple's endpoint negotiates `X25519MLKEM768` (logged as `kx_group` on each `push` line, 2026-12-31). The encryption matches the RFC 8291 example.
- **Not yet checked on a real iPhone:** that the declarative push shows after hours locked in Do Not Disturb, and that the badge appears and clears.
