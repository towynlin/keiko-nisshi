-- PQC spike: raw check-in events and failed TLS handshakes. No client IPs.
CREATE TABLE checkin_events (
  id           TEXT PRIMARY KEY,      -- UUIDv7
  received_at  TEXT NOT NULL,         -- RFC 3339 UTC, server clock
  event        TEXT NOT NULL,         -- 'arrive' | 'leave' | 'manual'
  device_time  TEXT,                  -- as sent by the Shortcut, unparsed
  kx_group     TEXT NOT NULL,         -- negotiated key-exchange group
  tls_version  TEXT NOT NULL,
  cipher_suite TEXT NOT NULL,
  user_agent   TEXT
);

CREATE TABLE handshake_failures (
  id             TEXT PRIMARY KEY,    -- UUIDv7
  at             TEXT NOT NULL,       -- RFC 3339 UTC
  sni            TEXT,
  alpn           TEXT,                -- comma-separated offered ALPN
  offered_groups TEXT,                -- comma-separated supported_groups from ClientHello
  error          TEXT NOT NULL
);
