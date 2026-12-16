-- Web login sessions. Only the SHA-256 of the cookie value is stored.
CREATE TABLE web_sessions (
  id_sha256  TEXT PRIMARY KEY,         -- hex SHA-256 of the cookie value
  created_at TEXT NOT NULL,            -- RFC 3339 UTC
  expires_at TEXT NOT NULL             -- RFC 3339 UTC
);
