//! One authenticated provider call: find the integration and its credential, check it may be
//! called (**IG3**), add the key, send, and log the call (**AC1**, **AC2**: path template only,
//! never a body or a secret).

use std::time::Instant;

use idazmahai_core::Id;
use idazmahai_core::integrations::{ApiCall, AuthScheme, CredentialData, Integration};
use idazmahai_core::types::NonEmptyString;
use idazmahai_store::integrations::default_credential;
use idazmahai_store::queries::live;
use idazmahai_vault::DataKey;
use secrecy::ExposeSecret;
use serde_json::Value;

use super::http::Http;
use crate::data::Db;

/// What a call needs besides the database: the transport and the key that opens credentials.
pub struct Net {
    /// The transport.
    pub http: std::sync::Arc<dyn Http>,
    /// The data key (decrypts API keys at call time only).
    pub key: DataKey,
    /// The provider's team listing per kind (national or not) and the call that fetched it:
    /// there is no search endpoint, so the listing is fetched once per session.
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

/// The integration of `provider` (by its stored provider name, e.g. `BigBallsData`).
pub fn integration(db: &Db, provider: idazmahai_core::integrations::Provider) -> Result<Option<Integration>, String> {
    let all = db.read(async |c| live::<Integration>(c, false).await).map_err(|e| e.to_string())?;
    Ok(all.into_iter().find(|i| i.provider == provider))
}

/// GETs `path` (with `query` pairs) from the integration of `provider` for `job`. `endpoint`
/// is the path template that goes into the call log (`/v1/teams/{id}/matches`).
pub fn get_json(
    db: &Db,
    net: &Net,
    provider: idazmahai_core::integrations::Provider,
    job: &str,
    endpoint: &str,
    path: &str,
    query: &[(&str, String)],
) -> Result<Fetched, String> {
    let clock = db.clock();
    let integ = integration(db, provider)?.ok_or_else(|| format!("{} is not set up", provider.as_str()))?;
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
        _ => crate::tui::form::plain(&e),
    })?;

    let mut url = format!("{}{}", integ.base_url.as_str().trim_end_matches('/'), path);
    let mut pairs: Vec<(String, String)> = query.iter().map(|(k, v)| ((*k).to_string(), v.clone())).collect();
    let mut headers = vec![("accept".to_string(), "application/json".to_string())];
    if let Some(c) = &cred {
        let secret = idazmahai_vault::reveal(&net.key, c).map_err(|e| crate::tui::form::plain(&e))?;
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
