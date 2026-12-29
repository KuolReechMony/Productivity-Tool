-- User settings and their dated overrides. (UI state is in 0001.)

CREATE TABLE user_settings (
  id BLOB PRIMARY KEY CHECK (length(id) = 16),
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, archived_at INTEGER, trashed_at INTEGER,
  singleton  INTEGER NOT NULL DEFAULT 1 UNIQUE CHECK (singleton = 1),
  app_started_at INTEGER NOT NULL,
  home_tz        TEXT NOT NULL CHECK (length(home_tz) > 0),
  active_hours   TEXT NOT NULL CHECK (length(trim(active_hours)) > 0),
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
  home_tz      TEXT, active_hours TEXT,
  CONSTRAINT R1 CHECK (period_start <= period_end),
  CONSTRAINT US2 CHECK (home_tz IS NOT NULL OR active_hours IS NOT NULL), -- overlap: Rust
  PRIMARY KEY (settings_id, period_start)
) STRICT;
