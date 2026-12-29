-- Feeds. Fetched tables carry SourceRef columns instead of META and are not in the change
-- log; user-curated tables are normal records.

CREATE TABLE f1_weekends (
  id BLOB PRIMARY KEY CHECK (length(id) = 16),
  source_integration_id BLOB NOT NULL REFERENCES integrations(id) ON DELETE RESTRICT,
  source_external_id    TEXT NOT NULL, source_api_call_id BLOB NOT NULL, source_fetched_at INTEGER NOT NULL,
  season                INTEGER NOT NULL, round INTEGER NOT NULL,
  name                  TEXT NOT NULL, circuit TEXT NOT NULL, country TEXT NOT NULL,
  status                TEXT NOT NULL CHECK (status IN ('Scheduled', 'Cancelled')),
  UNIQUE (source_integration_id, source_external_id)
) STRICT;
CREATE UNIQUE INDEX "F1-1" ON f1_weekends (season, round);

CREATE TABLE f1_sessions (
  weekend_id BLOB NOT NULL REFERENCES f1_weekends(id) ON DELETE CASCADE,
  kind       TEXT NOT NULL CHECK (kind IN ('Practice1','Practice2','Practice3','SprintQualifying','Sprint','Qualifying','Race')),
  start      INTEGER NOT NULL, "end" INTEGER,
  PRIMARY KEY (weekend_id, kind)
) STRICT;

CREATE TABLE soccer_teams (
  id BLOB PRIMARY KEY CHECK (length(id) = 16),
  source_integration_id BLOB NOT NULL REFERENCES integrations(id) ON DELETE RESTRICT,
  source_external_id    TEXT NOT NULL, source_api_call_id BLOB NOT NULL, source_fetched_at INTEGER NOT NULL,
  name                  TEXT NOT NULL, short_name TEXT, country TEXT NOT NULL,
  kind                  TEXT NOT NULL CHECK (kind IN ('Club', 'National')),
  UNIQUE (source_integration_id, source_external_id)
) STRICT;

CREATE TABLE soccer_competitions (
  id BLOB PRIMARY KEY CHECK (length(id) = 16),
  source_integration_id BLOB NOT NULL REFERENCES integrations(id) ON DELETE RESTRICT,
  source_external_id    TEXT NOT NULL, source_api_call_id BLOB NOT NULL, source_fetched_at INTEGER NOT NULL,
  name                  TEXT NOT NULL, country TEXT,
  kind                  TEXT NOT NULL CHECK (kind IN ('League', 'Cup', 'International', 'Friendly')),
  UNIQUE (source_integration_id, source_external_id)
) STRICT;

CREATE TABLE soccer_matches (
  id BLOB PRIMARY KEY CHECK (length(id) = 16),
  source_integration_id BLOB NOT NULL REFERENCES integrations(id) ON DELETE RESTRICT,
  source_external_id    TEXT NOT NULL, source_api_call_id BLOB NOT NULL, source_fetched_at INTEGER NOT NULL,
  competition_id        BLOB NOT NULL REFERENCES soccer_competitions(id) ON DELETE CASCADE,
  season                TEXT NOT NULL, stage TEXT, is_final INTEGER NOT NULL CHECK (is_final IN (0, 1)),
  home_team_id          BLOB NOT NULL REFERENCES soccer_teams(id) ON DELETE CASCADE,
  away_team_id          BLOB NOT NULL REFERENCES soccer_teams(id) ON DELETE CASCADE,
  kickoff               INTEGER NOT NULL, venue TEXT,
  status                TEXT NOT NULL CHECK (status IN ('Scheduled','Live','HalfTime','FullTime','Postponed','Cancelled','Abandoned')),
  score_home            INTEGER, score_away INTEGER, pens_home INTEGER, pens_away INTEGER, minute INTEGER,
  lineups               TEXT CHECK (lineups IS NULL OR json_valid(lineups)),
  UNIQUE (source_integration_id, source_external_id),
  CONSTRAINT M1 CHECK (home_team_id <> away_team_id),
  CONSTRAINT M2_a CHECK ((score_home IS NOT NULL) = (status IN ('Live','HalfTime','FullTime','Abandoned'))),
  CONSTRAINT M2_b CHECK ((score_home IS NULL) = (score_away IS NULL)),
  CONSTRAINT M2_c CHECK (minute IS NULL OR status IN ('Live','HalfTime'))
) STRICT;
CREATE INDEX soccer_matches_kickoff ON soccer_matches (kickoff);

CREATE TABLE soccer_match_tracked_by (
  match_id BLOB NOT NULL REFERENCES soccer_matches(id) ON DELETE CASCADE,
  list_kind TEXT NOT NULL CHECK (list_kind IN ('Favourite','England','Europe','National')),
  PRIMARY KEY (match_id, list_kind)
) STRICT;

CREATE TABLE tracking_lists (
  id BLOB PRIMARY KEY CHECK (length(id) = 16),
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, archived_at INTEGER, trashed_at INTEGER,
  kind       TEXT NOT NULL CHECK (kind IN ('Favourite','England','Europe','National')),
  include_cup_finals INTEGER NOT NULL DEFAULT 1 CHECK (include_cup_finals IN (0, 1)),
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

CREATE TABLE tracking_list_competitions (
  list_id BLOB NOT NULL REFERENCES tracking_lists(id) ON DELETE CASCADE,
  position INTEGER NOT NULL,
  provider_competition_id TEXT NOT NULL, name TEXT NOT NULL,
  rule                    TEXT NOT NULL CHECK (rule IN ('AnyListTeam', 'BothListTeams')),
  PRIMARY KEY (list_id, provider_competition_id)
) STRICT;

CREATE TABLE films (
  id BLOB PRIMARY KEY CHECK (length(id) = 16),
  source_integration_id BLOB NOT NULL REFERENCES integrations(id) ON DELETE RESTRICT,
  source_external_id    TEXT NOT NULL, source_api_call_id BLOB NOT NULL, source_fetched_at INTEGER NOT NULL,
  imdb_id               TEXT NOT NULL CHECK (imdb_id GLOB 'tt[0-9][0-9][0-9][0-9][0-9][0-9][0-9]*'),
  title                 TEXT NOT NULL, year INTEGER, runtime_mins INTEGER,
  genres                TEXT NOT NULL CHECK (json_valid(genres)), poster TEXT, imdb_rating TEXT,
  UNIQUE (source_integration_id, source_external_id)
) STRICT;
CREATE UNIQUE INDEX films_imdb ON films (imdb_id);

CREATE TABLE film_entries (
  id BLOB PRIMARY KEY CHECK (length(id) = 16),
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, archived_at INTEGER, trashed_at INTEGER,
  imdb_id    TEXT NOT NULL,
  status     TEXT NOT NULL CHECK (status IN ('Watchlist', 'Watched')),
  added_at   INTEGER NOT NULL,
  my_rating  INTEGER,
  notes      TEXT CHECK (notes IS NULL OR length(trim(notes)) > 0),
  CONSTRAINT L1 CHECK (updated_at >= created_at),
  CONSTRAINT L2_a CHECK (archived_at IS NULL OR archived_at >= created_at),
  CONSTRAINT L2_b CHECK (trashed_at IS NULL OR trashed_at >= created_at),
  CONSTRAINT FE1_a CHECK (imdb_id GLOB 'tt[0-9][0-9][0-9][0-9][0-9][0-9][0-9]*'),
  CONSTRAINT FE3 CHECK (my_rating IS NULL OR my_rating BETWEEN 1 AND 10)
) STRICT;
CREATE UNIQUE INDEX FE1 ON film_entries (imdb_id);

CREATE TABLE film_viewings (
  entry_id BLOB NOT NULL REFERENCES film_entries(id) ON DELETE CASCADE,
  seq      INTEGER NOT NULL, "on" TEXT NOT NULL,
  rating   INTEGER,
  CONSTRAINT FE3_b CHECK (rating IS NULL OR rating BETWEEN 1 AND 10),
  PRIMARY KEY (entry_id, seq)
) STRICT;

CREATE TABLE film_entry_tags (owner_id BLOB NOT NULL REFERENCES film_entries(id) ON DELETE CASCADE,
  target_id BLOB NOT NULL REFERENCES tags(id) ON DELETE CASCADE, position INTEGER NOT NULL, PRIMARY KEY (owner_id, target_id)) STRICT;

CREATE TABLE weather_locations (
  id BLOB PRIMARY KEY CHECK (length(id) = 16),
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, archived_at INTEGER, trashed_at INTEGER,
  location_id BLOB NOT NULL REFERENCES locations(id) ON DELETE RESTRICT,
  is_primary  INTEGER NOT NULL DEFAULT 0 CHECK (is_primary IN (0, 1)),
  CONSTRAINT L1 CHECK (updated_at >= created_at),
  CONSTRAINT L2_a CHECK (archived_at IS NULL OR archived_at >= created_at),
  CONSTRAINT L2_b CHECK (trashed_at IS NULL OR trashed_at >= created_at),
  CONSTRAINT W2_b CHECK (is_primary = 0 OR trashed_at IS NULL)
) STRICT;
CREATE UNIQUE INDEX W2 ON weather_locations (is_primary) WHERE is_primary = 1 AND trashed_at IS NULL;
CREATE UNIQUE INDEX weather_locations_location ON weather_locations (location_id) WHERE trashed_at IS NULL;

CREATE TABLE weather_hourly (
  weather_location_id BLOB NOT NULL REFERENCES weather_locations(id) ON DELETE CASCADE,
  hour                INTEGER NOT NULL,
  temperature_c       TEXT NOT NULL, precipitation_probability TEXT NOT NULL, precipitation_mm TEXT NOT NULL,
  issued_at           INTEGER NOT NULL, source_api_call_id BLOB NOT NULL,
  sky                 TEXT
  CHECK (sky IN ('Clear','PartlyCloudy','Cloudy','Fog','Drizzle','Rain','Sleet','Snow','Thunderstorm')),
  apparent_c TEXT,
  humidity   TEXT,
  wind_kmh   TEXT,
  PRIMARY KEY (weather_location_id, hour)
) STRICT;

CREATE TABLE weather_sun (
  weather_location_id BLOB NOT NULL REFERENCES weather_locations(id) ON DELETE CASCADE,
  date                TEXT NOT NULL, sunrise INTEGER NOT NULL, sunset INTEGER NOT NULL,
  PRIMARY KEY (weather_location_id, date)
) STRICT;

CREATE TABLE weather_spells (
  weather_location_id BLOB NOT NULL REFERENCES weather_locations(id) ON DELETE CASCADE,
  starts_at           INTEGER NOT NULL, ends_at INTEGER,
  peak_rate_mm_h      TEXT NOT NULL,
  peak_intensity      TEXT NOT NULL CHECK (peak_intensity IN ('Light','Moderate','Heavy','Violent')),
  forecast            INTEGER NOT NULL CHECK (forecast IN (0, 1)),
  CONSTRAINT W3 CHECK (ends_at IS NULL OR starts_at < ends_at),
  PRIMARY KEY (weather_location_id, starts_at)
) STRICT;
