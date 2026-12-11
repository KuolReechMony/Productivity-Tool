-- 0006: wikis (design/02-db-schema.md §4.6).

CREATE TABLE wikis (
  id BLOB PRIMARY KEY CHECK (length(id) = 16),
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, archived_at INTEGER, trashed_at INTEGER,
  title TEXT NOT NULL CHECK (length(trim(title)) > 0),
  notes TEXT NOT NULL CHECK (length(trim(notes)) > 0),
  CONSTRAINT L1 CHECK (updated_at >= created_at),
  CONSTRAINT L2_a CHECK (archived_at IS NULL OR archived_at >= created_at),
  CONSTRAINT L2_b CHECK (trashed_at IS NULL OR trashed_at >= created_at)
) STRICT;
CREATE UNIQUE INDEX WI1 ON wikis (lower(title));

CREATE TABLE wiki_resources (
  owner_id BLOB NOT NULL REFERENCES wikis(id) ON DELETE CASCADE,
  target_id BLOB NOT NULL REFERENCES resources(id) ON DELETE CASCADE,
  position INTEGER NOT NULL, PRIMARY KEY (owner_id, target_id)) STRICT;
CREATE TABLE wiki_tags (
  owner_id BLOB NOT NULL REFERENCES wikis(id) ON DELETE CASCADE,
  target_id BLOB NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
  position INTEGER NOT NULL, PRIMARY KEY (owner_id, target_id)) STRICT;
