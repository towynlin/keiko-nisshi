---
type: Decision Record
title: "ADR 0006 — Aizome visual design and self-hosted fonts"
description: Indigo and white-thread styling with progress drawn as sashiko stitches, one stylesheet for the PWA and the server's pages, and fonts served from our own origin.
tags: [adr, frontend, design, fonts]
status: stable
generated: { by: "agent:claude-code", at: "2026-12-30T22:00:00Z" }
---

# ADR 0006 — Aizome visual design and self-hosted fonts

**Decided:** 2026-12-30 · **Related:** [ADR 0004](0004-frontend.md), [DESIGN §2](../DESIGN.md#2-product-principles)

## Decision

- **Aizome (藍染):** indigo-dyed cotton and white sashiko thread. Chosen from four proposals. Colors are custom properties at the top of `crates/keiko-web/app.css`.
- **Progress is sewn:** one stitch per day (or session) of the requirement, so the finished cloth is exactly the target. It restates the count and nothing else: no streaks, no rewards. Without a requirement there is no cloth, only the number.
- **One stylesheet:** the server's `/style.css` is `fonts.css` + `app.css`, so sign-in and passkeys match the app.
- **Fonts:** Source Serif 4 (headings), IBM Plex Sans (text), Kaisei Tokumin (Japanese). The CSP allows only our own origin, so `scripts/build-fonts.sh` downloads them into `public/fonts`, named by hash.
- **Japanese fonts set only Japanese.** Kaisei Tokumin, like many Japanese fonts, has no macron vowels (ō, ū), which this app uses everywhere.

## Consequences

- About 230 KB of fonts in the binary, fetched once per device and then cached.
- Kaisei Tokumin is cut down to the glossary's characters. Rerun `scripts/build-fonts.sh` after adding a term; until then new kanji use the system font.
- IBM Plex reserves its font name for unmodified files, so the Latin fonts are Google's builds as they are. Licenses sit beside the fonts.
- Light only. A dark theme would redefine the custom properties.
