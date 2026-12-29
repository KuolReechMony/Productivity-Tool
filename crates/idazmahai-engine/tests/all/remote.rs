//! The desktop's side of the server, with a recorded server.

use std::sync::Arc;

use idazmahai_core::settings::Module;
use idazmahai_engine::action::Action;
use idazmahai_engine::feeds::call::{Net, Source, get_json};
use idazmahai_engine::feeds::http::Recorded;
use idazmahai_engine::modules::feeds::film_card;
use idazmahai_engine::modules::integrations::{Check, SERVER};
use idazmahai_engine::remote::client::{Sync, Through, connected, link, shared};
use idazmahai_engine::remote::{FilmChange, Snapshot, apply, snapshot};
use idazmahai_vault::DataKey;

use crate::common::{T, clock, open_with, pw};

const FILM: &str = r#"{"Response":"True","imdbID":"tt0903747","Title":"Breaking Bad","Type":"series","Year":"2008-2013","totalSeasons":"1"}"#;

fn key(t: &T) -> DataKey {
    t.ws.cx().net.unwrap().key.clone()
}

fn with(http: &Recorded) -> T {
    open_with(clock("2026-12-14T10:00:00", "Europe/Berlin"), Arc::new(http.clone()), |_| ())
}

fn connect(t: &T) -> Result<String, String> {
    Check::connect(&t.ws.cx(), "home.example.com/", pw("hunter2 hunter2"))?.run()
}

#[test]
fn a_snapshot_says_what_when_and_where_but_not_how_much() {
    let mut t = with(&Recorded::new());
    t.go(Module::Tasks, "Open");
    t.create(&[(0, "Pay rent")]);
    let s = snapshot(&t.ws.cx(), 7).unwrap();
    assert_eq!((s.tz.as_str(), s.applied_through, s.fahrenheit), ("Europe/Berlin", 7, false));
    let task = s.agenda.iter().find(|e| e.title == "Pay rent").expect("the task");
    assert_eq!((task.module.as_str(), task.kind.as_str()), ("Tasks", "Task"));
    let text = serde_json::to_string(&s).unwrap();
    assert_eq!(serde_json::from_str::<Snapshot>(&text).unwrap(), s);
    for private in ["amount", "notes\":\"", "currency"] {
        assert!(!text.contains(private), "{private}");
    }
}

#[test]
fn changes_from_the_phone_are_made_once() {
    let t = with(&Recorded::new());
    let db = t.ws.db();
    let entry = db.clock().new_id();
    let film = || film_card(db, entry).unwrap().unwrap().0;
    let add = FilmChange::Add { entry, imdb: "tt0133093".into() };
    apply(db, &add).unwrap();
    apply(db, &add).unwrap();
    assert_eq!(film().imdb_id.as_str(), "tt0133093");
    let on = db.clock().today();
    apply(db, &FilmChange::Watched { entry, on, rating: Some(9) }).unwrap();
    assert_eq!(film().viewings.len(), 1);
    apply(db, &FilmChange::Unwatched { entry }).unwrap();
    apply(db, &FilmChange::Unwatched { entry }).unwrap();
    assert!(film().viewings.is_empty());
    let gone = db.clock().new_id();
    apply(db, &FilmChange::Watched { entry: gone, on, rating: None }).unwrap();
    assert!(apply(db, &FilmChange::Add { entry: gone, imdb: "matrix".into() }).is_err());
}

#[test]
fn the_connection_is_kept_and_can_be_given_up() {
    let http = Recorded::new().route("/api/login", 200, r#"{"token":"tok"}"#).route("/api/desktop/news", 200, "{}");
    let mut t = with(&http);
    let cx = t.ws.cx();
    let bad = |a: &str| Check::connect(&cx, a, pw("x")).err().unwrap();
    assert!(bad("http://home.example.com").contains("https://"));
    assert!(Check::connect(&cx, "home.example.com", pw("")).is_err());
    assert_eq!(connect(&t).unwrap(), "connected to https://home.example.com");
    assert_eq!(connected(t.ws.db()).as_deref(), Some("https://home.example.com"));
    t.go(Module::Account, "Integrations");
    t.ws.select(SERVER);
    assert_eq!(t.ws.selected().unwrap().status, "Working");
    t.act(Action::RevokeKey);
    t.ok();
    assert_eq!(t.ws.selected().unwrap().status, "Off");
    assert!(link(t.ws.db(), &key(&t)).is_none());
}

#[test]
fn a_refused_password_keeps_nothing() {
    let http = Recorded::new().route("/api/login", 401, r#"{"error":"wrong password"}"#);
    let t = with(&http);
    assert!(connect(&t).unwrap_err().contains("wrong password"));
    assert!(connected(t.ws.db()).is_none());
}

#[test]
fn a_round_brings_changes_and_alerts_and_sends_what_is_new() {
    let entry = "0194d8c2-0000-7000-8000-000000000001";
    let news = format!(
        r#"{{"commands":[{{"seq":3,"change":{{"do":"add","entry":"{entry}","imdb":"tt0133093"}}}}],
            "alerts":[{{"id":5,"at":0,"kind":"Soccer","title":"Kick-off","body":"Liverpool"}}],"last_alert":5}}"#
    );
    let http = Recorded::new()
        .route("/api/login", 200, r#"{"token":"tok"}"#)
        .route("/api/desktop/news", 200, &news)
        .route("/api/desktop/", 200, "{}");
    let t = with(&http);
    connect(&t).unwrap();
    let (db, key) = (t.ws.db(), key(&t));
    let mut sync = Sync::new(Arc::new(http.clone()), key.clone(), shared(db, &key));
    let round = sync.round(db, &t.ws.options);
    assert_eq!(round.error, None);
    assert!(round.changed && round.alerts[0].title == "Kick-off");
    let sent = http.sent.lock().unwrap().clone();
    let (url, body) = sent.last().unwrap();
    assert!(url.ends_with("/api/desktop/snapshot"));
    let s: Snapshot = serde_json::from_str(body).unwrap();
    assert_eq!((s.films.len(), s.applied_through), (1, 3), "with the change that was just made");
    let n = sent.len();
    sync.round(db, &t.ws.options);
    assert_eq!(http.sent.lock().unwrap().len(), n, "nothing new, nothing sent");
    let seen = http.seen.lock().unwrap();
    assert!(seen.iter().skip(1).all(|(_, h)| h.iter().any(|(k, v)| k == "authorization" && v == "Bearer tok")));
}

#[test]
fn feeds_go_through_the_server_and_around_it_when_it_is_down() {
    let fetch = |server: u16| {
        let http = Recorded::new()
            .route("/api/login", 200, r#"{"token":"tok"}"#)
            .route("home.example.com/api/provider/weather/", server, r#"{"by":"server"}"#)
            .route("open-meteo.com", 200, r#"{"by":"provider"}"#);
        let t = with(&http);
        connect(&t).unwrap();
        let (db, key) = (t.ws.db(), key(&t));
        let net = Net::new(Arc::new(Through::new(Arc::new(http.clone()), shared(db, &key))), key);
        let f = get_json(db, &net, Source::Weather, "x", "/v1/forecast", "/v1/forecast", &[("latitude", "1".into())]);
        let urls: Vec<String> = http.seen.lock().unwrap().iter().map(|(u, _)| u.clone()).collect();
        (f.unwrap().json["by"].as_str().unwrap().to_string(), urls)
    };
    let (by, urls) = fetch(200);
    assert_eq!(by, "server");
    assert_eq!(urls[1], "https://home.example.com/api/provider/weather/v1/forecast?latitude=1");
    for down in [421, 502, 530] {
        assert_eq!(fetch(down).0, "provider");
    }
}

#[test]
fn episodes_are_set_from_the_phone() {
    let season = r#"{"Response":"True","Season":"1","Episodes":[{"Episode":"1","Title":"a","Released":"2008-01-20"},{"Episode":"2","Title":"b","Released":"2008-01-27"}]}"#;
    let http = Recorded::new().route("Season=1", 200, season).route("omdbapi.com", 200, FILM);
    let mut t = with(&http);
    t.go(Module::Account, "Integrations");
    t.select("OMDb");
    t.act(Action::SetKey);
    t.answer("omdb1234");
    t.go(Module::Feeds, "Films");
    t.create(&[(0, "tt0903747")]);
    t.act(Action::Sync);
    let entry = t.ws.selected().unwrap().id;
    apply(t.ws.db(), &FilmChange::Episodes { entry, season: 1, watched: vec![2] }).unwrap();
    let (e, facts) = film_card(t.ws.db(), entry).unwrap().unwrap();
    assert_eq!(facts.unwrap().progress(&e), "[1/2]");
}
