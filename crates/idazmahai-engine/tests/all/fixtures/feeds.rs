//! Recorded provider replies for the feeds tests.

use idazmahai_engine::feeds::http::Recorded;

pub const TEAMS: &str = r#"{"data": [
  {"id": "t-liv", "sport": "football", "name": "Liverpool", "native_name": null, "short_name": "LIV", "country": "ENG"},
  {"id": "t-che", "sport": "football", "name": "Chelsea FC", "native_name": null, "country": "ENG"},
  {"id": "t-ars", "sport": "football", "name": "Arsenal", "country": "ENG"},
  {"id": "t-ars-w", "sport": "football", "name": "Arsenal Women", "country": "ENG"},
  {"id": "t-rma", "sport": "football", "name": "Real Madrid", "native_name": "Real Madrid CF", "country": "ESP"},
  {"id": "t-bur", "sport": "football", "name": "Burnley", "country": "ENG"}
], "pagination": {"total": 6, "limit": 200, "offset": 0}}"#;

pub const NATIONS: &str = r#"{"data": [
  {"id": "n-esp", "sport": "football", "name": "Spain"},
  {"id": "n-usa", "sport": "football", "name": "USA"},
  {"id": "n-eng21", "sport": "football", "name": "England U21"}
]}"#;

pub const LIV_MATCHES: &str = r#"{"data": [
  {"id": "m1", "sport": "football", "league": {"id": "epl", "name": "Premier League"}, "kickoff_utc": "2026-12-19T15:00:00Z",
   "status": "scheduled", "home": {"id": "t-liv", "name": "Liverpool"}, "away": {"id": "t-che", "name": "Chelsea FC"}, "round": 17},
  {"id": "m2", "sport": "football", "league": {"id": "ucl", "name": "UEFA Champions League"}, "kickoff_utc": "2026-12-14T08:00:00Z",
   "status": "live", "home": {"id": "t-rma", "name": "Real Madrid"}, "away": {"id": "t-liv", "name": "Liverpool"},
   "score": {"home": 1, "away": 1}, "minute": 63},
  {"id": "m3", "sport": "football", "league": {"id": "epl", "name": "Premier League"}, "kickoff_utc": "2026-12-06T15:00:00Z",
   "status": "finished", "home": {"id": "t-liv", "name": "Liverpool"}, "away": {"id": "t-ars", "name": "Arsenal"},
   "score": {"home": 2, "away": 1}, "round": 15},
  {"id": "m0", "sport": "football", "league": {"id": "epl", "name": "Premier League"}, "kickoff_utc": "2026-05-24T15:00:00Z",
   "status": "finished", "home": {"id": "t-liv", "name": "Liverpool"}, "away": {"id": "t-bur", "name": "Burnley"},
   "score": {"home": 3, "away": 0}, "round": 38}
]}"#;

pub const CHE_MATCHES: &str = r#"{"data": [
  {"id": "m5", "sport": "football", "league": {"id": "epl", "name": "Premier League"}, "kickoff_utc": "2026-12-07T16:30:00Z",
   "status": "finished", "home": {"id": "t-che", "name": "Chelsea FC"}, "away": {"id": "t-ars", "name": "Arsenal"},
   "score": {"home": 0, "away": 0}, "round": 15},
  {"id": "m6", "sport": "football", "league": {"id": "epl", "name": "Premier League"}, "kickoff_utc": "2026-12-27T15:00:00Z",
   "status": "scheduled", "home": {"id": "t-bur", "name": "Burnley"}, "away": {"id": "t-che", "name": "Chelsea FC"}}
]}"#;

pub const M3_EVENTS: &str = r#"{"data": [
  {"sequence_number": 1, "elapsed": 12, "team_id": "t-liv", "player_name": "Salah", "assist_name": "Szoboszlai",
   "event_type": "Goal", "event_detail": "Normal Goal", "home_score": 1, "away_score": 0},
  {"sequence_number": 2, "elapsed": 45, "elapsed_extra": 2, "team_id": "t-ars", "player_name": "Saka",
   "event_type": "Goal", "event_detail": "Penalty", "home_score": 1, "away_score": 1},
  {"sequence_number": 3, "elapsed": 81, "team_id": "t-liv", "player_name": "Gakpo",
   "event_type": "Goal", "event_detail": "Normal Goal", "home_score": 2, "away_score": 1}
]}"#;

pub const M3_STATS: &str = r#"{"data": {"home": {"team_id": "t-liv", "ball_possession": 58, "total_shots": 16, "corner_kicks": 7},
  "away": {"team_id": "t-ars", "ball_possession": 42, "total_shots": 9, "corner_kicks": 3}}}"#;

pub const M3_MORE: &str = r#"{"data": {"id": "m3", "lineups": {
  "home": {"formation": "4-3-3", "starting_xi": [{"player_name": "Alisson", "shirt_number": 1}, {"player_name": "Salah", "shirt_number": 11}],
           "substitutes": [{"player_name": "Elliott", "shirt_number": 19}]},
  "away": {"formation": "4-2-3-1", "starting_xi": [{"player_name": "Raya", "shirt_number": 22}]}},
  "injuries": [{"team_id": "t-ars", "player_name": "Ødegaard", "reason": "Ankle"}]}}"#;

pub const RACE_RESULTS: &str = r#"{"data": {"id": "s3", "sessions": [{"type": "race", "results": [
  {"position": 1, "driver_name": "Max Verstappen", "team_name": "Red Bull", "laps_completed": 58},
  {"position": 2, "driver_name": "Lando Norris", "team_name": "McLaren", "gap_to_leader_seconds": 3.1, "laps_completed": 58}
]}]}}"#;

pub const SESSION_RESULTS: &str = r#"{"data": {"sessions": [{"results": [
  {"position": 1, "driver_name": "Charles Leclerc", "team_name": "Ferrari", "best_lap_seconds": 83.456},
  {"position": 2, "driver_name": "Max Verstappen", "team_name": "Red Bull", "best_lap_seconds": 83.601}
]}]}}"#;

pub const F1: &str = r#"{"data": [
  {"id": "s1", "sport": "formula1", "league": "Abu Dhabi Grand Prix", "session_type": "practice", "name": "Practice 1", "kickoff_utc": "2026-12-04T09:30:00Z"},
  {"id": "s2", "sport": "formula1", "league": "Abu Dhabi Grand Prix", "session_type": "qualifying", "kickoff_utc": "2026-12-05T14:00:00Z"},
  {"id": "s3", "sport": "formula1", "league": "Abu Dhabi Grand Prix", "session_type": "race", "kickoff_utc": "2026-12-06T13:00:00Z", "round": 24},
  {"id": "s4", "sport": "formula1", "league": "Desert Night Grand Prix", "session_type": "qualifying", "kickoff_utc": "2026-12-19T15:00:00Z", "round": 25},
  {"id": "s5", "sport": "formula1", "league": "Desert Night Grand Prix", "session_type": "race", "kickoff_utc": "2026-12-20T15:00:00Z", "round": 25}
]}"#;

/// Two whole days from midnight UTC on 2026-12-14 (the clock is at 10:00): today has rain
/// with a thunderstorm at 13:00 and 14:00, tomorrow snow in the evening.
pub fn forecast() -> String {
    let base = 1_797_206_400i64;
    let n = 48;
    let hours: Vec<i64> = (0..n).map(|h| base + h * 3600).collect();
    let temp: Vec<f64> = (0..n).map(|h| 2.0 + 3.0 * (((h % 24) as f64 - 14.0) / 4.0).cos().max(-1.0)).collect();
    let prob: Vec<i64> = (0..n).map(|h| if [12, 13, 14, 15, 42].contains(&h) { 85 } else { 5 }).collect();
    let mm: Vec<f64> = (0..n)
        .map(|h| match h {
            12 => 0.6,
            13 => 2.4,
            14 => 1.6,
            15 => 0.2,
            42 => 1.0,
            _ => 0.0,
        })
        .collect();
    let code: Vec<i64> = (0..n)
        .map(|h| match h {
            12 | 15 => 61,
            13 | 14 => 95,
            42 => 73,
            _ => 3,
        })
        .collect();
    let feels: Vec<f64> = temp.iter().map(|t| t - 2.5).collect();
    let hum: Vec<i64> = vec![88; n as usize];
    let wind: Vec<f64> = vec![14.2; n as usize];
    format!(
        r#"{{"hourly": {{"time": {hours:?}, "temperature_2m": {temp:?}, "precipitation_probability": {prob:?},
            "precipitation": {mm:?}, "weather_code": {code:?}, "apparent_temperature": {feels:?},
            "relative_humidity_2m": {hum:?}, "wind_speed_10m": {wind:?}}},
            "daily": {{"time": [1797206400, 1797292800], "sunrise": [1797236000, 1797322450], "sunset": [1797265000, 1797351380]}},
            "minutely_15": {{"time": [1797249600, 1797250500, 1797251400], "precipitation": [0.4, 0.6, 0.0]}}}}"#
    )
}

pub const OMDB_SEARCH: &str = r#"{"Search": [{"Title": "The Matrix", "Year": "1999", "imdbID": "tt0133093", "Type": "movie"}], "totalResults": "1", "Response": "True"}"#;
pub const OMDB_TITLE: &str = r#"{"Title": "The Matrix", "Year": "1999", "Runtime": "136 min", "Genre": "Action, Sci-Fi", "Poster": "N/A",
  "imdbRating": "8.7", "imdbID": "tt0133093", "Response": "True"}"#;

/// A series with two seasons.
pub const OMDB_SERIES: &str = r#"{"Title": "Breaking Bad", "Year": "2008–2013", "Runtime": "49 min", "Genre": "Crime, Drama",
  "Poster": "https://img.example/poster.svg", "imdbRating": "9.5", "imdbID": "tt0903747", "Type": "series",
  "totalSeasons": "2", "Response": "True"}"#;

/// A season of `n` episodes.
pub fn episodes(n: usize) -> String {
    let list: Vec<String> = (1..=n).map(|i| format!(r#"{{"Episode": "{i}"}}"#)).collect();
    format!(r#"{{"Episodes": [{}], "Response": "True"}}"#, list.join(","))
}

/// Every reply above, at its address.
pub fn replies() -> Recorded {
    Recorded::new()
        .route("/v1/leagues", 200, r#"{"data": []}"#)
        .route("/v1/teams/t-liv/matches", 200, LIV_MATCHES)
        .route("/v1/teams/t-che/matches", 200, CHE_MATCHES)
        .route("/v1/teams/", 200, r#"{"data": []}"#)
        .route("tournament=wc2026", 200, NATIONS)
        .route("/v1/teams?", 200, TEAMS)
        // The free plan refuses the full event stream; goals are free.
        .route("/v1/matches/m3/events?type=all", 403, r#"{"error": "plan"}"#)
        .route("/v1/matches/m3/events", 200, M3_EVENTS)
        .route("/v1/matches/m3/statistics", 200, M3_STATS)
        .route("/v1/matches/m3?fields", 200, M3_MORE)
        .route("/v1/matches/s3", 200, RACE_RESULTS)
        .route("/v1/matches/s", 200, SESSION_RESULTS)
        .route("sport=formula1", 200, F1)
        .route("status=live", 200, LIV_MATCHES)
        .route("/v1/forecast", 200, &forecast())
        .route("s=matrix", 200, OMDB_SEARCH)
        .route("i=tt0133093", 200, OMDB_TITLE)
        .route("i=tt0903747&Season=1", 200, &episodes(7))
        .route("i=tt0903747&Season=2", 200, &episodes(13))
        .route("i=tt0903747", 200, OMDB_SERIES)
        .route("/3/find/tt0133093", 200, r#"{"movie_results": [{"id": 603}], "tv_results": []}"#)
        .route("/3/movie/603/videos", 200, r#"{"results": [{"key": "neo", "site": "YouTube", "type": "Trailer"}]}"#)
        .route("/ergast/", 200, r#"{"MRData": {"RaceTable": {"Races": []}}}"#)
        .route("poster.svg", 200, "<svg/>")
}
