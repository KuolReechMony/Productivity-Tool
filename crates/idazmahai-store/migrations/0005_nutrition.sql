-- Food: recipes with their ingredients and steps.

CREATE TABLE recipes (
  id BLOB PRIMARY KEY CHECK (length(id) = 16),
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, archived_at INTEGER, trashed_at INTEGER,
  title      TEXT NOT NULL CHECK (length(trim(title)) > 0),
  description TEXT NOT NULL CHECK (length(trim(description)) > 0),
  prep_time_mins INTEGER NOT NULL CHECK (prep_time_mins >= 0),
  cook_time_mins INTEGER NOT NULL CHECK (cook_time_mins >= 0),
  servings       INTEGER NOT NULL,
  CONSTRAINT L1 CHECK (updated_at >= created_at),
  CONSTRAINT L2_a CHECK (archived_at IS NULL OR archived_at >= created_at),
  CONSTRAINT L2_b CHECK (trashed_at IS NULL OR trashed_at >= created_at),
  CONSTRAINT RE1 CHECK (servings BETWEEN 1 AND 255)
) STRICT;
CREATE UNIQUE INDEX RE2 ON recipes (lower(title));

CREATE TABLE recipe_ingredients (
  recipe_id BLOB NOT NULL REFERENCES recipes(id) ON DELETE CASCADE,
  position  INTEGER NOT NULL,
  name      TEXT NOT NULL CHECK (length(trim(name)) > 0),
  quantity  TEXT,
  unit      TEXT,
  is_optional INTEGER NOT NULL CHECK (is_optional IN (0, 1)),
  CONSTRAINT IN1_a CHECK (quantity IS NULL OR CAST(quantity AS REAL) > 0),
  CONSTRAINT IN1_b CHECK (unit IS NULL OR quantity IS NOT NULL),
  PRIMARY KEY (recipe_id, position)
) STRICT;
CREATE UNIQUE INDEX RE3 ON recipe_ingredients (recipe_id, lower(name));

CREATE TABLE recipe_instructions (
  recipe_id BLOB NOT NULL REFERENCES recipes(id) ON DELETE CASCADE,
  position  INTEGER NOT NULL,
  text      TEXT NOT NULL CHECK (length(trim(text)) > 0),
  PRIMARY KEY (recipe_id, position)
) STRICT;

CREATE TABLE recipe_resources (
  owner_id BLOB NOT NULL REFERENCES recipes(id) ON DELETE CASCADE,
  target_id BLOB NOT NULL REFERENCES resources(id) ON DELETE CASCADE,
  position  INTEGER NOT NULL, PRIMARY KEY (owner_id, target_id)) STRICT;

CREATE TABLE recipe_tags (
  owner_id BLOB NOT NULL REFERENCES recipes(id) ON DELETE CASCADE,
  target_id BLOB NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
  position  INTEGER NOT NULL, PRIMARY KEY (owner_id, target_id)) STRICT;
