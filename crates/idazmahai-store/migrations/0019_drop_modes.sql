-- Modes are gone: every window is always available (locking the app is how access is
-- restricted). Drops the tables and the modes' history rows.
UPDATE _purge_guard SET active = 1;
DELETE FROM change_log WHERE record_type = 'Mode';
UPDATE _purge_guard SET active = 0;
DROP TABLE mode_modules;
DROP TABLE modes;
