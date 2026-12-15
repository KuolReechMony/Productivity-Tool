# 02 — Database Schema (SQLite primary + DuckDB analytics)

> Implements the storage rules of `00-core-spec.md` ("Primary Database" and "Analytics" sections). Table and column names follow the core field names in `snake_case`. When the core spec changes, this doc and the migrations change in the same PR.

## 1. Files and locations
| File | Path (XDG) | Purpose |
|---|---|---|
| `idazmahai.db` | `$XDG_DATA_HOME/idazmahai/idazmahai.db` | primary SQLite database (source of truth) |
| `idazmahai.db-wal`, `-shm` | same dir | WAL files |
| `analytics.duckdb` | `$XDG_DATA_HOME/idazmahai/analytics.duckdb` | DuckDB file: views, macros, optional rollups; attaches `idazmahai.db` read-only |
| `backups/` | `$XDG_DATA_HOME/idazmahai/backups/` | `VACUUM INTO` snapshots (daily, keep 14) |

Windows: `%APPDATA%\idazmahai\` with the same names.

## 2. Connection setup (every connection)
```sql
PRAGMA foreign_keys = ON;
PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;
PRAGMA busy_timeout = 5000;
PRAGMA trusted_schema = OFF;
PRAGMA secure_delete = ON;      -- overwrite deleted content (credentials, purged records)
PRAGMA recursive_triggers = OFF;
```
The app uses **one writer connection** (all writes serialised through the store) and a small pool of read-only connections (`PRAGMA query_only = ON`). Access is through `sqlx` with compile-time checked queries (`03-architecture.md` §4).

### 2.1 Naming constraints after rules
So database errors can be reported with the rule they enforce:
- CHECK constraints are named `CONSTRAINT <RULE> CHECK (…)`, with `_a`, `_b`, … when one rule needs several (`CONSTRAINT L2_b CHECK (…)`). Purely technical checks (encodings) stay unnamed.
- Unique indexes are named after the rule (`CREATE UNIQUE INDEX TG1 ON tags (lower(name))`).
- Triggers abort with `RAISE(ABORT, '<RULE>: message')`.
The DDL below shows rule IDs as trailing comments for readability; the migrations use the named form.

## 3. Conventions

### 3.1 Types (from core "Type mapping")
| Spec | SQL | Encoding | CHECK |
|---|---|---|---|
| `ID` | `BLOB` | UUIDv7, 16 bytes | `length(x) = 16` |
| `Timestamp` | `INTEGER` | Unix µs UTC | `x >= 0` |
| `Date` | `TEXT` | `YYYY-MM-DD` | `date(x) IS x` |
| `DateTime` | `TEXT` | `YYYY-MM-DDTHH:MM:SS` | `length(x) = 19 AND datetime(x) IS replace(x,'T',' ')` |
| `Time` | `TEXT` | `HH:MM:SS` | `time(x) IS x` |
| `Tz` | `TEXT` | IANA name | `length(x) > 0` |
| `Span` | `TEXT` | ISO 8601 duration (jiff) | `x LIKE 'P%' OR x LIKE '-P%'` |
| `Decimal`, `Money.amount`, `Percent` | `TEXT` | canonical decimal | `x GLOB '-[0-9]*' OR x GLOB '[0-9]*'` |
| `CurrencyCode` | `TEXT` | ISO 4217 | `length(x) = 3 AND x = upper(x)` |
| enum | `TEXT` | variant name | `x IN (…)` |
| `bool` | `INTEGER` | 0/1 | `x IN (0,1)` |
| `NonEmptyString`, `Markdown` | `TEXT` | trimmed | `length(trim(x)) > 0` |
| `Url`, `Email`, `PhoneNumber` | `TEXT` | validated in Rust | `length(x) > 0` |
| JSON | `TEXT` | JSON | `json_valid(x)` |
| `EncryptedSecret` | 3 cols | `*_ciphertext BLOB`, `*_nonce BLOB`, `*_key_version INTEGER` | `length(nonce) = 24` |

### 3.2 Record header (`META`)
Every **record** table (anything with `meta: Meta` in the core spec) starts with these columns. In this doc they are abbreviated as `META,`; migrations write them out (a `meta_columns!()` helper generates them).
```sql
id          BLOB    PRIMARY KEY CHECK (length(id) = 16),
created_at  INTEGER NOT NULL,
updated_at  INTEGER NOT NULL CHECK (updated_at >= created_at),                          -- L1
archived_at INTEGER CHECK (archived_at IS NULL OR archived_at >= created_at),           -- L2
trashed_at  INTEGER CHECK (trashed_at  IS NULL OR trashed_at  >= created_at),           -- L2
```
`<= now` parts of L1/L2 are checked in Rust (CHECK must be deterministic).

### 3.3 References
| Core | SQL |
|---|---|
| `Ref<T>` (required) | `x_id BLOB NOT NULL REFERENCES t(id) ON DELETE RESTRICT` (enforces L7) |
| `Option<Ref<T>>` | `x_id BLOB REFERENCES t(id) ON DELETE SET NULL` |
| `Vec<Ref<T>>` | join table `<owner>_<field>(owner_id, target_id, position)`; both FKs `ON DELETE CASCADE`; `PRIMARY KEY (owner_id, target_id)` (no duplicates: TG2, T7…) |
| `SeriesLink` | columns `series_id BLOB REFERENCES series(id) ON DELETE SET NULL`, `series_occurrence TEXT`, `series_detached INTEGER NOT NULL DEFAULT 0`, plus `UNIQUE (series_id, series_occurrence)` (SE3) |
| `SourceRef` (feeds) | `source_integration_id BLOB NOT NULL REFERENCES integrations(id) ON DELETE RESTRICT`, `source_external_id TEXT NOT NULL`, `source_api_call_id BLOB NOT NULL`, `source_fetched_at INTEGER NOT NULL`, `UNIQUE (source_integration_id, source_external_id)` |

L5 (trash blocked by Live required refs) and L4 (new refs only to Active records) need record state, so they are enforced in Rust inside the write transaction.

### 3.4 Uniqueness (L8: includes trashed rows)
Case-insensitive uniqueness uses expression indexes: `CREATE UNIQUE INDEX … ON t (lower(name));`. Normalised uniqueness (Location address, Resource link) stores a normalised shadow column (`address_norm`, `link_norm`) written by Rust and indexed `UNIQUE`.

### 3.5 Immutability triggers
Fields the core says never change get a trigger:
```sql
CREATE TRIGGER tasks_original_due_immutable BEFORE UPDATE OF original_due_date ON tasks
WHEN NEW.original_due_date IS NOT OLD.original_due_date
BEGIN SELECT RAISE(ABORT, 'T6: original_due_date is immutable'); END;
```
Same pattern for: `assignments.original_due` (AG1), `user_settings.app_started_at` (US1), `change_log` / `api_calls` (no UPDATE at all: CH1, AC1), completed `finance_transactions` money/accounts/type/dates (FT9).

## 4. Primary schema (DDL)

### 4.1 Primitives
```sql
CREATE TABLE locations (
  META,
  name         TEXT NOT NULL CHECK (length(trim(name)) > 0),
  address      TEXT NOT NULL CHECK (length(trim(address)) > 0),
  address_norm TEXT NOT NULL,
  unit         TEXT CHECK (unit IS NULL OR length(trim(unit)) > 0),
  unit_norm    TEXT,
  lat TEXT, lon TEXT,
  CHECK ((lat IS NULL) = (lon IS NULL)),
  CHECK (lat IS NULL OR (CAST(lat AS REAL) BETWEEN -90 AND 90 AND CAST(lon AS REAL) BETWEEN -180 AND 180))
) STRICT;
CREATE UNIQUE INDEX locations_addr_unit ON locations (address_norm, ifnull(unit_norm, ''));   -- LO1
CREATE UNIQUE INDEX locations_name ON locations (lower(name));                                -- LO2

CREATE TABLE tags (META, name TEXT NOT NULL CHECK (length(trim(name)) > 0)) STRICT;
CREATE UNIQUE INDEX tags_name ON tags (lower(name));                                          -- TG1

CREATE TABLE contacts (
  META,
  name  TEXT NOT NULL CHECK (length(trim(name)) > 0),
  email TEXT,
  phone_no TEXT,
  phone_availability TEXT,
  CHECK ((phone_no IS NULL) = (phone_availability IS NULL))                                    -- C1
) STRICT;
CREATE UNIQUE INDEX contacts_name  ON contacts (lower(name));                                 -- C2
CREATE UNIQUE INDEX contacts_email ON contacts (lower(email)) WHERE email IS NOT NULL;        -- C3
CREATE UNIQUE INDEX contacts_phone ON contacts (phone_no)     WHERE phone_no IS NOT NULL;     -- C4

CREATE TABLE resources (
  META,
  title     TEXT NOT NULL CHECK (length(trim(title)) > 0),
  link      TEXT NOT NULL,
  link_norm TEXT NOT NULL UNIQUE,                                                              -- RS1
  expiry    TEXT CHECK (expiry IS NULL OR date(expiry) IS expiry)
) STRICT;
```

### 4.2 Tasks
```sql
CREATE TABLE tasks (
  META,
  title             TEXT NOT NULL CHECK (length(trim(title)) > 0),
  description       TEXT CHECK (description IS NULL OR length(trim(description)) > 0),
  status            TEXT NOT NULL CHECK (status IN ('Todo','InProgress','Waiting','Done','Cancelled')),
  review_date       TEXT CHECK (review_date IS NULL OR date(review_date) IS review_date),
  due_date          TEXT NOT NULL,
  original_due_date TEXT NOT NULL,
  estimate          TEXT,
  last_reviewed_at  INTEGER,
  tz                TEXT NOT NULL,
  waiting_on        TEXT CHECK (waiting_on IS NULL OR length(trim(waiting_on)) > 0),
  reopened_from     BLOB UNIQUE REFERENCES tasks(id) ON DELETE SET NULL,                       -- T8 at most once
  available_from    TEXT,
  course_id         BLOB REFERENCES courses(id) ON DELETE SET NULL,
  assignment_id     BLOB REFERENCES assignments(id) ON DELETE SET NULL,
  started_at        INTEGER,
  completed_at      INTEGER,
  cancelled_at      INTEGER,
  series_id BLOB REFERENCES series(id) ON DELETE SET NULL, series_occurrence TEXT, series_detached INTEGER NOT NULL DEFAULT 0 CHECK (series_detached IN (0,1)),
  -- T1: status/field table
  CHECK (
    (status = 'Todo'       AND started_at IS NULL     AND completed_at IS NULL     AND cancelled_at IS NULL     AND waiting_on IS NULL) OR
    (status = 'InProgress' AND started_at IS NOT NULL AND completed_at IS NULL     AND cancelled_at IS NULL     AND waiting_on IS NULL) OR
    (status = 'Waiting'    AND started_at IS NOT NULL AND completed_at IS NULL     AND cancelled_at IS NULL     AND waiting_on IS NOT NULL) OR
    (status = 'Done'       AND started_at IS NOT NULL AND completed_at IS NOT NULL AND cancelled_at IS NULL     AND waiting_on IS NULL) OR
    (status = 'Cancelled'  AND                            completed_at IS NULL     AND cancelled_at IS NOT NULL AND waiting_on IS NULL)
  ),
  CHECK (completed_at IS NULL OR started_at <= completed_at),                                  -- T2
  CHECK (cancelled_at IS NULL OR started_at IS NULL OR started_at <= cancelled_at),            -- T2
  CHECK (review_date IS NULL OR review_date <= substr(due_date, 1, 10)),                       -- T4
  CHECK (available_from IS NULL OR available_from < due_date),                                 -- T11
  CHECK (assignment_id IS NULL OR course_id IS NOT NULL),                                      -- T10 (part)
  CHECK (series_id IS NULL OR series_occurrence IS NOT NULL),
  UNIQUE (series_id, series_occurrence)                                                        -- SE3
) STRICT;
CREATE INDEX tasks_status_due ON tasks (status, due_date) WHERE trashed_at IS NULL;
CREATE TABLE task_depends_on (owner_id BLOB NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
                              target_id BLOB NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
                              position INTEGER NOT NULL, PRIMARY KEY (owner_id, target_id),
                              CHECK (owner_id <> target_id)) STRICT;                           -- T7 (cycles: Rust)
-- task_tags, task_resources, task_locations: standard join tables (§3.3)
```

### 4.3 Events
```sql
CREATE TABLE events (
  META,
  title TEXT NOT NULL CHECK (length(trim(title)) > 0),
  description TEXT,
  status TEXT NOT NULL CHECK (status IN ('Planned','Cancelled')),
  start TEXT NOT NULL, "end" TEXT NOT NULL, tz TEXT NOT NULL,
  attended INTEGER NOT NULL DEFAULT 0 CHECK (attended IN (0,1)),
  location_id BLOB REFERENCES locations(id) ON DELETE SET NULL,
  cancelled_at INTEGER,
  series_id BLOB REFERENCES series(id) ON DELETE SET NULL, series_occurrence TEXT, series_detached INTEGER NOT NULL DEFAULT 0,
  CHECK (start < "end"),                                                                      -- E1
  CHECK (attended = 0 OR status = 'Planned'),                                                 -- E2 (time part: Rust)
  CHECK ((cancelled_at IS NOT NULL) = (status = 'Cancelled')),                                -- E3
  UNIQUE (series_id, series_occurrence)
) STRICT;
-- event_resources, event_tags
```

### 4.4 Finance
```sql
CREATE TABLE finance_institutes (
  META, title TEXT NOT NULL,
  institute_type TEXT NOT NULL CHECK (institute_type IN ('Bank','CreditUnion','Lender','CryptoExchange','Other')),
  routing_no TEXT
) STRICT;
CREATE UNIQUE INDEX finance_institutes_title ON finance_institutes (lower(title));            -- FI1
-- finance_institute_locations, _resources, _tags

CREATE TABLE finance_accounts (
  META,
  institute_id BLOB REFERENCES finance_institutes(id) ON DELETE RESTRICT,
  account_type TEXT NOT NULL CHECK (account_type IN ('Checking','Savings','CreditCard','HYSA','HSA','Loan','Cash')),
  title TEXT NOT NULL, description TEXT NOT NULL CHECK (length(trim(description)) > 0),
  account_no_last4 TEXT CHECK (account_no_last4 IS NULL OR account_no_last4 GLOB '[0-9][0-9][0-9][0-9]'),
  currency TEXT NOT NULL CHECK (length(currency) = 3),
  interest_rate TEXT,
  review_date TEXT NOT NULL, last_reviewed_at INTEGER, review_pattern TEXT CHECK (review_pattern IS NULL OR json_valid(review_pattern)),
  CHECK ((account_type = 'Cash') = (institute_id IS NULL))                                     -- FA1
) STRICT;
CREATE UNIQUE INDEX finance_accounts_title ON finance_accounts (lower(title), ifnull(institute_id, x'')); -- FA7
CREATE TABLE finance_account_opening_transactions (                                           -- FA3–FA5 (Rust checks content)
  owner_id BLOB NOT NULL REFERENCES finance_accounts(id) ON DELETE CASCADE,
  target_id BLOB NOT NULL REFERENCES finance_transactions(id) ON DELETE RESTRICT,             -- FT10
  position INTEGER NOT NULL, PRIMARY KEY (owner_id, target_id)) STRICT;
-- finance_account_resources, _tags

CREATE TABLE finance_transactions (
  META,
  transaction_type TEXT NOT NULL CHECK (transaction_type IN ('Income','Expense','Transfer')),
  status TEXT NOT NULL CHECK (status IN ('Planned','Completed','Cancelled')),
  amount TEXT NOT NULL CHECK (CAST(amount AS REAL) > 0), currency TEXT NOT NULL,               -- FT1
  amount_to TEXT CHECK (amount_to IS NULL OR CAST(amount_to AS REAL) > 0), currency_to TEXT,
  description TEXT NOT NULL CHECK (length(trim(description)) > 0),
  account_from BLOB REFERENCES finance_accounts(id) ON DELETE RESTRICT,
  account_to   BLOB REFERENCES finance_accounts(id) ON DELETE RESTRICT,
  budget_id BLOB REFERENCES finance_budgets(id) ON DELETE SET NULL,
  subscription_id BLOB REFERENCES subscriptions(id) ON DELETE SET NULL,
  reverses BLOB UNIQUE REFERENCES finance_transactions(id) ON DELETE RESTRICT,                 -- FT7 at most one, FT10
  planned_for TEXT NOT NULL, completed_at TEXT, cancelled_at INTEGER, tz TEXT NOT NULL,
  series_id BLOB REFERENCES series(id) ON DELETE SET NULL, series_occurrence TEXT, series_detached INTEGER NOT NULL DEFAULT 0,
  CHECK ((amount_to IS NULL) = (currency_to IS NULL)),
  CHECK (                                                                                     -- FT2
    (transaction_type = 'Income'   AND account_from IS NULL     AND account_to IS NOT NULL) OR
    (transaction_type = 'Expense'  AND account_from IS NOT NULL AND account_to IS NULL) OR
    (transaction_type = 'Transfer' AND account_from IS NOT NULL AND account_to IS NOT NULL AND account_from <> account_to)),
  CHECK ((completed_at IS NOT NULL) = (status = 'Completed')),                                -- FT4
  CHECK ((cancelled_at IS NOT NULL) = (status = 'Cancelled')),
  CHECK (budget_id IS NULL OR transaction_type = 'Expense'),                                  -- FT8 (part)
  CHECK (amount_to IS NULL OR transaction_type = 'Transfer'),
  UNIQUE (series_id, series_occurrence)
) STRICT;
CREATE INDEX finance_tx_account_from ON finance_transactions (account_from, status);
CREATE INDEX finance_tx_account_to   ON finance_transactions (account_to, status);
CREATE TRIGGER finance_tx_completed_frozen BEFORE UPDATE ON finance_transactions
WHEN OLD.status = 'Completed' AND (NEW.amount IS NOT OLD.amount OR NEW.currency IS NOT OLD.currency
  OR NEW.account_from IS NOT OLD.account_from OR NEW.account_to IS NOT OLD.account_to
  OR NEW.transaction_type IS NOT OLD.transaction_type OR NEW.completed_at IS NOT OLD.completed_at OR NEW.status IS NOT OLD.status)
BEGIN SELECT RAISE(ABORT, 'FT9: completed transactions are immutable; reverse instead'); END;
-- finance_transaction_tags

CREATE TABLE finance_budgets (
  META, title TEXT NOT NULL, description TEXT NOT NULL,
  amount TEXT NOT NULL CHECK (CAST(amount AS REAL) > 0), currency TEXT NOT NULL,
  start TEXT NOT NULL, "end" TEXT NOT NULL CHECK (start <= "end"),                            -- FB1
  rollover_unused INTEGER NOT NULL CHECK (rollover_unused IN (0,1)),
  rolls_into BLOB UNIQUE REFERENCES finance_budgets(id) ON DELETE SET NULL,                  -- FB3 (one predecessor)
  series_id BLOB REFERENCES series(id) ON DELETE SET NULL, series_occurrence TEXT, series_detached INTEGER NOT NULL DEFAULT 0,
  CHECK (rolls_into IS NULL OR rollover_unused = 1),                                         -- FB2 (part)
  CHECK (rolls_into IS NULL OR rolls_into <> id)
) STRICT;

CREATE TABLE subscriptions (
  META,
  account_id BLOB NOT NULL REFERENCES finance_accounts(id) ON DELETE RESTRICT,
  budget_id BLOB REFERENCES finance_budgets(id) ON DELETE SET NULL,
  status TEXT NOT NULL CHECK (status IN ('Trial','Active','Paused','Cancelled')),
  title TEXT NOT NULL, description TEXT NOT NULL,
  amount TEXT NOT NULL CHECK (CAST(amount AS REAL) > 0), currency TEXT NOT NULL,
  started_on TEXT NOT NULL, trial_end_date TEXT, next_billing_date TEXT NOT NULL,
  auto_renew INTEGER NOT NULL CHECK (auto_renew IN (0,1)),
  paused_at INTEGER, cancelled_at INTEGER,
  billing_series_id BLOB REFERENCES series(id) ON DELETE SET NULL,
  CHECK (status <> 'Trial' OR trial_end_date IS NOT NULL),                                   -- SU1
  CHECK (trial_end_date IS NULL OR trial_end_date >= started_on),
  CHECK ((paused_at IS NOT NULL) = (status = 'Paused')),                                     -- SU2
  CHECK ((cancelled_at IS NOT NULL) = (status = 'Cancelled')),
  CHECK (next_billing_date >= started_on)                                                    -- SU4
) STRICT;
-- subscription_contacts, _resources, _tags
```

### 4.5 Career
```sql
CREATE TABLE job_prospects (
  META, role_title TEXT NOT NULL, company_name TEXT NOT NULL, description TEXT NOT NULL,
  status TEXT NOT NULL CHECK (status IN ('Researching','ReadyToApply','Applied','Abandoned')),
  apply_by TEXT, available_from TEXT,
  comp_min TEXT, comp_max TEXT, comp_currency TEXT, comp_period TEXT CHECK (comp_period IS NULL OR comp_period IN ('Hourly','Annually')),
  work_mode TEXT NOT NULL CHECK (work_mode IN ('OnSite','Remote','Hybrid')),
  location_id BLOB REFERENCES locations(id) ON DELETE SET NULL,
  tz TEXT NOT NULL,                                 -- zone of the user-entered date-times (status log, apply_by)
  CHECK ((comp_min IS NULL) = (comp_max IS NULL) AND (comp_min IS NULL) = (comp_currency IS NULL) AND (comp_min IS NULL) = (comp_period IS NULL)),
  CHECK (comp_min IS NULL OR CAST(comp_min AS REAL) <= CAST(comp_max AS REAL)),             -- R1, JP2 (single currency column)
  CHECK (work_mode = 'Remote' OR location_id IS NOT NULL),                                  -- JP1
  CHECK (available_from IS NULL OR apply_by IS NULL OR available_from < apply_by)           -- JP5
) STRICT;
CREATE TABLE job_prospect_status_log (
  prospect_id BLOB NOT NULL REFERENCES job_prospects(id) ON DELETE CASCADE,
  seq INTEGER NOT NULL, status TEXT NOT NULL, "on" TEXT NOT NULL,
  PRIMARY KEY (prospect_id, seq)) STRICT;                                                    -- JP4 ordering: Rust
-- job_prospect_contacts, _resources, _tags

CREATE TABLE job_applications (
  META,
  job_prospect_id BLOB NOT NULL REFERENCES job_prospects(id) ON DELETE RESTRICT,
  application_status TEXT NOT NULL CHECK (application_status IN
    ('Applied','Screening','Interviewing','Offer','Accepted','Declined','Rejected','Withdrawn')),
  application_form TEXT NOT NULL CHECK (length(trim(application_form)) > 0),               -- JA7
  applied_at TEXT NOT NULL, last_feedback_date TEXT, response_required_by TEXT, tz TEXT NOT NULL,
  CHECK (response_required_by IS NULL OR application_status IN ('Interviewing','Offer'))   -- JA5
) STRICT;
CREATE UNIQUE INDEX JA1 ON job_applications (job_prospect_id)
  WHERE application_status IN ('Applied','Screening','Interviewing','Offer') AND trashed_at IS NULL; -- JA1
CREATE TABLE job_application_status_log (
  application_id BLOB NOT NULL REFERENCES job_applications(id) ON DELETE CASCADE,
  seq INTEGER NOT NULL, status TEXT NOT NULL, "on" TEXT NOT NULL,
  PRIMARY KEY (application_id, seq)) STRICT;                                                 -- JA3: Rust
-- job_application_tags

CREATE TABLE job_positions (
  META,
  job_application_id BLOB NOT NULL REFERENCES job_applications(id) ON DELETE RESTRICT, -- JA6; unique index JPo1
  title TEXT NOT NULL, start TEXT NOT NULL, "end" TEXT,
  compensation TEXT NOT NULL CHECK (CAST(compensation AS REAL) > 0), currency TEXT NOT NULL,
  pay_period TEXT NOT NULL CHECK (pay_period IN ('Hourly','Annually')),
  weekly_hours TEXT NOT NULL CHECK (CAST(weekly_hours AS REAL) > 0 AND CAST(weekly_hours AS REAL) <= 168), -- JPo3
  work_mode TEXT NOT NULL CHECK (work_mode IN ('OnSite','Remote','Hybrid')),
  location_id BLOB REFERENCES locations(id) ON DELETE SET NULL,
  CHECK ("end" IS NULL OR start < "end"),                                                    -- JPo2
  CHECK (work_mode = 'Remote' OR location_id IS NOT NULL)                                   -- JPo4
) STRICT;
-- job_position_resources, _contacts, _tags
```

### 4.6 Nutrition, Wikis
```sql
CREATE TABLE recipes (
  META, title TEXT NOT NULL, description TEXT NOT NULL,
  prep_time_mins INTEGER NOT NULL CHECK (prep_time_mins >= 0),
  cook_time_mins INTEGER NOT NULL CHECK (cook_time_mins >= 0),
  servings INTEGER NOT NULL CHECK (servings BETWEEN 1 AND 255)                               -- RE1
) STRICT;
CREATE UNIQUE INDEX recipes_title ON recipes (lower(title));                                -- RE2
CREATE TABLE recipe_ingredients (
  recipe_id BLOB NOT NULL REFERENCES recipes(id) ON DELETE CASCADE, position INTEGER NOT NULL,
  name TEXT NOT NULL, quantity TEXT, unit TEXT, is_optional INTEGER NOT NULL CHECK (is_optional IN (0,1)),
  CHECK (quantity IS NULL OR CAST(quantity AS REAL) > 0), CHECK (unit IS NULL OR quantity IS NOT NULL), -- IN1
  PRIMARY KEY (recipe_id, position)) STRICT;
CREATE UNIQUE INDEX recipe_ingredients_name ON recipe_ingredients (recipe_id, lower(name));  -- RE3
CREATE TABLE recipe_instructions (recipe_id BLOB NOT NULL REFERENCES recipes(id) ON DELETE CASCADE,
  position INTEGER NOT NULL, text TEXT NOT NULL CHECK (length(trim(text)) > 0), PRIMARY KEY (recipe_id, position)) STRICT;
-- recipe_resources, _tags.  RE1 non-empty lists: Rust.

CREATE TABLE wikis (META, title TEXT NOT NULL, notes TEXT NOT NULL CHECK (length(trim(notes)) > 0)) STRICT;
CREATE UNIQUE INDEX wikis_title ON wikis (lower(title));                                    -- WI1
-- wiki_resources, _tags
```

### 4.7 Checklists
```sql
CREATE TABLE checklists (META, title TEXT NOT NULL) STRICT;
CREATE UNIQUE INDEX checklists_title ON checklists (lower(title));                          -- CL2
CREATE TABLE checklist_steps (checklist_id BLOB NOT NULL REFERENCES checklists(id) ON DELETE CASCADE,
  position INTEGER NOT NULL, title TEXT NOT NULL, duration_to_next_step TEXT,
  PRIMARY KEY (checklist_id, position)) STRICT;                                              -- CL1 last-step rule: Rust
CREATE TABLE checklist_runs (
  META,
  checklist_id BLOB NOT NULL REFERENCES checklists(id) ON DELETE RESTRICT,
  status TEXT NOT NULL CHECK (status IN ('InProgress','Completed','Abandoned')),
  steps_snapshot TEXT NOT NULL CHECK (json_valid(steps_snapshot) AND json_array_length(steps_snapshot) > 0),
  started_at INTEGER NOT NULL, completed_at INTEGER, abandoned_at INTEGER,
  CHECK ((completed_at IS NOT NULL) = (status = 'Completed')),                               -- CR3
  CHECK ((abandoned_at IS NOT NULL) = (status = 'Abandoned'))
) STRICT;
CREATE TABLE checklist_run_checks (run_id BLOB NOT NULL REFERENCES checklist_runs(id) ON DELETE CASCADE,
  position INTEGER NOT NULL, checked_at INTEGER, PRIMARY KEY (run_id, position)) STRICT;      -- CR1, CR2: Rust
-- checklist_tags
```

### 4.8 Inventory
```sql
CREATE TABLE assets (META, title TEXT NOT NULL, description TEXT NOT NULL,
  location_id BLOB REFERENCES locations(id) ON DELETE SET NULL) STRICT;
CREATE UNIQUE INDEX assets_title ON assets (lower(title));                                  -- AS1
CREATE TABLE documents (META, title TEXT NOT NULL, received TEXT NOT NULL, expires TEXT,
  asset_id BLOB REFERENCES assets(id) ON DELETE SET NULL,
  CHECK (expires IS NULL OR expires > received)) STRICT;                                     -- DO1
CREATE TABLE lent_items (
  META, title TEXT NOT NULL, description TEXT NOT NULL,
  direction TEXT NOT NULL CHECK (direction IN ('LentOut','Borrowed')),
  contact_id BLOB NOT NULL REFERENCES contacts(id) ON DELETE RESTRICT,
  asset_id BLOB REFERENCES assets(id) ON DELETE SET NULL,
  checked_out_at TEXT NOT NULL, due_date TEXT, returned_at TEXT, tz TEXT NOT NULL,
  CHECK (due_date IS NULL OR due_date > checked_out_at),                                    -- LI1
  CHECK (returned_at IS NULL OR returned_at >= checked_out_at)
) STRICT;
CREATE UNIQUE INDEX lent_items_asset_out ON lent_items (asset_id)
  WHERE direction = 'LentOut' AND returned_at IS NULL AND asset_id IS NOT NULL AND trashed_at IS NULL; -- LI2
-- asset/document/lent_item _resources, _tags
```

### 4.9 College
```sql
CREATE TABLE courses (META, code TEXT NOT NULL, title TEXT NOT NULL, term TEXT NOT NULL,
  start TEXT NOT NULL, "end" TEXT NOT NULL CHECK (start <= "end"), syllabus TEXT,
  location_id BLOB REFERENCES locations(id) ON DELETE SET NULL) STRICT;                      -- CO1
CREATE UNIQUE INDEX courses_code_term ON courses (lower(code), lower(term));                -- CO2
-- course_instructors (target → contacts, CO4), course_resources, course_tags

CREATE TABLE course_sessions (
  META, course_id BLOB NOT NULL REFERENCES courses(id) ON DELETE RESTRICT,
  kind TEXT NOT NULL CHECK (kind IN ('Lecture','Lab','Tutorial','Seminar','Exam','OfficeHours','Other')),
  title TEXT, status TEXT NOT NULL CHECK (status IN ('Scheduled','Cancelled')),
  start TEXT NOT NULL, "end" TEXT NOT NULL, tz TEXT NOT NULL,
  attended INTEGER NOT NULL DEFAULT 0 CHECK (attended IN (0,1)),
  location_id BLOB REFERENCES locations(id) ON DELETE SET NULL, notes TEXT, cancelled_at INTEGER,
  series_id BLOB REFERENCES series(id) ON DELETE SET NULL, series_occurrence TEXT, series_detached INTEGER NOT NULL DEFAULT 0,
  CHECK (start < "end"),                                                                     -- CS1 (course range: Rust)
  CHECK ((cancelled_at IS NOT NULL) = (status = 'Cancelled')),                               -- CS3
  CHECK (attended = 0 OR status = 'Scheduled'),
  UNIQUE (series_id, series_occurrence)
) STRICT;

CREATE TABLE assignments (
  META, course_id BLOB NOT NULL REFERENCES courses(id) ON DELETE RESTRICT,
  title TEXT NOT NULL, instructions TEXT,
  status TEXT NOT NULL CHECK (status IN ('Pending','Submitted','Excused')),
  opens_at TEXT NOT NULL, due TEXT NOT NULL, original_due TEXT NOT NULL, tz TEXT NOT NULL,
  weight TEXT CHECK (weight IS NULL OR CAST(weight AS REAL) BETWEEN 0 AND 100),
  submitted_at INTEGER, excused_at INTEGER,
  grade TEXT CHECK (grade IS NULL OR CAST(grade AS REAL) >= 0),
  series_id BLOB REFERENCES series(id) ON DELETE SET NULL, series_occurrence TEXT, series_detached INTEGER NOT NULL DEFAULT 0,
  CHECK (opens_at < due),                                                                    -- AG1
  CHECK ((submitted_at IS NOT NULL) = (status = 'Submitted')),                               -- AG2
  CHECK ((excused_at IS NOT NULL) = (status = 'Excused')),
  CHECK (grade IS NULL OR status = 'Submitted'),                                             -- AG4
  UNIQUE (series_id, series_occurrence)
) STRICT;                                                                                    -- AG5 sum ≤ 100: Rust

CREATE TABLE course_requirements (
  META, course_id BLOB NOT NULL REFERENCES courses(id) ON DELETE RESTRICT,
  kind TEXT NOT NULL CHECK (kind IN ('Book','Material','Software','Equipment','Other')),
  title TEXT NOT NULL, details TEXT, required INTEGER NOT NULL CHECK (required IN (0,1)),
  status TEXT NOT NULL CHECK (status IN ('Needed','Acquired','NotNeeded')),
  acquired_at INTEGER, asset_id BLOB REFERENCES assets(id) ON DELETE SET NULL,
  CHECK ((acquired_at IS NOT NULL) = (status = 'Acquired')),                                 -- CRQ1
  CHECK (asset_id IS NULL OR status = 'Acquired')
) STRICT;
```

Tasks gain the course links in the same migration: `ALTER TABLE tasks ADD COLUMN course_id … ON DELETE SET NULL`, `assignment_id … ON DELETE SET NULL`. ALTER TABLE can't add CHECKs, so **T10** is a `BEFORE INSERT`/`BEFORE UPDATE OF course_id, assignment_id` trigger pair (`RAISE(ABORT,'T10: …')`), backed by the same check in `save_task`. **AG1** `original_due` immutability is a trigger; **AG5** (weights ≤ 100 per course, re-checked on restore) and **CO3** (sessions inside new course dates) are checked in Rust.

### 4.10 User settings, auth, modes, UI state
```sql
CREATE TABLE user_settings (META,
  singleton INTEGER NOT NULL DEFAULT 1 UNIQUE CHECK (singleton = 1),
  app_started_at INTEGER NOT NULL CHECK (app_started_at <= created_at),                      -- US1
  home_tz TEXT NOT NULL, active_hours TEXT NOT NULL,
  CHECK (archived_at IS NULL AND trashed_at IS NULL)) STRICT;                                -- US3
CREATE TABLE settings_overrides (settings_id BLOB NOT NULL REFERENCES user_settings(id) ON DELETE CASCADE,
  period_start INTEGER NOT NULL, period_end INTEGER NOT NULL, home_tz TEXT, active_hours TEXT,
  CHECK (period_start <= period_end), CHECK (home_tz IS NOT NULL OR active_hours IS NOT NULL), -- US2 (overlap: Rust)
  PRIMARY KEY (settings_id, period_start)) STRICT;

CREATE TABLE auth_config (META,                -- unique index AU1 on singleton; delete trigger AU1; CHECK AU5 ties all totp_* columns together
  singleton INTEGER NOT NULL DEFAULT 1 CHECK (singleton = 1),
  username TEXT NOT NULL, password_hash TEXT NOT NULL CHECK (password_hash LIKE '$argon2id$%'),
  kek_salt BLOB NOT NULL CHECK (length(kek_salt) = 16),
  data_key_ciphertext BLOB NOT NULL, data_key_nonce BLOB NOT NULL CHECK (length(data_key_nonce) = 24), data_key_version INTEGER NOT NULL,
  totp_secret_ciphertext BLOB, totp_secret_nonce BLOB, totp_key_version INTEGER,
  totp_digits INTEGER, totp_period_secs INTEGER, totp_enabled_at INTEGER, totp_last_used_step INTEGER,
  failed_attempts INTEGER NOT NULL DEFAULT 0, locked_until INTEGER,
  password_changed_at INTEGER NOT NULL, auto_lock_after TEXT,
  CHECK ((totp_secret_ciphertext IS NULL) = (totp_enabled_at IS NULL)),
  CHECK (archived_at IS NULL AND trashed_at IS NULL)) STRICT;                                -- AU1
CREATE TABLE recovery_codes (auth_id BLOB NOT NULL REFERENCES auth_config(id) ON DELETE CASCADE,
  position INTEGER NOT NULL, hash TEXT NOT NULL, used_at INTEGER, PRIMARY KEY (auth_id, position)) STRICT;

CREATE TABLE modes (META, name TEXT NOT NULL, pause_jobs_of_disabled INTEGER NOT NULL DEFAULT 1,
  is_active INTEGER NOT NULL DEFAULT 0 CHECK (is_active IN (0,1)), sort_order INTEGER NOT NULL) STRICT;
CREATE UNIQUE INDEX MD3 ON modes (lower(name));                                             -- MD3
CREATE UNIQUE INDEX MD1_one_active ON modes (is_active) WHERE is_active = 1;              -- MD1
CREATE TABLE mode_modules (mode_id BLOB NOT NULL REFERENCES modes(id) ON DELETE CASCADE,
  module TEXT NOT NULL CHECK (module IN ('Tasks','Events','Finance','Career','College','Nutrition','Wikis','Checklists','Inventory','Feeds','Account')),
  PRIMARY KEY (mode_id, module)) STRICT;                                                     -- MD2: Rust

-- Also enforced: active mode must be Live (CHECK MD1) and can't be purged (trigger MD1);
-- app_started_at immutable (trigger US1); user_settings can't be purged (trigger US3).
CREATE TABLE ui_state (singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
  state TEXT NOT NULL CHECK (json_valid(state)), updated_at INTEGER NOT NULL) STRICT;
```

### 4.11 Recurrence
```sql
CREATE TABLE series (
  META,
  target TEXT NOT NULL CHECK (target IN ('Task','Event','CourseSession','Assignment','Transaction','Budget','ChecklistRun')),
  parent_id BLOB,                                   -- polymorphic (course/subscription/checklist); integrity in Rust
  template TEXT NOT NULL CHECK (json_valid(template)),
  offsets  TEXT NOT NULL CHECK (json_valid(offsets)),
  pattern  TEXT NOT NULL CHECK (json_valid(pattern)),
  anchor TEXT NOT NULL, tz TEXT NOT NULL,
  end_kind TEXT NOT NULL CHECK (end_kind IN ('Never','Until','Count')),
  end_until TEXT, end_count INTEGER CHECK (end_count IS NULL OR end_count >= 1),            -- SE1
  mode TEXT NOT NULL DEFAULT 'Schedule' CHECK (mode IN ('Schedule','Completion')),
  horizon TEXT NOT NULL, generated_until TEXT NOT NULL, stopped_at TEXT,
  CHECK ((end_kind = 'Until') = (end_until IS NOT NULL)),
  CHECK ((end_kind = 'Count') = (end_count IS NOT NULL)),
  CHECK (end_until IS NULL OR end_until >= substr(anchor, 1, 10)),
  CHECK (mode = 'Schedule' OR target = 'Task')                                               -- SE2
) STRICT;
CREATE TABLE series_skipped (series_id BLOB NOT NULL REFERENCES series(id) ON DELETE CASCADE,
  occurrence TEXT NOT NULL, PRIMARY KEY (series_id, occurrence)) STRICT;                     -- SE4
-- All seven targets are implemented (Task/Event: 0014; CourseSession, Assignment, Transaction, Budget: 0015;
-- ChecklistRun instances are tasks). Generated instances go through each module's create path and are logged
-- as `generate` (G4). edit_future updates Task/Event/ChecklistRun instances in place and replaces the others.
-- Task and Event link columns (migration 0014): `ALTER TABLE tasks/events ADD COLUMN series_id …
-- ON DELETE SET NULL, series_occurrence, series_detached`, with partial unique indexes SE3_tasks / SE3_events on
-- (series_id, series_occurrence) WHERE series_id IS NOT NULL. Purging an instance records its date in
-- series_skipped inside the purge savepoint. An instance saved with changed template fields is marked detached.
```

### 4.12 Integrations
```sql
CREATE TABLE integrations (META,
  provider TEXT NOT NULL, name TEXT NOT NULL, base_url TEXT NOT NULL,
  auth TEXT NOT NULL CHECK (json_valid(auth)), enabled INTEGER NOT NULL CHECK (enabled IN (0,1)),
  quota TEXT CHECK (quota IS NULL OR json_valid(quota)), notes TEXT) STRICT;
CREATE UNIQUE INDEX integrations_name ON integrations (lower(name));                        -- IG1

CREATE TABLE credentials (META,
  integration_id BLOB NOT NULL REFERENCES integrations(id) ON DELETE RESTRICT,
  label TEXT NOT NULL, kind TEXT NOT NULL CHECK (json_valid(kind)),
  secret_ciphertext BLOB NOT NULL, secret_nonce BLOB NOT NULL CHECK (length(secret_nonce) = 24), secret_key_version INTEGER NOT NULL,
  fingerprint TEXT NOT NULL CHECK (length(fingerprint) BETWEEN 1 AND 8),
  status TEXT NOT NULL CHECK (status IN ('Active','Expired','Revoked')),
  is_default INTEGER NOT NULL DEFAULT 0 CHECK (is_default IN (0,1)),
  expires_at INTEGER, rotated_at INTEGER, revoked_at INTEGER, last_used_at INTEGER, last_verified_at INTEGER,
  CHECK ((revoked_at IS NOT NULL) = (status = 'Revoked'))) STRICT;                           -- CD1
CREATE UNIQUE INDEX credentials_one_default ON credentials (integration_id)
  WHERE is_default = 1 AND status = 'Active' AND trashed_at IS NULL;                         -- CD3

CREATE TABLE api_calls (                            -- append-only (AC1); no META
  id BLOB PRIMARY KEY CHECK (length(id) = 16), at INTEGER NOT NULL,
  integration_id BLOB NOT NULL REFERENCES integrations(id) ON DELETE RESTRICT,
  credential_id BLOB REFERENCES credentials(id) ON DELETE SET NULL,
  job TEXT NOT NULL, method TEXT NOT NULL, endpoint TEXT NOT NULL,
  status INTEGER, latency_ms INTEGER NOT NULL, response_bytes INTEGER NOT NULL,
  records_changed INTEGER NOT NULL, rate_remaining INTEGER, error TEXT) STRICT;
CREATE INDEX api_calls_at ON api_calls (at);
CREATE TRIGGER api_calls_no_update BEFORE UPDATE ON api_calls BEGIN SELECT RAISE(ABORT, 'AC1: append-only'); END;
CREATE TABLE api_call_daily (day TEXT NOT NULL, integration_id BLOB NOT NULL, job TEXT NOT NULL, endpoint TEXT NOT NULL,
  calls INTEGER NOT NULL, errors INTEGER NOT NULL, bytes INTEGER NOT NULL, records_changed INTEGER NOT NULL,
  p50_ms INTEGER NOT NULL, p95_ms INTEGER NOT NULL, PRIMARY KEY (day, integration_id, job, endpoint)) STRICT; -- AC3

CREATE TABLE fetch_jobs (META, name TEXT NOT NULL UNIQUE,
  integration_id BLOB NOT NULL REFERENCES integrations(id) ON DELETE RESTRICT,
  module TEXT NOT NULL, trigger TEXT NOT NULL CHECK (json_valid(trigger)),
  enabled INTEGER NOT NULL CHECK (enabled IN (0,1)),
  next_run_at INTEGER, last_run_at INTEGER, last_outcome TEXT, consecutive_failures INTEGER NOT NULL DEFAULT 0) STRICT;
```

### 4.13 Feeds
Fetched (cache) tables carry `SourceRef` columns (§3.3) instead of `META` and are not in the change log.
```sql
CREATE TABLE f1_weekends (id BLOB PRIMARY KEY, SOURCE, season INTEGER NOT NULL, round INTEGER NOT NULL,
  name TEXT NOT NULL, circuit TEXT NOT NULL, country TEXT NOT NULL,
  status TEXT NOT NULL CHECK (status IN ('Scheduled','Cancelled')), UNIQUE (season, round)) STRICT;   -- F1-1
CREATE TABLE f1_sessions (weekend_id BLOB NOT NULL REFERENCES f1_weekends(id) ON DELETE CASCADE,
  kind TEXT NOT NULL CHECK (kind IN ('Practice1','Practice2','Practice3','SprintQualifying','Sprint','Qualifying','Race')),
  start INTEGER NOT NULL, "end" INTEGER, PRIMARY KEY (weekend_id, kind)) STRICT;

CREATE TABLE soccer_teams (id BLOB PRIMARY KEY, SOURCE, name TEXT NOT NULL, short_name TEXT,
  country TEXT NOT NULL, kind TEXT NOT NULL CHECK (kind IN ('Club','National'))) STRICT;
CREATE TABLE soccer_competitions (id BLOB PRIMARY KEY, SOURCE, name TEXT NOT NULL, country TEXT,
  kind TEXT NOT NULL CHECK (kind IN ('League','Cup','International','Friendly'))) STRICT;
CREATE TABLE soccer_matches (id BLOB PRIMARY KEY, SOURCE,
  competition_id BLOB NOT NULL REFERENCES soccer_competitions(id),
  season TEXT NOT NULL, stage TEXT, is_final INTEGER NOT NULL CHECK (is_final IN (0,1)),
  home_team_id BLOB NOT NULL REFERENCES soccer_teams(id), away_team_id BLOB NOT NULL REFERENCES soccer_teams(id),
  kickoff INTEGER NOT NULL, venue TEXT,
  status TEXT NOT NULL CHECK (status IN ('Scheduled','Live','HalfTime','FullTime','Postponed','Cancelled','Abandoned')),
  score_home INTEGER, score_away INTEGER, pens_home INTEGER, pens_away INTEGER, minute INTEGER,
  lineups TEXT CHECK (lineups IS NULL OR json_valid(lineups)), lineups_fetched_at INTEGER,
  CHECK (home_team_id <> away_team_id),                                                      -- M1
  CHECK ((score_home IS NOT NULL) = (status IN ('Live','HalfTime','FullTime','Abandoned'))), -- M2
  CHECK ((score_home IS NULL) = (score_away IS NULL)),
  CHECK (minute IS NULL OR status IN ('Live','HalfTime'))) STRICT;
CREATE INDEX soccer_matches_kickoff ON soccer_matches (kickoff);
CREATE TABLE soccer_match_tracked_by (match_id BLOB NOT NULL REFERENCES soccer_matches(id) ON DELETE CASCADE,
  list_kind TEXT NOT NULL CHECK (list_kind IN ('Favourite','England','Europe','National')),
  PRIMARY KEY (match_id, list_kind)) STRICT;                                                 -- M4: Rust drops untracked

CREATE TABLE tracking_lists (META, kind TEXT NOT NULL UNIQUE CHECK (kind IN ('Favourite','England','Europe','National')),
  include_cup_finals INTEGER NOT NULL DEFAULT 1) STRICT;                                     -- TL1
CREATE TABLE tracking_list_teams (list_id BLOB NOT NULL REFERENCES tracking_lists(id) ON DELETE CASCADE,
  provider_team_id TEXT NOT NULL, name TEXT NOT NULL, kind TEXT NOT NULL CHECK (kind IN ('Club','National')),
  PRIMARY KEY (list_id, provider_team_id)) STRICT;                                           -- TL4 (TL3, Favourite=1: Rust)
CREATE TABLE tracking_list_competitions (list_id BLOB NOT NULL REFERENCES tracking_lists(id) ON DELETE CASCADE,
  provider_competition_id TEXT NOT NULL, name TEXT NOT NULL,
  rule TEXT NOT NULL CHECK (rule IN ('AnyListTeam','BothListTeams')),
  PRIMARY KEY (list_id, provider_competition_id)) STRICT;

CREATE TABLE films (id BLOB PRIMARY KEY, SOURCE, imdb_id TEXT NOT NULL UNIQUE CHECK (imdb_id GLOB 'tt[0-9][0-9][0-9][0-9][0-9][0-9][0-9]*'),
  title TEXT NOT NULL, year INTEGER, runtime_mins INTEGER, genres TEXT NOT NULL CHECK (json_valid(genres)),
  poster TEXT, imdb_rating TEXT) STRICT;
CREATE TABLE film_entries (META, imdb_id TEXT NOT NULL UNIQUE,                               -- FE1
  status TEXT NOT NULL CHECK (status IN ('Watchlist','Watched')), added_at INTEGER NOT NULL,
  my_rating INTEGER CHECK (my_rating IS NULL OR my_rating BETWEEN 1 AND 10), notes TEXT) STRICT;   -- FE3
CREATE TABLE film_viewings (entry_id BLOB NOT NULL REFERENCES film_entries(id) ON DELETE CASCADE,
  seq INTEGER NOT NULL, "on" TEXT NOT NULL, rating INTEGER CHECK (rating IS NULL OR rating BETWEEN 1 AND 10),
  PRIMARY KEY (entry_id, seq)) STRICT;                                                       -- FE2: Rust
-- film_entry_tags

CREATE TABLE weather_locations (META, location_id BLOB NOT NULL REFERENCES locations(id) ON DELETE RESTRICT,
  is_primary INTEGER NOT NULL DEFAULT 0 CHECK (is_primary IN (0,1))) STRICT;
CREATE UNIQUE INDEX weather_locations_primary ON weather_locations (is_primary) WHERE is_primary = 1 AND trashed_at IS NULL; -- W2
CREATE TABLE weather_hourly (weather_location_id BLOB NOT NULL REFERENCES weather_locations(id) ON DELETE CASCADE,
  hour INTEGER NOT NULL, temperature_c TEXT NOT NULL, precipitation_probability TEXT NOT NULL, precipitation_mm TEXT NOT NULL,
  issued_at INTEGER NOT NULL, source_api_call_id BLOB NOT NULL,
  sky TEXT CHECK (sky IN ('Clear','PartlyCloudy','Cloudy','Fog','Drizzle','Rain','Sleet','Snow','Thunderstorm')),
  apparent_c TEXT, humidity TEXT, wind_kmh TEXT,                                            -- nullable (migration 0018)
  PRIMARY KEY (weather_location_id, hour)) STRICT;                                          -- W1 (freeze past hours: Rust)
CREATE TABLE weather_sun (weather_location_id BLOB NOT NULL REFERENCES weather_locations(id) ON DELETE CASCADE,
  date TEXT NOT NULL, sunrise INTEGER NOT NULL, sunset INTEGER NOT NULL, PRIMARY KEY (weather_location_id, date)) STRICT;
CREATE TABLE weather_spells (weather_location_id BLOB NOT NULL REFERENCES weather_locations(id) ON DELETE CASCADE,
  starts_at INTEGER NOT NULL, ends_at INTEGER, peak_rate_mm_h TEXT NOT NULL,
  peak_intensity TEXT NOT NULL CHECK (peak_intensity IN ('Light','Moderate','Heavy','Violent')),
  forecast INTEGER NOT NULL CHECK (forecast IN (0,1)),
  CHECK (ends_at IS NULL OR starts_at < ends_at), PRIMARY KEY (weather_location_id, starts_at)) STRICT; -- W3 overlap: Rust
```
(`SOURCE` = the four `SourceRef` columns + their `UNIQUE`.)

### 4.14 Change log, sessions, tombstones, view log
```sql
CREATE TABLE app_sessions (id BLOB PRIMARY KEY, started_at INTEGER NOT NULL, ended_at INTEGER,
  surface TEXT NOT NULL CHECK (surface IN ('Terminal','DesktopWindow')),
  CHECK (ended_at IS NULL OR ended_at >= started_at)) STRICT;

CREATE TABLE change_log (
  seq INTEGER PRIMARY KEY,                          -- rowid alias, monotonic (CH2)
  at INTEGER NOT NULL,
  record_type TEXT NOT NULL, record_id BLOB NOT NULL, action TEXT NOT NULL,
  before TEXT CHECK (before IS NULL OR json_valid(before)),
  after  TEXT CHECK (after  IS NULL OR json_valid(after)),
  session_id BLOB REFERENCES app_sessions(id) ON DELETE SET NULL,
  effective_tz TEXT NOT NULL) STRICT;
CREATE INDEX change_log_record ON change_log (record_type, record_id, seq);
CREATE INDEX change_log_at ON change_log (at);
CREATE TRIGGER change_log_no_update BEFORE UPDATE ON change_log BEGIN SELECT RAISE(ABORT, 'CH1: append-only'); END;
CREATE TRIGGER change_log_at_monotonic BEFORE INSERT ON change_log
WHEN NEW.at < (SELECT max(at) FROM change_log)
BEGIN SELECT RAISE(ABORT, 'CH2: at must not decrease'); END;
-- DELETE is allowed only by purge (CH3); the store sets a connection flag checked by a trigger:
CREATE TABLE _purge_guard (active INTEGER NOT NULL) STRICT;   -- one row, set to 1 inside purge transactions
CREATE TRIGGER change_log_delete_only_in_purge BEFORE DELETE ON change_log
WHEN (SELECT active FROM _purge_guard) IS NOT 1
BEGIN SELECT RAISE(ABORT, 'CH3: change_log rows are deleted only by purge'); END;

CREATE TABLE purged_tombstones (record_type TEXT NOT NULL, record_id BLOB NOT NULL, purged_at INTEGER NOT NULL,
  synced INTEGER NOT NULL DEFAULT 0, PRIMARY KEY (record_type, record_id)) STRICT;

CREATE TABLE ui_view_log (at INTEGER NOT NULL, session_id BLOB, module TEXT NOT NULL, view TEXT NOT NULL,
  record_type TEXT, record_id BLOB) STRICT;          -- "fetched but never opened" insight (11.3); kept 365 days
```
- `before`/`after` hold **changed fields only** (header fields flattened to the top level), as the serde JSON of the core types: timestamps RFC 3339, decimals as strings, ids as UUID strings. Secrets never appear (CD4): credential entries carry `fingerprint` only.
- `log_cooked` and other "log-only" actions insert a change-log row with no record update.

## 5. Migrations
- Tool: **sqlx's migrator** (`sqlx::migrate!`, files `crates/idazmahai-store/migrations/NNNN_name.sql`, applied in order and checksummed in `_sqlx_migrations`). The same files build the compile-time schema used by the `query!` macros (Q-004).
- Migrations that only add tables, columns, indexes or triggers run as-is. One that must rebuild a table follows SQLite's 12-step recipe: `PRAGMA foreign_keys = OFF` → migrate → `PRAGMA foreign_key_check` (must return no rows) → `foreign_keys = ON` (to be added with the first such migration).
- Migrations are forward-only. Before migrating, the app writes a `VACUUM INTO backups/pre-V<n>.db` snapshot.
- Every migration has a test that applies it to the previous schema with fixture data and checks invariants (see `04-testing.md` §5).

## 6. Analytics (DuckDB)

### 6.1 Setup
```sql
INSTALL sqlite; LOAD sqlite;
ATTACH '<data>/idazmahai.db' AS db (TYPE sqlite, READ_ONLY);
```
Start with **direct attach** (no copy). Switch a heavy view to an incremental materialised table only when a query exceeds 500 ms on real data.

### 6.2 Helper macros
```sql
CREATE MACRO ts(us)       AS to_timestamp(us / 1e6);                      -- Timestamp → TIMESTAMPTZ
CREATE MACRO uuid_of(b)   AS lower(hex(b));                               -- BLOB id → text
CREATE MACRO dt(s)        AS strptime(s, '%Y-%m-%dT%H:%M:%S');            -- civil DateTime
CREATE MACRO dec(s)       AS CAST(s AS DECIMAL(38,10));
CREATE MACRO local(us, tz) AS timezone(tz, ts(us));                       -- local wall time for hour-of-day
```

### 6.3 Core views
```sql
-- Every task with its due instant and the status it had when trashed
CREATE VIEW task_facts AS
SELECT t.id, t.status,
       ts(t.created_at) AS created, ts(t.started_at) AS started,
       ts(t.completed_at) AS completed, ts(t.cancelled_at) AS cancelled,
       timezone(t.tz, dt(t.due_date)) AS due_at, timezone(t.tz, dt(t.original_due_date)) AS original_due_at,
       t.trashed_at IS NOT NULL AS trashed,
       (SELECT json_extract_string(c.before, '$.status') FROM db.change_log c
         WHERE c.record_type = 'Task' AND c.record_id = t.id AND c.action = 'trash'
         ORDER BY c.seq DESC LIMIT 1) AS status_when_trashed
FROM db.tasks t;

-- Completion rate (core Tasks → Productivity queries); returns both variants
CREATE MACRO completion_rate(w_start, w_end, baseline, due_ref, within_pct, cancelled_policy) AS TABLE
WITH pop AS (
  SELECT *,
    CASE WHEN due_ref = 'Original' THEN original_due_at ELSE due_at END AS due_x,
    CASE WHEN baseline = 'StartedAt' THEN started ELSE created END AS base_x,
    -- trashed while open = a miss in the "including" variant; trashed after Done/Cancelled = treated as live
    (trashed AND coalesce(status_when_trashed, status) IN ('Todo','InProgress','Waiting')) AS trashed_open
  FROM task_facts
  WHERE (CASE WHEN due_ref = 'Original' THEN original_due_at ELSE due_at END) BETWEEN w_start AND w_end
    AND NOT (status = 'Cancelled' AND cancelled_policy = 'Exclude')
), scored AS (
  SELECT *, (NOT trashed_open AND status = 'Done' AND base_x IS NOT NULL AND due_x > base_x
             AND epoch(completed - base_x) / epoch(due_x - base_x) <= within_pct / 100.0) AS hit
  FROM pop
)
SELECT
  100.0 * count(*) FILTER (WHERE hit) / nullif(count(*) FILTER (WHERE NOT trashed_open), 0) AS excluding_trashed,
  100.0 * count(*) FILTER (WHERE hit) / nullif(count(*), 0)                                 AS including_trashed,
  count(*) FILTER (WHERE trashed_open)                                                       AS trashed_while_open
FROM scored;
```
```sql
-- Late completions (core Tasks → Late completions; mirrors idazmahai_core::analytics::lateness_report)
CREATE MACRO task_lateness(w_start, w_end, due_ref) AS TABLE
WITH done AS (
  SELECT *, CASE WHEN due_ref = 'Original' THEN original_due_at ELSE due_at END AS due_x
  FROM task_facts
  WHERE status = 'Done'
    AND (CASE WHEN due_ref = 'Original' THEN original_due_at ELSE due_at END) BETWEEN w_start AND w_end
), late AS (
  SELECT *, completed - due_x AS late_by FROM done WHERE completed > due_x
)
SELECT
  (SELECT count(*) FROM done)                                         AS completed,
  count(*)                                                            AS completed_late,
  100.0 * count(*) / nullif((SELECT count(*) FROM done), 0)           AS share_late,
  count(*) FILTER (WHERE started > due_x)                             AS started_after_due,
  avg(epoch(late_by))                                                 AS mean_late_s,
  quantile_disc(epoch(late_by), 0.5)                                  AS median_late_s,
  quantile_disc(epoch(late_by), 0.9)                                  AS p90_late_s,
  max(epoch(late_by))                                                 AS max_late_s,
  count(*) FILTER (WHERE epoch(late_by) < 86400)                      AS under_1_day,
  count(*) FILTER (WHERE epoch(late_by) >= 86400  AND epoch(late_by) < 259200)  AS days_1_to_3,
  count(*) FILTER (WHERE epoch(late_by) >= 259200 AND epoch(late_by) < 604800)  AS days_3_to_7,
  count(*) FILTER (WHERE epoch(late_by) >= 604800 AND epoch(late_by) < 2419200) AS weeks_1_to_4,
  count(*) FILTER (WHERE epoch(late_by) >= 2419200)                   AS over_4_weeks
FROM late;
```
The exact SQL is pinned by the analytics golden tests (`04-testing.md` §6); this block is the reference shape.

Other views (one per insight family in the core catalogue), each documented with the core row it implements:

| View / macro | Core insight |
|---|---|
| `task_status_history` (status per task over time from change_log) | WIP, blocked time, cycle time |
| `task_due_moves` (count and total shift of `update_due_date`) | due-date slipping |
| `daily_task_state(date)` | WIP / overdue over time (optional rollup) |
| `event_attendance` | attendance, last-minute cancelling, time committed |
| `budget_adherence` | spent / money, overspend date |
| `account_balance_at(account, ts)` | balances and net worth on any date (reversals subtract) |
| `career_funnel`, `career_stage_durations` | funnel conversion, stage durations |
| `college_submissions`, `college_attendance` | submission timing, class attendance |
| `series_adherence` | streaks, skipping, drift |
| `api_usage` (from `api_calls` + `api_call_daily`) | integration usage insights (11.3) |
| `app_usage` (from `app_sessions`, `change_log`, `ui_view_log`) | time in app, module focus, planning vs doing |

### 6.4 Purges and freshness
- With direct attach there is nothing to sync; purged rows are simply gone.
- If any view is materialised, the sync job reads `purged_tombstones` (synced = 0), deletes matching rows from DuckDB tables, then sets `synced = 1`.
- Time bucketing always uses `change_log.effective_tz` (or the record's `tz`), never the current tz.
