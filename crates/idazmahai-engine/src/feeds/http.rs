//! The HTTP transport. [`Http`] is a trait so tests can replay recorded responses
//! ([`Recorded`]) instead of reaching the network.

use std::sync::{Arc, Mutex};
use std::time::Duration;

/// A response: status, body and the provider's remaining-calls header, if any.
#[derive(Debug, Clone)]
pub struct Response {
    /// HTTP status.
    pub status: u16,
    /// Body bytes.
    pub body: Vec<u8>,
    /// `X-RateLimit-Remaining` (or similar), when sent.
    pub rate_remaining: Option<u32>,
}

/// Something that can do a GET.
pub trait Http: Send + Sync {
    /// GETs `url` with `headers`. `Err` is a network failure (no status).
    fn get(&self, url: &str, headers: &[(String, String)]) -> Result<Response, String>;
    /// Sends `body` with `method` (`POST` or `PUT`).
    fn send(&self, method: &str, url: &str, headers: &[(String, String)], body: &[u8]) -> Result<Response, String> {
        let _ = (method, url, headers, body);
        Err("this transport only reads".into())
    }
}

/// Start of the names of headers that are only for this app and never sent: which feed a request
/// is for ([`SOURCE`]).
const OWN: &str = "x-idazmahai-";
/// The feed a request is for.
pub const SOURCE: &str = "x-idazmahai-source";

/// The real client: `ureq` with rustls (ring) and the Mozilla root certificates.
pub struct Ureq {
    agent: ureq::Agent,
}

impl Ureq {
    /// A client with a 20 s timeout. Non-2xx statuses are returned, not turned into errors.
    pub fn new() -> Self {
        // ureq is built without a default crypto provider; install ring once per process.
        // ring is deprecated in rustls only for lacking post-quantum key exchange; it is kept
        // because aws-lc-rs needs a C toolchain (and NASM on Windows) to build.
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let tls = ureq::tls::TlsConfig::builder()
            .provider(ureq::tls::TlsProvider::Rustls)
            .root_certs(ureq::tls::RootCerts::WebPki)
            .build();
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(20)))
            .http_status_as_error(false)
            .user_agent(concat!("idazmahai/", env!("CARGO_PKG_VERSION")))
            .tls_config(tls)
            .build()
            .into();
        Self { agent }
    }
}

impl Default for Ureq {
    fn default() -> Self {
        Self::new()
    }
}

impl Http for Ureq {
    fn get(&self, url: &str, headers: &[(String, String)]) -> Result<Response, String> {
        let mut req = self.agent.get(url);
        for (k, v) in headers.iter().filter(|(k, _)| !k.starts_with(OWN)) {
            req = req.header(k.as_str(), v.as_str());
        }
        read(req.call().map_err(|e| network_error(&e))?)
    }

    fn send(&self, method: &str, url: &str, headers: &[(String, String)], body: &[u8]) -> Result<Response, String> {
        let mut req = if method == "PUT" { self.agent.put(url) } else { self.agent.post(url) };
        for (k, v) in headers.iter().filter(|(k, _)| !k.starts_with(OWN)) {
            req = req.header(k.as_str(), v.as_str());
        }
        read(req.send(body).map_err(|e| network_error(&e))?)
    }
}

fn read(mut resp: ureq::http::Response<ureq::Body>) -> Result<Response, String> {
    let status = resp.status().as_u16();
    let rate_remaining = ["x-ratelimit-remaining", "x-rate-limit-remaining", "ratelimit-remaining"]
        .iter()
        .find_map(|h| resp.headers().get(*h))
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse().ok());
    let body = resp.body_mut().with_config().limit(16 * 1024 * 1024).read_to_vec().map_err(|e| network_error(&e))?;
    Ok(Response { status, body, rate_remaining })
}

/// A short network error without the URL (which can hold a query-string key).
fn network_error(e: &ureq::Error) -> String {
    match e {
        ureq::Error::Timeout(_) => "timed out".into(),
        ureq::Error::HostNotFound => "host not found (offline?)".into(),
        ureq::Error::ConnectionFailed => "could not connect".into(),
        ureq::Error::Tls(_) | ureq::Error::Rustls(_) => "TLS error".into(),
        ureq::Error::Io(io) => format!("network error ({})", io.kind()),
        _ => "network error".into(),
    }
}

/// One request a [`Recorded`] saw: the URL and its headers.
pub type Seen = (String, Vec<(String, String)>);

/// Replays canned responses: the first route whose pattern is contained in the URL answers.
/// Records every URL asked for (with the key, so tests can check it is sent).
#[derive(Clone, Default)]
pub struct Recorded {
    routes: Arc<Mutex<Vec<(String, u16, String)>>>,
    /// URLs and headers requested, in order.
    pub seen: Arc<Mutex<Vec<Seen>>>,
    /// Bodies sent: the URL and the text, in order.
    pub sent: Arc<Mutex<Vec<(String, String)>>>,
}

impl Recorded {
    /// No routes yet (every request gets 404).
    pub fn new() -> Self {
        Self::default()
    }
    /// Answers URLs containing `pattern` with `status` and `body`.
    pub fn route(self, pattern: &str, status: u16, body: &str) -> Self {
        self.routes.lock().expect("routes").push((pattern.into(), status, body.into()));
        self
    }
}

impl Http for Recorded {
    fn get(&self, url: &str, headers: &[(String, String)]) -> Result<Response, String> {
        self.seen.lock().expect("seen").push((url.into(), headers.to_vec()));
        let routes = self.routes.lock().expect("routes");
        let (status, body) = routes
            .iter()
            .find(|(p, _, _)| url.contains(p.as_str()))
            .map(|(_, s, b)| (*s, b.clone()))
            .unwrap_or((404, r#"{"error":{"message":"not found"}}"#.into()));
        Ok(Response { status, body: body.into_bytes(), rate_remaining: Some(99) })
    }
    fn send(&self, _: &str, url: &str, headers: &[(String, String)], body: &[u8]) -> Result<Response, String> {
        self.sent.lock().expect("sent").push((url.into(), String::from_utf8_lossy(body).into()));
        self.get(url, headers)
    }
}
