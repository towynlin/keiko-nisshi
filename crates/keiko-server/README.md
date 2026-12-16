# keiko-server

The keiko-nisshi server. It terminates PQ-only TLS (`X25519MLKEM768`), takes check-ins from iOS Shortcuts, turns them into training sessions in SQLite, serves the login, home and write pages, and serves the [keiko-web](../keiko-web/) PWA under `/app/`. Shortcut setup is in [`shortcuts/`](../../shortcuts/README.md).

It began as the PQC spike for issue #1, which showed that iOS Shortcuts and Let's Encrypt both negotiate `X25519MLKEM768`. Failed handshakes are still recorded with what the client offered.

## What it does

- **TLS:** rustls (aws-lc-rs) terminates TLS 1.3 in the app. The key-exchange list is exactly `[X25519MLKEM768]` (`tls::server_kx_groups`). Classical-only clients fail the handshake.
- **Certificates:** Let's Encrypt via ACME TLS-ALPN-01 on 443 (`rustls-acme`), cached in `/data/acme`. Staging by default. A static PEM cert can be used instead for local runs.
- **`POST /api/checkin`:** needs `Authorization: Bearer <token>`. The server holds only the token's SHA-256 and compares in constant time. Body: `{"event": "arrive" | "leave" | "nfc" | "manual", "device_time": "<optional string>"}`; unknown fields get `400`. Every event is logged raw in `checkin_events` (server time; `device_time` stored unparsed). In the same transaction, `arrive`, `nfc` and `leave` are applied to the home dōjō's sessions by the `keiko-core` rule (DESIGN §5): create, reopen (Arrive/NFC within 30 minutes of the last Leave), close, or nothing for a duplicate Arrive. `manual` is logged only. Responses always have `ok`, `id`, `kx_group` and `session_id` (`null` for `manual`):
  - Arrive/NFC: `{"ok": true, "id": "<uuid>", "kx_group": "X25519MLKEM768", "session_id": "<uuid>", "intention": "<latest intention>" | null, "message": "Today: <intention>" | "Have a good class."}`
  - Leave: `{"ok": true, "id": "<uuid>", "kx_group": "X25519MLKEM768", "session_id": "<uuid>", "prompt_key": "class-clicked", "question": "What clicked today?", "message": "What clicked today?", "write_url": "https://$DOMAIN/write/<session_id>?exp=…&sig=…"}`. The question avoids the last 5 asked and is stored in `session_prompts`; a repeat Leave for the same session returns the same question.

  `message` is one line, for the Shortcut to show directly. Errors: `401` bad token, `400` bad body or `device_time` over 64 chars, `413` body over 1 KiB, `429` over 30 requests/minute (global), `500` storage error.
- **`GET /healthz`:** returns `ok`, unauthenticated.
- **Web auth (M1):** `GET /login` shows a one-field form; `POST /login` checks the login token (SHA-256, constant time, `401` if wrong, `429` over 10/minute) and sets `__Host-keiko_session` (256-bit random, only its SHA-256 stored in `web_sessions`; `Secure; HttpOnly; SameSite=Strict; Path=/`, 30 days). `POST /logout` deletes the session. Signed links (`?exp=<unix secs>&sig=<hex>`, HMAC-SHA-256, 7 days) grant access to one training session only and set no cookie. Non-`GET` requests with an `Origin` other than `https://$DOMAIN` get `403`. Every response carries `Content-Security-Policy: default-src 'self'` (plus `script-src 'self' 'wasm-unsafe-eval'` under `/app/` only) and `X-Content-Type-Options: nosniff`. The ingest token never logs in, and the login token never checks in.
- **Passkeys (M2):** `GET /passkeys` (cookie required) lists passkeys, registers one, and deletes one (`POST /passkeys/{id}/delete`). JSON ceremonies: `POST /api/passkeys/register/{start,finish}` (cookie required) and `POST /api/passkeys/login/{start,finish}` (shares the `/login` limit; `finish` sets the session cookie, `401` if rejected). The server checks type, challenge, origin `https://$DOMAIN`, rpIdHash, UP and UV, and that the sign count rises (or stays 0), and verifies with aws-lc-rs. Attestation `none` only; discoverable credentials. Challenges are 32 random bytes, single-use, 5 minutes. With `PASSKEY_STRICT` (default) only ML-DSA-44/65/87 is accepted, otherwise also ES256. `/login` offers a passkey first; the login token stays for bootstrap and recovery. `/passkeys.js` is the only JS.
- **Ranks (M2):** organizations and requirements come from `seed/requirements/*.toml` (one file per org, embedded at build time), upserted at startup; a bad seed stops startup. Ranks and memberships are written through sync. `GET /api/progress` (cookie, else `401`) returns `{"ok": true, "rank": {...} | null, "progress": {...} | null}`: `keiko_core::rank_progress` for the latest-awarded rank, with `org_id`, `source_org_id`, `inherited`, `requirement`, `count` (`mode`, `total` including `before_app`, `by_type`), `target_days`, `months_elapsed`, `min_months`, `months_met_on`, `satisfied`. `GET /api/requirements` (cookie) returns `{"ok": true, "orgs": [...], "requirements": [...]}`.
- **`POST /api/sync` (M2):** cookie required (else `401` `{"ok": false, "error": "unauthorized"}`), `Origin` checked as above. Body is `keiko_core::sync::SyncRequest`: `{"since": "<cursor>" | null, "changes": [{"table": "sessions", "row": {...}}, ...]}` over `dojos`, `events`, `sessions`, `entries`, `ranks`, `memberships`; `user_id` is set server-side. In one transaction the server applies each change by `keiko_core::sync::merge` against the stored row, then returns `{"cursor": "<cursor>", "changes": [...]}`: every row written since `since` (all rows if `since` is null or past the server's head), plus the server's row for any change that lost, minus the client's changes that won. Each row appears once, in its current state, ordered by table (parents first) then write order. The cursor is base64url (no padding) of the latest `change_log.seq`; clients treat it as opaque. Every write of a synced table (sync, check-ins, `/log`, the write page, startup) is logged by triggers in `change_log`, so server-created rows show up in the next pull. Tombstones (`deleted: true`) sync like any row; pages, the counter and rank progress skip them. Errors: `400` `{"ok": false, "error": "bad request" | "bad cursor"}`, `413` `"payload too large"` (over 1 MiB), `422` `{"ok": false, "error": "invalid change", "table", "id", "field", "reason"}` for the first bad change (unparseable row, `Change::validate`, a missing referenced row, an unknown rank; entry bodies over 64 KiB) with nothing applied, `500` `"storage error"`.
- **Home page (M1):** `GET /` (cookie required, else `303` to `/login`) shows rank progress if a rank exists (labeled "inherited, unverified" when the requirement comes from a parent org); otherwise the day counter (distinct practice days since `COUNT_SINCE`, plus `COUNT_OFFSET_DAYS`, as "212 / 300 days" with a by-type breakdown; without `COUNT_SINCE`, only the raw total), the latest intention, the last 14 sessions (date, source, reflection yes/no, each linking to `/write/{session_id}`), and a "Log practice" form. `POST /log` (`date` YYYY-MM-DD, 1900 through today in `HOME_DOJO_TZ`; `count` 1–10) creates that many `manual` `class` sessions at the home dōjō and redirects to `/`; bad input gets `400`. Server-rendered with maud; no JS, styled by `/style.css`.
- **Write page (M1):** `GET /write/{session_id}` (cookie or signed link) shows the session's date and dōjō, the question asked at Leave with one textarea, a smaller "One thing to work on next time" field, and **Save**. `POST /write/{session_id}` (the form keeps `exp`/`sig` in its action) stores one `reflection` (with `prompt_key`) and one `intention` entry per session: saving again updates them, an empty field saves nothing and soft-deletes an existing entry. Fields over 16 KiB get `413`. Pages are maud templates (escaped by default), no JS, styled by `/style.css`.
- **Web app (M2):** `GET /app/*` serves `crates/keiko-web/dist`, embedded at build time by `build.rs` (release builds fail without it; debug builds serve a stub). Unknown paths without a file extension get `index.html` for client-side routing; unknown files get `404`. trunk-hashed files are `immutable` for a year, everything else `no-cache`. `GET /app` redirects to `/app/`.
- **`GET /api/me`:** `{"ok": true}` with a valid session cookie, else `401` `{"ok": false, "error": "unauthorized"}`.
- **Logs:** JSON lines on stdout. Every handshake failure logs SNI, offered ALPN, offered cipher suites and offered named groups, and writes a `handshake_failures` row. Client IPs are never stored.

## Configuration

All configuration is environment variables. Secrets go in `fly secrets`, never in the repo.

| Variable | Default | Meaning |
|---|---|---|
| `INGEST_TOKEN_SHA256` | required | Hex SHA-256 of the ingest token |
| `LOGIN_TOKEN_SHA256` | required | Hex SHA-256 of the web login token. Must differ from the ingest token |
| `LINK_KEY` | required | 64 hex chars (32 random bytes): HMAC key for signed links |
| `DOMAIN` | required | Domain for the certificate, e.g. `checkin.example.com`. `https://$DOMAIN` is the allowed `Origin`; with a static cert it may include a port, e.g. `localhost:8443` |
| `ACME_CONTACT` | none | Contact email for Let's Encrypt (`mailto:` is added if missing) |
| `ACME_PROD` | `false` | `true` uses Let's Encrypt production instead of staging |
| `ACME_CACHE_DIR` | `/data/acme` | ACME account and certificate cache. Must be on the volume |
| `ACME_CHALLENGE_ALLOW_CLASSICAL` | `false` | `true` lets `acme-tls/1` validation handshakes also use `X25519`. App traffic stays PQ-only |
| `HOME_DOJO_NAME` | required | Name of the home dōjō. Upserted at startup as the `dojos` row `home` |
| `HOME_DOJO_TZ` | required | IANA timezone of the home dōjō, e.g. `America/Los_Angeles`. Checked at startup; sets each session's `local_date` |
| `COUNT_SINCE` | unset | Used only without a rank. `YYYY-MM-DD`: first day the counter counts, e.g. the last rank's award date. Unset: the home page shows only the raw total. Malformed `COUNT_*` values stop startup |
| `COUNT_OFFSET_DAYS` | `0` | Days practiced before the app existed, added to the count. 0–100000; needs `COUNT_SINCE` |
| `COUNT_TARGET_DAYS` | unset | Target shown as `N / target days`. 1–100000; needs `COUNT_SINCE` |
| `PASSKEY_STRICT` | `true` | `false` also accepts ES256 passkeys and logs a warning at startup. Documented exception in DESIGN §8 |
| `DB_PATH` | `/data/keiko.db` | SQLite file |
| `LISTEN_ADDR` | `[::]:8443` | Listen address |
| `TLS_CERT_PEM`, `TLS_KEY_PEM` | unset | Paths to a static cert and key. If both are set, ACME is off |
| `RUST_LOG` | `info` | Log filter |

## Build and test

```sh
(cd crates/keiko-web && trunk build --release)   # trunk 0.22; release builds embed dist/
cargo build --release
cargo test        # no network; uses an rcgen self-signed cert in place of ACME
cargo clippy --all-targets -- -D warnings
```

Install trunk with `cargo install --locked trunk@0.22.2` and `rustup target add wasm32-unknown-unknown`. Without `dist/`, debug builds and tests use a stub `index.html` plus `keiko-web/public`.

The tests check that the key-exchange list is exactly `[X25519MLKEM768]`, that a PQ-only client checks in and gets `200`, that an `X25519`-only client is refused and a `handshake_failures` row is written, that a wrong token gets `401`, the check-in → session rule over TLS (`tests/checkin.rs`), that the ACME classical exception applies only to an exact `acme-tls/1` ALPN, the web auth behavior above (`tests/web_auth.rs`), the write page (`tests/write.rs`), the home page and manual log (`tests/home.rs`), `/app/` and `/api/me` (`tests/web_app.rs`), passkeys with a software ML-DSA authenticator (`src/webauthn.rs` unit tests, `tests/passkeys.rs`), seed loading, the rank APIs, rank progress on the home page, and the progress fixture shared with keiko-core (`tests/ranks.rs`), and sync round trips, cursors, LWW, tombstones, server writes in pulls, and atomic rejection (`tests/sync.rs`).

## Run locally with a self-signed cert

```sh
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 30 \
  -keyout key.pem -out cert.pem -subj /CN=localhost -addext subjectAltName=DNS:localhost
TOKEN=$(openssl rand -hex 32) LOGIN=$(openssl rand -hex 32)
INGEST_TOKEN_SHA256=$(printf %s "$TOKEN" | sha256sum | cut -d' ' -f1) \
LOGIN_TOKEN_SHA256=$(printf %s "$LOGIN" | sha256sum | cut -d' ' -f1) \
LINK_KEY=$(openssl rand -hex 32) DOMAIN=localhost:8443 \
HOME_DOJO_NAME='Home dōjō' HOME_DOJO_TZ=America/Los_Angeles \
TLS_CERT_PEM=cert.pem TLS_KEY_PEM=key.pem DB_PATH=./keiko.db LISTEN_ADDR=127.0.0.1:8443 \
  cargo run --release
```

On macOS use `shasum -a 256` in place of `sha256sum`. A client needs `X25519MLKEM768` support to connect, for example `curl` built against OpenSSL 3.5 or later:

```sh
curl --cacert cert.pem --curves X25519MLKEM768 https://localhost:8443/api/checkin \
  -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' -d '{"event":"manual"}'
```

## Deploy to Fly

Fly passes raw TCP through on 443 (`handlers = []` in `fly.toml`), so Fly never sees plaintext.

> **Raw TCP services need a dedicated IPv4** (`fly ips allocate-v4`). Shared IPv4 only routes services with Fly's HTTP or TLS handlers. IPv6 is dedicated by default.

```sh
fly launch --no-deploy                 # keep the existing fly.toml
fly volumes create data --size 1
fly ips allocate-v4
# Point DOMAIN at the app: A/AAAA records of a custom domain, or <app>.fly.dev.

TOKEN=$(openssl rand -hex 32)          # put this in the Shortcuts; don't store it on the server
LOGIN=$(openssl rand -hex 32)          # keep in a password manager; paste into /login once
fly secrets set --stage \
  INGEST_TOKEN_SHA256=$(printf %s "$TOKEN" | sha256sum | cut -d' ' -f1) \
  LOGIN_TOKEN_SHA256=$(printf %s "$LOGIN" | sha256sum | cut -d' ' -f1) \
  LINK_KEY=$(openssl rand -hex 32) \
  DOMAIN=checkin.example.com \
  HOME_DOJO_NAME='Home dōjō' HOME_DOJO_TZ=America/Los_Angeles \
  ACME_CONTACT=you@example.com
fly deploy
fly logs                               # look for an "acme" log line with event DeployedNewCert
```

`--stage` defers the restart to `fly deploy`. The server refuses to start if a required variable is missing or malformed, so stage them all before deploying. Optional `COUNT_*` values can go in `fly secrets` too, or in `fly.toml` `[env]` (commented examples there) if you don't mind them being public. Rotating `LINK_KEY` invalidates outstanding write links.

Then set up the Shortcuts and sign in once: [`shortcuts/README.md`](../../shortcuts/README.md).

After staging issuance works, set `ACME_PROD = "true"` in `fly.toml` and run `fly deploy` again. The cache on the volume keeps restarts from re-issuing.

**If staging validation fails.** Not needed so far: on 2026-12-16 staging and production both issued with the server PQ-only. If validation fails because the Let's Encrypt validator doesn't offer `X25519MLKEM768`, the logs show a `handshake failed` line with `alpn: "acme-tls/1"` and its `offered_groups`. Set `ACME_CHALLENGE_ALLOW_CLASSICAL = "true"` and redeploy. With it, only handshakes whose ALPN is exactly `acme-tls/1` may use `X25519`; the server closes them right after the handshake, so they carry no user data.

## Container image

- **Web stage:** `cgr.dev/chainguard/wolfi-base` with rustup (`wasm32`) and trunk's static release binary, checksum-pinned. It runs `trunk build --release`; the build stage copies `dist/` in before `cargo build`.
- **Build stage:** `cgr.dev/chainguard/rust`. **Runtime:** `cgr.dev/chainguard/glibc-dynamic`, which is Wolfi glibc and libgcc only, with no shell or package manager. Both are public Chainguard images (no auth), signed, with SBOMs, and pinned by digest. About 26 MB (distroless was 42 MB); grype found 0 CVEs (distroless: 41 matches) on 2026-12-16.
- **Privileges:** Chainguard images default to uid 65532, so the runtime stage sets `USER root`: Fly mounts volumes root-owned. Before the async runtime starts, `keiko-server` chowns the database and ACME cache directories (and their direct entries) to uid/gid 65532 (`nonroot`), clears supplementary groups, drops to 65532, and asserts root can't be regained. When it isn't started as root, this step does nothing.
- **Updating:** the public tier has only the `latest` tag, rebuilt for security fixes, but a digest pin doesn't move. Bump the digests deliberately (`docker buildx imagetools inspect cgr.dev/chainguard/<image>:latest`) and verify each signature before pinning:

  ```sh
  cosign verify cgr.dev/chainguard/<image>@<digest> \
    --certificate-oidc-issuer=https://token.actions.githubusercontent.com \
    --certificate-identity=https://github.com/chainguard-images/images/.github/workflows/release.yaml@refs/heads/main
  ```

## Verify the TLS policy

```sh
scripts/check-pq.sh checkin.example.com     # needs OpenSSL >= 3.5; OPENSSL=/path/to/openssl to override
```

It passes only if an `X25519MLKEM768`-only handshake succeeds and negotiates that group, and an `X25519:P-256` handshake is refused.

## Query results

The runtime image has no shell and no `sqlite3`, so `fly ssh console` has nothing to run. Copy the database off the volume and query it locally. sqlx leaves SQLite's default rollback journal in place (no WAL), so `keiko.db` alone holds every committed row.

```sh
fly ssh sftp get /data/keiko.db keiko.db

# Events per day (UTC) and kind
sqlite3 keiko.db 'select substr(received_at,1,10) as day, event, count(*) from checkin_events group by day, event order by day'

# Key-exchange groups seen
sqlite3 keiko.db 'select kx_group, tls_version, cipher_suite, count(*) from checkin_events group by 1, 2, 3'

# Failed handshakes and what the client offered
sqlite3 keiko.db 'select at, sni, alpn, offered_groups, error from handshake_failures order by at desc limit 20'

# Sessions and reflections
sqlite3 keiko.db "select s.local_date, s.source, e.kind, e.body from sessions s left join entries e on e.session_id = s.id and not e.deleted order by s.local_date desc limit 20"
```

The JSON logs (`fly logs`) carry the same handshake-failure details, plus offered cipher suites.
