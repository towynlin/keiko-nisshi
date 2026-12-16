-- DESIGN §6 rank tables. `ranks` and `memberships` also carry the sync columns
-- of `keiko_core::sync::{RankRow, MembershipRow}`. Organizations and requirements
-- are seed data (`seed/requirements/*.toml`), loaded at startup.
CREATE TABLE organizations (
  id          TEXT PRIMARY KEY,         -- 'aikikai-hombu', 'shimbokukai', 'usaf'…
  name        TEXT NOT NULL,
  url         TEXT,
  parent_id   TEXT REFERENCES organizations(id)  -- e.g. Shimbokukai → Aikikai Hombu
);

CREATE TABLE memberships (              -- organizations change; history is kept
  id          TEXT PRIMARY KEY,         -- UUIDv7
  org_id      TEXT NOT NULL REFERENCES organizations(id),
  dojo_id     TEXT REFERENCES dojos(id),
  joined_on   DATE NOT NULL,
  left_on     DATE,
  updated_at  TIMESTAMP NOT NULL,
  deleted     BOOLEAN NOT NULL DEFAULT 0
);

CREATE TABLE ranks (
  id          TEXT PRIMARY KEY,         -- UUIDv7
  user_id     TEXT NOT NULL,
  rank        TEXT NOT NULL,            -- glossary key: 'nidan'
  awarded_on  DATE NOT NULL,
  org_id      TEXT REFERENCES organizations(id),  -- who awarded it
  registered_on DATE,                   -- Hombu registration date, if different
  notes       TEXT,
  days_before_app INTEGER NOT NULL DEFAULT 0,  -- practice days since this rank, before the app
  updated_at  TIMESTAMP NOT NULL,
  deleted     BOOLEAN NOT NULL DEFAULT 0
);

CREATE TABLE rank_requirements (
  org_id      TEXT NOT NULL REFERENCES organizations(id),
  rank        TEXT NOT NULL,            -- the rank being worked toward: 'sandan'
  min_days    INTEGER,                  -- practice days since previous rank
  min_months  INTEGER,                  -- calendar time since previous rank
  count_mode  TEXT NOT NULL DEFAULT 'days',  -- 'days' | 'sessions'
  counts_from TEXT NOT NULL DEFAULT 'awarded',  -- 'awarded' | 'registered'
  other       TEXT,                     -- JSON checklist: essays, seminars/yr, min age…
  source_url  TEXT,                     -- where this came from
  status      TEXT NOT NULL,            -- 'verified' | 'inherited' | 'proposed'
  PRIMARY KEY (org_id, rank)
);

CREATE INDEX ranks_by_awarded ON ranks (user_id, awarded_on);
CREATE INDEX memberships_by_joined ON memberships (joined_on);
