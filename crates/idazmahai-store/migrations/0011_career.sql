-- Career: prospects, applications and positions.

CREATE TABLE job_prospects (
  id BLOB PRIMARY KEY CHECK (length(id) = 16),
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, archived_at INTEGER, trashed_at INTEGER,
  role_title TEXT NOT NULL CHECK (length(trim(role_title)) > 0),
  company_name TEXT NOT NULL CHECK (length(trim(company_name)) > 0),
  description  TEXT NOT NULL CHECK (length(trim(description)) > 0),
  status       TEXT NOT NULL CHECK (status IN ('Researching','ReadyToApply','Applied','Abandoned')),
  apply_by     TEXT, available_from TEXT,
  comp_min     TEXT, comp_max TEXT, comp_currency TEXT,
  comp_period  TEXT CHECK (comp_period IS NULL OR comp_period IN ('Hourly','Annually')),
  work_mode    TEXT NOT NULL CHECK (work_mode IN ('OnSite','Remote','Hybrid')),
  location_id  BLOB REFERENCES locations(id) ON DELETE SET NULL,
  tz           TEXT NOT NULL,
  CONSTRAINT L1 CHECK (updated_at >= created_at),
  CONSTRAINT L2_a CHECK (archived_at IS NULL OR archived_at >= created_at),
  CONSTRAINT L2_b CHECK (trashed_at IS NULL OR trashed_at >= created_at),
  CONSTRAINT JP2 CHECK ((comp_min IS NULL) = (comp_max IS NULL) AND (comp_min IS NULL) = (comp_currency IS NULL)
                        AND (comp_min IS NULL) = (comp_period IS NULL)),
  CONSTRAINT R1 CHECK (comp_min IS NULL OR CAST(comp_min AS REAL) <= CAST(comp_max AS REAL)),
  CONSTRAINT JP1 CHECK (work_mode = 'Remote' OR location_id IS NOT NULL),
  CONSTRAINT JP5 CHECK (available_from IS NULL OR apply_by IS NULL OR available_from < apply_by)
) STRICT;

CREATE TABLE job_prospect_status_log (
  prospect_id BLOB NOT NULL REFERENCES job_prospects(id) ON DELETE CASCADE,
  seq         INTEGER NOT NULL, status TEXT NOT NULL CHECK (status IN ('Researching','ReadyToApply','Applied','Abandoned')),
  "on" TEXT NOT NULL,
  PRIMARY KEY (prospect_id, seq)
) STRICT;

CREATE TABLE job_prospect_contacts (owner_id BLOB NOT NULL REFERENCES job_prospects(id) ON DELETE CASCADE,
  target_id BLOB NOT NULL REFERENCES contacts(id) ON DELETE CASCADE, position INTEGER NOT NULL, PRIMARY KEY (owner_id, target_id)) STRICT;

CREATE TABLE job_prospect_resources (owner_id BLOB NOT NULL REFERENCES job_prospects(id) ON DELETE CASCADE,
  target_id BLOB NOT NULL REFERENCES resources(id) ON DELETE CASCADE, position INTEGER NOT NULL, PRIMARY KEY (owner_id, target_id)) STRICT;

CREATE TABLE job_prospect_tags (owner_id BLOB NOT NULL REFERENCES job_prospects(id) ON DELETE CASCADE,
  target_id BLOB NOT NULL REFERENCES tags(id) ON DELETE CASCADE, position INTEGER NOT NULL, PRIMARY KEY (owner_id, target_id)) STRICT;

CREATE TABLE job_applications (
  id BLOB PRIMARY KEY CHECK (length(id) = 16),
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, archived_at INTEGER, trashed_at INTEGER,
  job_prospect_id BLOB NOT NULL REFERENCES job_prospects(id) ON DELETE RESTRICT,
  application_status TEXT NOT NULL CHECK (application_status IN
    ('Applied','Screening','Interviewing','Offer','Accepted','Declined','Rejected','Withdrawn')),
  application_form TEXT NOT NULL,
  applied_at       TEXT NOT NULL, last_feedback_date TEXT, response_required_by TEXT,
  tz               TEXT NOT NULL,
  CONSTRAINT L1 CHECK (updated_at >= created_at),
  CONSTRAINT L2_a CHECK (archived_at IS NULL OR archived_at >= created_at),
  CONSTRAINT L2_b CHECK (trashed_at IS NULL OR trashed_at >= created_at),
  CONSTRAINT JA7 CHECK (length(trim(application_form)) > 0),
  CONSTRAINT JA5 CHECK (response_required_by IS NULL OR application_status IN ('Interviewing','Offer'))
) STRICT;
CREATE UNIQUE INDEX JA1 ON job_applications (job_prospect_id)
  WHERE application_status IN ('Applied','Screening','Interviewing','Offer') AND trashed_at IS NULL;

CREATE TABLE job_application_status_log (
  application_id BLOB NOT NULL REFERENCES job_applications(id) ON DELETE CASCADE,
  seq            INTEGER NOT NULL, status TEXT NOT NULL CHECK (status IN
    ('Applied','Screening','Interviewing','Offer','Accepted','Declined','Rejected','Withdrawn')),
  "on" TEXT NOT NULL,
  PRIMARY KEY (application_id, seq)
) STRICT;

CREATE TABLE job_application_tags (owner_id BLOB NOT NULL REFERENCES job_applications(id) ON DELETE CASCADE,
  target_id BLOB NOT NULL REFERENCES tags(id) ON DELETE CASCADE, position INTEGER NOT NULL, PRIMARY KEY (owner_id, target_id)) STRICT;

CREATE TABLE job_positions (
  id BLOB PRIMARY KEY CHECK (length(id) = 16),
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, archived_at INTEGER, trashed_at INTEGER,
  job_application_id BLOB NOT NULL REFERENCES job_applications(id) ON DELETE RESTRICT,
  title              TEXT NOT NULL CHECK (length(trim(title)) > 0),
  start              TEXT NOT NULL, "end" TEXT,
  compensation       TEXT NOT NULL, currency TEXT NOT NULL,
  pay_period         TEXT NOT NULL CHECK (pay_period IN ('Hourly','Annually')),
  weekly_hours       TEXT NOT NULL,
  work_mode          TEXT NOT NULL CHECK (work_mode IN ('OnSite','Remote','Hybrid')),
  location_id        BLOB REFERENCES locations(id) ON DELETE SET NULL,
  CONSTRAINT L1 CHECK (updated_at >= created_at),
  CONSTRAINT L2_a CHECK (archived_at IS NULL OR archived_at >= created_at),
  CONSTRAINT L2_b CHECK (trashed_at IS NULL OR trashed_at >= created_at),
  CONSTRAINT JPo2 CHECK ("end" IS NULL OR start < "end"),
  CONSTRAINT JPo3_a CHECK (CAST(compensation AS REAL) > 0),
  CONSTRAINT JPo3_b CHECK (CAST(weekly_hours AS REAL) > 0 AND CAST(weekly_hours AS REAL) <= 168),
  CONSTRAINT JPo4 CHECK (work_mode = 'Remote' OR location_id IS NOT NULL)
) STRICT;
CREATE UNIQUE INDEX JPo1 ON job_positions (job_application_id);

CREATE TABLE job_position_contacts (owner_id BLOB NOT NULL REFERENCES job_positions(id) ON DELETE CASCADE,
  target_id BLOB NOT NULL REFERENCES contacts(id) ON DELETE CASCADE, position INTEGER NOT NULL, PRIMARY KEY (owner_id, target_id)) STRICT;

CREATE TABLE job_position_resources (owner_id BLOB NOT NULL REFERENCES job_positions(id) ON DELETE CASCADE,
  target_id BLOB NOT NULL REFERENCES resources(id) ON DELETE CASCADE, position INTEGER NOT NULL, PRIMARY KEY (owner_id, target_id)) STRICT;

CREATE TABLE job_position_tags (owner_id BLOB NOT NULL REFERENCES job_positions(id) ON DELETE CASCADE,
  target_id BLOB NOT NULL REFERENCES tags(id) ON DELETE CASCADE, position INTEGER NOT NULL, PRIMARY KEY (owner_id, target_id)) STRICT;
