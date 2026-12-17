//! Feeds end to end with recorded provider replies (no network): keys in Me → Integrations,
//! the built-in teams, sync, soccer / F1 / weather / films on screen.

use std::sync::Arc;

use idazmahai_app::data::Db;
use idazmahai_app::feeds::http::Recorded;
use idazmahai_app::tui::app::{App, LineNumbers, Screen};
use idazmahai_app::tui::screen::Detail;
use idazmahai_core::Clock;
use idazmahai_core::time::FakeClock;
use idazmahai_vault::{KdfParams, Vault};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

struct T {
    app: App,
    http: Recorded,
    _dir: tempfile::TempDir,
}

const TEAMS: &str = r#"{"data": [
  {"id": "t-liv", "sport": "football", "name": "Liverpool", "native_name": null, "short_name": "LIV", "country": "ENG"},
  {"id": "t-che", "sport": "football", "name": "Chelsea FC", "native_name": null, "country": "ENG"},
  {"id": "t-ars", "sport": "football", "name": "Arsenal", "country": "ENG"},
  {"id": "t-ars-w", "sport": "football", "name": "Arsenal Women", "country": "ENG"},
  {"id": "t-rma", "sport": "football", "name": "Real Madrid", "native_name": "Real Madrid CF", "country": "ESP"},
  {"id": "t-bur", "sport": "football", "name": "Burnley", "country": "ENG"}
], "pagination": {"total": 6, "limit": 200, "offset": 0}}"#;

const NATIONS: &str = r#"{"data": [
  {"id": "n-esp", "sport": "football", "name": "Spain"},
  {"id": "n-usa", "sport": "football", "name": "USA"},
  {"id": "n-eng21", "sport": "football", "name": "England U21"}
]}"#;

const LIV_MATCHES: &str = r#"{"data": [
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

const CHE_MATCHES: &str = r#"{"data": [
  {"id": "m5", "sport": "football", "league": {"id": "epl", "name": "Premier League"}, "kickoff_utc": "2026-12-07T16:30:00Z",
   "status": "finished", "home": {"id": "t-che", "name": "Chelsea FC"}, "away": {"id": "t-ars", "name": "Arsenal"},
   "score": {"home": 0, "away": 0}, "round": 15},
  {"id": "m6", "sport": "football", "league": {"id": "epl", "name": "Premier League"}, "kickoff_utc": "2026-12-27T15:00:00Z",
   "status": "scheduled", "home": {"id": "t-bur", "name": "Burnley"}, "away": {"id": "t-che", "name": "Chelsea FC"}}
]}"#;

const M3_EVENTS: &str = r#"{"data": [
  {"sequence_number": 1, "elapsed": 12, "team_id": "t-liv", "player_name": "Salah", "assist_name": "Szoboszlai",
   "event_type": "Goal", "event_detail": "Normal Goal", "home_score": 1, "away_score": 0},
  {"sequence_number": 2, "elapsed": 45, "elapsed_extra": 2, "team_id": "t-ars", "player_name": "Saka",
   "event_type": "Goal", "event_detail": "Penalty", "home_score": 1, "away_score": 1},
  {"sequence_number": 3, "elapsed": 81, "team_id": "t-liv", "player_name": "Gakpo",
   "event_type": "Goal", "event_detail": "Normal Goal", "home_score": 2, "away_score": 1}
]}"#;

const M3_STATS: &str = r#"{"data": {"home": {"team_id": "t-liv", "ball_possession": 58, "total_shots": 16, "corner_kicks": 7},
  "away": {"team_id": "t-ars", "ball_possession": 42, "total_shots": 9, "corner_kicks": 3}}}"#;

const M3_MORE: &str = r#"{"data": {"id": "m3", "lineups": {
  "home": {"formation": "4-3-3", "starting_xi": [{"player_name": "Alisson", "shirt_number": 1}, {"player_name": "Salah", "shirt_number": 11}],
           "substitutes": [{"player_name": "Elliott", "shirt_number": 19}]},
  "away": {"formation": "4-2-3-1", "starting_xi": [{"player_name": "Raya", "shirt_number": 22}]}},
  "injuries": [{"team_id": "t-ars", "player_name": "Ødegaard", "reason": "Ankle"}]}}"#;

const RACE_RESULTS: &str = r#"{"data": {"id": "s3", "sessions": [{"type": "race", "results": [
  {"position": 1, "driver_name": "Max Verstappen", "team_name": "Red Bull", "laps_completed": 58},
  {"position": 2, "driver_name": "Lando Norris", "team_name": "McLaren", "gap_to_leader_seconds": 3.1, "laps_completed": 58}
]}]}}"#;

const SESSION_RESULTS: &str = r#"{"data": {"sessions": [{"results": [
  {"position": 1, "driver_name": "Charles Leclerc", "team_name": "Ferrari", "best_lap_seconds": 83.456},
  {"position": 2, "driver_name": "Max Verstappen", "team_name": "Red Bull", "best_lap_seconds": 83.601}
]}]}}"#;

const F1: &str = r#"{"data": [
  {"id": "s1", "sport": "formula1", "league": "Abu Dhabi Grand Prix", "session_type": "practice", "name": "Practice 1", "kickoff_utc": "2026-12-04T09:30:00Z"},
  {"id": "s2", "sport": "formula1", "league": "Abu Dhabi Grand Prix", "session_type": "qualifying", "kickoff_utc": "2026-12-05T14:00:00Z"},
  {"id": "s3", "sport": "formula1", "league": "Abu Dhabi Grand Prix", "session_type": "race", "kickoff_utc": "2026-12-06T13:00:00Z", "round": 24},
  {"id": "s4", "sport": "formula1", "league": "Desert Night Grand Prix", "session_type": "qualifying", "kickoff_utc": "2026-12-19T15:00:00Z", "round": 25},
  {"id": "s5", "sport": "formula1", "league": "Desert Night Grand Prix", "session_type": "race", "kickoff_utc": "2026-12-20T15:00:00Z", "round": 25}
]}"#;

/// Two whole days from midnight UTC on 2026-12-14 (the clock is at 10:00): today has rain
/// with a thunderstorm at 13:00 and 14:00, tomorrow snow in the evening.
fn forecast() -> String {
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

const OMDB_SEARCH: &str = r#"{"Search": [{"Title": "The Matrix", "Year": "1999", "imdbID": "tt0133093", "Type": "movie"}], "totalResults": "1", "Response": "True"}"#;
const OMDB_TITLE: &str = r#"{"Title": "The Matrix", "Year": "1999", "Runtime": "136 min", "Genre": "Action, Sci-Fi", "Poster": "N/A",
  "imdbRating": "8.7", "imdbID": "tt0133093", "Response": "True"}"#;

fn fresh() -> T {
    fresh_with(|_| ())
}

/// Like [`fresh`], with `prep` run on the database before the app opens it.
fn fresh_with(prep: impl FnOnce(&Db)) -> T {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(FakeClock::at("2026-12-14T10:00:00", "UTC"));
    let db = Db::open(&dir.path().join("idazmahai.db"), clock as Arc<dyn Clock>).unwrap();
    prep(&db);
    let mut app = App::new(db, Vault::with_params(KdfParams::INSECURE_FOR_TESTS), LineNumbers::Relative).unwrap();
    let http = Recorded::new()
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
        .route("i=tt0133093", 200, OMDB_TITLE);
    app.set_http(Arc::new(http.clone()));
    let mut t = T { app, http, _dir: dir };
    line(&mut t, "kuol");
    line(&mut t, "correct horse");
    line(&mut t, "correct horse");
    key(&mut t, KeyCode::Enter);
    assert!(matches!(t.app.screen, Screen::Main));
    t
}

fn render(t: &T, w: u16, h: u16) -> String {
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(w, h)).unwrap();
    term.draw(|f| idazmahai_app::tui::view::draw(f, &t.app)).unwrap();
    let buf = term.backend().buffer();
    (0..h).map(|y| (0..w).map(|x| buf[(x, y)].symbol()).collect::<String>() + "\n").collect()
}

fn key(t: &mut T, code: KeyCode) {
    t.app.key(KeyEvent::new(code, KeyModifiers::NONE));
}
fn typ(t: &mut T, s: &str) {
    for c in s.chars() {
        key(t, KeyCode::Char(c));
    }
}
fn line(t: &mut T, s: &str) {
    typ(t, s);
    key(t, KeyCode::Enter);
}
fn go(t: &mut T, w: char) {
    key(t, KeyCode::Char('g'));
    key(t, KeyCode::Char(w));
}
fn sub(t: &mut T, name: &str) {
    for _ in 0..10 {
        if t.app.view().name() == name {
            return;
        }
        key(t, KeyCode::Char(']'));
    }
    panic!("no sub-view {name}");
}
fn select(t: &mut T, title: &str) {
    t.app.cursor = t.app.rows.iter().position(|r| r.title == title).unwrap_or_else(|| panic!("no row {title}"));
}
fn ok(t: &T) {
    if let Some((m, err, _)) = &t.app.toast {
        assert!(!err, "error: {m}");
    }
}
fn set_key(t: &mut T, provider: &str, secret: &str) {
    go(t, 'a');
    sub(t, "Integrations");
    select(t, provider);
    key(t, KeyCode::Char('K'));
    assert!(t.app.prompt.as_ref().unwrap().masked, "keys are typed masked");
    line(t, secret);
}

#[test]
fn api_keys_are_sent_but_never_stored_in_clear() {
    let mut t = fresh();
    go(&mut t, 'a');
    sub(&mut t, "Integrations");
    assert_eq!(t.app.rows.len(), 4, "soccer and F1 keys are separate");
    set_key(&mut t, "BigBallsData Soccer", "bbs_live_0123456789abcdef");
    ok(&t);
    assert!(t.app.toast.as_ref().unwrap().0.contains("works"), "{:?}", t.app.toast);
    let seen = t.http.seen.lock().unwrap().clone();
    let (_, headers) = seen.last().unwrap();
    assert!(headers.iter().any(|(k, v)| k == "x-api-key" && v == "bbs_live_0123456789abcdef"));
    let leaked: i64 = t
        .app
        .db()
        .read(async |c| {
            Ok(sqlx::query_scalar(
                "SELECT (SELECT count(*) FROM change_log WHERE coalesce(before,'') || coalesce(after,'') LIKE '%0123456789abcdef%')
                      + (SELECT count(*) FROM api_calls WHERE endpoint LIKE '%0123456789abcdef%' OR coalesce(error,'') LIKE '%0123456789abcdef%')",
            )
            .fetch_one(c)
            .await?)
        })
        .unwrap();
    assert_eq!(leaked, 0, "the key must not appear in the change log or call log");
    assert_eq!(t.app.rows.iter().find(|r| r.title == "BigBallsData Soccer").unwrap().status, "on");
    assert_eq!(t.app.rows.iter().find(|r| r.title == "BigBallsData F1").unwrap().status, "needs a key");
}

#[test]
fn built_in_teams_sync_and_see_matches_and_f1() {
    let mut t = fresh();
    set_key(&mut t, "BigBallsData Soccer", "bbs_soccer_1234");
    set_key(&mut t, "BigBallsData F1", "bbs_f1_5678");
    go(&mut t, '0');
    sub(&mut t, "Following");
    // Built in, read-only: nothing to add or remove.
    assert!(t.app.rows.len() > 50, "every built-in team is listed");
    assert!(!t.app.hints().iter().any(|(k, _)| *k == "n" || *k == "x" || *k == "D"));
    assert!(t.app.rows.iter().all(|r| r.cells[3].text != "found"), "not matched to the provider yet");
    key(&mut t, KeyCode::Char('r'));
    ok(&t);
    let state = |t: &T, list: &str, name: &str| {
        t.app.rows.iter().find(|r| r.cells[0].text == list && r.title == name).map(|r| r.cells[3].text.clone())
    };
    assert_eq!(state(&t, "Favourite", "Liverpool").as_deref(), Some("found"));
    assert_eq!(state(&t, "England", "Chelsea FC").as_deref(), Some("found"), "\"FC\" doesn't matter");
    assert_eq!(state(&t, "England", "Arsenal").as_deref(), Some("found"), "the men's team, not Arsenal Women");
    assert_eq!(state(&t, "Spain", "Real Madrid").as_deref(), Some("found"));
    assert_eq!(state(&t, "National", "USA").as_deref(), Some("found"), "USA is United States");
    assert_eq!(state(&t, "National", "England").as_deref(), Some("not found yet"), "never the U21 side");
    assert_eq!(state(&t, "England", "Brentford").as_deref(), Some("not found yet"));
    assert!(t.app.messages.iter().any(|m| m.contains("not found at the provider") && m.contains("Brentford")));

    sub(&mut t, "Soccer");
    assert_eq!(t.app.view().title_extra().as_deref(), Some("all matches"));
    let titles: Vec<&str> = t.app.rows.iter().map(|r| r.title.as_str()).collect();
    assert_eq!(
        titles,
        [
            "Real Madrid 1 – 1 Liverpool",
            "Liverpool – Chelsea FC",
            "Chelsea FC 0 – 0 Arsenal",
            "Liverpool 2 – 1 Arsenal",
        ],
        "this season: live and coming first, then finished, latest first; Burnley isn't listed and May is last season"
    );
    let live = t.app.rows.iter().find(|r| r.status == "Live").expect("live match");
    assert_eq!(live.cells[0].text, "63'");
    assert_eq!(live.cells[2].text, "1 – 1");
    key(&mut t, KeyCode::Char('v'));
    assert_eq!(t.app.view().title_extra().as_deref(), Some("favourite"));
    assert_eq!(t.app.rows.len(), 3);
    key(&mut t, KeyCode::Char('v'));
    assert_eq!(t.app.view().title_extra().as_deref(), Some("other matches"));
    assert_eq!(t.app.rows.iter().map(|r| r.title.as_str()).collect::<Vec<_>>(), ["Chelsea FC 0 – 0 Arsenal"]);
    assert!(t.app.rows[0].details.iter().all(|d| !matches!(d, Detail::Heading(h) if h == "Timeline")), "scores only");
    key(&mut t, KeyCode::Char('v'));
    assert_eq!(t.app.view().title_extra().as_deref(), Some("all matches"));

    // The favourite's finished match: its details were fetched once and are read from the DB.
    let seen = t.http.seen.lock().unwrap().clone();
    assert!(seen.iter().any(|(u, _)| u.contains("/v1/matches/m3/events?type=goals")), "goals only after the refusal");
    assert!(!seen.iter().any(|(u, _)| u.contains("/v1/matches/m5")), "no details for other matches");
    t.app.set_http(Arc::new(Recorded::new()));
    key(&mut t, KeyCode::Char('r')); // offline now: the sync fails, the stored details stay
    select(&mut t, "Liverpool 2 – 1 Arsenal");
    key(&mut t, KeyCode::Enter);
    let screen = render(&t, 160, 60);
    for want in [
        "12'  LIV  Goal  Salah (Szoboszlai)  1–0",
        "45+2'  ARS  Penalty goal  Saka  1–1",
        "81'  LIV  Goal  Gakpo  2–1",
        "goals only",
        "Possession",
        "58%",
        "LIV  4-3-3",
        "1 Alisson, 11 Salah",
        "Bench: 19 Elliott",
        "ARS  Ødegaard  Ankle",
    ] {
        assert!(screen.contains(want), "details show {want}:\n{screen}");
    }
    key(&mut t, KeyCode::Esc);

    go(&mut t, '0');
    sub(&mut t, "F1");
    t.app.set_http(Arc::new(t.http.clone()));
    key(&mut t, KeyCode::Char('r'));
    ok(&t);
    assert_eq!(
        t.app.rows.iter().map(|r| r.title.as_str()).collect::<Vec<_>>(),
        ["Abu Dhabi Grand Prix", "Desert Night Grand Prix"]
    );
    assert_eq!(t.app.rows[0].cells[3].text, "Max Verstappen", "the winner, from the stored classification");
    let text = |r: &idazmahai_app::tui::screen::Item| {
        r.details
            .iter()
            .map(|d| match d {
                Detail::Spans(p) => p.iter().map(|x| x.0.as_str()).collect::<String>(),
                Detail::Heading(h) | Detail::Text(h) => h.clone(),
                _ => String::new(),
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    let abu = text(&t.app.rows[0]);
    assert!(abu.contains("Race · final classification"), "{abu}");
    assert!(abu.contains("Lando Norris") && abu.contains("+3.1s"), "{abu}");
    assert!(abu.contains("Qualifying") && abu.contains("Charles Leclerc") && abu.contains("1:23.456"), "{abu}");
    assert!(!abu.contains("finish order"), "the finish order is only polled right after the race");
    let calls = t.http.seen.lock().unwrap().iter().filter(|(u, _)| u.contains("/v1/matches/s")).count();
    key(&mut t, KeyCode::Char('r'));
    let again = t.http.seen.lock().unwrap().iter().filter(|(u, _)| u.contains("/v1/matches/s")).count();
    assert_eq!(calls, again, "results are fetched once, then read from the DB");
    // A run that makes no call and finds the same as last time isn't written to the history.
    let runs = |t: &T| -> i64 {
        t.app
            .db()
            .read(async |c| {
                Ok(sqlx::query_scalar(
                    "SELECT count(*) FROM change_log WHERE record_type = 'FetchJob' AND after LIKE '%f1.results%'",
                )
                .fetch_one(c)
                .await?)
            })
            .unwrap()
    };
    let before = runs(&t);
    key(&mut t, KeyCode::Char('r'));
    assert_eq!(runs(&t), before, "idle: nothing recorded");

    // The calendar: what's coming, by day, matches and sessions together; past sessions left out.
    sub(&mut t, "Calendar");
    let cal: Vec<(String, String, String)> = t
        .app
        .rows
        .iter()
        .map(|r| (r.cells[0].text.clone(), r.cells[1].text.clone(), r.cells[2].text.clone()))
        .collect();
    let cal: Vec<(&str, &str, &str)> = cal.iter().map(|(a, b, c)| (a.as_str(), b.as_str(), c.as_str())).collect();
    assert_eq!(
        cal,
        [
            ("Today", "63'", "Real Madrid 1–1 Liverpool"),
            ("Sat 19 Dec", "15:00", "Liverpool – Chelsea FC"),
            ("", "15:00", "Desert Night Grand Prix · Qualifying"),
            ("Sun 20 Dec", "15:00", "Desert Night Grand Prix · Race"),
        ]
    );
    assert_eq!(t.app.rows[1].cells[3].text, "Premier League · Matchday 17", "the round, when the provider gives it");
    assert!(t.app.rows[2].details.iter().any(|d| matches!(d, Detail::Kv(k, v, _) if k == "Circuit" && !v.is_empty())));
}

#[test]
fn weather_for_a_place_with_coordinates() {
    let mut t = fresh();
    go(&mut t, 'a');
    sub(&mut t, "Places");
    key(&mut t, KeyCode::Char('n'));
    key(&mut t, KeyCode::Enter);
    line(&mut t, "Home");
    t.app.form.as_mut().unwrap().sel = 1;
    key(&mut t, KeyCode::Enter);
    line(&mut t, "Alexanderplatz 1");
    t.app.form.as_mut().unwrap().sel = 3;
    key(&mut t, KeyCode::Enter);
    line(&mut t, "52.52, 13.41");
    key(&mut t, KeyCode::Char('w'));
    assert!(t.app.form.is_none(), "{:?}", t.app.toast);
    key(&mut t, KeyCode::Char('W'));
    ok(&t);
    go(&mut t, '0');
    sub(&mut t, "Weather");
    key(&mut t, KeyCode::Char('r'));
    ok(&t);
    // One page per day: today and tomorrow.
    let days: Vec<(&str, &str)> = t.app.rows.iter().map(|r| (r.title.as_str(), r.status.as_str())).collect();
    assert_eq!(days, [("Mon 14 Dec", "Thunder"), ("Tue 15 Dec", "Snow")], "{:?}", t.app.messages);
    let screen = render(&t, 160, 44);
    assert!(!screen.contains("[e] edit"), "nothing to edit on the weather pages");
    assert!(screen.contains("temp °C") && screen.contains('●'), "the graph, not a table:\n{screen}");
    assert!(screen.contains('ϟ'), "thunder in the bars");
    // Details: current conditions, always open.
    for want in ["Now · Home", "Cloudy", "feels like", "88%", "14 km/h", "Next rain", "Updated", "just now"] {
        assert!(screen.contains(want), "details show {want}:\n{screen}");
    }
    key(&mut t, KeyCode::Char('t'));
    let screen = render(&t, 160, 44);
    assert!(screen.contains("temp °F"), "t switches units for the view");
    key(&mut t, KeyCode::Char('l'));
    assert_eq!(t.app.cursor, 1, "l: next day");
    let screen = render(&t, 160, 44);
    assert!(screen.contains("Tue 15 Dec · Home") && screen.contains("Snow"), "{screen}");
    key(&mut t, KeyCode::Left);
    assert_eq!(t.app.cursor, 0, "←: previous day");
    key(&mut t, KeyCode::Char('t'));
    let q = t.http.seen.lock().unwrap().iter().find(|(u, _)| u.contains("/v1/forecast")).cloned().unwrap().0;
    assert!(q.contains("latitude=52.52") && q.contains("longitude=13.41"));
}

#[test]
fn films_by_title_with_omdb() {
    let mut t = fresh();
    go(&mut t, '0');
    sub(&mut t, "Watchlist");
    key(&mut t, KeyCode::Char('n'));
    line(&mut t, "matrix");
    assert!(t.app.toast.as_ref().unwrap().1, "searching by title needs a key");
    key(&mut t, KeyCode::Char('n'));
    line(&mut t, "tt0111161");
    ok(&t);
    assert_eq!(t.app.rows.len(), 1, "an IMDb id works without a key");
    set_key(&mut t, "OMDb", "omdb1234");
    let url = t.http.seen.lock().unwrap().last().unwrap().0.clone();
    assert!(url.contains("apikey=omdb1234"), "OMDb takes the key in the query");
    go(&mut t, '0');
    sub(&mut t, "Watchlist");
    key(&mut t, KeyCode::Char('n'));
    line(&mut t, "matrix");
    key(&mut t, KeyCode::Enter);
    ok(&t);
    let m = t.app.rows.iter().find(|r| r.title == "The Matrix").expect("title from OMDb");
    assert_eq!(m.cells[1].text, "1999");
}

#[test]
fn each_feed_syncs_on_its_own() {
    let mut t = fresh();
    // Soccer without its key: `r` there says so, about soccer only.
    go(&mut t, '0');
    key(&mut t, KeyCode::Char('r'));
    let (msg, err, _) = t.app.toast.clone().unwrap();
    assert!(err && msg.contains("BigBallsData Soccer isn't set up"), "{msg}");
    assert!(!t.app.messages.iter().any(|m| m.contains("weather") || m.contains("f1")), "{:?}", t.app.messages);
    // `:sync` runs whatever is set up and skips the rest quietly: only weather needs no key,
    // and without a place it just says so.
    key(&mut t, KeyCode::Char(':'));
    line(&mut t, "sync");
    assert!(
        t.app.messages.iter().any(|m| m.contains("weather") && m.contains("no weather location")),
        "{:?}",
        t.app.messages
    );
    assert!(!t.app.messages.iter().any(|m| m.contains("f1.calendar") || m.contains("films")), "{:?}", t.app.messages);
    let seen = t.http.seen.lock().unwrap().clone();
    assert!(
        seen.iter().all(|(u, _)| !u.contains("bigballsdata") && !u.contains("omdb")),
        "no calls for feeds without keys"
    );
}

/// Weather needs no key and nothing from the other feeds: with no BigBallsData or OMDb key at
/// all, a place with coordinates gets its forecast, and no error mentions another feed.
#[test]
fn weather_works_without_any_other_feed() {
    let mut t = fresh();
    go(&mut t, 'a');
    sub(&mut t, "Places");
    key(&mut t, KeyCode::Char('n'));
    key(&mut t, KeyCode::Enter);
    line(&mut t, "Home");
    t.app.form.as_mut().unwrap().sel = 1;
    key(&mut t, KeyCode::Enter);
    line(&mut t, "Alexanderplatz 1");
    t.app.form.as_mut().unwrap().sel = 3;
    key(&mut t, KeyCode::Enter);
    line(&mut t, "52.52, 13.41");
    key(&mut t, KeyCode::Char('w'));
    key(&mut t, KeyCode::Char('W'));
    ok(&t);
    go(&mut t, '0');
    sub(&mut t, "Weather");
    key(&mut t, KeyCode::Char('r'));
    ok(&t);
    assert_eq!(t.app.rows.len(), 2, "{:?}", t.app.messages);
    assert!(t.app.messages.iter().all(|m| !m.contains("BigBallsData") && !m.contains("OMDb")), "{:?}", t.app.messages);
}

/// Each BigBallsData key is scoped to one sport: soccer calls carry the soccer key, F1 calls
/// the F1 key, and with only a soccer key the F1 calendar asks for its own key.
#[test]
fn soccer_and_f1_use_their_own_keys() {
    let mut t = fresh();
    set_key(&mut t, "BigBallsData Soccer", "bbs_soccer_1234");
    go(&mut t, '0');
    sub(&mut t, "F1");
    key(&mut t, KeyCode::Char('r'));
    let (msg, err, _) = t.app.toast.clone().unwrap();
    assert!(err && msg.contains("BigBallsData F1"), "F1 asks for its own key: {msg}");
    assert!(t.app.rows.is_empty());
    assert!(t.app.view().empty().contains("F1 key"));
    set_key(&mut t, "BigBallsData F1", "bbs_f1_5678");
    go(&mut t, '0');
    key(&mut t, KeyCode::Char('r'));
    sub(&mut t, "F1");
    key(&mut t, KeyCode::Char('r'));
    let seen = t.http.seen.lock().unwrap().clone();
    let key_of =
        |(_, h): &(String, Vec<(String, String)>)| h.iter().find(|(k, _)| k == "x-api-key").map(|(_, v)| v.clone());
    for call in seen.iter().filter(|(u, _)| u.contains("bigballsdata")) {
        let f1 = call.0.contains("sport=formula1") || call.0.contains("/v1/matches/s");
        let want = if f1 { "bbs_f1_5678" } else { "bbs_soccer_1234" };
        assert_eq!(key_of(call).as_deref(), Some(want), "{}", call.0);
    }
    assert!(seen.iter().any(|(u, _)| u.contains("sport=formula1")));
    sub(&mut t, "F1");
    assert_eq!(t.app.rows.len(), 2);
}

/// Soccer has no add-team key (the teams are built in), and weather syncs twice in a row
/// without spell clashes.
#[test]
fn no_adding_teams_and_weather_syncs_twice() {
    let mut t = fresh();
    go(&mut t, '0');
    sub(&mut t, "Soccer");
    assert!(t.app.hints().iter().any(|(k, a)| *k == "v" && a.contains("favourite")));
    assert!(!t.app.hints().iter().any(|(k, _)| *k == "n"), "no [n] here");
    key(&mut t, KeyCode::Char('n'));
    assert_eq!(t.app.view().name(), "Soccer");
    assert!(t.app.prompt.is_none());
    // Weather, synced twice.
    go(&mut t, 'a');
    sub(&mut t, "Places");
    key(&mut t, KeyCode::Char('n'));
    key(&mut t, KeyCode::Enter);
    line(&mut t, "Home");
    t.app.form.as_mut().unwrap().sel = 1;
    key(&mut t, KeyCode::Enter);
    line(&mut t, "Alexanderplatz 1");
    t.app.form.as_mut().unwrap().sel = 3;
    key(&mut t, KeyCode::Enter);
    line(&mut t, "52.52, 13.41");
    key(&mut t, KeyCode::Char('w'));
    key(&mut t, KeyCode::Char('W'));
    go(&mut t, '0');
    sub(&mut t, "Weather");
    key(&mut t, KeyCode::Char('r'));
    ok(&t);
    key(&mut t, KeyCode::Char('r'));
    ok(&t);
    assert!(!t.app.messages.iter().any(|m| m.contains("W3")), "{:?}", t.app.messages);
    // :messages opens the history as a list.
    key(&mut t, KeyCode::Char(':'));
    line(&mut t, "messages");
    assert!(t.app.show_messages);
    key(&mut t, KeyCode::Esc);
    assert!(!t.app.show_messages);
}

/// A live match that drops out of the provider's live list has ended: its final score is read
/// once, and the details of a favourite match wait for the statistics (30 minutes).
#[test]
fn a_live_match_that_ends_gets_its_final_score() {
    let mut t = fresh();
    set_key(&mut t, "BigBallsData Soccer", "bbs_soccer_1234");
    go(&mut t, '0');
    sub(&mut t, "Soccer");
    key(&mut t, KeyCode::Char('r'));
    ok(&t);
    assert!(t.app.rows.iter().any(|r| r.status == "Live"));
    let ended = Recorded::new().route("status=live", 200, r#"{"data": []}"#).route(
        "/v1/matches/m2",
        200,
        r#"{"data": {"id": "m2", "league": {"id": "ucl", "name": "UEFA Champions League"}, "kickoff_utc": "2026-12-14T08:00:00Z",
            "status": "finished", "home": {"id": "t-rma", "name": "Real Madrid"}, "away": {"id": "t-liv", "name": "Liverpool"},
            "score": {"home": 1, "away": 2}}}"#,
    );
    t.app.set_http(Arc::new(ended.clone()));
    key(&mut t, KeyCode::Char('r'));
    let m = t.app.rows.iter().find(|r| r.title.starts_with("Real Madrid")).unwrap();
    assert_eq!((m.title.as_str(), m.status.as_str()), ("Real Madrid 1 – 2 Liverpool", "Full time"));
    assert!(m.details.iter().any(|d| matches!(d, Detail::Kv(k, v, _) if k == "Details" && v.contains("30 minutes"))));
    let seen = ended.seen.lock().unwrap().clone();
    assert!(!seen.iter().any(|(u, _)| u.contains("/v1/teams")), "team fixtures keep their own clock: {seen:?}");
}
