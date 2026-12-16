# Shortcuts setup

iOS Shortcuts automations that check in to `keiko-server`. Replace `checkin.example.com` with your `DOMAIN` and `<token>` with the ingest token (the one whose SHA-256 is `INGEST_TOKEN_SHA256`). The API is described in the [server README](../crates/keiko-server/README.md#what-it-does).

Every automation starts with the same request:

- **Get Contents of URL**
  - URL: `https://checkin.example.com/api/checkin`
  - Method: **POST**
  - Headers: `Authorization` = `Bearer <token>`
  - Request Body: **JSON**, with `event` (Text) = the event below and `device_time` (Text) = **Current Date**

Set each automation to **Run Immediately**. Don't create a location automation while inside its geofence: it fires only when you cross the boundary.

## Arrive

1. Shortcuts → **Automation** → **+** → **Arrive** → choose the dōjō, radius **at least 150 m**.
2. **Get Contents of URL** with `event` = `arrive`.
3. **Get Dictionary Value** `message` from **Contents of URL** → **Show Notification** with it. It shows your last intention ("Today: …") or "Have a good class."

## Leave

1. **Automation** → **+** → **Leave** → same dōjō and radius.
2. **Get Contents of URL** with `event` = `leave`.
3. **Get Dictionary Value** `message` → **Show Notification** with it. This is the day's question.
4. **Get Dictionary Value** `write_url` from **Contents of URL** → **Open URLs**. The link opens the write page for that session without signing in, for 7 days.

iOS may open the URL only once the phone is unlocked. If that's unreliable, an alternative to try later (not built): **Ask for Input** with `question` and answer in the Shortcut itself. That needs an API to save the answer, which doesn't exist yet.

## NFC fallback

For when geofencing misses arrivals (issue #7: set this up first if Arrive catches under ~90%).

1. **Automation** → **+** → **NFC** → scan a tag placed at the dōjō.
2. **Get Contents of URL** with `event` = `nfc`, then show `message` as in Arrive. NFC counts as an arrival.

## Sign in to Safari

The home page (`/`) needs a login cookie. Once per phone:

1. Open `https://checkin.example.com/login` in Safari.
2. Paste the login token (the one whose SHA-256 is `LOGIN_TOKEN_SHA256`; not the ingest token) and submit.

The cookie lasts 30 days; sign in again when it expires. Write links from Leave work without it.

## Check it works

- Open `https://checkin.example.com/` in Safari: it shows the day counter and the "Log practice" form.
- Run a copy of the Arrive actions as an ordinary shortcut: a notification appears, and the home page lists a session for today. That session counts as a practice day.
