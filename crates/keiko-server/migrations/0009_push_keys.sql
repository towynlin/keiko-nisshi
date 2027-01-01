-- Pushes now carry a fixed message (ADR 0005), encrypted to each subscription's keys.
-- Existing subscriptions have none stored; each device registers again when the app opens.
DROP TABLE push_subscriptions;
CREATE TABLE push_subscriptions (
  endpoint    TEXT PRIMARY KEY,         -- the push service's URL for one device; a secret
  p256dh      BLOB NOT NULL,            -- the device's P-256 public key, uncompressed (65 bytes)
  auth        BLOB NOT NULL,            -- the device's authentication secret (16 bytes)
  created_at  TEXT NOT NULL             -- RFC 3339 UTC
);
