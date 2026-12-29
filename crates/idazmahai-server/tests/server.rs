//! The server as the desktop app and the phone use it: over real connections, with recorded
//! providers.

#[path = "../../idazmahai-engine/tests/all/fixtures/feeds.rs"]
mod fixtures;

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::Receiver;

use idazmahai_core::tasks::{NewTask, Task};
use idazmahai_core::time::{Clock, FakeClock, SignedDuration};
use idazmahai_core::types::NonEmptyString;
use idazmahai_engine::data::Db;
use idazmahai_engine::feeds::call::{Net, Source, get_json};
use idazmahai_engine::feeds::http::{Http, Recorded, Response, Ureq};
use idazmahai_engine::options::Options;
use idazmahai_engine::remote::client::{self, Sync, Through, shared};
use idazmahai_server::app::App;
use idazmahai_server::web;
use idazmahai_vault::{DataKey, KdfParams, random_bytes};
use serde_json::{Value, json};

const PASSWORD: &str = "correct horse battery";

struct Server {
    app: Arc<App>,
    fetch: Receiver<Source>,
    url: String,
    dir: tempfile::TempDir,
    clock: Arc<FakeClock>,
    providers: Recorded,
}

fn set_password(dir: &Path, p: &str) {
    App::set_password(dir, KdfParams::INSECURE_FOR_TESTS, &p.into()).unwrap();
}

fn server() -> Server {
    let dir = tempfile::tempdir().unwrap();
    set_password(dir.path(), PASSWORD);
    let clock = Arc::new(FakeClock::at("2026-12-14T10:00:00", "UTC"));
    let providers = fixtures::replies();
    let (app, fetch) = App::open(dir.path(), clock.clone(), Arc::new(providers.clone()), None).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let router = web::router(app.clone());
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
        rt.block_on(async {
            let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            tx.send(l.local_addr().unwrap()).unwrap();
            axum::serve(l, router).await.unwrap();
        });
    });
    let url = format!("http://{}", rx.recv().unwrap());
    Server { app, fetch, url, dir, clock, providers }
}

impl Server {
    /// Fetches what is waiting to be fetched, as the background does.
    fn sync(&self) {
        let db = Db::open(&self.dir.path().join("feeds.db"), self.clock.clone()).unwrap();
        let net =
            Net::new(Arc::new(self.providers.clone()), idazmahai_server::saved::data_key(self.dir.path()).unwrap());
        for s in self.fetch.try_iter() {
            idazmahai_engine::feeds::jobs::run_all(&db, &net, Some(s));
        }
        self.app.rebuild().unwrap();
    }
    fn phone(&self) -> Phone {
        let body = json!({"password": PASSWORD, "name": "Galaxy", "kind": "phone"});
        let r = Ureq::new().send("POST", &format!("{}/api/login", self.url), &json_type(), body.to_string().as_bytes());
        let v: Value = serde_json::from_slice(&r.unwrap().body).unwrap();
        Phone { url: self.url.clone(), token: v["token"].as_str().unwrap().into(), http: Ureq::new() }
    }
}

fn json_type() -> Vec<(String, String)> {
    vec![("content-type".into(), "application/json".into())]
}

struct Phone {
    url: String,
    token: String,
    http: Ureq,
}

impl Phone {
    fn headers(&self) -> Vec<(String, String)> {
        let mut h = json_type();
        h.push(("authorization".into(), format!("Bearer {}", self.token)));
        h
    }
    fn raw(&self, path: &str) -> Response {
        self.http.get(&format!("{}{path}", self.url), &self.headers()).unwrap()
    }
    fn get(&self, path: &str) -> Value {
        let r = self.raw(path);
        assert_eq!(r.status, 200, "{}", String::from_utf8_lossy(&r.body));
        serde_json::from_slice(&r.body).unwrap()
    }
    fn send(&self, method: &str, path: &str, body: &Value) -> (u16, Value) {
        let url = format!("{}{path}", self.url);
        let r = self.http.send(method, &url, &self.headers(), body.to_string().as_bytes()).unwrap();
        (r.status, serde_json::from_slice(&r.body).unwrap())
    }
}

/// A desktop with its own database.
struct Desktop {
    db: Db,
    key: DataKey,
    _dir: tempfile::TempDir,
}

impl Desktop {
    fn new(clock: Arc<FakeClock>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("idazmahai.db"), clock).unwrap();
        idazmahai_engine::feeds::jobs::seed(&db).unwrap();
        Self { db, key: DataKey::from_bytes(random_bytes()), _dir: dir }
    }
    fn connect(&self, s: &Server) -> Sync {
        client::connect(&self.db, &self.key, &Ureq::new(), &s.url, &PASSWORD.into()).unwrap();
        Sync::new(Arc::new(Ureq::new()), self.key.clone(), shared(&self.db, &self.key))
    }
}

/// What a desktop with nothing in it sends, with `more`.
fn snapshot(more: Value) -> Value {
    let mut s = json!({
        "tz": "Europe/Berlin", "fahrenheit": false, "sunday_first": false, "muted": [], "due": [], "agenda": [],
        "films": [], "place": null, "applied_through": 0,
    });
    s.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    s
}

fn dated(kind: &str, title: &str, start: &str, end: Option<&str>, all_day: bool) -> Value {
    let at = |t: &str| t.parse::<jiff::Timestamp>().unwrap().as_second();
    json!({"id": uuid::Uuid::now_v7(), "module": "Tasks", "kind": kind, "title": title, "place": "Room 5",
        "start": at(start), "end": end.map(at), "all_day": all_day, "done": false})
}

#[test]
fn only_the_password_gets_in() {
    let s = server();
    let mut p = s.phone();
    assert_eq!(p.raw("/api/phone/state").status, 404, "logged in, but there is nothing to show yet");
    let token = std::mem::replace(&mut p.token, "made up".into());
    for path in
        ["/api/phone/state", "/api/desktop/news?alerts=0", "/api/alerts?alerts=0", "/api/events", "/api/images/x"]
    {
        assert_eq!(p.raw(path).status, 401, "{path}");
    }
    assert_eq!(p.raw("/api/provider/weather/v1/forecast").status, 421);
    p.token = token;
    set_password(s.dir.path(), "another long password");
    assert_eq!(p.raw("/api/phone/state").status, 401, "a new password logs everyone out");
    let mut statuses = vec![];
    for _ in 0..6 {
        let wrong = json!({"password": PASSWORD, "name": "x", "kind": "phone"});
        statuses.push(p.send("POST", "/api/login", &wrong).0);
    }
    assert_eq!(statuses, [401, 401, 401, 401, 401, 429]);
    let kept = std::fs::read_to_string(s.dir.path().join("state.json")).unwrap();
    assert!(!kept.contains(&p.token), "only the token's hash is kept");
    assert!(App::set_password(s.dir.path(), KdfParams::INSECURE_FOR_TESTS, &"short".into()).is_err());
}

#[test]
fn the_phone_sees_what_the_desktop_has_and_changes_films() {
    let s = server();
    let d = Desktop::new(s.clock.clone());
    let c = s.clock.clone();
    let title = NonEmptyString::parse("Pay rent").unwrap();
    let new = NewTask::new(title, c.now_civil().saturating_add(SignedDuration::from_hours(48)));
    let task = Task::try_new(&*c, new).unwrap();
    d.db.write(async |tx| tx.create_task(&task).await).unwrap();
    let mut sync = d.connect(&s);
    let round = sync.round(&d.db, &Options::default());
    assert_eq!(round.error, None);
    let p = s.phone();
    let state = p.get("/api/phone/state");
    assert_eq!(state["due"][0]["title"], "Pay rent");
    assert_eq!(state["agenda"][0]["kind"], "Task");

    // Added on the phone, it gets to the desktop, and stays on the server when that sends its own.
    let entry = uuid::Uuid::now_v7().to_string();
    let (status, _) = p.send("POST", "/api/phone/films", &json!({"do": "add", "entry": entry, "imdb": "tt0133093"}));
    assert_eq!(status, 200);
    assert_eq!(p.get("/api/phone/state")["films"][0]["id"], entry);
    assert_eq!(p.send("POST", "/api/phone/films", &json!({"do": "add", "entry": entry, "imdb": "x"})).0, 422);
    assert!(sync.round(&d.db, &Options::default()).error.is_none());
    std::thread::sleep(std::time::Duration::from_millis(10));
    let mut fresh = Sync::new(Arc::new(Ureq::new()), d.key.clone(), shared(&d.db, &d.key));
    assert!(fresh.round(&d.db, &Options::default()).changed);
    let films = d.db.read(async |c| idazmahai_store::queries::live::<idazmahai_core::feeds::FilmEntry>(c, false).await);
    assert_eq!(films.unwrap()[0].meta.id.to_string(), entry);
    let news = p.get("/api/desktop/news?commands=0&alerts=0");
    assert_eq!(news["commands"], json!([]), "the desktop has it, so it is forgotten");
    assert_eq!(p.get("/api/phone/state")["films"][0]["id"], entry);
}

#[test]
fn a_change_the_desktop_has_not_seen_survives_its_snapshot() {
    let s = server();
    let p = s.phone();
    p.send("PUT", "/api/desktop/snapshot", &snapshot(json!({})));
    let entry = uuid::Uuid::now_v7().to_string();
    p.send("POST", "/api/phone/films", &json!({"do": "add", "entry": entry, "imdb": "tt0133093"}));
    p.send("PUT", "/api/desktop/snapshot", &snapshot(json!({})));
    assert_eq!(p.get("/api/phone/state")["films"].as_array().unwrap().len(), 1);
    p.send("PUT", "/api/desktop/snapshot", &snapshot(json!({"applied_through": 1})));
    assert_eq!(p.get("/api/phone/state")["films"], json!([]), "the desktop had it and removed it");
}

#[test]
fn feeds_are_fetched_with_the_desktops_keys_and_only_once() {
    let s = server();
    let p = s.phone();
    p.send("PUT", "/api/desktop/snapshot", &snapshot(json!({})));
    assert_eq!(p.raw("/api/provider/films/?i=tt0133093").status, 421, "no key yet");
    let keys = json!({"soccer": "bbs_soccer_1234", "f1": "bbs_f1_1234", "films": "omdb1234"});
    assert_eq!(p.send("PUT", "/api/desktop/keys", &keys).0, 200);
    s.sync();
    let state = p.get("/api/phone/state");
    assert!(!state["matches"].as_array().unwrap().is_empty());
    assert!(!state["races"].as_array().unwrap().is_empty());
    assert!(state["agenda"].as_array().unwrap().iter().any(|e| e["module"] == "Feeds"), "matches are in the calendar");
    assert_eq!(state["film_search"], true);
    let told = s.app.look().unwrap();
    assert!(told.iter().any(|a| a.title == "Real Madrid 1–1 Liverpool" && a.body.starts_with("63'")), "{told:?}");
    assert!(!p.get("/api/phone/search?q=matrix").as_array().unwrap().is_empty());
    s.providers.seen.lock().unwrap().clear();
    for _ in 0..3 {
        assert_eq!(p.raw("/api/provider/films/?i=tt0133093").status, 200);
    }
    let seen = s.providers.seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 1);
    assert!(seen[0].0.contains("apikey=omdb1234"));
    let kept = ["state.json", "feeds.db"].map(|f| std::fs::read(s.dir.path().join(f)).unwrap());
    assert!(!kept.iter().any(|b| b.windows(8).any(|w| w == b"omdb1234")), "keys are kept encrypted");
    // A key that is taken away is gone here too.
    p.send("PUT", "/api/desktop/keys", &json!({"soccer": "bbs_soccer_1234"}));
    assert_eq!(p.raw("/api/provider/films/?i=tt0944947").status, 421);
}

#[test]
fn the_desktop_reads_a_feed_through_the_server() {
    let s = server();
    let d = Desktop::new(s.clock.clone());
    let _sync = d.connect(&s);
    let http = Arc::new(Through::new(Arc::new(Ureq::new()), shared(&d.db, &d.key)));
    let q = [("latitude", "52.52".to_string()), ("hourly", "a,b".to_string())];
    let net = Net::new(http, d.key.clone());
    let f = get_json(&d.db, &net, Source::Weather, "x", "/v1/forecast", "/v1/forecast", &q).unwrap();
    assert!(f.json["hourly"].is_object());
    let seen = s.providers.seen.lock().unwrap();
    assert!(seen[0].0.starts_with("https://api.open-meteo.com/v1/forecast?latitude=52.52&hourly=a%2Cb"), "{seen:?}");
}

#[test]
fn alerts_come_once_to_everyone() {
    let s = server();
    let p = s.phone();
    // 10:00 UTC is 11:00 in Berlin.
    let agenda = json!([
        dated("Lecture", "Algorithms", "2026-12-14T10:10:00Z", Some("2026-12-14T12:00:00Z"), false),
        dated("Assignment", "Essay", "2026-12-14T10:30:00Z", None, false),
        dated("Task", "Much later", "2026-12-14T15:00:00Z", None, false),
        dated("Bill", "Netflix", "2026-12-13T23:00:00Z", None, true),
    ]);
    p.send("PUT", "/api/desktop/snapshot", &snapshot(json!({"agenda": agenda})));
    let new = s.app.look().unwrap();
    let lines: Vec<_> = new.iter().map(|a| (a.title.as_str(), a.body.as_str())).collect();
    assert_eq!(
        lines,
        [
            ("Algorithms", "Lecture at 11:10 · Room 5"),
            ("Essay", "Assignment due at 11:30 · Room 5"),
            ("Today", "Bill: Netflix"),
        ]
    );
    assert!(s.app.look().unwrap().is_empty());
    let got = p.get("/api/alerts?alerts=1");
    assert_eq!((got["alerts"].as_array().unwrap().len(), &got["last"]), (2, &json!(3)));
    // Restarted, it doesn't tell again.
    let (app, _) = App::open(s.dir.path(), s.clock.clone(), Arc::new(Recorded::new()), None).unwrap();
    assert!(app.look().unwrap().is_empty());
    s.clock.advance(jiff::Span::new().hours(4).minutes(15));
    assert_eq!(s.app.look().unwrap()[0].title, "Much later");
}

#[test]
fn a_connection_that_stays_open_says_what_changed() {
    let s = server();
    let p = s.phone();
    p.send("PUT", "/api/desktop/snapshot", &snapshot(json!({})));
    let mut c = std::net::TcpStream::connect(s.url.trim_start_matches("http://")).unwrap();
    c.set_read_timeout(Some(std::time::Duration::from_secs(10))).unwrap();
    write!(c, "GET /api/events HTTP/1.1\r\nhost: x\r\nauthorization: Bearer {}\r\n\r\n", p.token).unwrap();
    let mut lines = BufReader::new(c).lines().map(Result::unwrap);
    let mut next = |what: &str| {
        lines.find(|l| *l == format!("event: {what}")).unwrap();
        lines.next().unwrap()
    };
    let first = next("state");
    let entry = uuid::Uuid::now_v7().to_string();
    p.send("POST", "/api/phone/films", &json!({"do": "add", "entry": entry, "imdb": "tt0133093"}));
    assert_ne!(next("state"), first);
    // Asked for with the mark it has, the phone gets nothing new.
    let mark = next_mark(&p);
    let mut h = p.headers();
    h.push(("if-none-match".into(), mark));
    assert_eq!(p.http.get(&format!("{}/api/phone/state", p.url), &h).unwrap().status, 304);
}

fn next_mark(p: &Phone) -> String {
    let mut c = std::net::TcpStream::connect(p.url.trim_start_matches("http://")).unwrap();
    write!(c, "GET /api/phone/state HTTP/1.0\r\nauthorization: Bearer {}\r\n\r\n", p.token).unwrap();
    let mark = BufReader::new(c).lines().map(Result::unwrap).find_map(|l| l.strip_prefix("etag: ").map(str::to_string));
    mark.unwrap()
}

#[test]
fn pictures_are_only_those_of_the_feeds() {
    let s = server();
    let p = s.phone();
    std::fs::create_dir_all(s.dir.path().join("images")).unwrap();
    std::fs::write(s.dir.path().join("images/00000000000000aa"), b"\x89PNG").unwrap();
    assert_eq!(p.raw("/api/images/00000000000000aa").body, b"\x89PNG");
    for name in ["00000000000000ab", "..%2fkey", "..%2f..%2fkey", "key"] {
        assert_eq!(p.raw(&format!("/api/images/{name}")).status, 404, "{name}");
    }
}

#[test]
fn a_phone_is_woken_through_firebase() {
    let s = server();
    let p = s.phone();
    assert_eq!(p.get("/api/phone/push"), Value::Null);
    let key = include_str!("test-key.txt");
    let account = json!({"private_key": format!("-----BEGIN PRIVATE KEY-----\n{key}-----END PRIVATE KEY-----\n"),
        "project_id": "p", "client_email": "a@b", "token_uri": "https://token.example/t"});
    let settings = json!({"project_info": {"project_id": "p", "project_number": "12"},
        "client": [{"client_info": {"mobilesdk_app_id": "1:2:android:3"}, "api_key": [{"current_key": "k"}]}]});
    let write = |name: &str, v: &Value| std::fs::write(s.dir.path().join(name), v.to_string()).unwrap();
    write(idazmahai_server::push::ACCOUNT, &account);
    write(idazmahai_server::push::SETTINGS, &settings);
    p.send("PUT", "/api/phone/push", &json!({"token": "device-1"}));
    p.send(
        "PUT",
        "/api/desktop/snapshot",
        &snapshot(json!({"agenda": [
        dated("Assignment", "Essay", "2026-12-14T10:30:00Z", None, false)]})),
    );
    let http = Recorded::new().route("token.example", 200, r#"{"access_token":"a"}"#).route("fcm.", 200, "{}");
    let (app, _) = App::open(s.dir.path(), s.clock.clone(), Arc::new(http.clone()), None).unwrap();
    assert!(app.pushes());
    assert_eq!(idazmahai_server::push::settings(app.dir()).unwrap()["sender"], "12");
    assert_eq!(app.look().unwrap().len(), 1);
    let sent = http.sent.lock().unwrap().clone();
    assert!(sent[1].1.contains("device-1") && !sent[1].1.contains("Essay"), "Google doesn't learn what it is");
}

/// Every path in a JSON value: `films.seasons.watched`.
fn paths(v: &Value, at: &str, out: &mut std::collections::BTreeSet<String>) {
    match v {
        Value::Object(o) => o.iter().for_each(|(k, v)| paths(v, &format!("{at}.{k}"), out)),
        Value::Array(a) => a.iter().for_each(|v| paths(v, at, out)),
        Value::Null => {}
        _ => {
            out.insert(at.to_string());
        }
    }
}

/// The phone app's tests read this file, so it must look like what the server sends. To renew it,
/// run this test with `UPDATE_PHONE_STATE=1`.
#[test]
fn the_phone_apps_example_is_what_the_server_sends() {
    let s = server();
    let p = s.phone();
    let film = |imdb: &str| json!({"do": "add", "entry": uuid::Uuid::now_v7(), "imdb": imdb});
    p.send("PUT", "/api/desktop/keys", &json!({"soccer": "bbs_soccer_1234", "f1": "bbs_f1_1234", "films": "omdb1234"}));
    let now = "2026-12-14T10:00:00Z";
    let place = json!({"location": {"meta": {"id": uuid::Uuid::now_v7(), "created_at": now, "updated_at": now,
        "archived_at": null, "trashed_at": null}, "name": "Berlin", "address": "Berlin", "unit": null,
        "coordinates": {"lat": "52.52", "lon": "13.41"}}});
    let due = json!([{"id": uuid::Uuid::now_v7(), "module": "Tasks", "what": "Task due", "title": "Pay rent",
        "at": 1_797_264_000, "all_day": false}]);
    let agenda = json!([dated("Lecture", "Algorithms", "2026-12-15T10:10:00Z", Some("2026-12-15T12:00:00Z"), false)]);
    let (status, answer) =
        p.send("PUT", "/api/desktop/snapshot", &snapshot(json!({"due": due, "agenda": agenda, "place": place})));
    assert_eq!(status, 200, "{answer}");
    let (movie, series) = (film("tt0133093"), film("tt0903747"));
    assert_eq!(p.send("POST", "/api/phone/films", &movie).0, 200);
    assert_eq!(p.send("POST", "/api/phone/films", &series).0, 200);
    s.sync();
    let seen = json!({"do": "episodes", "entry": series["entry"], "season": 1, "watched": [1, 2]});
    assert_eq!(p.send("POST", "/api/phone/films", &seen).0, 200);
    let seen = json!({"do": "watched", "entry": movie["entry"], "on": "2026-12-13", "rating": 9});
    assert_eq!(p.send("POST", "/api/phone/films", &seen).0, 200);
    let state = p.get("/api/phone/state");
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../android/app/src/test/resources/state.json");
    if std::env::var_os("UPDATE_PHONE_STATE").is_some() {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, serde_json::to_string_pretty(&state).unwrap() + "\n").unwrap();
    }
    let example: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let all = |v: &Value| {
        let mut out = Default::default();
        paths(v, "", &mut out);
        out
    };
    assert_eq!(all(&example), all(&state));
}
