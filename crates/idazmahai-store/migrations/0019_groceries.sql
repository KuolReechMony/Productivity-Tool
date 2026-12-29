-- Food that is bought ready-made, and each time it was bought.

CREATE TABLE groceries (
  id BLOB PRIMARY KEY CHECK (length(id) = 16),
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, archived_at INTEGER, trashed_at INTEGER,
  title      TEXT NOT NULL CHECK (length(trim(title)) > 0),
  quantity   TEXT NOT NULL,
  unit       TEXT CHECK (unit IS NULL OR length(trim(unit)) > 0),
  servings   INTEGER NOT NULL,
  CONSTRAINT L1 CHECK (updated_at >= created_at),
  CONSTRAINT L2_a CHECK (archived_at IS NULL OR archived_at >= created_at),
  CONSTRAINT L2_b CHECK (trashed_at IS NULL OR trashed_at >= created_at),
  CONSTRAINT GR1_a CHECK (CAST(quantity AS REAL) > 0),
  CONSTRAINT GR1_b CHECK (servings BETWEEN 1 AND 255)
) STRICT;
CREATE UNIQUE INDEX GR2 ON groceries (lower(title));

-- Quantity, unit and servings are those of the day it was bought. Dates are YYYY-MM-DD.
CREATE TABLE grocery_purchases (
  grocery_id BLOB NOT NULL REFERENCES groceries(id) ON DELETE CASCADE,
  position   INTEGER NOT NULL,
  bought_on  TEXT NOT NULL,
  expires_on TEXT,
  used_up_on TEXT,
  quantity   TEXT NOT NULL,
  unit       TEXT CHECK (unit IS NULL OR length(trim(unit)) > 0),
  servings   INTEGER NOT NULL,
  CONSTRAINT GR1_a CHECK (CAST(quantity AS REAL) > 0),
  CONSTRAINT GR1_b CHECK (servings BETWEEN 1 AND 255),
  CONSTRAINT GR3_a CHECK (expires_on IS NULL OR expires_on >= bought_on),
  CONSTRAINT GR3_b CHECK (used_up_on IS NULL OR used_up_on >= bought_on),
  PRIMARY KEY (grocery_id, position)
) STRICT;
CREATE INDEX grocery_purchases_at_home ON grocery_purchases (expires_on) WHERE used_up_on IS NULL;

CREATE TABLE grocery_tags (
  owner_id BLOB NOT NULL REFERENCES groceries(id) ON DELETE CASCADE,
  target_id BLOB NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
  position  INTEGER NOT NULL, PRIMARY KEY (owner_id, target_id)) STRICT;
