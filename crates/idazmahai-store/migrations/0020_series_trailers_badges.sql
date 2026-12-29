-- Series beside films (FE4): what kind a title is, how many episodes each season has, and the
-- episodes watched. Also trailers for films, and badges for teams.

ALTER TABLE films ADD COLUMN kind TEXT NOT NULL DEFAULT 'Movie' CHECK (kind IN ('Movie', 'Series'));
-- [{"number": 1, "episodes": 10}, …]
ALTER TABLE films ADD COLUMN seasons TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(seasons));
ALTER TABLE films ADD COLUMN trailer TEXT;

CREATE TABLE film_episodes (
  entry_id BLOB NOT NULL REFERENCES film_entries(id) ON DELETE CASCADE,
  season   INTEGER NOT NULL,
  episode  INTEGER NOT NULL,
  CONSTRAINT FE4 CHECK (season BETWEEN 1 AND 999 AND episode BETWEEN 1 AND 9999),
  PRIMARY KEY (entry_id, season, episode)
) STRICT;

ALTER TABLE soccer_teams ADD COLUMN logo TEXT;
