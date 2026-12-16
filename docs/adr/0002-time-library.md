---
type: Decision Record
title: "ADR 0002 — Use jiff for dates, times and time zones"
description: Use jiff instead of chrono and chrono-tz, because chrono-tz is unmaintained and jiff bundles the tz database for wasm.
tags: [adr, dependencies, time]
status: stable
generated: { by: "agent:claude-code", at: "2026-12-16T08:16:00Z" }
---

# ADR 0002 — Use jiff for dates, times and time zones

**Decided:** 2026-12-16 (issues #10, #11).

## Context

`keiko-core` needs IANA time zones to compute `local_date`, natively and on `wasm32`. chrono-tz is flagged unmaintained (RUSTSEC-2026-0555) with no fix, and chrono is flagged too (RUSTSEC-2026-0543).

## Decision

Use `jiff` 1.x everywhere, and no chrono in our code.
- **`keiko-core`** uses `features = ["std", "tzdb-bundle-always"]`: the tz database is embedded, so it reads no system files and works on wasm. Callers pass a `&TimeZone`.
- **`keiko-server`** uses `features = ["std"]`. It gets time zone lookups through `keiko-core`'s copy of jiff.
- **Stored timestamps** go through `keiko_server::rfc3339` (RFC 3339 UTC, milliseconds, `Z`).

## Consequences

- **chrono-tz** is gone from the tree.
- **chrono** remains only as a dependency of `rustls-acme` 0.15, so the RUSTSEC-2026-0543 ignore in `deny.toml` stays. Revisit when rustls-acme drops it.
- **Versions:** keep a single jiff major across crates.
