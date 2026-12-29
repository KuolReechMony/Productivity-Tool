-- no-transaction
-- Sessions can be discussions and recitations.
--
-- SQLite can't change a CHECK in place, so the table is rebuilt the way its documentation gives.
-- Foreign keys are off meanwhile: dropping the old table would otherwise delete the links of the
-- sessions. That can't be switched inside a transaction, so this file has one of its own.

PRAGMA foreign_keys = OFF;
BEGIN IMMEDIATE;

CREATE TABLE course_sessions_new (
  id BLOB PRIMARY KEY CHECK (length(id) = 16),
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, archived_at INTEGER, trashed_at INTEGER,
  course_id  BLOB NOT NULL REFERENCES courses(id) ON DELETE RESTRICT,
  kind       TEXT NOT NULL CHECK (kind IN ('Lecture','Discussion','Recitation','Lab','Tutorial','Seminar','Exam','OfficeHours','Other')),
  title      TEXT CHECK (title IS NULL OR length(trim(title)) > 0),
  status     TEXT NOT NULL CHECK (status IN ('Scheduled','Cancelled')),
  start      TEXT NOT NULL, "end" TEXT NOT NULL, tz TEXT NOT NULL,
  attended   INTEGER NOT NULL CHECK (attended IN (0, 1)),
  location_id BLOB REFERENCES locations(id) ON DELETE SET NULL,
  notes       TEXT CHECK (notes IS NULL OR length(trim(notes)) > 0),
  cancelled_at INTEGER,
  series_id    BLOB REFERENCES series(id) ON DELETE SET NULL,
  series_occurrence TEXT,
  series_detached   INTEGER NOT NULL DEFAULT 0 CHECK (series_detached IN (0, 1)),
  CONSTRAINT L1 CHECK (updated_at >= created_at),
  CONSTRAINT L2_a CHECK (archived_at IS NULL OR archived_at >= created_at),
  CONSTRAINT L2_b CHECK (trashed_at IS NULL OR trashed_at >= created_at),
  CONSTRAINT CS1 CHECK (start < "end"),
  CONSTRAINT CS3 CHECK ((cancelled_at IS NOT NULL) = (status = 'Cancelled') AND NOT (status = 'Cancelled' AND attended = 1))
) STRICT;
INSERT INTO course_sessions_new
  SELECT id, created_at, updated_at, archived_at, trashed_at, course_id, kind, title, status, start, "end", tz, attended,
         location_id, notes, cancelled_at, series_id, series_occurrence, series_detached FROM course_sessions;
DROP TABLE course_sessions;
ALTER TABLE course_sessions_new RENAME TO course_sessions;
CREATE UNIQUE INDEX SE3_course_sessions ON course_sessions (series_id, series_occurrence) WHERE series_id IS NOT NULL;

COMMIT;
PRAGMA foreign_keys = ON;
