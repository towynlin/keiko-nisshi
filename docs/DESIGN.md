---
type: Design Doc
title: 稽古日誌 — Design
description: Goals, architecture, data model, post-quantum crypto policy, AI, risks, and milestones for keiko-nisshi.
tags: [design, architecture]
---

# 稽古日誌 — Design

## 1. Goals and non-goals

**Goals**
- Count practice days toward the next rank with zero effort.
- Get *some* reflection written after most classes, from someone who historically doesn't journal.
- Surface patterns across months/years with AI.
- Work offline; near-zero battery cost.
- Be a clean, readable Rust codebase worth showing.

**Non-goals**
- Multi-tenant SaaS. Single user per deployment (a `user_id` column exists; nothing else does).
- Native iOS app (revisit only if Shortcuts triggers prove unreliable — see §10).
- Social features, streaks, gamification.

## 2. Product principles

1. **Attendance is decoupled from writing.** A session row exists the moment the geofence fires.
2. **One question per prompt.** Rotated from a small pool. Any length answer, including one word.
3. **The loop pays off fast.** *Leave* asks for one thing to work on; *Arrive* shows it back. Value within days, not months.
4. **At most one nudge.** If no note by next morning, one reminder, then silence. Forever.
5. **Japanese is first-class, never a barrier.** Every term has a reading available.

## 3. Architecture

```
keiko-nisshi/
├── crates/
│   ├── keiko-core/     # domain types, rank-day counting, sync merge — no I/O; native + wasm32
│   ├── keiko-server/   # Axum, sqlx, auth, AI jobs
│   └── keiko-web/      # Leptos CSR PWA, IndexedDB store, service worker
├── prompts/            # versioned LLM prompts + eval fixtures
├── shortcuts/          # exported .shortcut files + setup notes
├── seed/               # demo dataset
└── docs/             # OKF v0.3 bundle: design, ADRs, change log
```

`keiko-core` is the centerpiece: the same counting and merge logic runs on server and client, tested once.

## 4. Training types

| Type | 漢字 | Romaji | Typical shape | How it's logged |
|---|---|---|---|---|
| Regular class | 通常稽古 | tsūjō geiko | 1 session at the home dōjō | Geofence, automatic |
| Seminar | 講習会 | kōshūkai | Several sessions per day, often multi-day, often a visiting instructor; at home or away | Geofence if at home (then retag), otherwise manual; grouped under an **event** |
| Visiting another dōjō | 出稽古 | degeiko | 1 session at a dōjō in another city | Manual, from the PWA: pick or create the dōjō |

Seminar sessions belong to an `event` (name, dates, host dōjō, instructor), so a weekend 講習会 is one item with several sessions inside it rather than a pile of unrelated entries.

Prompts are type-aware. A 講習会 asks things like "What did the instructor do differently from your sensei?" A 出稽古 asks "What's different about how this dōjō trains?"

## 5. Triggers

| Trigger | Mechanism | Action |
|---|---|---|
| Arrive | Shortcuts *Arrive* automation, run without asking | `POST /api/checkin` → notification showing last intention |
| Leave | Shortcuts *Leave* automation | `POST /api/checkin` → 30 minutes later the server sends a web push with one question; tapping it opens `/app/write/{session_id}` ([ADR 0005](adr/0005-web-push.md)) |
| Fallback | NFC tag (Shortcuts NFC trigger) or manual button | same as Arrive |
| Manual | PWA "Log practice": date, type, dōjō, optional event, number of sessions | creates sessions; works offline |
| Backfill | Manual date entry / starting offset | for days before the app existed |

Notes
- Geofence events fire on boundary *crossing* only. Setup flow warns if you configure while at the dōjō.
- An Arrive within 30 minutes of the previous Leave reopens that session instead of creating a new one (stepping out between classes isn't a new session). Seminar sessions are split or added by hand.
- Only the home dōjō has a geofence. Other dōjō are records with a name, city, and timezone.
- Shortcuts' known flakiness on small radii → recommend ≥150 m radius; log trigger source for later reliability analysis.

## 6. Data model

```sql
CREATE TABLE dojos (
  id          TEXT PRIMARY KEY,
  name        TEXT NOT NULL,
  city        TEXT,
  timezone    TEXT NOT NULL,            -- IANA, e.g. 'America/Los_Angeles'
  is_home     BOOLEAN NOT NULL DEFAULT 0,
  lat REAL, lon REAL, radius_m INTEGER, -- home dōjō geofence only
  updated_at  TIMESTAMP NOT NULL,       -- sync
  deleted     BOOLEAN NOT NULL DEFAULT 0
);

CREATE TABLE events (                   -- 講習会 kōshūkai, 合宿 gasshuku
  id          TEXT PRIMARY KEY,
  name        TEXT NOT NULL,
  dojo_id     TEXT REFERENCES dojos(id),
  instructor  TEXT,
  starts_on   DATE NOT NULL,
  ends_on     DATE NOT NULL,
  updated_at  TIMESTAMP NOT NULL,       -- sync
  deleted     BOOLEAN NOT NULL DEFAULT 0
);

CREATE TABLE organizations (
  id          TEXT PRIMARY KEY,         -- 'aikikai-hombu', 'shimbokukai', 'usaf'…
  name        TEXT NOT NULL,
  url         TEXT,
  parent_id   TEXT REFERENCES organizations(id)  -- e.g. Shimbokukai → Aikikai Hombu
);

CREATE TABLE memberships (              -- organizations change; history is kept
  id          TEXT PRIMARY KEY,
  org_id      TEXT NOT NULL REFERENCES organizations(id),
  dojo_id     TEXT REFERENCES dojos(id),
  joined_on   DATE NOT NULL,
  left_on     DATE,
  updated_at  TIMESTAMP NOT NULL,       -- sync
  deleted     BOOLEAN NOT NULL DEFAULT 0
);

CREATE TABLE ranks (
  id          TEXT PRIMARY KEY,         -- UUIDv7
  user_id     TEXT NOT NULL,
  rank        TEXT NOT NULL,            -- glossary key: 'nidan'
  awarded_on  DATE NOT NULL,
  org_id      TEXT REFERENCES organizations(id),  -- who awarded it
  registered_on DATE,                   -- Hombu registration date, if different
  notes       TEXT,
  days_before_app INTEGER NOT NULL DEFAULT 0,  -- backfill: practice since this rank, before the app
  updated_at  TIMESTAMP NOT NULL,       -- sync
  deleted     BOOLEAN NOT NULL DEFAULT 0
);

CREATE TABLE rank_requirements (
  org_id      TEXT NOT NULL REFERENCES organizations(id),
  rank        TEXT NOT NULL,            -- the rank being worked toward: 'sandan'
  min_days    INTEGER,                  -- practice days since previous rank
  min_months  INTEGER,                  -- calendar time since previous rank
  count_mode  TEXT NOT NULL DEFAULT 'days',  -- 'days' | 'sessions'
  counts_from TEXT NOT NULL DEFAULT 'awarded',  -- 'awarded' | 'registered'
  other       TEXT,                     -- JSON checklist: essays, seminars/yr, min age…
  source_url  TEXT,                     -- where this came from
  status      TEXT NOT NULL,            -- 'verified' | 'inherited' | 'proposed'
  PRIMARY KEY (org_id, rank)
);

CREATE TABLE sessions (
  id          TEXT PRIMARY KEY,
  user_id     TEXT NOT NULL,
  dojo_id     TEXT NOT NULL REFERENCES dojos(id),
  event_id    TEXT REFERENCES events(id),
  type        TEXT NOT NULL,            -- 'class' | 'seminar' | 'visit'
  instructor  TEXT,                     -- if not your usual sensei
  local_date  DATE NOT NULL,            -- in that dōjō's timezone
  source      TEXT NOT NULL,            -- 'arrive' | 'leave' | 'nfc' | 'manual' | 'backfill'
  started_at  TIMESTAMP,
  ended_at    TIMESTAMP,
  updated_at  TIMESTAMP NOT NULL,
  deleted     BOOLEAN NOT NULL DEFAULT 0
);

CREATE TABLE entries (
  id          TEXT PRIMARY KEY,
  session_id  TEXT REFERENCES sessions(id),
  prompt_key  TEXT,                     -- which question was asked
  kind        TEXT NOT NULL,            -- 'reflection' | 'intention' | 'hansei'
  body        TEXT NOT NULL,
  created_at  TIMESTAMP NOT NULL,
  updated_at  TIMESTAMP NOT NULL,
  deleted     BOOLEAN NOT NULL DEFAULT 0
);

CREATE TABLE techniques (
  id          TEXT PRIMARY KEY,
  glossary_key TEXT NOT NULL,           -- ASCII key 'ikkyo' → displayed ikkyō 一教
  stage       TEXT NOT NULL,            -- 'shu' | 'ha' | 'ri'
  updated_at  TIMESTAMP NOT NULL
);

CREATE TABLE glossary (
  key TEXT PRIMARY KEY, kanji TEXT, kana TEXT, romaji TEXT, english TEXT, notes TEXT
);

CREATE TABLE summaries (                -- 振り返り output
  id TEXT PRIMARY KEY, period_start DATE, period_end DATE,
  body TEXT, model TEXT, prompt_version TEXT, created_at TIMESTAMP
);
```

**Rank progress** is a pure function in `keiko-core`. It counts sessions with `local_date >= current_rank.awarded_on` and compares against `rank_requirements` for the next rank:
- `days` mode: `COUNT(DISTINCT local_date)`. A three-session seminar day counts once.
- `sessions` mode: `COUNT(*)`. Each seminar session counts.

**Which requirement applies:** the current membership's organization. If that org has no verified entry for the rank, the parent org's requirement is used and labeled "inherited, unverified" in the UI. Changing organizations is a setting: it adds a membership row and never rewrites past ranks.

**Starting data** (`seed/requirements/*.toml`, contributions welcome):

| Org | 三段 sandan | Status |
|---|---|---|
| Aikikai Hombu Dōjō | 2 years and 300 days since nidan | verified, [aikikai.or.jp](https://aikikai.or.jp/eng/hombudojo/grading/) |
| Aikido Shimbokukai | members-only | inherits Aikikai Hombu until verified |

Other organizations differ widely (some require 500+ days, seminars per year, or essays), which is why requirements are per organization and carry a source.

All types count by default. The UI breaks the total down by type (e.g. "212 days: 180 class · 24 seminar · 8 visit").

**Romanization:** modified Hepburn with macrons everywhere text is displayed (dōjō, kōshūkai, ikkyō, aikidō). Glossary and database keys stay ASCII so URLs, code, and search don't depend on Unicode input; search also matches without macrons ("dojo" finds dōjō).

## 7. Offline and sync

- Client writes to IndexedDB first; service worker caches the app shell.
- IDs are UUIDv7 generated client-side — no server round-trip to create.
- Sync: `POST /api/sync { since, changes[] }` → server applies last-write-wins by `updated_at`, returns changes since cursor. The cursor is a position in the server's `change_log`, which triggers append to on every write of a synced table.
- Conflicts are rare by construction (single user, append-mostly). Deletes are tombstones.
- Server is source of truth; iOS may evict PWA storage, so unsynced-change count is visible in the UI.

## 8. Cryptography and auth — post-quantum policy

**Policy:** post-quantum *confidentiality* on every channel and at rest; post-quantum *authentication* wherever the ecosystem allows; every classical exception is listed here and tested in CI.

**Why split it this way:** harvest-now-decrypt-later threatens confidentiality *today* — recorded traffic can be decrypted later. Forging a classical signature requires a quantum computer *at the moment of attack*, so classical authentication is a future, not present, exposure.

| Surface | Mechanism | PQ status |
|---|---|---|
| Client ↔ server TLS | TLS 1.3 terminated **in-app** by rustls (aws-lc-rs, `prefer-post-quantum`). Fly TCP passthrough, certs via ACME. **Server offers only `X25519MLKEM768`** — classical-only clients are refused. iOS 26 Safari and URLSession (Shortcuts) offer it by default. **Verified 2026-12-16:** Shortcuts on iOS 27.2.1 negotiated `X25519MLKEM768` against the PQ-only spike server (#1). Safari not yet tested. | ✅ |
| Alternative: Fly edge TLS | Fly's edge has offered PQ key exchange since 2026-12-07, but it terminates TLS outside our control and the edge→machine hop is Fly's. Not chosen. | ⚠️ |
| Alternative: Fly Sprites | Sprite URLs are HTTP-only through Fly's proxy, which terminates TLS for `*.sprites.app`; no TCP passthrough, no native custom domain. Same exposure as edge TLS, less control. Not chosen — see [ADR 0001](adr/0001-hosting.md). | ❌ |
| TLS certificate signatures | ECDSA from a public CA. Browsers don't trust PQ certificates yet. Exposure: active MITM with a quantum computer only. | ❌ documented exception |
| ACME challenge handshakes (`acme-tls/1`) | Let's Encrypt's TLS-ALPN-01 validator must complete a handshake with us. PQ-only by default. **Verified 2026-12-16:** staging and production both issued with the server PQ-only and the fallback off, so the validators negotiated `X25519MLKEM768` (#1). The fallback stays available in case that changes, and is slated for removal after a PQ-only production renewal succeeds (#4): `ACME_CHALLENGE_ALLOW_CLASSICAL=true` also allows `X25519`, only for handshakes whose ALPN is exactly `acme-tls/1`, closed right after the handshake, so they carry no user data. | ✅ no exception needed; fallback off |
| Passkeys | WebAuthn. **Strict mode accepts only ML-DSA credentials** (COSE algs -48/-49/-50, AKP keys, RFC 9964). Authenticator support is thin: 1Password ships ML-DSA passkeys. **Checked 2026-12-16:** iCloud Keychain on iOS 27.2.1 does not; asked for ML-DSA only, it returned a classical credential, which strict mode rejected. **Checked 2026-12-16:** webauthn-rs 0.6.3 has no ML-DSA, so the server runs the ceremony itself (`webauthn.rs`, attestation `none` only, UP+UV required) and verifies with aws-lc-rs 1.20 ML-DSA (stable API, no `unstable` feature). **Exception:** `PASSKEY_STRICT=false` also accepts ES256 and logs a warning at startup; default `true`. The login token stays as bootstrap and recovery (symmetric, see below). | ⚠️ authenticator-dependent; ES256 only with `PASSKEY_STRICT=false` |
| Session cookies, ingest token | 256-bit random secrets; stored as SHA-256 hashes; HMAC-SHA-256 where signing is needed. | ✅ symmetric (Grover → 128-bit effective) |
| Web push | Pushes are empty; the service worker fetches the question over our own TLS. The push service requires VAPID, which is ES256 only. Outbound TLS prefers `X25519MLKEM768` and logs the negotiated group. See [ADR 0005](adr/0005-web-push.md). | ⚠️ documented exception: ES256 authentication, no content |
| Backups (Litestream) | Encrypted with AES-256-GCM under a symmetric key in Fly secrets **before** upload. Doesn't depend on the object store's TLS. | ✅ |
| Outbound LLM API | rustls client offers `X25519MLKEM768`; negotiated group logged per request. `REQUIRE_PQ_OUTBOUND=true` refuses classical — AI features pause rather than send journal text over a harvestable channel. | ⚠️ provider-dependent |
| Admin (`fly ssh`) | flyctl-managed WireGuard with Fly-provided pre-shared key. | ✅ |

**Tests:** CI asserts the server's key-exchange list contains no classical-only group; a post-deploy check runs `openssl s_client -groups X25519MLKEM768` and fails if not negotiated; a second check confirms a classical-only handshake is *rejected*.

**Scope:** the Shortcuts ingest token is limited to `POST /api/checkin` and is rotatable. If it leaks, someone can fake attendance but can't read the journal. All endpoints are rate-limited.

**Hosting:** Fly Machine, not Sprites — see [ADR 0001](adr/0001-hosting.md).

## 9. AI

- Corpus is small (~150 sessions/yr × ~100 words), so **send full history in context** — no embeddings or RAG until it's actually needed.
- **振り返り (furikaeri):** weekly/monthly summaries via scheduled job; stored with model + prompt version.
- **反省 (hansei):** monthly prompt comparing intentions against what entries describe.
- **守破離 tagging:** suggest technique-stage updates from entry text; user confirms (AI never writes stages directly).
- Prompts live in `prompts/` with fixture journals and expected-property tests (e.g., summary mentions recurring themes, never invents techniques).
- Provider behind a trait; model configurable.

## 10. Risks

| Risk | Mitigation |
|---|---|
| I stop writing | Principles §2; ship the loop before anything else |
| Shortcuts triggers unreliable | Log trigger source; NFC fallback; native CLMonitor shell is the escape hatch (same backend) |
| PWA storage eviction | Sync eagerly; show unsynced count |
| Leptos PWA ergonomics | Keep `keiko-core` framework-free; frontend is swappable |
| Over-engineering for the portfolio | Milestones below; M1 must be in daily use before M2 starts |
| No ML-DSA passkey on my authenticator | Use 1Password as the iOS passkey provider, or run non-strict mode with the exception documented |
| LLM provider lacks PQ key exchange | AI pauses under strict mode; journal stays local until resolved |

## 11. Milestones

- **M1 — The loop (weekend):** check-in endpoint, Shortcuts Arrive/Leave, one-question write page, intention echo, day counter. Ugly is fine.
- **M2 — Ranks & offline:** rank history, requirements, backfill, IndexedDB + sync, passkeys, glossary/ruby component.
- **M3 — AI:** furikaeri summaries, hansei prompt, shu-ha-ri suggestions, prompt evals.
- **M4 — Polish:** demo seed, screenshots, CI, ADRs, exported Shortcut.
- **M5 — Requirement discovery (post-MVP):** given an organization name or URL, an AI agent searches its public pages and proposes requirements **with a citation for each number**. Nothing applies until I confirm; confirmed entries become `verified` and can go upstream as a PR to `seed/requirements/`. Pasting text or a PDF from a members-only area works the same way (the content stays local). If nothing public turns up, the agent says so and falls back to the parent org rather than guessing.

## 12. Open questions

- What does Shimbokukai require for 三段 sandan? (Members area, or ask sensei.)
- Does Shimbokukai count from the award date or the Hombu registration date?
- Does the chosen LLM API negotiate `X25519MLKEM768`? (Test before M3.)
- Does Sprites 2.0 offer TCP passthrough or custom domains? (Would reopen [ADR 0001](adr/0001-hosting.md).)
- Does iCloud Keychain create ML-DSA passkeys yet? **No, as of iOS 27.2.1 (2026-12-16)**; recheck on later iOS releases.
- Does Shimbokukai count days or sessions, and do seminar days count the same as regular class?
