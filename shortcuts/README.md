# Shortcuts setup

iOS Shortcuts automations that check in to `keiko-server`. Replace `checkin.example.com` with your `DOMAIN` and `<token>` with the ingest token (the one whose SHA-256 is `INGEST_TOKEN_SHA256`). The API is described in the [server README](../crates/keiko-server/README.md#what-it-does).

Every automation starts with the same request:

- **Get Contents of URL**
  - URL: `https://checkin.example.com/api/checkin`
  - Method: **POST**
  - Headers: `Authorization` = `Bearer <token>`
  - Request Body: **JSON**, with `event` (Text) = the event below and `device_time` (Text) = **Current Date**

Set each automation to **Run Immediately**, if iOS asks. Don't create a location automation while inside its geofence: it fires only when you cross the boundary.

iOS 27 also shows "Running …" each time Arrive or Leave fires. Location triggers have no switch to turn that off (seen on iOS 27), so ignore it.

## Arrive

1. Shortcuts → **Automation** → **+** → **Arrive** → choose the dōjō, radius **at least 150 m**.
2. **Get Contents of URL** with `event` = `arrive`.
3. **Get Dictionary Value** `message` from **Contents of URL** → **Show Notification** with it. It shows your last intention ("Today: …") or "Have a good class."

## Leave

1. **Automation** → **+** → **Leave** → same dōjō and radius.
2. **Get Contents of URL** with `event` = `leave`.

That's all: 30 minutes later the server pushes a reminder to your phone, and tapping it opens the write page. Turn that on once, below. Don't open the response's `write_url` from the Shortcut: you leave with the phone locked, and iOS won't open an app then.

**Updating an older Leave Shortcut** (made before v0.3.0): delete every action after **Get Contents of URL**, and turn on notifications, below. Otherwise you get two more notifications that can't open the app, one of them an error.

To check whether a reminder is coming, add **Get Dictionary Value** `message` → **Show Notification** for a while. It says "Reminder to write in 30 minutes." or "No reminder: turn on Notifications in the app." It counts any subscribed device, not only this phone. Tapping it can't open the app either.

## Notifications

1. Open the app from the Home Screen. In Safari: Share → **Add to Home Screen**. iOS allows web notifications only there.
2. Sign in (below), then Home → **Notifications** → **Turn on**, and allow them.
3. **Send a test**, then lock the phone. The notification should arrive within seconds, with a badge on the icon that goes away when you open the app.

In Do Not Disturb the reminder arrives silently, in Notification Center and as a badge. To be alerted anyway, allow the app in Settings → Focus → Do Not Disturb → Apps.

## NFC fallback

For when geofencing misses arrivals (issue #7: set this up first if Arrive catches under ~90%).

1. **Automation** → **+** → **NFC** → scan a tag placed at the dōjō.
2. **Get Contents of URL** with `event` = `nfc`, then show `message` as in Arrive. NFC counts as an arrival.

## Sign in to Safari

The app (`/app/`; `/` redirects there) needs a login cookie. Once per phone:

1. Open `https://checkin.example.com/login` in Safari.
2. Paste the login token (the one whose SHA-256 is `LOGIN_TOKEN_SHA256`; not the ingest token) and submit.

The cookie lasts 30 days; sign in again when it expires. Signed out, notifications still arrive but open Home. A Home Screen copy of the app keeps its own sign-in and offline data, separate from Safari's, so sign in there too.

## Check it works

- Open `https://checkin.example.com/` in Safari: it opens the app at `/app/`, with progress and "Log practice".
- Run a copy of the Arrive actions as an ordinary shortcut: a notification appears, and the app's home lists a session for today. That session counts as a practice day.
