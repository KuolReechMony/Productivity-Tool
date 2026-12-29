//! One authenticated provider call: find the integration and its credential, check it may be
//! called (**IG3**), add the key, send, and log the call (**AC1**, **AC2**: path template only,
//! never a body or a secret).

use std::time::Instant;

use idazmahai_core::Id;
use idazmahai_core::integrations::{ApiCall, AuthScheme, CredentialData, Integration, Provider};
use idazmahai_core::types::NonEmptyString;
use idazmahai_store::integrations::default_credential;
use idazmahai_store::queries::live;
use idazmahai_vault::DataKey;
use secrecy::ExposeSecret;
use serde_json::Value;

use super::http::Http;
use crate::data::Db;

/// One integration the app sets up, i.e. one key. BigBallsData keys are scoped to a single
/// sport, so soccer and F1 are two integrations of the same provider; every
/// call and job names the source it needs, and the integration is found by its name (**IG1**).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Source {
    /// BigBallsData with a football key.
    Soccer,
    /// BigBallsData with a Formula 1 key.
    F1,
    /// Open-Meteo (no key).
    Weather,
    /// OMDb (the core's `ImdbUnofficial`).
    Films,
    /// TMDB, for trailers.
    Trailers,
    /// Jolpica, for the points of F1 races (no key).
    F1Points,
}

impl Source {
    /// Every source, in the order they are set up.
    pub const ALL: [Source; 6] =
        [Source::Soccer, Source::F1, Source::Weather, Source::Films, Source::Trailers, Source::F1Points];

    /// The provider behind it.
    pub fn provider(self) -> Provider {
        match self {
            Source::Soccer | Source::F1 => Provider::BigBallsData,
            Source::Weather => Provider::OpenMeteo,
            Source::Films => Provider::ImdbUnofficial,
            Source::Trailers | Source::F1Points => Provider::Custom,
        }
    }

    /// The integration's name.
    pub fn name(self) -> &'static str {
        match self {
            Source::Soccer => "BigBallsData Soccer",
            Source::F1 => "BigBallsData F1",
            Source::Weather => "Open-Meteo",
            Source::Films => "OMDb",
            Source::Trailers => "TMDB",
            Source::F1Points => "Jolpica F1",
        }
    }

    /// The API's base URL.
    pub fn base_url(self) -> &'static str {
        match self {
            Source::Soccer | Source::F1 => "https://api.bigballsdata.com",
            Source::Weather => "https://api.open-meteo.com",
            Source::Films => "https://www.omdbapi.com",
            Source::Trailers => "https://api.themoviedb.org",
            Source::F1Points => "https://api.jolpi.ca",
        }
    }

    /// How the key is sent.
    pub fn auth(self) -> AuthScheme {
        let nes = |s: &str| NonEmptyString::parse(s).expect("literal");
        match self {
            Source::Soccer | Source::F1 => AuthScheme::ApiKeyHeader { header: nes("x-api-key") },
            Source::Weather | Source::F1Points => AuthScheme::None,
            Source::Films => AuthScheme::ApiKeyQuery { param: nes("apikey") },
            Source::Trailers => AuthScheme::ApiKeyQuery { param: nes("api_key") },
        }
    }

    /// Its short name in addresses.
    pub fn slug(self) -> &'static str {
        match self {
            Source::Soccer => "soccer",
            Source::F1 => "f1",
            Source::Weather => "weather",
            Source::Films => "films",
            Source::Trailers => "trailers",
            Source::F1Points => "points",
        }
    }

    /// What it feeds, for the Integrations list.
    pub fn purpose(self) -> &'static str {
        match self {
            Source::Soccer => "soccer",
            Source::F1 => "F1",
            Source::Weather => "weather",
            Source::Films => "film details and search",
            Source::Trailers => "film trailers",
            Source::F1Points => "F1 points",
        }
    }

    /// Who to credit for its data, in the words they ask for.
    pub fn credit(self) -> &'static str {
        match self {
            Source::Soccer | Source::F1 => "Data by BigBallsData",
            Source::Weather => "Weather data by Open-Meteo.com (CC BY 4.0)",
            Source::Films => "Data by OMDb API (CC BY-NC 4.0)",
            Source::Trailers => "This product uses the TMDB API but is not endorsed or certified by TMDB.",
            Source::F1Points => "Data by Jolpica F1 (CC BY-NC-SA 4.0)",
        }
    }

    /// Where to get a key.
    pub fn key_help(self) -> &'static str {
        match self {
            Source::Soccer => "a BigBallsData key for football (sport: soccer), starts with bbs_",
            Source::F1 => "a BigBallsData key for Formula 1 (sport: F1), starts with bbs_",
            Source::Weather | Source::F1Points => "no key needed",
            Source::Trailers => "get a free API key at themoviedb.org, in your account's settings under API",
            Source::Films => "get a free key at omdbapi.com/apikey.aspx",
        }
    }

    /// One cheap call that the key must allow: path and query.
    pub fn probe(self) -> (&'static str, Vec<(&'static str, String)>) {
        match self {
            Source::Soccer => ("/v1/leagues", vec![("sport", "football".into())]),
            Source::F1 => ("/v1/matches", vec![("sport", "formula1".into()), ("limit", "1".into())]),
            Source::Weather => (
                "/v1/forecast",
                vec![("latitude", "52.52".into()), ("longitude", "13.41".into()), ("current", "temperature_2m".into())],
            ),
            Source::Films => ("/", vec![("i", "tt0111161".into())]),
            Source::Trailers => ("/3/configuration", vec![]),
            Source::F1Points => ("/ergast/f1/current/last/results.json", vec![("limit", "1".into())]),
        }
    }

    /// The source an integration was set up for (by name).
    pub fn of(i: &Integration) -> Option<Source> {
        Source::ALL.into_iter().find(|s| i.name.as_str().eq_ignore_ascii_case(s.name()))
    }
}

/// What a call needs besides the database: the transport and the key that opens credentials.
pub struct Net {
    /// The transport.
    pub http: std::sync::Arc<dyn Http>,
    /// The data key (decrypts API keys at call time only).
    pub key: DataKey,
    /// The provider's team listing per kind (national or not) and the call that fetched it:
    /// there is no search endpoint, so built-in teams are found in the listing, fetched once per
    /// session.
    pub team_cache: std::sync::Mutex<std::collections::HashMap<bool, (Vec<super::bbs::TeamRow>, Id)>>,
}

impl Net {
    /// A transport and key with an empty cache.
    pub fn new(http: std::sync::Arc<dyn Http>, key: DataKey) -> Self {
        Self { http, key, team_cache: Default::default() }
    }
}

/// A successful call's parsed body and its log id (for `SourceRef::api_call_id`).
pub struct Fetched {
    /// Parsed JSON.
    pub json: Value,
    /// The `ApiCall` row.
    pub call_id: Id,
    /// The integration called.
    pub integration: Integration,
}

/// The integration set up for `source`.
pub fn integration(db: &Db, source: Source) -> Result<Option<Integration>, String> {
    let all = db.read(async |c| live::<Integration>(c, false).await).map_err(|e| e.to_string())?;
    Ok(all.into_iter().find(|i| Source::of(i) == Some(source)))
}

struct Request {
    integ: Integration,
    cred: Option<CredentialData>,
    url: String,
    headers: Vec<(String, String)>,
}

/// A request to `source` with its key, if it may be called now.
fn request(
    db: &Db,
    net: &Net,
    source: Source,
    path: &str,
    mut pairs: Vec<(String, String)>,
) -> Result<Request, String> {
    let clock = db.clock();
    let integ = integration(db, source)?.ok_or_else(|| format!("{} is not set up", source.name()))?;
    let cred: Option<CredentialData> = if integ.auth == AuthScheme::None {
        None
    } else {
        let id = integ.meta.id;
        let now = clock.now();
        db.read(async |c| default_credential(c, id, now).await).map_err(|e| e.to_string())?
    };
    integ.check_call(cred.as_ref(), clock.now(), true).map_err(|e| match cred {
        None if integ.auth != AuthScheme::None => {
            format!("{}: add an API key (Me → Integrations)", integ.name.as_str())
        }
        _ => crate::form::plain(&e),
    })?;

    let mut url = format!("{}{}", integ.base_url.as_str().trim_end_matches('/'), path);
    let mut headers = vec![("accept".to_string(), "application/json".to_string())];
    if let Some(c) = &cred {
        let secret = idazmahai_vault::reveal(&net.key, c).map_err(|e| crate::form::plain(&e))?;
        let s = secret.expose_secret().to_string();
        match &integ.auth {
            AuthScheme::ApiKeyHeader { header } => headers.push((header.as_str().to_string(), s)),
            AuthScheme::ApiKeyQuery { param } => pairs.push((param.as_str().to_string(), s)),
            AuthScheme::Bearer => headers.push(("authorization".into(), format!("Bearer {s}"))),
            _ => return Err(format!("{}: this kind of login isn't supported yet", integ.name.as_str())),
        }
    }
    if !pairs.is_empty() {
        url.push('?');
        url.push_str(&pairs.iter().map(|(k, v)| format!("{}={}", enc(k), enc(v))).collect::<Vec<_>>().join("&"));
    }
    Ok(Request { integ, cred, url, headers })
}

/// Makes a request for someone else: `path` and `query` as they came, with the key that is kept
/// here. It isn't logged, because it may be answered from what was fetched before.
pub fn pass_on(
    db: &Db,
    net: &Net,
    source: Source,
    path: &str,
    query: Vec<(String, String)>,
) -> Result<super::http::Response, String> {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"/-_.%".contains(&b);
    if !path.starts_with('/') || path.contains("..") || !path.bytes().all(plain) {
        return Err("not a path of this provider".into());
    }
    let r = request(db, net, source, path, query)?;
    net.http.get(&r.url, &r.headers)
}

/// The job name of a check of a key.
pub const TEST: &str = "test";

/// GETs `path` (with `query` pairs) from the integration of `source` for `job`. `endpoint`
/// is the path template that goes into the call log (`/v1/teams/{id}/matches`).
pub fn get_json(
    db: &Db,
    net: &Net,
    source: Source,
    job: &str,
    endpoint: &str,
    path: &str,
    query: &[(&str, String)],
) -> Result<Fetched, String> {
    let clock = db.clock();
    let pairs = query.iter().map(|(k, v)| ((*k).to_string(), v.clone())).collect();
    let Request { integ, cred, url, mut headers } = request(db, net, source, path, pairs)?;
    // A test is of the key that is kept here, not of the server's.
    if job != TEST {
        headers.push((super::http::SOURCE.to_string(), source.slug().to_string()));
    }

    let started = Instant::now();
    let result = net.http.get(&url, &headers);
    let latency_ms = u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX);
    let (status, bytes, rate, error) = match &result {
        Ok(r) => (Some(r.status), r.body.len(), r.rate_remaining, (r.status >= 400).then(|| status_text(r.status))),
        Err(e) => (None, 0, None, Some(e.clone())),
    };
    let call = ApiCall {
        id: clock.new_id(),
        at: clock.now(),
        integration_id: idazmahai_core::Ref::new(integ.meta.id),
        credential_id: cred.as_ref().map(|c| idazmahai_core::Ref::new(c.meta.id)),
        job: nes(job),
        method: nes("GET"),
        endpoint: nes(endpoint),
        status,
        latency_ms,
        response_bytes: u32::try_from(bytes).unwrap_or(u32::MAX),
        records_changed: 0,
        rate_remaining: rate,
        error: error.as_deref().map(nes),
    };
    let call_id = call.id;
    db.write(async |tx| tx.record_api_call(&call).await).map_err(|e| e.to_string())?;

    let resp = result?;
    if resp.status >= 400 {
        return Err(format!("{}: {}", integ.name.as_str(), status_text(resp.status)));
    }
    let json: Value =
        serde_json::from_slice(&resp.body).map_err(|e| format!("{}: unexpected reply ({e})", integ.name.as_str()))?;
    Ok(Fetched { json, call_id, integration: integ })
}

fn nes(s: &str) -> NonEmptyString {
    NonEmptyString::parse(s).unwrap_or_else(|_| NonEmptyString::parse("?").expect("literal"))
}

/// What an HTTP status means for the user.
pub fn status_text(status: u16) -> String {
    match status {
        401 | 403 => "the API key was rejected (check it in Me → Integrations)".into(),
        404 => "not found".into(),
        429 => "rate limit reached; trying again later".into(),
        500..=599 => format!("the service had an error ({status})"),
        s => format!("HTTP {s}"),
    }
}

/// Percent-encodes a query component.
pub fn enc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::enc;

    #[test]
    fn encodes_query_components() {
        assert_eq!(enc("the matrix"), "the%20matrix");
        assert_eq!(enc("a&b=c"), "a%26b%3Dc");
        assert_eq!(enc("tt0111161"), "tt0111161");
    }
}
