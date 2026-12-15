-- 0009: user settings, modes (design/02-db-schema.md §4.10). ui_state lives in 0001.

CREATE TABLE user_settings (
  id BLOB PRIMARY KEY CHECK (length(id) = 16),
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, archived_at INTEGER, trashed_at INTEGER,
  singleton INTEGER NOT NULL DEFAULT 1 UNIQUE CHECK (singleton = 1),
  app_started_at INTEGER NOT NULL,
  home_tz TEXT NOT NULL CHECK (length(home_tz) > 0),
  active_hours TEXT NOT NULL CHECK (length(trim(active_hours)) > 0),
  CONSTRAINT L1 CHECK (updated_at >= created_at),
  CONSTRAINT US1 CHECK (app_started_at <= created_at),
  CONSTRAINT US3 CHECK (archived_at IS NULL AND trashed_at IS NULL)
) STRICT;
CREATE TRIGGER user_settings_us1 BEFORE UPDATE OF app_started_at ON user_settings
  WHEN NEW.app_started_at IS NOT OLD.app_started_at
  BEGIN SELECT RAISE(ABORT, 'US1: app_started_at is immutable'); END;
CREATE TRIGGER user_settings_us3 BEFORE DELETE ON user_settings
  BEGIN SELECT RAISE(ABORT, 'US3: user settings cannot be purged'); END;

CREATE TABLE settings_overrides (
  settings_id BLOB NOT NULL REFERENCES user_settings(id) ON DELETE CASCADE,
  period_start INTEGER NOT NULL, period_end INTEGER NOT NULL,
  home_tz TEXT, active_hours TEXT,
  CONSTRAINT R1 CHECK (period_start <= period_end),
  CONSTRAINT US2 CHECK (home_tz IS NOT NULL OR active_hours IS NOT NULL), -- overlap: Rust
  PRIMARY KEY (settings_id, period_start)
) STRICT;

CREATE TABLE modes (
  id BLOB PRIMARY KEY CHECK (length(id) = 16),
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, archived_at INTEGER, trashed_at INTEGER,
  name TEXT NOT NULL CHECK (length(trim(name)) > 0),
  pause_jobs_of_disabled INTEGER NOT NULL DEFAULT 1 CHECK (pause_jobs_of_disabled IN (0, 1)),
  is_active INTEGER NOT NULL DEFAULT 0 CHECK (is_active IN (0, 1)),
  sort_order INTEGER NOT NULL CHECK (sort_order BETWEEN 0 AND 255),
  CONSTRAINT L1 CHECK (updated_at >= created_at),
  CONSTRAINT L2_a CHECK (archived_at IS NULL OR archived_at >= created_at),
  CONSTRAINT L2_b CHECK (trashed_at IS NULL OR trashed_at >= created_at),
  CONSTRAINT MD1 CHECK (is_active = 0 OR (archived_at IS NULL AND trashed_at IS NULL))
) STRICT;
CREATE UNIQUE INDEX MD3 ON modes (lower(name));
CREATE UNIQUE INDEX MD1_one_active ON modes (is_active) WHERE is_active = 1;
CREATE TRIGGER modes_md1_purge BEFORE DELETE ON modes WHEN OLD.is_active = 1
  BEGIN SELECT RAISE(ABORT, 'MD1: the active mode cannot be purged'); END;
CREATE TABLE mode_modules (
  mode_id BLOB NOT NULL REFERENCES modes(id) ON DELETE CASCADE,
  module TEXT NOT NULL CHECK (module IN ('Tasks','Events','Finance','Career','College','Nutrition','Wikis','Checklists','Inventory','Feeds','Account')),
  position INTEGER NOT NULL,
  PRIMARY KEY (mode_id, module)
) STRICT;
