-- WebAuthn credentials (DESIGN §8). Strict mode stores only ML-DSA keys.
CREATE TABLE passkeys (
  id            TEXT PRIMARY KEY,         -- UUIDv7
  credential_id BLOB NOT NULL UNIQUE,
  public_key    BLOB NOT NULL,            -- raw ML-DSA key, or uncompressed P-256 point
  alg           INTEGER NOT NULL,         -- COSE alg: -48/-49/-50 ML-DSA, -7 ES256
  sign_count    INTEGER NOT NULL,
  name          TEXT NOT NULL,
  created_at    TEXT NOT NULL,            -- RFC 3339 UTC
  last_used_at  TEXT                      -- RFC 3339 UTC
);

-- Short-lived, single-use ceremony challenges.
CREATE TABLE passkey_challenges (
  challenge  TEXT PRIMARY KEY,            -- base64url, 32 random bytes
  purpose    TEXT NOT NULL CHECK (purpose IN ('register', 'login')),
  expires_at TEXT NOT NULL                -- RFC 3339 UTC
);
