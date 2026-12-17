-- Items: assets, documents, and things lent or borrowed.

CREATE TABLE assets (
  id BLOB PRIMARY KEY CHECK (length(id) = 16),
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, archived_at INTEGER, trashed_at INTEGER,
  title      TEXT NOT NULL CHECK (length(trim(title)) > 0),
  description TEXT NOT NULL CHECK (length(trim(description)) > 0),
  location_id BLOB REFERENCES locations(id) ON DELETE SET NULL,
  CONSTRAINT L1 CHECK (updated_at >= created_at),
  CONSTRAINT L2_a CHECK (archived_at IS NULL OR archived_at >= created_at),
  CONSTRAINT L2_b CHECK (trashed_at IS NULL OR trashed_at >= created_at)
) STRICT;
CREATE UNIQUE INDEX AS1 ON assets (lower(title));

CREATE TABLE asset_resources (owner_id BLOB NOT NULL REFERENCES assets(id) ON DELETE CASCADE,
  target_id BLOB NOT NULL REFERENCES resources(id) ON DELETE CASCADE, position INTEGER NOT NULL, PRIMARY KEY (owner_id, target_id)) STRICT;

CREATE TABLE asset_tags (owner_id BLOB NOT NULL REFERENCES assets(id) ON DELETE CASCADE,
  target_id BLOB NOT NULL REFERENCES tags(id) ON DELETE CASCADE, position INTEGER NOT NULL, PRIMARY KEY (owner_id, target_id)) STRICT;

CREATE TABLE documents (
  id BLOB PRIMARY KEY CHECK (length(id) = 16),
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, archived_at INTEGER, trashed_at INTEGER,
  title      TEXT NOT NULL CHECK (length(trim(title)) > 0),
  received   TEXT NOT NULL CHECK (date(received) IS received),
  expires    TEXT CHECK (expires IS NULL OR date(expires) IS expires),
  asset_id   BLOB REFERENCES assets(id) ON DELETE SET NULL,
  CONSTRAINT L1 CHECK (updated_at >= created_at),
  CONSTRAINT L2_a CHECK (archived_at IS NULL OR archived_at >= created_at),
  CONSTRAINT L2_b CHECK (trashed_at IS NULL OR trashed_at >= created_at),
  CONSTRAINT DO1 CHECK (expires IS NULL OR expires > received)
) STRICT;

CREATE TABLE document_resources (owner_id BLOB NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
  target_id BLOB NOT NULL REFERENCES resources(id) ON DELETE CASCADE, position INTEGER NOT NULL, PRIMARY KEY (owner_id, target_id)) STRICT;

CREATE TABLE document_tags (owner_id BLOB NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
  target_id BLOB NOT NULL REFERENCES tags(id) ON DELETE CASCADE, position INTEGER NOT NULL, PRIMARY KEY (owner_id, target_id)) STRICT;

CREATE TABLE lent_items (
  id BLOB PRIMARY KEY CHECK (length(id) = 16),
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, archived_at INTEGER, trashed_at INTEGER,
  title      TEXT NOT NULL CHECK (length(trim(title)) > 0),
  description TEXT NOT NULL CHECK (length(trim(description)) > 0),
  direction   TEXT NOT NULL CHECK (direction IN ('LentOut', 'Borrowed')),
  contact_id  BLOB NOT NULL REFERENCES contacts(id) ON DELETE RESTRICT,
  asset_id    BLOB REFERENCES assets(id) ON DELETE SET NULL,
  checked_out_at TEXT NOT NULL CHECK (length(checked_out_at) = 19),
  due_date       TEXT CHECK (due_date IS NULL OR length(due_date) = 19),
  returned_at    TEXT CHECK (returned_at IS NULL OR length(returned_at) = 19),
  tz             TEXT NOT NULL,
  CONSTRAINT L1 CHECK (updated_at >= created_at),
  CONSTRAINT L2_a CHECK (archived_at IS NULL OR archived_at >= created_at),
  CONSTRAINT L2_b CHECK (trashed_at IS NULL OR trashed_at >= created_at),
  CONSTRAINT LI1_a CHECK (due_date IS NULL OR due_date > checked_out_at),
  CONSTRAINT LI1_b CHECK (returned_at IS NULL OR returned_at >= checked_out_at)
) STRICT;
CREATE UNIQUE INDEX LI2 ON lent_items (asset_id)
  WHERE direction = 'LentOut' AND returned_at IS NULL AND asset_id IS NOT NULL AND trashed_at IS NULL;

CREATE TABLE lent_item_resources (owner_id BLOB NOT NULL REFERENCES lent_items(id) ON DELETE CASCADE,
  target_id BLOB NOT NULL REFERENCES resources(id) ON DELETE CASCADE, position INTEGER NOT NULL, PRIMARY KEY (owner_id, target_id)) STRICT;

CREATE TABLE lent_item_tags (owner_id BLOB NOT NULL REFERENCES lent_items(id) ON DELETE CASCADE,
  target_id BLOB NOT NULL REFERENCES tags(id) ON DELETE CASCADE, position INTEGER NOT NULL, PRIMARY KEY (owner_id, target_id)) STRICT;
