-- Lists: checklist templates and their runs.

CREATE TABLE checklists (
  id BLOB PRIMARY KEY CHECK (length(id) = 16),
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, archived_at INTEGER, trashed_at INTEGER,
  title      TEXT NOT NULL CHECK (length(trim(title)) > 0),
  CONSTRAINT L1 CHECK (updated_at >= created_at),
  CONSTRAINT L2_a CHECK (archived_at IS NULL OR archived_at >= created_at),
  CONSTRAINT L2_b CHECK (trashed_at IS NULL OR trashed_at >= created_at)
) STRICT;
CREATE UNIQUE INDEX CL2 ON checklists (lower(title));

CREATE TABLE checklist_steps (
  checklist_id BLOB NOT NULL REFERENCES checklists(id) ON DELETE CASCADE,
  position     INTEGER NOT NULL,
  title        TEXT NOT NULL CHECK (length(trim(title)) > 0),
  duration_to_next_step TEXT,
  PRIMARY KEY (checklist_id, position)
) STRICT;

CREATE TABLE checklist_tags (
  owner_id BLOB NOT NULL REFERENCES checklists(id) ON DELETE CASCADE,
  target_id BLOB NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
  position  INTEGER NOT NULL, PRIMARY KEY (owner_id, target_id)) STRICT;

CREATE TABLE checklist_runs (
  id BLOB PRIMARY KEY CHECK (length(id) = 16),
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, archived_at INTEGER, trashed_at INTEGER,
  checklist_id BLOB NOT NULL REFERENCES checklists(id) ON DELETE RESTRICT,
  status       TEXT NOT NULL CHECK (status IN ('InProgress', 'Completed', 'Abandoned')),
  steps_snapshot TEXT NOT NULL CHECK (json_valid(steps_snapshot)),
  started_at     INTEGER NOT NULL,
  completed_at   INTEGER,
  abandoned_at   INTEGER,
  CONSTRAINT L1 CHECK (updated_at >= created_at),
  CONSTRAINT L2_a CHECK (archived_at IS NULL OR archived_at >= created_at),
  CONSTRAINT L2_b CHECK (trashed_at IS NULL OR trashed_at >= created_at),
  CONSTRAINT CL1 CHECK (json_array_length(steps_snapshot) > 0),
  CONSTRAINT CR3_a CHECK ((completed_at IS NOT NULL) = (status = 'Completed')),
  CONSTRAINT CR3_b CHECK ((abandoned_at IS NOT NULL) = (status = 'Abandoned'))
) STRICT;

CREATE TABLE checklist_run_checks (
  run_id BLOB NOT NULL REFERENCES checklist_runs(id) ON DELETE CASCADE,
  position INTEGER NOT NULL,
  checked_at INTEGER,
  PRIMARY KEY (run_id, position)
) STRICT;
