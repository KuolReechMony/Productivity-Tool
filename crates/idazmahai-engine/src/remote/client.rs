//! The desktop's side of the server: the saved connection, requests to the providers that go
//! through it ([`Through`]), and keeping both sides up to date ([`Sync`]), which the background
//! worker does. Without a connection nothing here does anything, and while the server can't be
//! reached the desktop asks the providers itself, as it does without one.

use std::collections::BTreeMap;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::{Duration, Instant};

use idazmahai_core::auth::EncryptedSecret;
use idazmahai_store::feeds::{feed_state, set_feed_state};
use idazmahai_store::integrations::default_credential;
use idazmahai_vault::DataKey;
use secrecy::{ExposeSecret, SecretString};
use serde_json::json;
use url::Url;

use super::{Alert, News, apply, snapshot};
use crate::data::Db;
use crate::feeds::call::{Source, integration};
use crate::feeds::http::{Http, Response, SOURCE};
use crate::options::Options;
use crate::screen::Ctx;

/// Where the connection is kept in the database.
const ADDRESS: &str = "server:address";
const TOKEN: &str = "server:token";
/// The last change from the phone that was made here.
const APPLIED: &str = "server:applied";
/// The last alert that was shown here.
const ALERTED: &str = "server:alerted";
/// Why it couldn't be talked to the last time.
const TROUBLE: &str = "server:trouble";

/// The server's answer when it can't pass a request on: ask the provider yourself.
pub const NOT_HERE: u16 = 421;

/// How often to ask the server for news.
const NEWS: Duration = Duration::from_secs(10);
/// How often to send what may have changed just by time passing.
const REFRESH: Duration = Duration::from_secs(600);

/// A server and the token this computer has for it.
#[derive(Clone)]
pub struct Link {
    /// `https://host`, without a slash at the end.
    pub address: String,
    token: SecretString,
}

impl std::fmt::Debug for Link {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Link({})", self.address)
    }
}

impl Link {
    fn headers(&self) -> Vec<(String, String)> {
        vec![
            ("authorization".into(), format!("Bearer {}", self.token.expose_secret())),
            ("content-type".into(), "application/json".into()),
        ]
    }

    /// The server is this computer, whose own alerts it already shows.
    fn here(&self) -> bool {
        Url::parse(&self.address).is_ok_and(|u| local(&u))
    }
}

fn local(u: &Url) -> bool {
    matches!(u.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
}

/// The address as it is kept: `https` unless it is this computer, and nothing after the host.
pub fn address(text: &str) -> Result<String, String> {
    let text = text.trim();
    let full = if text.contains("://") { text.to_string() } else { format!("https://{text}") };
    let u = Url::parse(&full).map_err(|_| "not an address, e.g. https://home.example.com".to_string())?;
    if u.host_str().is_none_or(str::is_empty) || !matches!(u.scheme(), "https" | "http") {
        return Err("not an address, e.g. https://home.example.com".into());
    }
    if u.scheme() == "http" && !local(&u) {
        return Err("the address must start with https://, or the password could be read on the way".into());
    }
    Ok(u[..url::Position::BeforePath].to_string())
}

/// Logs in and keeps the connection.
pub fn connect(db: &Db, key: &DataKey, http: &dyn Http, at: &str, password: &SecretString) -> Result<Link, String> {
    let address = address(at)?;
    let body = json!({"password": password.expose_secret(), "name": "Desktop app", "kind": "desktop"}).to_string();
    let json = [("content-type".to_string(), "application/json".to_string())];
    let r = http.send("POST", &format!("{address}/api/login"), &json, body.as_bytes())?;
    let v = answer(&r)?;
    let token = v["token"].as_str().ok_or("that isn't an Idazmahai server")?.to_string();
    let sealed = written(&idazmahai_vault::encrypt(key, token.as_bytes()));
    db.write(async |tx| {
        set_feed_state(tx.conn(), ADDRESS, &address).await?;
        set_feed_state(tx.conn(), TOKEN, &sealed).await?;
        set_feed_state(tx.conn(), TROUBLE, "").await?;
        set_feed_state(tx.conn(), APPLIED, "0").await?;
        set_feed_state(tx.conn(), ALERTED, "").await
    })
    .map_err(|e| e.to_string())?;
    Ok(Link { address, token: token.into() })
}

/// Forgets the connection, and logs out if the server can be reached, without waiting for it.
pub fn disconnect(db: &Db, key: &DataKey, http: Arc<dyn Http>) -> Result<(), String> {
    if let Some(l) = link(db, key) {
        std::thread::spawn(move || http.send("POST", &format!("{}/api/logout", l.address), &l.headers(), b"{}"));
    }
    db.write(async |tx| {
        set_feed_state(tx.conn(), ADDRESS, "").await?;
        set_feed_state(tx.conn(), TOKEN, "").await
    })
    .map_err(|e| e.to_string())
}

/// An encrypted secret as text: the key's version, the nonce and the ciphertext.
fn written(s: &EncryptedSecret) -> String {
    let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
    format!("{}:{}:{}", s.key_version, hex(&s.nonce), hex(&s.ciphertext))
}

fn read(text: &str) -> Option<EncryptedSecret> {
    let bytes = |s: &str| -> Option<Vec<u8>> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
    };
    let mut parts = text.split(':');
    Some(EncryptedSecret {
        key_version: parts.next()?.parse().ok()?,
        nonce: bytes(parts.next()?)?.try_into().ok()?,
        ciphertext: bytes(parts.next()?)?,
    })
}

fn state(db: &Db, key: &str) -> Option<String> {
    db.read(async |c| feed_state(c, key).await).ok().flatten().filter(|s| !s.is_empty())
}

/// The address of the connected server, if there is one.
pub fn connected(db: &Db) -> Option<String> {
    state(db, TOKEN).and_then(|_| state(db, ADDRESS))
}

/// Why the server couldn't be talked to the last time, if it couldn't.
pub fn trouble(db: &Db) -> Option<String> {
    state(db, TROUBLE)
}

/// The kept connection.
pub fn link(db: &Db, key: &DataKey) -> Option<Link> {
    let address = connected(db)?;
    let sealed = read(&state(db, TOKEN)?)?;
    let raw = idazmahai_vault::decrypt(key, &sealed).ok()?;
    Some(Link { address, token: std::str::from_utf8(&raw).ok()?.to_string().into() })
}

/// The JSON of a good answer, or what went wrong.
fn answer(r: &Response) -> Result<serde_json::Value, String> {
    let v: Option<serde_json::Value> = serde_json::from_slice(&r.body).ok();
    match (r.status, v) {
        (200..300, Some(v)) => Ok(v),
        (200..300, None) => Err("that isn't an Idazmahai server".into()),
        (s, Some(v)) if v["error"].is_string() => {
            let e = v["error"].as_str().unwrap_or_default();
            Err(if s == 401 { format!("server: {e} (Me → Integrations)") } else { format!("server: {e}") })
        }
        (s, _) => Err(format!("the server can't be reached ({s})")),
    }
}

/// Asks the server how it is.
pub fn test(db: &Db, key: &DataKey, http: &dyn Http) -> Result<String, String> {
    let l = link(db, key).ok_or("not connected to a server")?;
    let started = Instant::now();
    answer(&http.get(&format!("{}/api/desktop/news?commands=0&alerts=0", l.address), &l.headers())?)?;
    Ok(format!("the server works ({} ms)", started.elapsed().as_millis()))
}

/// The connection in use now, which the worker keeps up to date.
pub type Shared = Arc<RwLock<Option<Link>>>;

/// The kept connection, to share.
pub fn shared(db: &Db, key: &DataKey) -> Shared {
    Arc::new(RwLock::new(link(db, key)))
}

/// The transport for the feeds: a request to a provider goes to the server, which asks the
/// provider once for everyone. Anything else, and everything while there is no server to ask, goes
/// straight on.
pub struct Through {
    inner: Arc<dyn Http>,
    link: Shared,
}

impl Through {
    /// `inner`, by way of `link` while there is one.
    pub fn new(inner: Arc<dyn Http>, link: Shared) -> Self {
        Self { inner, link }
    }

    fn by_server(&self, url: &str, headers: &[(String, String)]) -> Option<Response> {
        let link = self.link.read().unwrap_or_else(PoisonError::into_inner).clone()?;
        let slug = headers.iter().find(|(k, _)| k == SOURCE).map(|(_, v)| v.as_str())?;
        let source = Source::ALL.into_iter().find(|s| s.slug() == slug)?;
        let rest = url.strip_prefix(source.base_url())?;
        let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
        // The server has the key: this one stays here.
        let own = match source.auth() {
            idazmahai_core::integrations::AuthScheme::ApiKeyQuery { param } => format!("{}=", param.as_str()),
            _ => "\0".into(),
        };
        let query: Vec<&str> = query.split('&').filter(|p| !p.is_empty() && !p.starts_with(&own)).collect();
        let url = format!("{}/api/provider/{slug}{path}?{}", link.address, query.join("&"));
        let r = self.inner.get(&url, &link.headers()).ok()?;
        // 502 to 504 and 520 to 530 come from what is in front of the server.
        (!matches!(r.status, NOT_HERE | 502..=504 | 520..=530)).then_some(r)
    }
}

impl Http for Through {
    fn get(&self, url: &str, headers: &[(String, String)]) -> Result<Response, String> {
        self.by_server(url, headers).map_or_else(|| self.inner.get(url, headers), Ok)
    }
    fn send(&self, method: &str, url: &str, headers: &[(String, String)], body: &[u8]) -> Result<Response, String> {
        self.inner.send(method, url, headers, body)
    }
}

/// What one round with the server brought.
#[derive(Debug, Default)]
pub struct Round {
    /// Something changed here.
    pub changed: bool,
    /// Alerts to show.
    pub alerts: Vec<Alert>,
    /// What went wrong, the first time it does.
    pub error: Option<String>,
}

/// Keeps the desktop and the server the same.
pub struct Sync {
    http: Arc<dyn Http>,
    key: DataKey,
    shared: Shared,
    asked: Option<Instant>,
    /// What was last sent, and when it was last compared.
    sent: Option<(String, Instant)>,
    /// The last change in the change log when it was.
    version: i64,
    keys: Option<String>,
    /// How the last round went.
    failing: Option<bool>,
}

impl Sync {
    /// Talks over `http`; `shared` follows the kept connection.
    pub fn new(http: Arc<dyn Http>, key: DataKey, shared: Shared) -> Self {
        Self { http, key, shared, asked: None, sent: None, version: -1, keys: None, failing: None }
    }

    /// What is shown here changed without a record changing: compare again.
    pub fn stale(&mut self) {
        self.version = -1;
    }

    /// One round: news from the server, then what is new here.
    pub fn round(&mut self, db: &Db, options: &Options) -> Round {
        let link = link(db, &self.key);
        let old = std::mem::replace(&mut *self.shared.write().unwrap_or_else(PoisonError::into_inner), link.clone());
        let Some(link) = link else { return Round::default() };
        if old.is_none_or(|o| o.token.expose_secret() != link.token.expose_secret()) {
            (self.asked, self.sent, self.keys) = (None, None, None);
        }
        let mut out = Round::default();
        match self.talk(db, options, &link, &mut out) {
            Ok(()) if self.failing != Some(false) => {
                self.failing = Some(false);
                out.changed = true;
                let _ = save(db, TROUBLE, "");
            }
            Ok(()) => {}
            Err(e) if self.failing != Some(true) => {
                self.failing = Some(true);
                out.changed = true;
                let _ = save(db, TROUBLE, &e);
                out.error = Some(e);
            }
            Err(_) => {}
        }
        out
    }

    fn talk(&mut self, db: &Db, options: &Options, link: &Link, out: &mut Round) -> Result<(), String> {
        if self.asked.is_some_and(|t| t.elapsed() < NEWS) && !self.changed(db) {
            return Ok(());
        }
        self.keys(db, link)?;
        let number = |key| state(db, key).and_then(|s| s.parse::<i64>().ok());
        let (mut applied, alerted) = (number(APPLIED).unwrap_or(0), number(ALERTED));
        let url =
            format!("{}/api/desktop/news?commands={applied}&alerts={}", link.address, alerted.unwrap_or(i64::MAX));
        let news: News = serde_json::from_value(answer(&self.http.get(&url, &link.headers())?)?)
            .map_err(|_| "the server is of another version: update both".to_string())?;
        self.asked = Some(Instant::now());
        for c in news.commands {
            // One that can't be made here is left out: asking again would never help.
            let _ = apply(db, &c.change);
            applied = applied.max(c.seq);
            out.changed = true;
        }
        if out.changed {
            save(db, APPLIED, &applied.to_string())?;
        }
        if alerted != Some(news.last_alert) {
            save(db, ALERTED, &news.last_alert.to_string())?;
        }
        if !link.here() {
            out.alerts = news.alerts;
        }
        if out.changed || self.changed(db) || self.sent.as_ref().is_none_or(|(_, t)| t.elapsed() >= REFRESH) {
            self.push(db, options, link, applied)?;
        }
        Ok(())
    }

    fn changed(&self, db: &Db) -> bool {
        self.version != last_change(db)
    }

    fn push(&mut self, db: &Db, options: &Options, link: &Link, applied: i64) -> Result<(), String> {
        let version = last_change(db);
        let cx = Ctx { db, clock: db.clock(), net: None, options, worker: None };
        let s = snapshot(&cx, applied).map_err(|e| e.to_string())?;
        let body = serde_json::to_string(&s).map_err(|e| e.to_string())?;
        if self.sent.as_ref().is_none_or(|(b, _)| *b != body) {
            let url = format!("{}/api/desktop/snapshot", link.address);
            answer(&self.http.send("PUT", &url, &link.headers(), body.as_bytes())?)?;
        }
        self.sent = Some((body, Instant::now()));
        self.version = version;
        Ok(())
    }

    /// Sends the providers' keys when they aren't the ones it has.
    fn keys(&mut self, db: &Db, link: &Link) -> Result<(), String> {
        let now = db.clock().now();
        let mut keys = BTreeMap::new();
        for s in Source::ALL {
            let Some(i) = integration(db, s)?.filter(|i| i.enabled) else { continue };
            let cred = db.read(async |c| default_credential(c, i.meta.id, now).await).map_err(|e| e.to_string())?;
            let Some(c) = cred else { continue };
            let k = idazmahai_vault::reveal(&self.key, &c).map_err(|e| crate::form::plain(&e))?;
            keys.insert(s.slug(), k.expose_secret().to_string());
        }
        let body = serde_json::to_string(&keys).map_err(|e| e.to_string())?;
        if self.keys.as_ref() != Some(&body) {
            let url = format!("{}/api/desktop/keys", link.address);
            answer(&self.http.send("PUT", &url, &link.headers(), body.as_bytes())?)?;
            self.keys = Some(body);
        }
        Ok(())
    }
}

fn save(db: &Db, key: &str, value: &str) -> Result<(), String> {
    db.write(async |tx| set_feed_state(tx.conn(), key, value).await).map_err(|e| e.to_string())
}

/// The number of the last change to any record.
fn last_change(db: &Db) -> i64 {
    db.read(async |c| Ok(sqlx::query_scalar("SELECT coalesce(max(seq), 0) FROM change_log").fetch_one(c).await?))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_kept_short_and_safe() {
        let ok = |s: &str| address(s).unwrap();
        assert_eq!(ok("home.example.com"), "https://home.example.com");
        assert_eq!(ok(" https://home.example.com/api/ "), "https://home.example.com");
        assert_eq!(ok("http://localhost:8787"), "http://localhost:8787");
        for bad in ["http://home.example.com", "ftp://x.example", "", "https://"] {
            assert!(address(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_token_is_kept_encrypted() {
        let key = DataKey::from_bytes(idazmahai_vault::random_bytes());
        let text = written(&idazmahai_vault::encrypt(&key, b"token"));
        assert!(!text.contains("token"));
        assert_eq!(*idazmahai_vault::decrypt(&key, &read(&text).unwrap()).unwrap(), b"token");
        assert!(read("1:zz:00").is_none() && read("").is_none());
    }
}
