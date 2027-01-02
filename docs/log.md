# Directory Update Log

## 2027-01-02
* **Update**: [ADR 0005](adr/0005-web-push.md): the app opens on a waiting reminder's session even if the tap doesn't follow the link (issue #66).

## 2027-01-01
* **Update**: [ADR 0005](adr/0005-web-push.md): reminders are Declarative Web Push with fixed text and a badge, so iOS shows them without running the service worker. [DESIGN §5, §8](DESIGN.md#5-triggers) updated (issue #66).
* **Update**: [ADR 0005](adr/0005-web-push.md): Leave's response, the log and Home say when no reminder is coming because no device is subscribed (issue #66).

## 2026-12-30
* **Creation**: Added [ADR 0006](adr/0006-visual-design.md): the Aizome visual design, progress as sashiko stitches, and self-hosted fonts.
* **Update**: [Deploy playbook](playbooks/deploy-fly.md): `scripts/fetch-db-copy.sh` downloads a copy of the database, named by UTC time.
* **Update**: Removed the rotating question pool: every session's field is "Notes" ([DESIGN §2, §4](DESIGN.md#2-product-principles), [ADR 0005](adr/0005-web-push.md)). `session_prompts` and `entries.prompt_key` are dropped. The write page gains an optional instructor.
* **Update**: [Deploy playbook](playbooks/deploy-fly.md): `scripts/deploy.sh` tags the Fly image with `git describe`.

## 2026-12-23
* **Update**: [ADR 0005](adr/0005-web-push.md): undelivered pushes are retried until 6 hours late, and the idle exit waits for handshakes and for the phone to fetch the question. Devices re-register a subscription the browser replaced or dropped, or made with an old VAPID key.

## 2026-12-22
* **Creation**: Added [ADR 0005](adr/0005-web-push.md): an empty web push 30 minutes after Leave replaces opening the write link from the Shortcut, which fails on a locked phone. [DESIGN §5, §8](DESIGN.md#5-triggers) updated.

## 2026-12-16
* **Update**: Retired the class question "What's one thing to work on next time?" (it repeated the write page's intention field); "How did class go?" is asked first. The PWA skips requests while offline, which avoids an iOS airplane-mode alert.
* **Update**: [DESIGN §8, §12](DESIGN.md#12-open-questions): iCloud Keychain on iOS 27.2.1 does not create ML-DSA passkeys. Rejected passkey registrations log the COSE algorithm.
* **Update**: Version `0.2.0` (M2). README status, setup and diagram refreshed; [delegating milestones](playbooks/delegating-milestones.md) playbook gains M2 learnings.
* **Update**: [DESIGN §5](DESIGN.md#5-triggers): the Leave link opens the PWA at `/app/write/{session_id}`. Home, write and manual log moved to the PWA; `/` redirects to `/app/`; `COUNT_*` env vars removed. [M2 plan](plans/m2.md) status updated (issue #38).
* **Update**: [DESIGN §6–7](DESIGN.md#7-offline-and-sync): `dojos`, `events` and `sessions` gain sync columns; `POST /api/sync` and the `change_log` cursor are implemented (issue #34).
* **Update**: [DESIGN §6](DESIGN.md#6-data-model): `ranks` gains `days_before_app`; `ranks` and `memberships` gain sync columns. Seeded Aikikai Hombu requirements (gokyū–yondan) from its grading page (issue #33).
* **Creation**: Added [ADR 0004](adr/0004-frontend.md) and `crates/keiko-web`, a Leptos CSR PWA shell served under `/app/` (issue #31).
* **Update**: [DESIGN §8](DESIGN.md#8-cryptography-and-auth--post-quantum-policy): passkeys implemented with ML-DSA verified by aws-lc-rs (webauthn-rs has no ML-DSA); `PASSKEY_STRICT=false` is the documented ES256 exception (issue #32).
* **Creation**: Added the [M2 plan](plans/m2.md) and issues #28–#39. M2 starts before M1's exit criteria, at the user's request.
* **Update**: One workspace version (`0.1.0`, M1) in the root `Cargo.toml`; [deploy playbook](playbooks/deploy-fly.md) notes how to tag a release.
* **Update**: CodeQL now runs weekly from `.github/workflows/codeql.yml` instead of on every PR.
* **Creation**: Added the [delegating milestones](playbooks/delegating-milestones.md) playbook, [ADR 0002](adr/0002-time-library.md) (jiff) and [ADR 0003](adr/0003-container-images.md) (Chainguard images). `repo-checks` now fails if a server env var is missing from its README.
* **Creation**: Added [Shortcuts setup](../shortcuts/README.md) (Arrive, Leave, NFC, Safari sign-in); `keiko-server` is no longer a spike, and its deploy steps cover the M1 secrets (issues #15, #20).
* **Update**: The `Dockerfile` now uses public Chainguard images (`rust`, `glibc-dynamic`), pinned by digest and cosign-verified (issue #21). See the [keiko-server README](../crates/keiko-server/README.md#container-image).
* **Creation**: Added the [M1 plan](plans/m1.md) and issues #10–#15.
* **Update**: OKF checks now run in Rust as part of `cargo test` (`crates/repo-checks`), replacing the vendored Python validator.
* **Creation**: Added [playbooks](playbooks/) for deploying to Fly and for working in cloud sessions, moved out of `AGENTS.md`.
* **Update**: [DESIGN §8](DESIGN.md#8-cryptography-and-auth--post-quantum-policy): Let's Encrypt issued under PQ-only TLS, so the ACME classical exception isn't needed.
* **Update**: [DESIGN §8](DESIGN.md#8-cryptography-and-auth--post-quantum-policy): Shortcuts on iOS 27.2.1 verified to negotiate `X25519MLKEM768`.
* **Creation**: Added the PQC spike `crates/keiko-server` (issue #1): PQ-only TLS (`X25519MLKEM768`) via rustls, ACME TLS-ALPN-01, `POST /api/checkin` into SQLite, `fly.toml`, `Dockerfile` and `scripts/check-pq.sh`. See its [README](../crates/keiko-server/README.md).
* **Update**: Added an "ACME challenge handshakes" row to [DESIGN §8](DESIGN.md#8-cryptography-and-auth--post-quantum-policy): untested until deploy, classical fallback behind a flag that is off by default.
* **Update**: Adopted [OKF v0.3](https://github.com/open-knowledge-format/open-knowledge-format/blob/main/SPEC.md) conventions: frontmatter, [index](index.md), and this log.
* **Creation**: Recorded [ADR 0001](adr/0001-hosting.md), hosting on a Fly Machine rather than Sprites.

## 2026-12-15
* **Initialization**: Wrote the [design doc](DESIGN.md).
