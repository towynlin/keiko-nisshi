-- Web push (ADR 0005). Pushes carry no content, so subscriptions need no encryption keys.
CREATE TABLE push_subscriptions (
  endpoint    TEXT PRIMARY KEY,         -- the push service's URL for one device; a secret
  created_at  TEXT NOT NULL             -- RFC 3339 UTC
);

-- The VAPID key, generated at first start. Replacing it invalidates every subscription.
CREATE TABLE push_key (
  id     INTEGER PRIMARY KEY CHECK (id = 1),
  pkcs8  BLOB NOT NULL                  -- P-256
);

-- One nudge per training session, at most.
CREATE TABLE push_notices (
  session_id  TEXT PRIMARY KEY REFERENCES sessions(id),
  due_at      TEXT NOT NULL,            -- RFC 3339 UTC
  sent_at     TEXT                      -- RFC 3339 UTC; NULL while pending
);
