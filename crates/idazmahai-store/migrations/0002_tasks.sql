-- Tasks, with their dependencies and links, the course work they belong to (T10) and the
-- series that made them.

CREATE TABLE tasks (
  id          BLOB    PRIMARY KEY CHECK (length(id) = 16),
  created_at  INTEGER NOT NULL,
  updated_at  INTEGER NOT NULL,
  archived_at INTEGER,
  trashed_at  INTEGER,
  title             TEXT NOT NULL CHECK (length(trim(title)) > 0),
  description       TEXT CHECK (description IS NULL OR length(trim(description)) > 0),
  status            TEXT NOT NULL CHECK (status IN ('Todo', 'InProgress', 'Waiting', 'Done', 'Cancelled')),
  review_date       TEXT CHECK (review_date IS NULL OR date(review_date) IS review_date),
  due_date          TEXT NOT NULL CHECK (length(due_date) = 19),
  original_due_date TEXT NOT NULL CHECK (length(original_due_date) = 19),
  estimate          TEXT,
  last_reviewed_at  INTEGER,
  tz                TEXT NOT NULL CHECK (length(tz) > 0),
  waiting_on        TEXT CHECK (waiting_on IS NULL OR length(trim(waiting_on)) > 0),
  reopened_from     BLOB REFERENCES tasks(id) ON DELETE SET NULL,
  available_from    TEXT CHECK (available_from IS NULL OR length(available_from) = 19),
  started_at        INTEGER,
  completed_at      INTEGER,
  cancelled_at      INTEGER,
  course_id         BLOB REFERENCES courses(id) ON DELETE SET NULL,
  assignment_id     BLOB REFERENCES assignments(id) ON DELETE SET NULL,
  series_id         BLOB REFERENCES series(id) ON DELETE SET NULL,
  series_occurrence TEXT,
  series_detached   INTEGER NOT NULL DEFAULT 0 CHECK (series_detached IN (0, 1)),
  CONSTRAINT L1 CHECK (updated_at >= created_at),
  CONSTRAINT L2_a CHECK (archived_at IS NULL OR archived_at >= created_at),
  CONSTRAINT L2_b CHECK (trashed_at IS NULL OR trashed_at >= created_at),
  CONSTRAINT T1 CHECK (
    (status = 'Todo'       AND started_at IS NULL     AND completed_at IS NULL     AND cancelled_at IS NULL     AND waiting_on IS NULL) OR
    (status = 'InProgress' AND started_at IS NOT NULL AND completed_at IS NULL     AND cancelled_at IS NULL     AND waiting_on IS NULL) OR
    (status = 'Waiting'    AND started_at IS NOT NULL AND completed_at IS NULL     AND cancelled_at IS NULL     AND waiting_on IS NOT NULL) OR
    (status = 'Done'       AND started_at IS NOT NULL AND completed_at IS NOT NULL AND cancelled_at IS NULL     AND waiting_on IS NULL) OR
    (status = 'Cancelled'  AND                            completed_at IS NULL     AND cancelled_at IS NOT NULL AND waiting_on IS NULL)
  ),
  CONSTRAINT T2_a CHECK (completed_at IS NULL OR started_at <= completed_at),
  CONSTRAINT T2_b CHECK (cancelled_at IS NULL OR started_at IS NULL OR started_at <= cancelled_at),
  CONSTRAINT T4 CHECK (review_date IS NULL OR review_date <= substr(due_date, 1, 10)),
  CONSTRAINT T11 CHECK (available_from IS NULL OR available_from < due_date)
) STRICT;
CREATE UNIQUE INDEX T8 ON tasks (reopened_from) WHERE reopened_from IS NOT NULL;
CREATE INDEX tasks_status_due ON tasks (status, due_date) WHERE trashed_at IS NULL;
CREATE TRIGGER T6_original_due_immutable BEFORE UPDATE OF original_due_date ON tasks
WHEN NEW.original_due_date IS NOT OLD.original_due_date
BEGIN SELECT RAISE(ABORT, 'T6: original_due_date is immutable'); END;

CREATE TABLE task_depends_on (
  owner_id  BLOB NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
  target_id BLOB NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
  position  INTEGER NOT NULL,
  PRIMARY KEY (owner_id, target_id),
  CONSTRAINT T7 CHECK (owner_id <> target_id)
) STRICT;
CREATE INDEX task_depends_on_target ON task_depends_on (target_id);

CREATE TABLE task_tags (
  owner_id  BLOB NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
  target_id BLOB NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
  position  INTEGER NOT NULL,
  PRIMARY KEY (owner_id, target_id)
) STRICT;

CREATE TABLE task_resources (
  owner_id  BLOB NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
  target_id BLOB NOT NULL REFERENCES resources(id) ON DELETE CASCADE,
  position  INTEGER NOT NULL,
  PRIMARY KEY (owner_id, target_id)
) STRICT;

CREATE TABLE task_locations (
  owner_id  BLOB NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
  target_id BLOB NOT NULL REFERENCES locations(id) ON DELETE CASCADE,
  position  INTEGER NOT NULL,
  PRIMARY KEY (owner_id, target_id)
) STRICT;

-- T10: a task's course is its assignment's course.
CREATE TRIGGER tasks_t10_insert BEFORE INSERT ON tasks
  WHEN NEW.assignment_id IS NOT NULL
   AND NEW.course_id IS NOT (SELECT course_id FROM assignments WHERE id = NEW.assignment_id)
  BEGIN SELECT RAISE(ABORT, 'T10: a task''s course must be its assignment''s course'); END;
CREATE TRIGGER tasks_t10_update BEFORE UPDATE OF course_id, assignment_id ON tasks
  WHEN NEW.assignment_id IS NOT NULL
   AND NEW.course_id IS NOT (SELECT course_id FROM assignments WHERE id = NEW.assignment_id)
  BEGIN SELECT RAISE(ABORT, 'T10: a task''s course must be its assignment''s course'); END;
CREATE UNIQUE INDEX SE3_tasks ON tasks (series_id, series_occurrence) WHERE series_id IS NOT NULL;
