# 稽古日誌 · keiko nisshi

*A training journal for aikidō (合気道) — counts practice days, prompts a short reflection after class, and uses AI to surface patterns over months and years.*

> **稽古** (けいこ, *keiko*) — practice; literally "studying the old."
> **日誌** (にっし, *nisshi*) — a daily log.

Status: **M2, ranks & offline** — see [`docs/DESIGN.md`](docs/DESIGN.md) and the [M2 plan](docs/plans/m2.md).
The server is [`crates/keiko-server`](crates/keiko-server/README.md), the PWA is [`crates/keiko-web`](crates/keiko-web/); phone setup is in [`shortcuts/`](shortcuts/README.md).

---

## Why

Most training logs are forms. Forms get abandoned. 稽古日誌 is built on three rules:

1. **Showing up counts, even if you write nothing.** Attendance is logged automatically when you're at the dōjō.
2. **Notes, not a form.** After class you get a blank space for notes and one thing to work on next time. One word is enough.
3. **No streaks.** Missing a note never costs you anything.

## Features

- **Automatic attendance** — an iOS Shortcuts *Arrive/Leave* automation (zero-power geofence) logs the day. NFC tag and manual entry as fallbacks.
- **Arrive → see your intention.** When you walk into the dōjō, the app shows what you said you'd work on last time.
- **Leave → one reminder.** Jot down notes and one thing to work on next time.
- **Every kind of training** — regular class (通常稽古 *tsūjō geiko*), seminars (講習会 *kōshūkai*, several sessions a day, grouped as one event), and training at another dōjō while traveling (出稽古 *degeiko*), logged by hand in seconds.
- **Organizations as a setting** — requirements are per organization, cite their source, and fall back to the parent organization (e.g. Aikikai Hombu) until verified. Later: AI-assisted lookup of an organization's published requirements.
- **Rank tracking** — 段位 (だんい, *dan'i*) history with dates; days practiced since current rank, toward a configurable requirement for the next.
- **振り返り** (ふりかえり, *furikaeri*, "looking back") — AI summaries over weeks and months.
- **反省** (はんせい, *hansei*, structured reflection) — an occasional sharper prompt comparing stated aims with what happened.
- **守破離** (しゅはり, *shu-ha-ri*) — techniques tagged by stage, because you're at different stages for different things.
- **Japanese throughout, readable by anyone** — every term renders with its reading (Hepburn romaji with macrons, kana, or hidden — your choice).
- **Offline-first PWA** — write on the mat with no signal; syncs later.

## How it works

```mermaid
flowchart LR
  subgraph iPhone
    SC[Shortcuts<br/>Arrive / Leave]
    PWA[PWA<br/>Rust → WASM<br/>IndexedDB]
  end
  subgraph fly.io
    API[Axum server]
    DB[(SQLite)]
  end
  S3[(Backup)]
  LLM[LLM API]
  SC -->|POST check-in| API
  API -->|empty web push → tap| PWA
  PWA <-->|sync| API
  API --- DB
  DB -.->|Litestream, planned| S3
  API -.->|summaries, M3| LLM
```

## Stack

| Layer | Choice |
|---|---|
| Shared domain | Rust crate (`keiko-core`), compiled native + WASM |
| Server | Rust, Axum, sqlx, SQLite |
| Frontend | Rust → WASM (Leptos, CSR) as an installable PWA |
| Auth | ML-DSA passkeys + scoped ingest token for Shortcuts |
| Crypto | Post-quantum: TLS 1.3 `X25519MLKEM768` only, terminated in-app by rustls; symmetric-encrypted backups ([policy](docs/DESIGN.md#8-cryptography-and-auth--post-quantum-policy)) |
| Hosting | fly.io (TCP passthrough), scale-to-zero; Litestream backups planned |
| AI (M3) | LLM API, prompts versioned in-repo |

## Setup

1. Deploy the server to Fly and set its secrets: [`crates/keiko-server`](crates/keiko-server/README.md#deploy-to-fly).
2. Sign in once with the login token, then register a passkey at `/passkeys`.
3. Open `/app/`, add your current rank at `/app/ranks`, and enter days practiced before the app at `/app/backfill`.
4. Install the PWA (Share → Add to Home Screen).
5. Build the Arrive and Leave Shortcuts: [`shortcuts/`](shortcuts/README.md).

## Privacy

Single-user by design. Your journal lives in your own deployment. The repo ships a demo dataset for development and screenshots — real entries never touch git.

## Glossary

| 漢字 | かな | Romaji | Meaning |
|---|---|---|---|
| 稽古 | けいこ | keiko | practice |
| 日誌 | にっし | nisshi | log, journal |
| 道場 | どうじょう | dōjō | training hall |
| 先生 | せんせい | sensei | teacher |
| 段 / 級 | だん / きゅう | dan / kyū | black-belt / pre-black-belt grades |
| 初段 · 二段 · 三段 | しょだん · にだん · さんだん | shodan · nidan · sandan | 1st · 2nd · 3rd dan |
| 審査 | しんさ | shinsa | rank examination |
| 合気道 | あいきどう | aikidō | the art itself |
| 通常稽古 | つうじょうげいこ | tsūjō geiko | regular class |
| 講習会 | こうしゅうかい | kōshūkai | seminar |
| 合宿 | がっしゅく | gasshuku | residential training camp |
| 出稽古 | でげいこ | degeiko | training at another dōjō |
| 守破離 | しゅはり | shu-ha-ri | obey · break · transcend |
| 反省 | はんせい | hansei | reflection on shortcomings |
| 振り返り | ふりかえり | furikaeri | looking back, retrospective |

## License

Apache-2.0
