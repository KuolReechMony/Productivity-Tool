-- Integrations, their encrypted credentials, the API call log and fetch jobs.

CREATE TABLE integrations (
  id BLOB PRIMARY KEY CHECK (length(id) = 16),
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, archived_at INTEGER, trashed_at INTEGER,
  provider   TEXT NOT NULL CHECK (provider IN ('BigBallsData','OpenMeteo','ImdbUnofficial','GitHub','X','Cloudflare','Email','Gmail',
    'GoogleCalendar','MicrosoftCalendar','CalDav','Custom')),
  name TEXT NOT NULL CHECK (length(trim(name)) > 0),
  base_url TEXT NOT NULL CHECK (base_url LIKE 'http%://%'),
  auth     TEXT NOT NULL CHECK (json_valid(auth)),
  enabled  INTEGER NOT NULL CHECK (enabled IN (0, 1)),
  quota    TEXT CHECK (quota IS NULL OR json_valid(quota)),
  notes    TEXT CHECK (notes IS NULL OR length(trim(notes)) > 0),
  CONSTRAINT L1 CHECK (updated_at >= created_at),
  CONSTRAINT L2_a CHECK (archived_at IS NULL OR archived_at >= created_at),
  CONSTRAINT L2_b CHECK (trashed_at IS NULL OR trashed_at >= created_at),
  CONSTRAINT IG3 CHECK (enabled = 0 OR (archived_at IS NULL AND trashed_at IS NULL))
) STRICT;
CREATE UNIQUE INDEX IG1 ON integrations (lower(name));

CREATE TABLE credentials (
  id BLOB PRIMARY KEY CHECK (length(id) = 16),
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, archived_at INTEGER, trashed_at INTEGER,
  integration_id BLOB NOT NULL REFERENCES integrations(id) ON DELETE RESTRICT,
  label          TEXT NOT NULL CHECK (length(trim(label)) > 0),
  kind           TEXT NOT NULL CHECK (json_valid(kind)),
  secret_ciphertext BLOB NOT NULL,
  secret_nonce      BLOB NOT NULL CHECK (length(secret_nonce) = 24),
  secret_key_version INTEGER NOT NULL,
  fingerprint        TEXT NOT NULL CHECK (length(fingerprint) BETWEEN 1 AND 8),
  status             TEXT NOT NULL CHECK (status IN ('Active', 'Revoked')),
  is_default         INTEGER NOT NULL DEFAULT 0 CHECK (is_default IN (0, 1)),
  expires_at         INTEGER, rotated_at INTEGER, revoked_at INTEGER, last_used_at INTEGER, last_verified_at INTEGER,
  CONSTRAINT L1 CHECK (updated_at >= created_at),
  CONSTRAINT L2_a CHECK (archived_at IS NULL OR archived_at >= created_at),
  CONSTRAINT L2_b CHECK (trashed_at IS NULL OR trashed_at >= created_at),
  CONSTRAINT CD1 CHECK ((revoked_at IS NOT NULL) = (status = 'Revoked')),
  CONSTRAINT CD3_a CHECK (is_default = 0 OR status = 'Active')
) STRICT;
CREATE UNIQUE INDEX CD3 ON credentials (integration_id) WHERE is_default = 1 AND status = 'Active' AND trashed_at IS NULL;

-- AC1: append-only. Only the retention job (guard on) may delete; nothing may update.
CREATE TABLE _api_retention_guard (singleton INTEGER PRIMARY KEY CHECK (singleton = 1), active INTEGER NOT NULL) STRICT;
INSERT INTO _api_retention_guard VALUES (1, 0);

CREATE TABLE api_calls (
  id BLOB PRIMARY KEY CHECK (length(id) = 16),
  at INTEGER NOT NULL,
  integration_id BLOB NOT NULL REFERENCES integrations(id) ON DELETE RESTRICT,
  credential_id  BLOB REFERENCES credentials(id) ON DELETE SET NULL,
  job            TEXT NOT NULL CHECK (length(trim(job)) > 0),
  method         TEXT NOT NULL CHECK (length(trim(method)) > 0),
  endpoint       TEXT NOT NULL CHECK (endpoint LIKE '/%' AND instr(endpoint, '?') = 0 AND instr(endpoint, '#') = 0),
  status         INTEGER, latency_ms INTEGER NOT NULL, response_bytes INTEGER NOT NULL,
  records_changed INTEGER NOT NULL, rate_remaining INTEGER, error TEXT,
  CONSTRAINT AC2 CHECK (instr(endpoint, '://') = 0 AND instr(endpoint, '@') = 0)
) STRICT;
CREATE INDEX api_calls_at ON api_calls (at);
CREATE INDEX api_calls_integration ON api_calls (integration_id, at);
CREATE TRIGGER api_calls_ac1_update BEFORE UPDATE ON api_calls
  WHEN NOT (OLD.credential_id IS NOT NULL AND NEW.credential_id IS NULL AND OLD.id = NEW.id AND OLD.at = NEW.at)
  BEGIN SELECT RAISE(ABORT, 'AC1: api_calls is append-only'); END;
CREATE TRIGGER api_calls_ac1_delete BEFORE DELETE ON api_calls
  WHEN (SELECT active FROM _api_retention_guard) = 0
  BEGIN SELECT RAISE(ABORT, 'AC1: api_calls is append-only'); END;

CREATE TABLE api_call_daily (
  day TEXT NOT NULL, integration_id BLOB NOT NULL, job TEXT NOT NULL, endpoint TEXT NOT NULL,
  calls INTEGER NOT NULL, errors INTEGER NOT NULL, bytes INTEGER NOT NULL, records_changed INTEGER NOT NULL,
  p50_ms INTEGER NOT NULL, p95_ms INTEGER NOT NULL,
  PRIMARY KEY (day, integration_id, job, endpoint)
) STRICT;

CREATE TABLE fetch_jobs (
  id BLOB PRIMARY KEY CHECK (length(id) = 16),
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, archived_at INTEGER, trashed_at INTEGER,
  name       TEXT NOT NULL CHECK (length(trim(name)) > 0),
  integration_id BLOB NOT NULL REFERENCES integrations(id) ON DELETE RESTRICT,
  module         TEXT NOT NULL,
  "trigger" TEXT NOT NULL CHECK (json_valid("trigger")),
  enabled INTEGER NOT NULL CHECK (enabled IN (0, 1)),
  next_run_at INTEGER, last_run_at INTEGER, last_outcome TEXT,
  consecutive_failures INTEGER NOT NULL DEFAULT 0 CHECK (consecutive_failures >= 0),
  CONSTRAINT L1 CHECK (updated_at >= created_at),
  CONSTRAINT L2_a CHECK (archived_at IS NULL OR archived_at >= created_at),
  CONSTRAINT L2_b CHECK (trashed_at IS NULL OR trashed_at >= created_at)
) STRICT;
CREATE UNIQUE INDEX fetch_jobs_name ON fetch_jobs (name);
