---
type: Decision Record
title: "ADR 0004 — Leptos CSR app, built with trunk, embedded in the server"
description: The web app is a Leptos client-side-rendered PWA built with trunk and embedded in keiko-server at build time, served under /app/.
tags: [adr, frontend, wasm, pwa]
status: stable
generated: { by: "agent:claude-code", at: "2026-12-16T17:00:00Z" }
---

# ADR 0004 — Leptos CSR app, built with trunk, embedded in the server

**Decided:** 2026-12-16 (issue #31).

## Decision

- **Leptos 0.8, CSR only** (`crates/keiko-web`). Rust end to end, sharing `keiko-core` with the server. No SSR or hydration: the server stays an axum JSON API plus static files.
- **trunk 0.22** builds `dist/` (hashed JS, wasm and CSS). It's the standard CSR bundler for Leptos; `cargo-leptos` targets SSR.
- **Embedded:** `keiko-server`'s `build.rs` `include_bytes!`s every file in `dist/`, so the Fly image stays one binary with no asset directory. Release builds fail without `dist/`; debug builds serve a stub page that says how to build it.
- **CSP:** only `/app/*` adds `script-src 'self' 'wasm-unsafe-eval'`. trunk's inline loader is replaced by a static `boot.js` (`pattern_script`), so no inline script is allowed.

## Consequences

- The Docker image gets a `web` stage on `wolfi-base` (rustup for `wasm32`, trunk's static binary pinned by checksum), since the Chainguard `rust` image has no wasm target. trunk downloads wasm-bindgen and wasm-opt itself.
- Changing the web app means rebuilding the server binary. Fine for one user; the service worker picks up the new shell on next load.
- `cargo deny` now allows `BSL-1.0` and ignores the unmaintained `paste` advisory, both pulled in by Leptos macros.
