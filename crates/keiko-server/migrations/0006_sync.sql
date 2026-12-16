-- Sync (DESIGN §7): sync columns where missing, and the server change sequence.
ALTER TABLE dojos ADD COLUMN updated_at TIMESTAMP NOT NULL DEFAULT '1970-01-01T00:00:00.000Z';
ALTER TABLE dojos ADD COLUMN deleted BOOLEAN NOT NULL DEFAULT 0;
ALTER TABLE events ADD COLUMN updated_at TIMESTAMP NOT NULL DEFAULT '1970-01-01T00:00:00.000Z';
ALTER TABLE events ADD COLUMN deleted BOOLEAN NOT NULL DEFAULT 0;
ALTER TABLE sessions ADD COLUMN deleted BOOLEAN NOT NULL DEFAULT 0;

-- One row per synced row: its latest write. Rewriting a row moves it to a new `seq`.
-- The sync cursor is a `seq`.
CREATE TABLE change_log (
  seq     INTEGER PRIMARY KEY AUTOINCREMENT,
  tbl     TEXT NOT NULL,
  row_id  TEXT NOT NULL,
  UNIQUE (tbl, row_id)
);

INSERT INTO change_log (tbl, row_id) SELECT 'dojos', id FROM dojos ORDER BY rowid;
INSERT INTO change_log (tbl, row_id) SELECT 'events', id FROM events ORDER BY rowid;
INSERT INTO change_log (tbl, row_id) SELECT 'sessions', id FROM sessions ORDER BY rowid;
INSERT INTO change_log (tbl, row_id) SELECT 'entries', id FROM entries ORDER BY rowid;
INSERT INTO change_log (tbl, row_id) SELECT 'ranks', id FROM ranks ORDER BY rowid;
INSERT INTO change_log (tbl, row_id) SELECT 'memberships', id FROM memberships ORDER BY rowid;

-- Every insert or update of a synced table is logged in the same transaction.
CREATE TRIGGER dojos_log_ins AFTER INSERT ON dojos BEGIN
  DELETE FROM change_log WHERE tbl = 'dojos' AND row_id = NEW.id;
  INSERT INTO change_log (tbl, row_id) VALUES ('dojos', NEW.id);
END;
CREATE TRIGGER dojos_log_upd AFTER UPDATE ON dojos BEGIN
  DELETE FROM change_log WHERE tbl = 'dojos' AND row_id = NEW.id;
  INSERT INTO change_log (tbl, row_id) VALUES ('dojos', NEW.id);
END;
CREATE TRIGGER events_log_ins AFTER INSERT ON events BEGIN
  DELETE FROM change_log WHERE tbl = 'events' AND row_id = NEW.id;
  INSERT INTO change_log (tbl, row_id) VALUES ('events', NEW.id);
END;
CREATE TRIGGER events_log_upd AFTER UPDATE ON events BEGIN
  DELETE FROM change_log WHERE tbl = 'events' AND row_id = NEW.id;
  INSERT INTO change_log (tbl, row_id) VALUES ('events', NEW.id);
END;
CREATE TRIGGER sessions_log_ins AFTER INSERT ON sessions BEGIN
  DELETE FROM change_log WHERE tbl = 'sessions' AND row_id = NEW.id;
  INSERT INTO change_log (tbl, row_id) VALUES ('sessions', NEW.id);
END;
CREATE TRIGGER sessions_log_upd AFTER UPDATE ON sessions BEGIN
  DELETE FROM change_log WHERE tbl = 'sessions' AND row_id = NEW.id;
  INSERT INTO change_log (tbl, row_id) VALUES ('sessions', NEW.id);
END;
CREATE TRIGGER entries_log_ins AFTER INSERT ON entries BEGIN
  DELETE FROM change_log WHERE tbl = 'entries' AND row_id = NEW.id;
  INSERT INTO change_log (tbl, row_id) VALUES ('entries', NEW.id);
END;
CREATE TRIGGER entries_log_upd AFTER UPDATE ON entries BEGIN
  DELETE FROM change_log WHERE tbl = 'entries' AND row_id = NEW.id;
  INSERT INTO change_log (tbl, row_id) VALUES ('entries', NEW.id);
END;
CREATE TRIGGER ranks_log_ins AFTER INSERT ON ranks BEGIN
  DELETE FROM change_log WHERE tbl = 'ranks' AND row_id = NEW.id;
  INSERT INTO change_log (tbl, row_id) VALUES ('ranks', NEW.id);
END;
CREATE TRIGGER ranks_log_upd AFTER UPDATE ON ranks BEGIN
  DELETE FROM change_log WHERE tbl = 'ranks' AND row_id = NEW.id;
  INSERT INTO change_log (tbl, row_id) VALUES ('ranks', NEW.id);
END;
CREATE TRIGGER memberships_log_ins AFTER INSERT ON memberships BEGIN
  DELETE FROM change_log WHERE tbl = 'memberships' AND row_id = NEW.id;
  INSERT INTO change_log (tbl, row_id) VALUES ('memberships', NEW.id);
END;
CREATE TRIGGER memberships_log_upd AFTER UPDATE ON memberships BEGIN
  DELETE FROM change_log WHERE tbl = 'memberships' AND row_id = NEW.id;
  INSERT INTO change_log (tbl, row_id) VALUES ('memberships', NEW.id);
END;
