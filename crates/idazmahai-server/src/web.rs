//! The requests the server answers. All but the login need the token a login gave.

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::Router;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, FromRequestParts, Path, Query, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use idazmahai_core::Id;
use idazmahai_core::feeds::FilmKind;
use idazmahai_engine::remote::client::NOT_HERE;
use idazmahai_engine::remote::{FilmChange, News, Snapshot};
use secrecy::SecretString;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio_stream::wrappers::WatchStream;
use tokio_stream::{Stream, StreamExt};
use tower_http::compression::CompressionLayer;

use crate::app::{App, Refused};
use crate::push;

type Server = State<Arc<App>>;

/// An error in words: `{"error": "…"}`.
#[derive(Debug)]
pub struct Problem(StatusCode, String);

impl IntoResponse for Problem {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error": self.1}))).into_response()
    }
}

fn broken(e: impl std::fmt::Display) -> Problem {
    eprintln!("{e:#}");
    Problem(StatusCode::INTERNAL_SERVER_ERROR, "the server had an error (see its log)".into())
}

fn refused(e: String) -> Problem {
    Problem(StatusCode::UNPROCESSABLE_ENTITY, e)
}

/// Runs what waits for the database or the network on a thread where that is fine.
async fn work<T: Send + 'static>(app: &Arc<App>, f: impl FnOnce(&App) -> T + Send + 'static) -> Result<T, Problem> {
    let app = app.clone();
    tokio::task::spawn_blocking(move || f(&app)).await.map_err(broken)
}

/// The device that makes a request, by its token.
pub struct Known(Id);

impl FromRequestParts<Arc<App>> for Known {
    type Rejection = Problem;
    async fn from_request_parts(parts: &mut Parts, app: &Arc<App>) -> Result<Self, Problem> {
        let token = parts.headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok());
        let token = token.and_then(|v| v.strip_prefix("Bearer ")).unwrap_or_default();
        app.device(token).map(Self).ok_or(Problem(StatusCode::UNAUTHORIZED, "log in again".into()))
    }
}

/// All routes.
pub fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/api/login", post(login))
        .route("/api/logout", post(logout))
        .route("/api/desktop/snapshot", put(snapshot).layer(DefaultBodyLimit::max(16 * 1024 * 1024)))
        .route("/api/desktop/keys", put(keys))
        .route("/api/desktop/news", get(news))
        .route("/api/provider/{slug}/", get(provider_root))
        .route("/api/provider/{slug}/{*path}", get(provider))
        .route("/api/phone/state", get(state))
        .route("/api/phone/films", post(change))
        .route("/api/phone/search", get(search))
        .route("/api/phone/push", get(push_settings).put(set_push))
        .route("/api/alerts", get(alerts))
        .route("/api/events", get(events))
        .route("/api/images/{name}", get(image))
        .layer(DefaultBodyLimit::max(64 * 1024))
        .layer(CompressionLayer::new())
        .with_state(app)
}

#[derive(Deserialize)]
struct Login {
    password: SecretString,
    name: String,
    kind: String,
}

async fn login(State(app): Server, Json(l): Json<Login>) -> Result<Json<Value>, Problem> {
    match work(&app, move |app| app.login(&l.password, &l.name, &l.kind)).await? {
        Ok(token) => Ok(Json(json!({"token": token}))),
        Err(Refused::Wrong) => Err(Problem(StatusCode::UNAUTHORIZED, "the password is wrong".into())),
        Err(Refused::NotSetUp) => Err(Problem(
            StatusCode::SERVICE_UNAVAILABLE,
            "no password is set yet: run idazmahai-server set-password on the server".into(),
        )),
        Err(Refused::Wait(s)) => {
            Err(Problem(StatusCode::TOO_MANY_REQUESTS, format!("too many wrong passwords: try again in {s} seconds")))
        }
        Err(Refused::Broken) => Err(broken("a login couldn't be kept")),
    }
}

async fn logout(State(app): Server, Known(id): Known) -> Result<Json<Value>, Problem> {
    work(&app, move |app| app.logout(id)).await?.map_err(broken)?;
    Ok(Json(json!({})))
}

async fn snapshot(State(app): Server, _: Known, Json(s): Json<Snapshot>) -> Result<Json<Value>, Problem> {
    work(&app, move |app| app.snapshot(s)).await?.map_err(broken)?;
    Ok(Json(json!({})))
}

async fn keys(
    State(app): Server,
    _: Known,
    Json(keys): Json<BTreeMap<String, SecretString>>,
) -> Result<Json<Value>, Problem> {
    work(&app, move |app| app.keys(&keys)).await?.map_err(broken)?;
    Ok(Json(json!({})))
}

#[derive(Deserialize)]
struct After {
    #[serde(default)]
    commands: i64,
    alerts: i64,
}

async fn news(State(app): Server, _: Known, Query(q): Query<After>) -> Json<News> {
    Json(app.news(q.commands, q.alerts))
}

type Pairs = Query<Vec<(String, String)>>;

async fn provider_root(app: Server, known: Result<Known, Problem>, Path(slug): Path<String>, q: Pairs) -> Response {
    provider(app, known, Path((slug, String::new())), q).await
}

/// Passes a request on to a provider. Anything the server can't answer itself is
/// [`NOT_HERE`], on which the desktop asks the provider with its own key.
async fn provider(
    State(app): Server,
    known: Result<Known, Problem>,
    Path((slug, path)): Path<(String, String)>,
    Query(query): Pairs,
) -> Response {
    let not_here = |why: String| {
        let status = StatusCode::from_u16(NOT_HERE).unwrap_or(StatusCode::BAD_GATEWAY);
        Problem(status, why).into_response()
    };
    if known.is_err() {
        return not_here("log in again".into());
    }
    match work(&app, move |app| app.provider(&slug, &format!("/{path}"), query)).await {
        Ok(Ok(r)) if !matches!(r.status, 401 | 403) => {
            let status = StatusCode::from_u16(r.status).unwrap_or(StatusCode::BAD_GATEWAY);
            (status, [(header::CONTENT_TYPE, "application/json")], r.body).into_response()
        }
        Ok(Ok(_)) => not_here("the provider refused the key".into()),
        Ok(Err(e)) => not_here(e),
        Err(p) => p.into_response(),
    }
}

async fn state(State(app): Server, _: Known, headers: HeaderMap) -> Response {
    let s = app.state.borrow().clone();
    if s.mark.is_empty() {
        let why = "connect the desktop app first, so that there is something to show";
        return Problem(StatusCode::NOT_FOUND, why.into()).into_response();
    }
    let mark = format!("\"{}\"", s.mark);
    // Compressing makes it a weak one (`W/"…"`) on the way.
    let known = headers.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok());
    if known.is_some_and(|k| k.contains(&mark)) {
        return (StatusCode::NOT_MODIFIED, [(header::ETAG, mark)]).into_response();
    }
    ([(header::ETAG, mark), (header::CONTENT_TYPE, "application/json".into())], s.body.clone()).into_response()
}

async fn change(State(app): Server, _: Known, Json(c): Json<FilmChange>) -> Result<Json<Value>, Problem> {
    work(&app, move |app| app.change(c)).await?.map_err(refused)?;
    Ok(Json(json!({})))
}

#[derive(Deserialize)]
struct Title {
    q: String,
}

async fn search(State(app): Server, _: Known, Query(t): Query<Title>) -> Result<Json<Value>, Problem> {
    let hits = work(&app, move |app| app.search(&t.q)).await?.map_err(refused)?;
    let one = |h: &idazmahai_engine::feeds::omdb::Hit| json!({"imdb": h.imdb_id, "title": h.title, "year": h.year, "series": h.kind == FilmKind::Series});
    Ok(Json(hits.iter().map(one).collect()))
}

async fn push_settings(State(app): Server, _: Known) -> Json<Value> {
    // Without the service account nothing is sent, so the phone looks for alerts itself.
    let settings = app.pushes().then(|| push::settings(app.dir())).flatten();
    Json(settings.unwrap_or(Value::Null))
}

#[derive(Deserialize)]
struct Token {
    token: String,
}

async fn set_push(State(app): Server, Known(id): Known, Json(t): Json<Token>) -> Result<Json<Value>, Problem> {
    work(&app, move |app| app.set_push(id, &t.token)).await?.map_err(broken)?;
    Ok(Json(json!({})))
}

async fn alerts(State(app): Server, _: Known, Query(q): Query<After>) -> Json<Value> {
    let n = app.news(i64::MAX, q.alerts);
    Json(json!({"alerts": n.alerts, "last": n.last_alert}))
}

/// Says when what the phone shows changed (`state`, with its mark) and when there is an alert
/// (`alert`, with its number), starting with how things are.
async fn events(State(app): Server, _: Known) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let states = WatchStream::new(app.state.subscribe()).map(|s| Event::default().event("state").data(&s.mark));
    let alerts = WatchStream::new(app.alerted.subscribe()).map(|n| Event::default().event("alert").data(n.to_string()));
    // Something every 25 s keeps the tunnel from closing it.
    Sse::new(states.merge(alerts).map(Ok)).keep_alive(KeepAlive::new().interval(Duration::from_secs(25)))
}

async fn image(State(app): Server, _: Known, Path(name): Path<String>) -> Result<Response, Problem> {
    let gone = || Problem(StatusCode::NOT_FOUND, "no such picture".into());
    let b = work(&app, move |app| app.image(&name)).await?.ok_or_else(gone)?;
    let kind = match &b[..] {
        [0x89, b'P', ..] => "image/png",
        [0xff, 0xd8, ..] => "image/jpeg",
        [b'G', ..] => "image/gif",
        [b'R', ..] => "image/webp",
        _ => "image/svg+xml",
    };
    let headers = [
        (header::CONTENT_TYPE, kind),
        (header::CACHE_CONTROL, "private, max-age=2592000"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::CONTENT_SECURITY_POLICY, "default-src 'none'; style-src 'unsafe-inline'; sandbox"),
    ];
    Ok((headers, Bytes::from(b)).into_response())
}
