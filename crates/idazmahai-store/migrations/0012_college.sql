-- 0012: college (design/02-db-schema.md §4.9) and the task → course/assignment links (T10).

CREATE TABLE courses (
  id BLOB PRIMARY KEY CHECK (length(id) = 16),
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, archived_at INTEGER, trashed_at INTEGER,
  code TEXT NOT NULL CHECK (length(trim(code)) > 0),
  title TEXT NOT NULL CHECK (length(trim(title)) > 0),
  term TEXT NOT NULL CHECK (length(trim(term)) > 0),
  start TEXT NOT NULL, "end" TEXT NOT NULL,
  syllabus TEXT CHECK (syllabus IS NULL OR length(trim(syllabus)) > 0),
  location_id BLOB REFERENCES locations(id) ON DELETE SET NULL,
  CONSTRAINT L1 CHECK (updated_at >= created_at),
  CONSTRAINT L2_a CHECK (archived_at IS NULL OR archived_at >= created_at),
  CONSTRAINT L2_b CHECK (trashed_at IS NULL OR trashed_at >= created_at),
  CONSTRAINT CO1 CHECK (start <= "end")
) STRICT;
CREATE UNIQUE INDEX CO2 ON courses (lower(code), lower(term));
-- CO4: instructors are Contact rows; the join row goes with the course, the contact stays.
CREATE TABLE course_instructors (owner_id BLOB NOT NULL REFERENCES courses(id) ON DELETE CASCADE,
  target_id BLOB NOT NULL REFERENCES contacts(id) ON DELETE CASCADE, position INTEGER NOT NULL, PRIMARY KEY (owner_id, target_id)) STRICT;
CREATE TABLE course_resources (owner_id BLOB NOT NULL REFERENCES courses(id) ON DELETE CASCADE,
  target_id BLOB NOT NULL REFERENCES resources(id) ON DELETE CASCADE, position INTEGER NOT NULL, PRIMARY KEY (owner_id, target_id)) STRICT;
CREATE TABLE course_tags (owner_id BLOB NOT NULL REFERENCES courses(id) ON DELETE CASCADE,
  target_id BLOB NOT NULL REFERENCES tags(id) ON DELETE CASCADE, position INTEGER NOT NULL, PRIMARY KEY (owner_id, target_id)) STRICT;

CREATE TABLE course_sessions (
  id BLOB PRIMARY KEY CHECK (length(id) = 16),
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, archived_at INTEGER, trashed_at INTEGER,
  course_id BLOB NOT NULL REFERENCES courses(id) ON DELETE RESTRICT,
  kind TEXT NOT NULL CHECK (kind IN ('Lecture','Lab','Tutorial','Seminar','Exam','OfficeHours','Other')),
  title TEXT CHECK (title IS NULL OR length(trim(title)) > 0),
  status TEXT NOT NULL CHECK (status IN ('Scheduled','Cancelled')),
  start TEXT NOT NULL, "end" TEXT NOT NULL, tz TEXT NOT NULL,
  attended INTEGER NOT NULL CHECK (attended IN (0, 1)),
  location_id BLOB REFERENCES locations(id) ON DELETE SET NULL,
  notes TEXT CHECK (notes IS NULL OR length(trim(notes)) > 0),
  cancelled_at INTEGER,
  CONSTRAINT L1 CHECK (updated_at >= created_at),
  CONSTRAINT L2_a CHECK (archived_at IS NULL OR archived_at >= created_at),
  CONSTRAINT L2_b CHECK (trashed_at IS NULL OR trashed_at >= created_at),
  CONSTRAINT CS1 CHECK (start < "end"),
  CONSTRAINT CS3 CHECK ((cancelled_at IS NOT NULL) = (status = 'Cancelled') AND NOT (status = 'Cancelled' AND attended = 1))
) STRICT;
CREATE TABLE course_session_resources (owner_id BLOB NOT NULL REFERENCES course_sessions(id) ON DELETE CASCADE,
  target_id BLOB NOT NULL REFERENCES resources(id) ON DELETE CASCADE, position INTEGER NOT NULL, PRIMARY KEY (owner_id, target_id)) STRICT;

CREATE TABLE assignments (
  id BLOB PRIMARY KEY CHECK (length(id) = 16),
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, archived_at INTEGER, trashed_at INTEGER,
  course_id BLOB NOT NULL REFERENCES courses(id) ON DELETE RESTRICT,
  title TEXT NOT NULL CHECK (length(trim(title)) > 0),
  instructions TEXT CHECK (instructions IS NULL OR length(trim(instructions)) > 0),
  status TEXT NOT NULL CHECK (status IN ('Pending','Submitted','Excused')),
  opens_at TEXT NOT NULL, due TEXT NOT NULL, original_due TEXT NOT NULL, tz TEXT NOT NULL,
  weight TEXT, submitted_at INTEGER, excused_at INTEGER, grade TEXT,
  CONSTRAINT L1 CHECK (updated_at >= created_at),
  CONSTRAINT L2_a CHECK (archived_at IS NULL OR archived_at >= created_at),
  CONSTRAINT L2_b CHECK (trashed_at IS NULL OR trashed_at >= created_at),
  CONSTRAINT AG1 CHECK (opens_at < due),
  CONSTRAINT AG2_a CHECK ((submitted_at IS NOT NULL) = (status = 'Submitted')),
  CONSTRAINT AG2_b CHECK ((excused_at IS NOT NULL) = (status = 'Excused')),
  CONSTRAINT AG4_a CHECK (grade IS NULL OR (status = 'Submitted' AND CAST(grade AS REAL) >= 0)),
  CONSTRAINT AG4_b CHECK (weight IS NULL OR (CAST(weight AS REAL) >= 0 AND CAST(weight AS REAL) <= 100))
) STRICT;
CREATE TRIGGER assignments_ag1 BEFORE UPDATE OF original_due ON assignments
  WHEN NEW.original_due IS NOT OLD.original_due
  BEGIN SELECT RAISE(ABORT, 'AG1: original_due is immutable'); END;
CREATE TABLE assignment_resources (owner_id BLOB NOT NULL REFERENCES assignments(id) ON DELETE CASCADE,
  target_id BLOB NOT NULL REFERENCES resources(id) ON DELETE CASCADE, position INTEGER NOT NULL, PRIMARY KEY (owner_id, target_id)) STRICT;
CREATE TABLE assignment_tags (owner_id BLOB NOT NULL REFERENCES assignments(id) ON DELETE CASCADE,
  target_id BLOB NOT NULL REFERENCES tags(id) ON DELETE CASCADE, position INTEGER NOT NULL, PRIMARY KEY (owner_id, target_id)) STRICT;

CREATE TABLE course_requirements (
  id BLOB PRIMARY KEY CHECK (length(id) = 16),
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, archived_at INTEGER, trashed_at INTEGER,
  course_id BLOB NOT NULL REFERENCES courses(id) ON DELETE RESTRICT,
  kind TEXT NOT NULL CHECK (kind IN ('Book','Material','Software','Equipment','Other')),
  title TEXT NOT NULL CHECK (length(trim(title)) > 0),
  details TEXT CHECK (details IS NULL OR length(trim(details)) > 0),
  required INTEGER NOT NULL CHECK (required IN (0, 1)),
  status TEXT NOT NULL CHECK (status IN ('Needed','Acquired','NotNeeded')),
  acquired_at INTEGER,
  asset_id BLOB REFERENCES assets(id) ON DELETE SET NULL,
  CONSTRAINT L1 CHECK (updated_at >= created_at),
  CONSTRAINT L2_a CHECK (archived_at IS NULL OR archived_at >= created_at),
  CONSTRAINT L2_b CHECK (trashed_at IS NULL OR trashed_at >= created_at),
  CONSTRAINT CRQ1_a CHECK ((acquired_at IS NOT NULL) = (status = 'Acquired')),
  CONSTRAINT CRQ1_b CHECK (asset_id IS NULL OR status = 'Acquired')
) STRICT;
CREATE TABLE course_requirement_resources (owner_id BLOB NOT NULL REFERENCES course_requirements(id) ON DELETE CASCADE,
  target_id BLOB NOT NULL REFERENCES resources(id) ON DELETE CASCADE, position INTEGER NOT NULL, PRIMARY KEY (owner_id, target_id)) STRICT;

-- Tasks link to course work. ALTER TABLE can't add CHECKs, so T10 is a trigger pair.
ALTER TABLE tasks ADD COLUMN course_id BLOB REFERENCES courses(id) ON DELETE SET NULL;
ALTER TABLE tasks ADD COLUMN assignment_id BLOB REFERENCES assignments(id) ON DELETE SET NULL;
CREATE TRIGGER tasks_t10_insert BEFORE INSERT ON tasks
  WHEN NEW.assignment_id IS NOT NULL
   AND NEW.course_id IS NOT (SELECT course_id FROM assignments WHERE id = NEW.assignment_id)
  BEGIN SELECT RAISE(ABORT, 'T10: a task''s course must be its assignment''s course'); END;
CREATE TRIGGER tasks_t10_update BEFORE UPDATE OF course_id, assignment_id ON tasks
  WHEN NEW.assignment_id IS NOT NULL
   AND NEW.course_id IS NOT (SELECT course_id FROM assignments WHERE id = NEW.assignment_id)
  BEGIN SELECT RAISE(ABORT, 'T10: a task''s course must be its assignment''s course'); END;
