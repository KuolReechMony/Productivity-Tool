-- Built-in tracking lists (TL1, TL7), favourite match details (MD1), F1 session results (F1-2).
--
-- The lists are now fixed: Favourite, England, Germany, Spain, Italy, France, Europe, National.
-- Their teams come from built-in names; competitions are no longer chosen per list. The old
-- lists and their history are dropped; the app rebuilds them on start.

UPDATE _purge_guard SET active = 1;
DELETE FROM change_log WHERE record_type = 'TrackingList';
DELETE FROM purged_tombstones WHERE record_type = 'TrackingList';
UPDATE _purge_guard SET active = 0;

DROP TABLE tracking_list_competitions;
DROP TABLE tracking_list_teams;
DROP TABLE tracking_lists;

CREATE TABLE tracking_lists (
  id BLOB PRIMARY KEY CHECK (length(id) = 16),
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, archived_at INTEGER, trashed_at INTEGER,
  kind       TEXT NOT NULL CHECK (kind IN ('Favourite','England','Germany','Spain','Italy','France','Europe','National')),
  CONSTRAINT L1 CHECK (updated_at >= created_at),
  CONSTRAINT L2_a CHECK (archived_at IS NULL OR archived_at >= created_at),
  CONSTRAINT L2_b CHECK (trashed_at IS NULL OR trashed_at >= created_at)
) STRICT;
CREATE UNIQUE INDEX TL1 ON tracking_lists (kind);

CREATE TABLE tracking_list_teams (
  list_id BLOB NOT NULL REFERENCES tracking_lists(id) ON DELETE CASCADE,
  position INTEGER NOT NULL,
  provider_team_id TEXT NOT NULL, name TEXT NOT NULL, kind TEXT NOT NULL CHECK (kind IN ('Club', 'National')),
  PRIMARY KEY (list_id, provider_team_id)
) STRICT;

-- TL7: built-in names the provider doesn't know (yet).
CREATE TABLE tracking_list_missing (
  list_id BLOB NOT NULL REFERENCES tracking_lists(id) ON DELETE CASCADE,
  position INTEGER NOT NULL,
  name TEXT NOT NULL CHECK (length(trim(name)) > 0),
  PRIMARY KEY (list_id, name)
) STRICT;

CREATE TABLE soccer_match_tracked_by_new (
  match_id BLOB NOT NULL REFERENCES soccer_matches(id) ON DELETE CASCADE,
  list_kind TEXT NOT NULL CHECK (list_kind IN ('Favourite','England','Germany','Spain','Italy','France','Europe','National')),
  PRIMARY KEY (match_id, list_kind)
) STRICT;
INSERT INTO soccer_match_tracked_by_new SELECT match_id, list_kind FROM soccer_match_tracked_by;
DROP TABLE soccer_match_tracked_by;
ALTER TABLE soccer_match_tracked_by_new RENAME TO soccer_match_tracked_by;

-- MD1: details of the favourite's finished matches, kept for offline reading.
CREATE TABLE soccer_match_details (
  match_id    BLOB PRIMARY KEY REFERENCES soccer_matches(id) ON DELETE CASCADE,
  events      TEXT NOT NULL CHECK (json_valid(events)),
  full_events INTEGER NOT NULL CHECK (full_events IN (0, 1)),
  stats       TEXT NOT NULL CHECK (json_valid(stats)),
  lineups     TEXT CHECK (lineups IS NULL OR json_valid(lineups)),
  injuries    TEXT NOT NULL CHECK (json_valid(injuries)),
  fetched_at  INTEGER NOT NULL,
  attempts    INTEGER NOT NULL CHECK (attempts >= 1),
  complete    INTEGER NOT NULL CHECK (complete IN (0, 1))
) STRICT;

-- Small facts the feed jobs remember between runs (such as what the plan refuses).
CREATE TABLE feed_state (
  key   TEXT PRIMARY KEY,
  value TEXT NOT NULL
) STRICT;

ALTER TABLE f1_sessions ADD COLUMN provider_id TEXT;

-- F1-2: results of a session, fetched once it is over.
CREATE TABLE f1_session_results (
  weekend_id BLOB NOT NULL REFERENCES f1_weekends(id) ON DELETE CASCADE,
  session    TEXT NOT NULL CHECK (session IN ('Practice1','Practice2','Practice3','SprintQualifying','Sprint','Qualifying','Race')),
  kind       TEXT NOT NULL CHECK (kind IN ('Session','FinishOrder','Classification')),
  rows       TEXT NOT NULL CHECK (json_valid(rows)),
  fetched_at INTEGER NOT NULL,
  attempts   INTEGER NOT NULL CHECK (attempts >= 1),
  PRIMARY KEY (weekend_id, session, kind)
) STRICT;
