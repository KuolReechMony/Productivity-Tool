-- no-transaction
-- C1: a contact's phone number no longer needs reachable hours; hours still need a number.
--
-- SQLite can't change a CHECK in place, so the table is rebuilt the way its documentation gives.
-- Foreign keys are off meanwhile: dropping the old table would otherwise delete what points at
-- the contacts. That can't be switched inside a transaction, so this file has one of its own.

PRAGMA foreign_keys = OFF;
BEGIN IMMEDIATE;

CREATE TABLE contacts_new (
  id          BLOB    PRIMARY KEY CHECK (length(id) = 16),
  created_at  INTEGER NOT NULL,
  updated_at  INTEGER NOT NULL,
  archived_at INTEGER,
  trashed_at  INTEGER,
  name  TEXT NOT NULL CHECK (length(trim(name)) > 0),
  email TEXT,
  phone_no TEXT,
  phone_availability TEXT,
  CONSTRAINT L1 CHECK (updated_at >= created_at),
  CONSTRAINT L2_a CHECK (archived_at IS NULL OR archived_at >= created_at),
  CONSTRAINT L2_b CHECK (trashed_at IS NULL OR trashed_at >= created_at),
  CONSTRAINT C1 CHECK (phone_availability IS NULL OR phone_no IS NOT NULL)
) STRICT;
INSERT INTO contacts_new
  SELECT id, created_at, updated_at, archived_at, trashed_at, name, email, phone_no, phone_availability FROM contacts;
DROP TABLE contacts;
ALTER TABLE contacts_new RENAME TO contacts;
CREATE UNIQUE INDEX C2 ON contacts (lower(name));
CREATE UNIQUE INDEX C3 ON contacts (lower(email)) WHERE email IS NOT NULL;
CREATE UNIQUE INDEX C4 ON contacts (phone_no) WHERE phone_no IS NOT NULL;

COMMIT;
PRAGMA foreign_keys = ON;
