-- Money: institutes, accounts, budgets, subscriptions and transactions.

CREATE TABLE finance_institutes (
  id BLOB PRIMARY KEY CHECK (length(id) = 16),
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, archived_at INTEGER, trashed_at INTEGER,
  title      TEXT NOT NULL CHECK (length(trim(title)) > 0),
  institute_type TEXT NOT NULL CHECK (institute_type IN ('Bank', 'CreditUnion', 'Lender', 'CryptoExchange', 'Other')),
  routing_no     TEXT,
  CONSTRAINT L1 CHECK (updated_at >= created_at),
  CONSTRAINT L2_a CHECK (archived_at IS NULL OR archived_at >= created_at),
  CONSTRAINT L2_b CHECK (trashed_at IS NULL OR trashed_at >= created_at)
) STRICT;
CREATE UNIQUE INDEX FI1 ON finance_institutes (lower(title));

CREATE TABLE finance_institute_locations (
  owner_id BLOB NOT NULL REFERENCES finance_institutes(id) ON DELETE CASCADE,
  target_id BLOB NOT NULL REFERENCES locations(id) ON DELETE CASCADE,
  position  INTEGER NOT NULL, PRIMARY KEY (owner_id, target_id)) STRICT;

CREATE TABLE finance_institute_resources (
  owner_id BLOB NOT NULL REFERENCES finance_institutes(id) ON DELETE CASCADE,
  target_id BLOB NOT NULL REFERENCES resources(id) ON DELETE CASCADE,
  position  INTEGER NOT NULL, PRIMARY KEY (owner_id, target_id)) STRICT;

CREATE TABLE finance_institute_tags (
  owner_id BLOB NOT NULL REFERENCES finance_institutes(id) ON DELETE CASCADE,
  target_id BLOB NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
  position  INTEGER NOT NULL, PRIMARY KEY (owner_id, target_id)) STRICT;

CREATE TABLE finance_accounts (
  id BLOB PRIMARY KEY CHECK (length(id) = 16),
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, archived_at INTEGER, trashed_at INTEGER,
  institute_id BLOB REFERENCES finance_institutes(id) ON DELETE RESTRICT,
  account_type TEXT NOT NULL CHECK (account_type IN ('Checking', 'Savings', 'CreditCard', 'HYSA', 'HSA', 'Loan', 'Cash')),
  title        TEXT NOT NULL CHECK (length(trim(title)) > 0),
  description  TEXT NOT NULL CHECK (length(trim(description)) > 0),
  account_no_last4 TEXT CHECK (account_no_last4 IS NULL OR account_no_last4 GLOB '[0-9][0-9][0-9][0-9]'),
  currency         TEXT NOT NULL CHECK (length(currency) = 3),
  interest_rate    TEXT,
  review_date      TEXT NOT NULL CHECK (date(review_date) IS review_date),
  last_reviewed_at INTEGER,
  CONSTRAINT L1 CHECK (updated_at >= created_at),
  CONSTRAINT L2_a CHECK (archived_at IS NULL OR archived_at >= created_at),
  CONSTRAINT L2_b CHECK (trashed_at IS NULL OR trashed_at >= created_at),
  CONSTRAINT FA1 CHECK ((account_type = 'Cash') = (institute_id IS NULL))
) STRICT;
CREATE UNIQUE INDEX FA7 ON finance_accounts (lower(title), ifnull(institute_id, x''));

CREATE TABLE finance_account_resources (
  owner_id BLOB NOT NULL REFERENCES finance_accounts(id) ON DELETE CASCADE,
  target_id BLOB NOT NULL REFERENCES resources(id) ON DELETE CASCADE,
  position  INTEGER NOT NULL, PRIMARY KEY (owner_id, target_id)) STRICT;

CREATE TABLE finance_account_tags (
  owner_id BLOB NOT NULL REFERENCES finance_accounts(id) ON DELETE CASCADE,
  target_id BLOB NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
  position  INTEGER NOT NULL, PRIMARY KEY (owner_id, target_id)) STRICT;

CREATE TABLE finance_budgets (
  id BLOB PRIMARY KEY CHECK (length(id) = 16),
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, archived_at INTEGER, trashed_at INTEGER,
  title      TEXT NOT NULL CHECK (length(trim(title)) > 0),
  description TEXT NOT NULL CHECK (length(trim(description)) > 0),
  amount      TEXT NOT NULL, currency TEXT NOT NULL CHECK (length(currency) = 3),
  start       TEXT NOT NULL CHECK (date(start) IS start),
  "end" TEXT NOT NULL CHECK (date("end") IS "end"),
  rollover_unused INTEGER NOT NULL CHECK (rollover_unused IN (0, 1)),
  rolls_into      BLOB REFERENCES finance_budgets(id) ON DELETE SET NULL,
  series_id       BLOB REFERENCES series(id) ON DELETE SET NULL,
  series_occurrence TEXT,
  series_detached   INTEGER NOT NULL DEFAULT 0 CHECK (series_detached IN (0, 1)),
  CONSTRAINT L1 CHECK (updated_at >= created_at),
  CONSTRAINT L2_a CHECK (archived_at IS NULL OR archived_at >= created_at),
  CONSTRAINT L2_b CHECK (trashed_at IS NULL OR trashed_at >= created_at),
  CONSTRAINT FB1_a CHECK (start <= "end"),
  CONSTRAINT FB1_b CHECK (CAST(amount AS REAL) > 0),
  CONSTRAINT FB2 CHECK (rolls_into IS NULL OR rollover_unused = 1),
  CONSTRAINT FB3 CHECK (rolls_into IS NULL OR rolls_into <> id)
) STRICT;
CREATE UNIQUE INDEX FB3_one_predecessor ON finance_budgets (rolls_into) WHERE rolls_into IS NOT NULL;

CREATE TABLE finance_budget_tags (
  owner_id BLOB NOT NULL REFERENCES finance_budgets(id) ON DELETE CASCADE,
  target_id BLOB NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
  position  INTEGER NOT NULL, PRIMARY KEY (owner_id, target_id)) STRICT;

CREATE TABLE subscriptions (
  id BLOB PRIMARY KEY CHECK (length(id) = 16),
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, archived_at INTEGER, trashed_at INTEGER,
  account_id BLOB NOT NULL REFERENCES finance_accounts(id) ON DELETE RESTRICT,
  budget_id  BLOB REFERENCES finance_budgets(id) ON DELETE SET NULL,
  status     TEXT NOT NULL CHECK (status IN ('Trial', 'Active', 'Paused', 'Cancelled')),
  title      TEXT NOT NULL CHECK (length(trim(title)) > 0),
  description TEXT NOT NULL CHECK (length(trim(description)) > 0),
  amount      TEXT NOT NULL, currency TEXT NOT NULL CHECK (length(currency) = 3),
  started_on  TEXT NOT NULL, trial_end_date TEXT, next_billing_date TEXT NOT NULL,
  auto_renew  INTEGER NOT NULL CHECK (auto_renew IN (0, 1)),
  paused_at   INTEGER, cancelled_at INTEGER,
  CONSTRAINT L1 CHECK (updated_at >= created_at),
  CONSTRAINT L2_a CHECK (archived_at IS NULL OR archived_at >= created_at),
  CONSTRAINT L2_b CHECK (trashed_at IS NULL OR trashed_at >= created_at),
  CONSTRAINT SU1_a CHECK (status <> 'Trial' OR trial_end_date IS NOT NULL),
  CONSTRAINT SU1_b CHECK (trial_end_date IS NULL OR trial_end_date >= started_on),
  CONSTRAINT SU2_a CHECK ((paused_at IS NOT NULL) = (status = 'Paused')),
  CONSTRAINT SU2_b CHECK ((cancelled_at IS NOT NULL) = (status = 'Cancelled')),
  CONSTRAINT SU3 CHECK (CAST(amount AS REAL) > 0),
  CONSTRAINT SU4 CHECK (next_billing_date >= started_on)
) STRICT;

CREATE TABLE subscription_contacts (
  owner_id BLOB NOT NULL REFERENCES subscriptions(id) ON DELETE CASCADE,
  target_id BLOB NOT NULL REFERENCES contacts(id) ON DELETE CASCADE,
  position  INTEGER NOT NULL, PRIMARY KEY (owner_id, target_id)) STRICT;

CREATE TABLE subscription_resources (
  owner_id BLOB NOT NULL REFERENCES subscriptions(id) ON DELETE CASCADE,
  target_id BLOB NOT NULL REFERENCES resources(id) ON DELETE CASCADE,
  position  INTEGER NOT NULL, PRIMARY KEY (owner_id, target_id)) STRICT;

CREATE TABLE subscription_tags (
  owner_id BLOB NOT NULL REFERENCES subscriptions(id) ON DELETE CASCADE,
  target_id BLOB NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
  position  INTEGER NOT NULL, PRIMARY KEY (owner_id, target_id)) STRICT;

CREATE TABLE finance_transactions (
  id BLOB PRIMARY KEY CHECK (length(id) = 16),
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, archived_at INTEGER, trashed_at INTEGER,
  transaction_type TEXT NOT NULL CHECK (transaction_type IN ('Income', 'Expense', 'Transfer')),
  status           TEXT NOT NULL CHECK (status IN ('Planned', 'Completed', 'Cancelled')),
  amount           TEXT NOT NULL, currency TEXT NOT NULL CHECK (length(currency) = 3),
  amount_to        TEXT, currency_to TEXT,
  description      TEXT NOT NULL CHECK (length(trim(description)) > 0),
  account_from     BLOB REFERENCES finance_accounts(id) ON DELETE RESTRICT,
  account_to       BLOB REFERENCES finance_accounts(id) ON DELETE RESTRICT,
  budget_id        BLOB REFERENCES finance_budgets(id) ON DELETE SET NULL,
  subscription_id  BLOB REFERENCES subscriptions(id) ON DELETE SET NULL,
  reverses         BLOB REFERENCES finance_transactions(id) ON DELETE RESTRICT,
  planned_for      TEXT NOT NULL CHECK (length(planned_for) = 19),
  completed_at     TEXT CHECK (completed_at IS NULL OR length(completed_at) = 19),
  cancelled_at     INTEGER,
  tz               TEXT NOT NULL,
  series_id        BLOB REFERENCES series(id) ON DELETE SET NULL,
  series_occurrence TEXT,
  series_detached   INTEGER NOT NULL DEFAULT 0 CHECK (series_detached IN (0, 1)),
  CONSTRAINT L1 CHECK (updated_at >= created_at),
  CONSTRAINT L2_a CHECK (archived_at IS NULL OR archived_at >= created_at),
  CONSTRAINT L2_b CHECK (trashed_at IS NULL OR trashed_at >= created_at),
  CONSTRAINT FT1_a CHECK (CAST(amount AS REAL) > 0),
  CONSTRAINT FT1_b CHECK (amount_to IS NULL OR CAST(amount_to AS REAL) > 0),
  CONSTRAINT FT2 CHECK (
    (transaction_type = 'Income'   AND account_from IS NULL     AND account_to IS NOT NULL) OR
    (transaction_type = 'Expense'  AND account_from IS NOT NULL AND account_to IS NULL) OR
    (transaction_type = 'Transfer' AND account_from IS NOT NULL AND account_to IS NOT NULL AND account_from <> account_to)),
  CONSTRAINT FT3_a CHECK ((amount_to IS NULL) = (currency_to IS NULL)),
  CONSTRAINT FT3_b CHECK (amount_to IS NULL OR transaction_type = 'Transfer'),
  CONSTRAINT FT4_a CHECK ((completed_at IS NOT NULL) = (status = 'Completed')),
  CONSTRAINT FT4_b CHECK ((cancelled_at IS NOT NULL) = (status = 'Cancelled')),
  CONSTRAINT FT8 CHECK (budget_id IS NULL OR transaction_type = 'Expense')
) STRICT;
CREATE UNIQUE INDEX FT7 ON finance_transactions (reverses) WHERE reverses IS NOT NULL;
CREATE INDEX finance_tx_from ON finance_transactions (account_from, status);
CREATE INDEX finance_tx_to ON finance_transactions (account_to, status);
CREATE INDEX finance_tx_budget ON finance_transactions (budget_id);
CREATE TRIGGER FT9_completed_frozen BEFORE UPDATE ON finance_transactions
WHEN OLD.status = 'Completed' AND (
  NEW.amount IS NOT OLD.amount OR NEW.currency IS NOT OLD.currency OR
  NEW.amount_to IS NOT OLD.amount_to OR NEW.currency_to IS NOT OLD.currency_to OR
  NEW.account_from IS NOT OLD.account_from OR NEW.account_to IS NOT OLD.account_to OR
  NEW.transaction_type IS NOT OLD.transaction_type OR NEW.completed_at IS NOT OLD.completed_at OR
  NEW.status IS NOT OLD.status OR NEW.reverses IS NOT OLD.reverses OR NEW.budget_id IS NOT OLD.budget_id)
BEGIN SELECT RAISE(ABORT, 'FT9: completed transactions are immutable; reverse instead'); END;

CREATE TABLE finance_transaction_tags (
  owner_id BLOB NOT NULL REFERENCES finance_transactions(id) ON DELETE CASCADE,
  target_id BLOB NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
  position  INTEGER NOT NULL, PRIMARY KEY (owner_id, target_id)) STRICT;

CREATE TABLE finance_account_opening_transactions (
  owner_id BLOB NOT NULL REFERENCES finance_accounts(id) ON DELETE CASCADE,
  target_id BLOB NOT NULL REFERENCES finance_transactions(id) ON DELETE RESTRICT,
  position  INTEGER NOT NULL, PRIMARY KEY (owner_id, target_id)) STRICT;
CREATE UNIQUE INDEX SE3_finance_transactions ON finance_transactions (series_id, series_occurrence) WHERE series_id IS NOT NULL;
CREATE UNIQUE INDEX SE3_finance_budgets ON finance_budgets (series_id, series_occurrence) WHERE series_id IS NOT NULL;
