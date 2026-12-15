-- 0014: recurrence (design/02-db-schema.md §4.11) and the series link on tasks and events.
-- The other targets (sessions, assignments, transactions, budgets, checklist runs) get their link
-- columns with their generators.

CREATE TABLE series (
  id BLOB PRIMARY KEY CHECK (length(id) = 16),
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, archived_at INTEGER, trashed_at INTEGER,
  target TEXT NOT NULL CHECK (target IN ('Task','Event','CourseSession','Assignment','Transaction','Budget','ChecklistRun')),
  parent_id BLOB,                                   -- polymorphic (course/subscription/checklist); integrity in Rust
  template TEXT NOT NULL CHECK (json_valid(template)),
  offsets  TEXT NOT NULL CHECK (json_valid(offsets)),
  pattern  TEXT NOT NULL CHECK (json_valid(pattern)),
  anchor TEXT NOT NULL, tz TEXT NOT NULL,
  end_kind TEXT NOT NULL CHECK (end_kind IN ('Never','Until','Count')),
  end_until TEXT, end_count INTEGER,
  mode TEXT NOT NULL DEFAULT 'Schedule' CHECK (mode IN ('Schedule','Completion')),
  horizon TEXT NOT NULL, generated_until TEXT NOT NULL, stopped_at TEXT,
  CONSTRAINT L1 CHECK (updated_at >= created_at),
  CONSTRAINT L2_a CHECK (archived_at IS NULL OR archived_at >= created_at),
  CONSTRAINT L2_b CHECK (trashed_at IS NULL OR trashed_at >= created_at),
  CONSTRAINT SE1_a CHECK ((end_kind = 'Until') = (end_until IS NOT NULL)),
  CONSTRAINT SE1_b CHECK ((end_kind = 'Count') = (end_count IS NOT NULL)),
  CONSTRAINT SE1_c CHECK (end_count IS NULL OR end_count >= 1),
  CONSTRAINT SE1_d CHECK (end_until IS NULL OR end_until >= substr(anchor, 1, 10)),
  CONSTRAINT SE2 CHECK (mode = 'Schedule' OR target = 'Task')
) STRICT;
CREATE TABLE series_skipped (
  series_id BLOB NOT NULL REFERENCES series(id) ON DELETE CASCADE,
  occurrence TEXT NOT NULL,
  PRIMARY KEY (series_id, occurrence)               -- SE4 (no duplicates; pattern match: Rust)
) STRICT;

ALTER TABLE tasks ADD COLUMN series_id BLOB REFERENCES series(id) ON DELETE SET NULL;
ALTER TABLE tasks ADD COLUMN series_occurrence TEXT;
ALTER TABLE tasks ADD COLUMN series_detached INTEGER NOT NULL DEFAULT 0 CHECK (series_detached IN (0, 1));
CREATE UNIQUE INDEX SE3_tasks ON tasks (series_id, series_occurrence) WHERE series_id IS NOT NULL;

ALTER TABLE events ADD COLUMN series_id BLOB REFERENCES series(id) ON DELETE SET NULL;
ALTER TABLE events ADD COLUMN series_occurrence TEXT;
ALTER TABLE events ADD COLUMN series_detached INTEGER NOT NULL DEFAULT 0 CHECK (series_detached IN (0, 1));
CREATE UNIQUE INDEX SE3_events ON events (series_id, series_occurrence) WHERE series_id IS NOT NULL;
