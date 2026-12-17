-- Primitives (locations, tags, contacts, resources), app sessions, the change log, purge
-- tombstones and UI state. CHECK constraints are named after the rule they enforce (suffix
-- _a, _b … when a rule needs several), so errors map back to rule ids.

CREATE TABLE locations (
  id          BLOB    PRIMARY KEY CHECK (length(id) = 16),
  created_at  INTEGER NOT NULL,
  updated_at  INTEGER NOT NULL,
  archived_at INTEGER,
  trashed_at  INTEGER,
  name         TEXT NOT NULL CHECK (length(trim(name)) > 0),
  address      TEXT NOT NULL CHECK (length(trim(address)) > 0),
  address_norm TEXT NOT NULL,
  unit         TEXT CHECK (unit IS NULL OR length(trim(unit)) > 0),
  unit_norm    TEXT,
  lat          TEXT,
  lon          TEXT,
  CONSTRAINT L1 CHECK (updated_at >= created_at),
  CONSTRAINT L2_a CHECK (archived_at IS NULL OR archived_at >= created_at),
  CONSTRAINT L2_b CHECK (trashed_at IS NULL OR trashed_at >= created_at),
  CONSTRAINT LatLon_a CHECK ((lat IS NULL) = (lon IS NULL)),
  CONSTRAINT LatLon_b CHECK (lat IS NULL OR (CAST(lat AS REAL) BETWEEN -90 AND 90 AND CAST(lon AS REAL) BETWEEN -180 AND 180))
) STRICT;
CREATE UNIQUE INDEX LO1 ON locations (address_norm, ifnull(unit_norm, ''));
CREATE UNIQUE INDEX LO2 ON locations (lower(name));

CREATE TABLE tags (
  id          BLOB    PRIMARY KEY CHECK (length(id) = 16),
  created_at  INTEGER NOT NULL,
  updated_at  INTEGER NOT NULL,
  archived_at INTEGER,
  trashed_at  INTEGER,
  name        TEXT NOT NULL CHECK (length(trim(name)) > 0),
  CONSTRAINT L1 CHECK (updated_at >= created_at),
  CONSTRAINT L2_a CHECK (archived_at IS NULL OR archived_at >= created_at),
  CONSTRAINT L2_b CHECK (trashed_at IS NULL OR trashed_at >= created_at)
) STRICT;
CREATE UNIQUE INDEX TG1 ON tags (lower(name));

CREATE TABLE contacts (
  id          BLOB    PRIMARY KEY CHECK (length(id) = 16),
  created_at  INTEGER NOT NULL,
  updated_at  INTEGER NOT NULL,
  archived_at INTEGER,
  trashed_at  INTEGER,
  name  TEXT NOT NULL CHECK (length(trim(name)) > 0),
  email TEXT,
  phone_no TEXT,
  phone_availability TEXT,
  CONSTRAINT L1 CHECK (updated_at >= created_at),
  CONSTRAINT L2_a CHECK (archived_at IS NULL OR archived_at >= created_at),
  CONSTRAINT L2_b CHECK (trashed_at IS NULL OR trashed_at >= created_at),
  CONSTRAINT C1 CHECK ((phone_no IS NULL) = (phone_availability IS NULL))
) STRICT;
CREATE UNIQUE INDEX C2 ON contacts (lower(name));
CREATE UNIQUE INDEX C3 ON contacts (lower(email)) WHERE email IS NOT NULL;
CREATE UNIQUE INDEX C4 ON contacts (phone_no) WHERE phone_no IS NOT NULL;

CREATE TABLE resources (
  id          BLOB    PRIMARY KEY CHECK (length(id) = 16),
  created_at  INTEGER NOT NULL,
  updated_at  INTEGER NOT NULL,
  archived_at INTEGER,
  trashed_at  INTEGER,
  title     TEXT NOT NULL CHECK (length(trim(title)) > 0),
  link      TEXT NOT NULL,
  link_norm TEXT NOT NULL,
  expiry    TEXT CHECK (expiry IS NULL OR date(expiry) IS expiry),
  CONSTRAINT L1 CHECK (updated_at >= created_at),
  CONSTRAINT L2_a CHECK (archived_at IS NULL OR archived_at >= created_at),
  CONSTRAINT L2_b CHECK (trashed_at IS NULL OR trashed_at >= created_at)
) STRICT;
CREATE UNIQUE INDEX RS1 ON resources (link_norm);

CREATE TABLE app_sessions (
  id BLOB PRIMARY KEY CHECK (length(id) = 16),
  started_at INTEGER NOT NULL,
  ended_at   INTEGER,
  surface    TEXT NOT NULL CHECK (surface IN ('Terminal', 'DesktopWindow')),
  CHECK (ended_at IS NULL OR ended_at >= started_at)
) STRICT;

CREATE TABLE change_log (
  seq INTEGER PRIMARY KEY,
  at  INTEGER NOT NULL,
  record_type TEXT NOT NULL,
  record_id   BLOB NOT NULL CHECK (length(record_id) = 16),
  action      TEXT NOT NULL,
  before      TEXT CHECK (before IS NULL OR json_valid(before)),
  after  TEXT CHECK (after  IS NULL OR json_valid(after)),
  session_id BLOB REFERENCES app_sessions(id) ON DELETE SET NULL,
  effective_tz TEXT NOT NULL
) STRICT;
CREATE INDEX change_log_record ON change_log (record_type, record_id, seq);
CREATE INDEX change_log_at ON change_log (at);
CREATE TRIGGER change_log_no_update BEFORE UPDATE ON change_log
BEGIN SELECT RAISE(ABORT, 'CH1: change_log is append-only'); END;
CREATE TRIGGER change_log_at_monotonic BEFORE INSERT ON change_log
WHEN NEW.at < (SELECT max(at) FROM change_log)
BEGIN SELECT RAISE(ABORT, 'CH2: change_log.at must not decrease'); END;

CREATE TABLE _purge_guard (singleton INTEGER PRIMARY KEY CHECK (singleton = 1), active INTEGER NOT NULL) STRICT;
INSERT INTO _purge_guard (singleton, active) VALUES (1, 0);
CREATE TRIGGER change_log_delete_only_in_purge BEFORE DELETE ON change_log
WHEN (SELECT active FROM _purge_guard) IS NOT 1
BEGIN SELECT RAISE(ABORT, 'CH3: change_log rows are deleted only by purge'); END;

CREATE TABLE purged_tombstones (
  record_type TEXT NOT NULL,
  record_id   BLOB NOT NULL,
  purged_at   INTEGER NOT NULL,
  synced      INTEGER NOT NULL DEFAULT 0 CHECK (synced IN (0, 1)),
  PRIMARY KEY (record_type, record_id)
) STRICT;

CREATE TABLE ui_view_log (
  at INTEGER NOT NULL,
  session_id BLOB,
  module     TEXT NOT NULL,
  view       TEXT NOT NULL,
  record_type TEXT,
  record_id   BLOB
) STRICT;

CREATE TABLE ui_state (
  singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
  state     TEXT NOT NULL CHECK (json_valid(state)),
  updated_at INTEGER NOT NULL
) STRICT;
