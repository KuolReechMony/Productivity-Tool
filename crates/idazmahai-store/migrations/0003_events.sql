-- Events.

CREATE TABLE events (
  id          BLOB    PRIMARY KEY CHECK (length(id) = 16),
  created_at  INTEGER NOT NULL,
  updated_at  INTEGER NOT NULL,
  archived_at INTEGER,
  trashed_at  INTEGER,
  title       TEXT NOT NULL CHECK (length(trim(title)) > 0),
  description TEXT CHECK (description IS NULL OR length(trim(description)) > 0),
  status      TEXT NOT NULL CHECK (status IN ('Planned', 'Cancelled')),
  start       TEXT NOT NULL CHECK (length(start) = 19),
  "end" TEXT NOT NULL CHECK (length("end") = 19),
  tz TEXT NOT NULL CHECK (length(tz) > 0),
  attended INTEGER NOT NULL DEFAULT 0 CHECK (attended IN (0, 1)),
  location_id BLOB REFERENCES locations(id) ON DELETE SET NULL,
  cancelled_at INTEGER,
  series_id    BLOB REFERENCES series(id) ON DELETE SET NULL,
  series_occurrence TEXT,
  series_detached   INTEGER NOT NULL DEFAULT 0 CHECK (series_detached IN (0, 1)),
  CONSTRAINT L1 CHECK (updated_at >= created_at),
  CONSTRAINT L2_a CHECK (archived_at IS NULL OR archived_at >= created_at),
  CONSTRAINT L2_b CHECK (trashed_at IS NULL OR trashed_at >= created_at),
  CONSTRAINT E1 CHECK (start < "end"),
  CONSTRAINT E2 CHECK (attended = 0 OR status = 'Planned'),
  CONSTRAINT E3 CHECK ((cancelled_at IS NOT NULL) = (status = 'Cancelled'))
) STRICT;
CREATE INDEX events_start ON events (start) WHERE trashed_at IS NULL;

CREATE TABLE event_resources (
  owner_id  BLOB NOT NULL REFERENCES events(id) ON DELETE CASCADE,
  target_id BLOB NOT NULL REFERENCES resources(id) ON DELETE CASCADE,
  position  INTEGER NOT NULL,
  PRIMARY KEY (owner_id, target_id)
) STRICT;

CREATE TABLE event_tags (
  owner_id  BLOB NOT NULL REFERENCES events(id) ON DELETE CASCADE,
  target_id BLOB NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
  position  INTEGER NOT NULL,
  PRIMARY KEY (owner_id, target_id)
) STRICT;
CREATE UNIQUE INDEX SE3_events ON events (series_id, series_occurrence) WHERE series_id IS NOT NULL;
