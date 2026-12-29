//! Waking the phone through Firebase Cloud Messaging. The message only has the number of the last
//! alert, and the phone fetches the alert itself from the server, so Google never sees one.
//!
//! Firebase is optional: without it the phone looks for alerts every quarter of an hour. It is
//! set up with two files in the server's folder, which stay there: the service account
//! (`firebase-service-account.json`) and the app's settings (`google-services.json`).

use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use idazmahai_engine::feeds::http::Http;
use ring::signature::{RSA_PKCS1_SHA256, RsaKeyPair};
use serde_json::{Value, json};

/// The name of the service account's file.
pub const ACCOUNT: &str = "firebase-service-account.json";
/// The name of the file with the app's settings.
pub const SETTINGS: &str = "google-services.json";

/// The sender.
pub struct Push {
    http: Arc<dyn Http>,
    project: String,
    email: String,
    token_uri: String,
    key: RsaKeyPair,
    /// Google's access token, and until when it is used.
    access: Mutex<Option<(String, Instant)>>,
}

impl std::fmt::Debug for Push {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Push({})", self.project)
    }
}

fn field(v: &Value, name: &str) -> Result<String> {
    v[name].as_str().map(str::to_string).ok_or_else(|| anyhow!("{name} is missing"))
}

impl Push {
    /// The sender for the service account in `dir`; `None` without one.
    pub fn read(dir: &Path, http: Arc<dyn Http>) -> Result<Option<Self>> {
        let text = match std::fs::read_to_string(dir.join(ACCOUNT)) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e).context(ACCOUNT),
        };
        Self::new(&text, http).context(ACCOUNT).map(Some)
    }

    fn new(account: &str, http: Arc<dyn Http>) -> Result<Self> {
        let v: Value = serde_json::from_str(account)?;
        let pem = field(&v, "private_key")?;
        let der: String = pem.lines().filter(|l| !l.starts_with("-----")).collect();
        let key = RsaKeyPair::from_pkcs8(&STANDARD.decode(der)?).map_err(|e| anyhow!("private_key: {e}"))?;
        Ok(Self {
            http,
            project: field(&v, "project_id")?,
            email: field(&v, "client_email")?,
            token_uri: field(&v, "token_uri")?,
            key,
            access: Mutex::default(),
        })
    }

    /// A signed request for an access token.
    fn assertion(&self, now: i64) -> Result<String> {
        let part = |v: Value| URL_SAFE_NO_PAD.encode(v.to_string());
        let text = format!(
            "{}.{}",
            part(json!({"alg": "RS256", "typ": "JWT"})),
            part(json!({
                "iss": self.email,
                "scope": "https://www.googleapis.com/auth/firebase.messaging",
                "aud": self.token_uri,
                "iat": now,
                "exp": now + 3600,
            }))
        );
        let mut signature = vec![0; self.key.public().modulus_len()];
        let random = ring::rand::SystemRandom::new();
        self.key
            .sign(&RSA_PKCS1_SHA256, &random, text.as_bytes(), &mut signature)
            .map_err(|_| anyhow!("can't sign with private_key"))?;
        Ok(format!("{text}.{}", URL_SAFE_NO_PAD.encode(signature)))
    }

    fn access(&self) -> Result<String> {
        let mut kept = self.access.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((token, until)) = &*kept
            && Instant::now() < *until
        {
            return Ok(token.clone());
        }
        let body = format!(
            "grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Ajwt-bearer&assertion={}",
            self.assertion(jiff::Timestamp::now().as_second())?
        );
        let form = [("content-type".to_string(), "application/x-www-form-urlencoded".to_string())];
        let r = self.http.send("POST", &self.token_uri, &form, body.as_bytes()).map_err(|e| anyhow!(e))?;
        if r.status != 200 {
            bail!("Google refused the service account ({})", r.status);
        }
        let token = field(&serde_json::from_slice(&r.body)?, "access_token")?;
        *kept = Some((token.clone(), Instant::now() + Duration::from_secs(50 * 60)));
        Ok(token)
    }

    /// Wakes the phone with the installation id `device` for alert `alert`. `Ok(false)` if the app is gone from there.
    pub fn wake(&self, device: &str, alert: i64) -> Result<bool> {
        let headers = [
            ("authorization".to_string(), format!("Bearer {}", self.access()?)),
            ("content-type".to_string(), "application/json".to_string()),
        ];
        let message = json!({"message": {
            "fid": device,
            "data": {"alert": alert.to_string()},
            "android": {"priority": "HIGH", "ttl": "7200s"},
        }});
        let url = format!("https://fcm.googleapis.com/v1/projects/{}/messages:send", self.project);
        let r = self.http.send("POST", &url, &headers, message.to_string().as_bytes()).map_err(|e| anyhow!(e))?;
        match r.status {
            200 => Ok(true),
            404 => Ok(false),
            s => bail!("Firebase answered {s}"),
        }
    }
}

/// What the phone needs to be reached, from the app's settings in `dir`. These aren't secret, but
/// they are the user's own, so they aren't built into the app.
pub fn settings(dir: &Path) -> Option<Value> {
    let v: Value = serde_json::from_slice(&std::fs::read(dir.join(SETTINGS)).ok()?).ok()?;
    let client = v["client"].get(0)?;
    Some(json!({
        "project": v["project_info"]["project_id"].as_str()?,
        "sender": v["project_info"]["project_number"].as_str()?,
        "app": client["client_info"]["mobilesdk_app_id"].as_str()?,
        "key": client["api_key"].get(0)?["current_key"].as_str()?,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use idazmahai_engine::feeds::http::Recorded;

    /// A key made for these tests with `openssl genpkey`, used nowhere else.
    const KEY: &str = include_str!("../tests/test-key.txt");

    fn account() -> String {
        let pem = format!("-----BEGIN PRIVATE KEY-----\n{KEY}-----END PRIVATE KEY-----\n");
        json!({"private_key": pem, "project_id": "p", "client_email": "a@b", "token_uri": "https://token.example/t"})
            .to_string()
    }

    #[test]
    fn a_message_has_nothing_but_the_number() {
        let http = Recorded::new().route("token.example", 200, r#"{"access_token":"abc"}"#).route(
            "fcm.googleapis.com",
            200,
            "{}",
        );
        let push = Push::new(&account(), Arc::new(http.clone())).unwrap();
        assert!(push.wake("phone", 7).unwrap());
        assert!(push.wake("phone", 8).unwrap());
        let sent = http.sent.lock().unwrap();
        assert_eq!(sent.len(), 3, "one access token for both");
        assert_eq!(sent[1].0, "https://fcm.googleapis.com/v1/projects/p/messages:send");
        let m: Value = serde_json::from_str(&sent[1].1).unwrap();
        assert_eq!(m["message"]["data"], json!({"alert": "7"}));
        assert_eq!(m["message"]["fid"], "phone");
        assert!(m["message"]["notification"].is_null());
    }

    #[test]
    fn the_assertion_is_signed_by_the_account() {
        let push = Push::new(&account(), Arc::new(Recorded::new())).unwrap();
        let jwt = push.assertion(1000).unwrap();
        let (text, signature) = jwt.rsplit_once('.').unwrap();
        let public = ring::signature::UnparsedPublicKey::new(
            &ring::signature::RSA_PKCS1_2048_8192_SHA256,
            push.key.public().as_ref(),
        );
        public.verify(text.as_bytes(), &URL_SAFE_NO_PAD.decode(signature).unwrap()).unwrap();
        let claims = URL_SAFE_NO_PAD.decode(text.split_once('.').unwrap().1).unwrap();
        let claims: Value = serde_json::from_slice(&claims).unwrap();
        assert_eq!((&claims["iss"], &claims["exp"]), (&json!("a@b"), &json!(4600)));
    }

    #[test]
    fn a_phone_without_the_app_is_told_apart() {
        let http = Recorded::new().route("token.example", 200, r#"{"access_token":"abc"}"#);
        let push = Push::new(&account(), Arc::new(http)).unwrap();
        assert!(!push.wake("gone", 1).unwrap());
        assert!(Push::new("{}", Arc::new(Recorded::new())).is_err());
    }
}
