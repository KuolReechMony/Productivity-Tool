//! Feeds end to end with recorded provider replies (no network): keys in Me → Integrations,
//! following teams, sync, soccer / F1 / weather / films on screen.

use std::sync::Arc;

use idazmahai_app::data::Db;
use idazmahai_app::feeds::http::Recorded;
use idazmahai_app::tui::app::{App, LineNumbers, Screen};
use idazmahai_core::Clock;
use idazmahai_core::time::FakeClock;
use idazmahai_vault::{KdfParams, Vault};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

struct T {
    app: App,
    http: Recorded,
    _dir: tempfile::TempDir,
}

const LEAGUES: &str = r#"{"data": [
  {"id": "epl", "sport": "football", "name": "Premier League", "country": "ENG"},
  {"id": "ucl", "sport": "football", "name": "UEFA Champions League"},
  {"id": "laliga", "sport": "football", "name": "La Liga", "country": "ESP"},
  {"id": "wsl", "sport": "football", "name": "Women's Super League", "country": "ENG"}
], "meta": {}, "error": null}"#;

const TEAMS: &str = r#"{"data": [
  {"id": "t-liv", "sport": "football", "name": "Liverpool", "native_name": null, "short_name": "LIV"},
  {"id": "t-che", "sport": "football", "name": "Chelsea", "native_name": null},
  {"id": "t-rma", "sport": "football", "name": "Real Madrid", "native_name": "Real Madrid CF"}
], "pagination": {"total": 3, "limit": 200, "offset": 0}}"#;

const LIV_MATCHES: &str = r#"{"data": [
  {"id": "m1", "sport": "football", "league": {"id": "epl", "name": "Premier League"}, "kickoff_utc": "2026-12-19T15:00:00Z",
   "status": "scheduled", "home": {"id": "t-liv", "name": "Liverpool"}, "away": {"id": "t-che", "name": "Chelsea"}, "round": 17},
  {"id": "m2", "sport": "football", "league": {"id": "ucl", "name": "UEFA Champions League"}, "kickoff_utc": "2026-12-14T08:00:00Z",
   "status": "live", "home": {"id": "t-rma", "name": "Real Madrid"}, "away": {"id": "t-liv", "name": "Liverpool"},
   "score": {"home": 1, "away": 1}, "minute": 63}
]}"#;

const F1: &str = r#"{"data": [
  {"id": "s1", "sport": "formula1", "league": "Abu Dhabi Grand Prix", "session_type": "practice", "name": "Practice 1", "kickoff_utc": "2026-12-04T09:30:00Z"},
  {"id": "s2", "sport": "formula1", "league": "Abu Dhabi Grand Prix", "session_type": "qualifying", "kickoff_utc": "2026-12-05T14:00:00Z"},
  {"id": "s3", "sport": "formula1", "league": "Abu Dhabi Grand Prix", "session_type": "race", "kickoff_utc": "2026-12-06T13:00:00Z", "round": 24}
]}"#;

fn forecast() -> String {
    // 10:00 UTC on 2026-12-14 and the next hours.
    let base = 1_797_242_400i64;
    let hours: Vec<i64> = (0..6).map(|h| base + h * 3600).collect();
    format!(
        r#"{{"hourly": {{"time": {:?}, "temperature_2m": [4.1, 4.5, 5.0, 5.2, 4.8, 4.0], "precipitation_probability": [10, 20, 80, 90, 40, 5],
            "precipitation": [0.0, 0.0, 1.6, 2.4, 0.2, 0.0]}},
            "daily": {{"time": [1797206400], "sunrise": [1797236000], "sunset": [1797265000]}},
            "minutely_15": {{"time": [1797249600, 1797250500, 1797251400], "precipitation": [0.4, 0.6, 0.0]}}}}"#,
        hours
    )
}

const OMDB_SEARCH: &str = r#"{"Search": [{"Title": "The Matrix", "Year": "1999", "imdbID": "tt0133093", "Type": "movie"}], "totalResults": "1", "Response": "True"}"#;
const OMDB_TITLE: &str = r#"{"Title": "The Matrix", "Year": "1999", "Runtime": "136 min", "Genre": "Action, Sci-Fi", "Poster": "N/A",
  "imdbRating": "8.7", "imdbID": "tt0133093", "Response": "True"}"#;

fn fresh() -> T {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(FakeClock::at("2026-12-14T10:00:00", "UTC"));
    let db = Db::open(&dir.path().join("idazmahai.db"), clock as Arc<dyn Clock>).unwrap();
    let mut app = App::new(db, Vault::with_params(KdfParams::INSECURE_FOR_TESTS), LineNumbers::Relative).unwrap();
    let http = Recorded::new()
        .route("/v1/leagues", 200, LEAGUES)
        .route("/v1/teams/t-liv/matches", 200, LIV_MATCHES)
        .route("/v1/teams/", 200, r#"{"data": []}"#)
        .route("/v1/teams?", 200, TEAMS)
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
    key(&mut t, KeyCode::Char(':'));
    line(&mut t, "mode personal");
    t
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
    assert_eq!(t.app.rows.len(), 3);
    set_key(&mut t, "BigBallsData", "bbs_live_0123456789abcdef");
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
    assert_eq!(t.app.rows.iter().find(|r| r.title == "BigBallsData").unwrap().status, "on");
}

#[test]
fn follow_teams_sync_and_see_matches_and_f1() {
    let mut t = fresh();
    set_key(&mut t, "BigBallsData", "bbs_key_1234");
    go(&mut t, '0');
    sub(&mut t, "Following");
    key(&mut t, KeyCode::Char('n'));
    line(&mut t, "Favourite");
    line(&mut t, "liverpool");
    key(&mut t, KeyCode::Enter); // first hit
    ok(&t);
    assert_eq!(t.app.rows.len(), 1);
    key(&mut t, KeyCode::Char('D'));
    ok(&t);
    let comps = t.app.rows.iter().filter(|r| r.cells[2].text == "competition").count();
    assert!(comps >= 3, "EPL + UCL (England), UCL + La Liga (Europe): {comps}");
    assert!(!t.app.rows.iter().any(|r| r.title.contains("Women")), "women's leagues aren't defaults");
    key(&mut t, KeyCode::Char('r'));
    sub(&mut t, "Soccer");
    assert_eq!(t.app.rows.len(), 2, "the scheduled EPL match and the live UCL match: {:?}", t.app.messages);
    let live = t.app.rows.iter().find(|r| r.status == "Live").expect("live match");
    assert_eq!(live.cells[0].text, "63'");
    assert_eq!(live.cells[2].text, "1 – 1");
    sub(&mut t, "F1");
    assert_eq!(t.app.rows.len(), 1);
    assert_eq!(t.app.rows[0].title, "Abu Dhabi Grand Prix");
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
    key(&mut t, KeyCode::Char('r'));
    sub(&mut t, "Weather");
    assert!(t.app.rows.len() >= 5, "{:?}", t.app.messages);
    assert!(t.app.rows.iter().any(|r| r.status == "Rain"));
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
fn sync_without_keys_reports_what_is_missing() {
    let mut t = fresh();
    go(&mut t, '0');
    key(&mut t, KeyCode::Char('r'));
    let (msg, err, _) = t.app.toast.clone().unwrap();
    assert!(err && msg.contains("off"), "{msg}");
    assert!(
        t.app.messages.iter().any(|m| m.contains("weather") && m.contains("no weather location")),
        "{:?}",
        t.app.messages
    );
}
