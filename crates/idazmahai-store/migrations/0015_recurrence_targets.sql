-- 0015: series links on the remaining recurrence targets (ChecklistRun instances are tasks).

ALTER TABLE course_sessions ADD COLUMN series_id BLOB REFERENCES series(id) ON DELETE SET NULL;
ALTER TABLE course_sessions ADD COLUMN series_occurrence TEXT;
ALTER TABLE course_sessions ADD COLUMN series_detached INTEGER NOT NULL DEFAULT 0 CHECK (series_detached IN (0, 1));
CREATE UNIQUE INDEX SE3_course_sessions ON course_sessions (series_id, series_occurrence) WHERE series_id IS NOT NULL;

ALTER TABLE assignments ADD COLUMN series_id BLOB REFERENCES series(id) ON DELETE SET NULL;
ALTER TABLE assignments ADD COLUMN series_occurrence TEXT;
ALTER TABLE assignments ADD COLUMN series_detached INTEGER NOT NULL DEFAULT 0 CHECK (series_detached IN (0, 1));
CREATE UNIQUE INDEX SE3_assignments ON assignments (series_id, series_occurrence) WHERE series_id IS NOT NULL;

ALTER TABLE finance_transactions ADD COLUMN series_id BLOB REFERENCES series(id) ON DELETE SET NULL;
ALTER TABLE finance_transactions ADD COLUMN series_occurrence TEXT;
ALTER TABLE finance_transactions ADD COLUMN series_detached INTEGER NOT NULL DEFAULT 0 CHECK (series_detached IN (0, 1));
CREATE UNIQUE INDEX SE3_finance_transactions ON finance_transactions (series_id, series_occurrence) WHERE series_id IS NOT NULL;

ALTER TABLE finance_budgets ADD COLUMN series_id BLOB REFERENCES series(id) ON DELETE SET NULL;
ALTER TABLE finance_budgets ADD COLUMN series_occurrence TEXT;
ALTER TABLE finance_budgets ADD COLUMN series_detached INTEGER NOT NULL DEFAULT 0 CHECK (series_detached IN (0, 1));
CREATE UNIQUE INDEX SE3_finance_budgets ON finance_budgets (series_id, series_occurrence) WHERE series_id IS NOT NULL;
