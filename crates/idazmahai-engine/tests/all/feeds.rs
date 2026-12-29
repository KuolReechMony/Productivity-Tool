//! Feeds end to end with recorded provider replies (no network): keys in Me → Integrations,
//! the built-in teams, sync, soccer / F1 / weather / films.

use crate::common;
#[path = "fixtures/feeds.rs"]
mod fixtures;

use std::sync::Arc;

use common::{T, clock, open_with};
use idazmahai_core::feeds::PrecipKind;
use idazmahai_core::settings::Module;
use idazmahai_engine::action::Action;
use idazmahai_engine::charts::Chart;
use idazmahai_engine::feeds::http::Recorded;
use idazmahai_engine::modules::feeds::film_card;
use idazmahai_engine::screen::{Detail, Item};

fn fresh() -> (T, Recorded) {
    let http = fixtures::replies();
    (open_with(clock("2026-12-14T10:00:00", "UTC"), Arc::new(http.clone()), |_| ()), http)
}

fn set_key(t: &mut T, provider: &str, secret: &str) {
    t.go(Module::Account, "Integrations");
    t.select(provider);
    t.act(Action::SetKey);
    assert!(t.asked.as_ref().unwrap().0.masked, "keys are typed masked");
    t.answer(secret);
}

fn home(t: &mut T) {
    t.go(Module::Account, "Places");
    t.create(&[(0, "Home"), (1, "Alexanderplatz 1"), (3, "52.52, 13.41")]);
    t.done(Action::UseForWeather);
}

fn text(r: &Item) -> String {
    let line = |d: &Detail| match d {
        Detail::Spans(p) => p.iter().map(|x| x.0.as_str()).collect::<String>(),
        Detail::Heading(h) | Detail::Text(h) => h.clone(),
        Detail::Kv(k, v, _) | Detail::IconKv(_, k, v, _) => format!("{k} {v}"),
        Detail::Big { value, unit, side, .. } => format!("{value} {unit} {}", side.join(" ")),
        _ => String::new(),
    };
    r.details.iter().map(line).collect::<Vec<_>>().join("\n")
}

#[test]
fn api_keys_are_sent_but_never_stored_in_clear() {
    let (mut t, http) = fresh();
    t.go(Module::Account, "Integrations");
    assert_eq!(t.ws.rows.len(), 7, "soccer and F1 keys are separate, and the last row is the server");
    set_key(&mut t, "BigBallsData Soccer", "bbs_live_0123456789abcdef");
    t.ok();
    assert!(t.ws.toast.as_ref().unwrap().0.contains("works"), "{:?}", t.ws.toast);
    let seen = http.seen.lock().unwrap().clone();
    let (_, headers) = seen.last().unwrap();
    assert!(headers.iter().any(|(k, v)| k == "x-api-key" && v == "bbs_live_0123456789abcdef"));
    let leaked: i64 = t
        .ws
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
    assert_eq!(t.ws.rows.iter().find(|r| r.title == "BigBallsData Soccer").unwrap().status, "Working");
    assert_eq!(t.ws.rows.iter().find(|r| r.title == "BigBallsData F1").unwrap().status, "Needs a key");
}

#[test]
fn built_in_teams_sync_and_see_matches_and_f1() {
    let (mut t, http) = fresh();
    set_key(&mut t, "BigBallsData Soccer", "bbs_soccer_1234");
    set_key(&mut t, "BigBallsData F1", "bbs_f1_5678");
    t.go(Module::Feeds, "Following");
    // Built in, read-only: nothing to add or remove.
    assert!(t.ws.rows.len() > 50, "every built-in team is listed");
    assert_eq!(t.ws.actions(), [(Action::Sync, t.ws.actions()[0].1)]);
    assert!(t.ws.rows.iter().all(|r| r.cells[3].text != "Found"), "not matched to the provider yet");
    t.act(Action::Sync);
    t.ok();
    let state = |t: &T, list: &str, name: &str| {
        t.ws.rows.iter().find(|r| r.cells[0].text == list && r.title == name).map(|r| r.cells[3].text.clone())
    };
    assert_eq!(state(&t, "Favourite", "Liverpool").as_deref(), Some("Found"));
    assert_eq!(state(&t, "England", "Chelsea FC").as_deref(), Some("Found"), "\"FC\" doesn't matter");
    assert_eq!(state(&t, "England", "Arsenal").as_deref(), Some("Found"), "the men's team, not Arsenal Women");
    assert_eq!(state(&t, "Spain", "Real Madrid").as_deref(), Some("Found"));
    assert_eq!(state(&t, "National", "USA").as_deref(), Some("Found"), "USA is United States");
    assert_eq!(state(&t, "National", "England").as_deref(), Some("Not found yet"), "never the U21 side");
    assert_eq!(state(&t, "England", "Brentford").as_deref(), Some("Not found yet"));
    assert!(t.ws.messages.iter().any(|m| m.contains("not found at the provider") && m.contains("Brentford")));

    t.go(Module::Feeds, "Soccer");
    assert_eq!(t.ws.view().title_extra().as_deref(), Some("all matches"));
    let titles: Vec<&str> = t.ws.rows.iter().map(|r| r.title.as_str()).collect();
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
    let live = t.ws.rows.iter().find(|r| r.status == "Live").expect("live match");
    assert_eq!((live.cells[0].text.as_str(), live.cells[4].text.as_str()), ("08:00", "63'"));
    assert_eq!(live.cells[2].text, "1 – 1");
    t.act(Action::CycleMatches);
    assert_eq!(t.ws.view().title_extra().as_deref(), Some("favourite"));
    assert_eq!(t.ws.rows.len(), 3);
    t.act(Action::CycleMatches);
    assert_eq!(t.ws.view().title_extra().as_deref(), Some("other matches"));
    assert_eq!(t.ws.rows.iter().map(|r| r.title.as_str()).collect::<Vec<_>>(), ["Chelsea FC 0 – 0 Arsenal"]);
    assert!(t.ws.rows[0].details.iter().all(|d| !matches!(d, Detail::Heading(h) if h == "Timeline")), "scores only");
    t.act(Action::CycleMatches);
    assert_eq!(t.ws.view().title_extra().as_deref(), Some("all matches"));

    // The favourite's finished match: its details were fetched once and are read from the DB.
    let seen = http.seen.lock().unwrap().clone();
    assert!(seen.iter().any(|(u, _)| u.contains("/v1/matches/m3/events?type=goals")), "goals only after the refusal");
    assert!(!seen.iter().any(|(u, _)| u.contains("/v1/matches/m5")), "no details for other matches");
    t.ws.set_http(Arc::new(Recorded::new()));
    t.act(Action::Sync); // offline now: the sync fails, the stored details stay
    t.select("Liverpool 2 – 1 Arsenal");
    let screen = text(t.ws.selected().unwrap());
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

    // Following tells what is next for a team, and how its last matches went.
    t.go(Module::Feeds, "Following");
    let ars = text(t.ws.rows.iter().find(|r| r.title == "Arsenal").unwrap());
    assert!(ars.contains("none known yet") && ars.contains("D   0 – 0   Chelsea FC (away)"), "{ars}");
    assert!(ars.contains("L   2 – 1   Liverpool (away)"), "{ars}");
    let che = text(t.ws.rows.iter().find(|r| r.title == "Chelsea FC").unwrap());
    assert!(che.contains("Against Liverpool (away)") && che.contains("Kickoff 2026-12-19 15:00"), "{che}");

    t.go(Module::Feeds, "F1");
    t.ws.set_http(Arc::new(http.clone()));
    t.act(Action::Sync);
    t.ok();
    assert_eq!(
        t.ws.rows.iter().map(|r| r.title.as_str()).collect::<Vec<_>>(),
        ["Abu Dhabi Grand Prix", "Desert Night Grand Prix"]
    );
    assert_eq!(t.ws.rows[0].cells[3].text, "Max Verstappen", "the winner, from the stored classification");
    let abu = text(&t.ws.rows[0]);
    assert!(abu.contains("Race · final classification"), "{abu}");
    assert!(abu.contains("Lando Norris") && abu.contains("+3.1s"), "{abu}");
    assert!(abu.contains("Qualifying") && abu.contains("Charles Leclerc") && abu.contains("1:23.456"), "{abu}");
    assert!(!abu.contains("finish order"), "the finish order is only polled right after the race");
    let calls = http.seen.lock().unwrap().iter().filter(|(u, _)| u.contains("/v1/matches/s")).count();
    t.act(Action::Sync);
    let again = http.seen.lock().unwrap().iter().filter(|(u, _)| u.contains("/v1/matches/s")).count();
    assert_eq!(calls, again, "results are fetched once, then read from the DB");
    // A run that makes no call and finds the same as last time isn't written to the history.
    let runs = |t: &T| -> i64 {
        t.ws.db()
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
    t.act(Action::Sync);
    assert_eq!(runs(&t), before, "idle: nothing recorded");

    // The calendar: what's coming, by day, matches and sessions together; past sessions left out.
    t.go(Module::Feeds, "Calendar");
    let cal: Vec<(String, String, String)> =
        t.ws.rows.iter().map(|r| (r.cells[0].text.clone(), r.cells[1].text.clone(), r.cells[2].text.clone())).collect();
    let cal: Vec<(&str, &str, &str)> = cal.iter().map(|(a, b, c)| (a.as_str(), b.as_str(), c.as_str())).collect();
    assert_eq!(
        cal,
        [
            ("Today", "63'", "Real Madrid 1–1 Liverpool"),
            ("Sat 19 Dec", "15:00", "Liverpool – Chelsea FC"),
            ("Sat 19 Dec", "15:00", "Desert Night Grand Prix · Qualifying"),
            ("Sun 20 Dec", "15:00", "Desert Night Grand Prix · Race"),
        ]
    );
    assert_eq!(t.ws.rows[1].cells[3].text, "Premier League · Matchday 17", "the round, when the provider gives it");
    // These replies name neither the track nor the country.
    let details = &t.ws.rows[2].details;
    assert!(details.iter().any(|d| matches!(d, Detail::Kv(k, _, _) if k == "Round")));
    assert!(!details.iter().any(|d| matches!(d, Detail::Kv(k, v, _) if k == "Circuit" || v.contains('?'))));
}

#[test]
fn weather_for_a_place_with_coordinates() {
    let (mut t, http) = fresh();
    home(&mut t);
    t.go(Module::Feeds, "Weather");
    t.act(Action::Sync);
    t.ok();
    // One page per day: today and tomorrow.
    let days: Vec<(&str, &str)> = t.ws.rows.iter().map(|r| (r.title.as_str(), r.status.as_str())).collect();
    assert_eq!(days, [("Mon 14 Dec", "Thunder"), ("Tue 15 Dec", "Snow")], "{:?}", t.ws.messages);
    assert!(!t.ws.actions().iter().any(|(a, _)| *a == Action::Edit), "nothing to edit on the weather pages");
    let day = |t: &T| match t.ws.view().chart(t.ws.selected().unwrap()) {
        Some(Chart::Weather(d)) => d,
        _ => panic!("a day's chart"),
    };
    let d = day(&t);
    assert_eq!((d.hours.len(), d.unit), (24, "°C"));
    assert!(d.hours[13].kind == Some(PrecipKind::Thunder) && d.hours[13].mm == 2.4 && d.hours[2].kind.is_none());
    let celsius = d.hours[10].temp;
    // Details: current conditions.
    let now = text(t.ws.selected().unwrap());
    for want in ["Now · Home", "Cloudy", "feels like", "88%", "14 km/h", "Next rain", "Updated", "just now"] {
        assert!(now.contains(want), "details show {want}:\n{now}");
    }
    t.act(Action::ToggleUnits);
    let d = day(&t);
    assert!(d.unit == "°F" && (d.hours[10].temp - (celsius * 1.8 + 32.0)).abs() < 0.1, "units switch for the view");
    t.act(Action::ToggleUnits);
    t.ws.move_cursor(1);
    assert!(day(&t).hours[18].kind == Some(PrecipKind::Snow));
    let q = http.seen.lock().unwrap().iter().find(|(u, _)| u.contains("/v1/forecast")).cloned().unwrap().0;
    assert!(q.contains("latitude=52.52") && q.contains("longitude=13.41"));
}

#[test]
fn films_by_title_with_omdb() {
    let (mut t, http) = fresh();
    t.go(Module::Feeds, "Films");
    assert!(t.ws.search_films("matrix").is_err(), "searching by title needs a key");
    t.create(&[(0, "tt0111161")]);
    assert_eq!(t.ws.rows.len(), 1, "an IMDb id works without a key");
    set_key(&mut t, "OMDb", "omdb1234");
    let url = http.seen.lock().unwrap().last().unwrap().0.clone();
    assert!(url.contains("apikey=omdb1234"), "OMDb takes the key in the query");
    t.go(Module::Feeds, "Films");
    let hit = t.ws.search_films("matrix").unwrap().remove(0);
    t.create(&[(0, &hit.imdb_id)]);
    t.ok();
    let m = t.ws.rows.iter().find(|r| r.title == "The Matrix").expect("title from OMDb");
    assert_eq!(m.cells[2].text, "1999");
}

#[test]
fn a_series_is_watched_by_the_episode() {
    let (mut t, _) = fresh();
    set_key(&mut t, "OMDb", "omdb1234");
    t.go(Module::Feeds, "Films");
    t.create(&[(0, "tt0903747")]);
    t.ok();
    t.act(Action::Sync);
    t.ok();
    t.select("Breaking Bad");
    let cells = |t: &T| {
        let r = t.ws.selected().unwrap();
        (r.status.clone(), r.cells[4].text.clone())
    };
    assert_eq!(cells(&t), ("To watch".into(), "[0/7, 0/13]".into()));
    assert_eq!(t.ws.selected().unwrap().cells[3].text, "49m");
    let id = t.ws.selected().unwrap().id;
    let film = |t: &T| film_card(t.ws.db(), id).unwrap().unwrap();
    assert!(film(&t).1.unwrap().poster.is_some_and(|p| p.is_file()), "the poster is kept on disk");
    let seven: Vec<u16> = (1..=7).collect();
    t.ws.set_episodes(id, 1, &seven).unwrap();
    t.ws.set_episodes(id, 2, &[1, 2]).unwrap();
    assert_eq!(cells(&t), ("Watching".into(), "[7/7, 2/13]".into()));
    assert!(t.ws.set_episodes(id, 0, &[1]).is_err(), "there is no season 0");
    // Watched it: the whole of it.
    t.act(Action::LogWatched);
    t.answer("2026-12-13");
    t.answer("10");
    t.ok();
    assert_eq!(cells(&t), ("Watched".into(), "[7/7, 13/13]".into()));
    assert!(film(&t).1.unwrap().trailer_link().contains("search_query=Breaking+Bad+2008+trailer"));
}

#[test]
fn a_trailer_comes_from_tmdb() {
    let (mut t, _) = fresh();
    set_key(&mut t, "OMDb", "omdb1234");
    set_key(&mut t, "TMDB", "tmdb1234");
    t.go(Module::Feeds, "Films");
    t.create(&[(0, "tt0133093")]);
    t.ws.sync_now(None);
    t.select("The Matrix");
    assert_eq!(t.ws.selected().unwrap().cells[3].text, "2h 16m");
    assert!(!t.ws.actions().iter().any(|(a, _)| *a == Action::PickEpisodes), "a film has no episodes");
    let (_, facts) = film_card(t.ws.db(), t.ws.selected().unwrap().id).unwrap().unwrap();
    assert_eq!(facts.unwrap().trailer.as_deref(), Some("https://www.youtube.com/watch?v=neo"), "{:?}", t.ws.messages);
}

#[test]
fn each_feed_syncs_on_its_own() {
    let (mut t, http) = fresh();
    // Soccer without its key: `r` there says so, about soccer only.
    t.go(Module::Feeds, "Soccer");
    t.act(Action::Sync);
    let (msg, err, _) = t.ws.toast.clone().unwrap();
    assert!(err && msg.contains("BigBallsData Soccer isn't set up"), "{msg}");
    assert!(!t.ws.messages.iter().any(|m| m.contains("weather") || m.contains("f1")), "{:?}", t.ws.messages);
    // `:sync` runs whatever is set up and skips the rest quietly: only weather needs no key,
    // and without a place it just says so.
    t.ws.sync_now(None);
    assert!(
        t.ws.messages.iter().any(|m| m.contains("weather") && m.contains("no weather location")),
        "{:?}",
        t.ws.messages
    );
    assert!(!t.ws.messages.iter().any(|m| m.contains("f1.calendar") || m.contains("films")), "{:?}", t.ws.messages);
    let seen = http.seen.lock().unwrap().clone();
    assert!(
        seen.iter().all(|(u, _)| !u.contains("bigballsdata") && !u.contains("omdb")),
        "no calls for feeds without keys"
    );
}

/// Weather needs no key and nothing from the other feeds: with no BigBallsData or OMDb key at
/// all, a place with coordinates gets its forecast, and no error mentions another feed.
#[test]
fn weather_works_without_any_other_feed() {
    let (mut t, _) = fresh();
    home(&mut t);
    t.go(Module::Feeds, "Weather");
    t.act(Action::Sync);
    t.ok();
    assert_eq!(t.ws.rows.len(), 2, "{:?}", t.ws.messages);
    assert!(t.ws.messages.iter().all(|m| !m.contains("BigBallsData") && !m.contains("OMDb")), "{:?}", t.ws.messages);
}

/// Each BigBallsData key is scoped to one sport: soccer calls carry the soccer key, F1 calls
/// the F1 key, and with only a soccer key the F1 calendar asks for its own key.
#[test]
fn soccer_and_f1_use_their_own_keys() {
    let (mut t, http) = fresh();
    set_key(&mut t, "BigBallsData Soccer", "bbs_soccer_1234");
    t.go(Module::Feeds, "F1");
    t.act(Action::Sync);
    let (msg, err, _) = t.ws.toast.clone().unwrap();
    assert!(err && msg.contains("BigBallsData F1"), "F1 asks for its own key: {msg}");
    assert!(t.ws.rows.is_empty());
    assert!(t.ws.view().empty().contains("F1 key"));
    set_key(&mut t, "BigBallsData F1", "bbs_f1_5678");
    t.go(Module::Feeds, "Soccer");
    t.act(Action::Sync);
    t.go(Module::Feeds, "F1");
    t.act(Action::Sync);
    let seen = http.seen.lock().unwrap().clone();
    let key_of =
        |(_, h): &(String, Vec<(String, String)>)| h.iter().find(|(k, _)| k == "x-api-key").map(|(_, v)| v.clone());
    for call in seen.iter().filter(|(u, _)| u.contains("bigballsdata")) {
        let f1 = call.0.contains("sport=formula1") || call.0.contains("/v1/matches/s");
        let want = if f1 { "bbs_f1_5678" } else { "bbs_soccer_1234" };
        assert_eq!(key_of(call).as_deref(), Some(want), "{}", call.0);
    }
    assert!(seen.iter().any(|(u, _)| u.contains("sport=formula1")));
    t.go(Module::Feeds, "F1");
    assert_eq!(t.ws.rows.len(), 2);
}

/// Soccer has no add-team key (the teams are built in), and weather syncs twice in a row
/// without spell clashes.
#[test]
fn no_adding_teams_and_weather_syncs_twice() {
    let (mut t, _) = fresh();
    t.go(Module::Feeds, "Soccer");
    assert!(t.ws.actions().iter().any(|(a, l)| *a == Action::CycleMatches && l.contains("favourite")));
    t.act(Action::New);
    assert!(t.ws.form.is_none() && t.asked.is_none());
    // Weather, synced twice.
    home(&mut t);
    t.go(Module::Feeds, "Weather");
    t.act(Action::Sync);
    t.ok();
    t.act(Action::Sync);
    t.ok();
    assert!(!t.ws.messages.iter().any(|m| m.contains("W3")), "{:?}", t.ws.messages);
}

/// A live match that drops out of the provider's live list has ended: its final score is read
/// once, and the details of a favourite match wait for the statistics (30 minutes).
#[test]
fn a_live_match_that_ends_gets_its_final_score() {
    let (mut t, _) = fresh();
    set_key(&mut t, "BigBallsData Soccer", "bbs_soccer_1234");
    t.go(Module::Feeds, "Soccer");
    t.act(Action::Sync);
    t.ok();
    assert!(t.ws.rows.iter().any(|r| r.status == "Live"));
    let ended = Recorded::new().route("status=live", 200, r#"{"data": []}"#).route(
        "/v1/matches/m2",
        200,
        r#"{"data": {"id": "m2", "league": {"id": "ucl", "name": "UEFA Champions League"}, "kickoff_utc": "2026-12-14T08:00:00Z",
            "status": "finished", "home": {"id": "t-rma", "name": "Real Madrid"}, "away": {"id": "t-liv", "name": "Liverpool"},
            "score": {"home": 1, "away": 2}}}"#,
    );
    t.ws.set_http(Arc::new(ended.clone()));
    t.act(Action::Sync);
    let m = t.ws.rows.iter().find(|r| r.title.starts_with("Real Madrid")).unwrap();
    assert_eq!((m.title.as_str(), m.status.as_str()), ("Real Madrid 1 – 2 Liverpool", "Full time"));
    assert!(m.details.iter().any(|d| matches!(d, Detail::Kv(k, v, _) if k == "Details" && v.contains("30 minutes"))));
    let seen = ended.seen.lock().unwrap().clone();
    assert!(!seen.iter().any(|(u, _)| u.contains("/v1/teams")), "team fixtures keep their own clock: {seen:?}");
}
