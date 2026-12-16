-- DESIGN §6 tables for M1. `events` exists because `sessions.event_id` references it.
-- TIMESTAMP columns hold RFC 3339 UTC with milliseconds and `Z`; DATE columns hold YYYY-MM-DD.
CREATE TABLE dojos (
  id          TEXT PRIMARY KEY,
  name        TEXT NOT NULL,
  city        TEXT,
  timezone    TEXT NOT NULL,            -- IANA, e.g. 'America/Los_Angeles'
  is_home     BOOLEAN NOT NULL DEFAULT 0,
  lat REAL, lon REAL, radius_m INTEGER  -- home dōjō geofence only
);

CREATE TABLE events (                   -- 講習会 kōshūkai, 合宿 gasshuku
  id          TEXT PRIMARY KEY,
  name        TEXT NOT NULL,
  dojo_id     TEXT REFERENCES dojos(id),
  instructor  TEXT,
  starts_on   DATE NOT NULL,
  ends_on     DATE NOT NULL
);

CREATE TABLE sessions (
  id          TEXT PRIMARY KEY,
  user_id     TEXT NOT NULL,
  dojo_id     TEXT NOT NULL REFERENCES dojos(id),
  event_id    TEXT REFERENCES events(id),
  type        TEXT NOT NULL,            -- 'class' | 'seminar' | 'visit'
  instructor  TEXT,                     -- if not your usual sensei
  local_date  DATE NOT NULL,            -- in that dōjō's timezone
  source      TEXT NOT NULL,            -- 'arrive' | 'leave' | 'nfc' | 'manual' | 'backfill'
  started_at  TIMESTAMP,
  ended_at    TIMESTAMP,
  updated_at  TIMESTAMP NOT NULL
);

CREATE TABLE entries (
  id          TEXT PRIMARY KEY,
  session_id  TEXT REFERENCES sessions(id),
  prompt_key  TEXT,                     -- which question was asked
  kind        TEXT NOT NULL,            -- 'reflection' | 'intention' | 'hansei'
  body        TEXT NOT NULL,
  created_at  TIMESTAMP NOT NULL,
  updated_at  TIMESTAMP NOT NULL,
  deleted     BOOLEAN NOT NULL DEFAULT 0
);

-- The question asked at Leave, one per session. The write page reads it.
CREATE TABLE session_prompts (
  session_id  TEXT PRIMARY KEY REFERENCES sessions(id),
  prompt_key  TEXT NOT NULL,
  asked_at    TIMESTAMP NOT NULL
);

CREATE INDEX sessions_by_dojo_date ON sessions (dojo_id, local_date);
CREATE INDEX entries_by_kind_created ON entries (kind, created_at);
CREATE INDEX session_prompts_by_asked ON session_prompts (asked_at);

-- The session a check-in was applied to; NULL for events that change no session.
ALTER TABLE checkin_events ADD COLUMN session_id TEXT REFERENCES sessions(id);
