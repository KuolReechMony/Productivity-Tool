//! Me → Integrations: the data providers. A provider's API key can be set or
//! replaced (stored encrypted), tested and revoked, and the provider turned on or off and
//! synced. Rows only say whether there is a key; its last four characters come from
//! [`key_ending`], when the user asks. Nothing shows more of it than that.
//!
//! The last row is the user's own server ([`SERVER`]), which is connected to with its address and
//! password ([`Check::connect`]) instead of a key.

use std::path::PathBuf;
use std::sync::Arc;

use idazmahai_core::Id;
use idazmahai_core::integrations::{
    AnyCredential, AuthScheme, Credential, CredentialData, CredentialKind, FetchJob, Integration,
};
use idazmahai_core::time::{Clock, Timestamp};
use idazmahai_core::types::NonEmptyString;
use idazmahai_store::StoreResult;
use idazmahai_store::integrations::{calls_since, default_credential};
use secrecy::{ExposeSecret, SecretString};

use super::common::*;
use crate::action::Action;
use crate::data::Db;
use crate::feeds::call::{Net, Source, get_json};
use crate::form::{Kind, plain};
use crate::remote::client;
use crate::screen::*;

/// The Integrations sub-view.
pub struct Integrations;

/// The row of the user's own server.
pub const SERVER: Id = Id(uuid::Uuid::from_u128(1));
/// Its name.
const SERVER_NAME: &str = "Idazmahai server";

/// A provider's sync job: when it runs, and how it went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    /// Its name.
    pub name: String,
    /// The next run, if one is planned.
    pub next: Option<String>,
    /// The last run and its result.
    pub last: Option<(String, String)>,
    /// The last run failed.
    pub failing: bool,
}

/// The sync jobs of integration `id`.
pub fn sync_jobs(cx: &Ctx<'_>, id: Id) -> Vec<Job> {
    let when = |t: Option<Timestamp>| t.map(|t| ts(cx.clock, t));
    crate::feeds::jobs::jobs(cx.db)
        .into_iter()
        .filter(|j| j.integration_id.id == id)
        .map(|j| Job {
            name: j.name.as_str().into(),
            next: when(j.next_run_at),
            last: j.last_outcome.as_ref().map(|o| (when(j.last_run_at).unwrap_or_default(), o.as_str().into())),
            failing: j.consecutive_failures > 0,
        })
        .collect()
}

/// The end of the saved key of integration `id` (`****a1b2`), for a moment after the user asks for
/// it. `None` without a key.
pub fn key_ending(cx: &Ctx<'_>, id: Id) -> Option<String> {
    let now = cx.clock.now();
    let cred = cx.db.read(async |c| default_credential(c, id, now).await).ok()??;
    Some(format!("****{}", cred.fingerprint.as_str().trim_start_matches('…')))
}

/// The last call failed: the provider turned the key down, broke, or couldn't be reached (no
/// status).
fn failed(cx: &Ctx<'_>, id: Id) -> StoreResult<bool> {
    let last: Option<Option<i64>> = cx.db.read(async |c| {
        Ok(sqlx::query_scalar(
            "SELECT status FROM api_calls WHERE integration_id = ? ORDER BY at DESC, id DESC LIMIT 1",
        )
        .bind(id.0)
        .fetch_optional(c)
        .await?)
    })?;
    Ok(last.is_some_and(|status| matches!(status, None | Some(401 | 403 | 500..))))
}

fn row(cx: &Ctx<'_>, i: &Integration, jobs: &[FetchJob]) -> StoreResult<Item> {
    let (id, now) = (i.meta.id, cx.clock.now());
    let cred: Option<CredentialData> = cx.db.read(async |c| default_credential(c, id, now).await)?;
    let day = cx.clock.today().to_zoned(cx.clock.tz()).map(|z| z.timestamp()).unwrap_or(Timestamp::UNIX_EPOCH);
    let calls = cx.db.read(async |c| calls_since(c, id, day).await)?;
    let missing = i.auth != AuthScheme::None && cred.is_none();
    let key = match i.auth {
        AuthScheme::None => "Not needed",
        _ if missing => "Missing",
        _ => "Saved",
    };
    let mine = || jobs.iter().filter(|j| j.integration_id.id == id);
    let (glyph, status) = if missing {
        (("○", Tone::Warn), "Needs a key")
    } else if !i.enabled {
        (("○", Tone::Dim), "Off")
    } else if failed(cx, id)? || mine().any(|j| j.consecutive_failures > 0) {
        (("!", Tone::Error), "Failing")
    } else {
        (("●", Tone::Ok), "Working")
    };
    let source = Source::of(i);
    let purpose = source.map_or(String::new(), |s| format!("Feeds · {}", s.purpose()));
    let synced = mine().filter_map(|j| j.last_run_at).max();
    let key_tone = if missing { Tone::Warn } else { Tone::Dim };
    let mut d = vec![
        Detail::Kv("Status".into(), status.into(), glyph.1),
        kv("Used for", purpose.clone()),
        kv("Address", i.base_url.as_str()),
        Detail::Kv("Key".into(), key.into(), if missing { Tone::Warn } else { Tone::Fg }),
    ];
    if missing {
        d.push(kv("Where to get one", source.map_or("", Source::key_help)));
    }
    if let Some(t) = cred.as_ref().and_then(|c| c.last_used_at) {
        d.push(kv("Key last used", ts(cx.clock, t)));
    }
    d.push(kv("Calls today", calls.to_string()));
    d.extend(source.map(|s| kv("Credit", s.credit())));
    Ok(Item {
        id,
        record: "",
        glyph,
        cells: vec![
            Cell::text(i.name.as_str()),
            Cell::text(purpose).dim(),
            Cell::text(status).tone(glyph.1),
            Cell::text(key).tone(key_tone),
            Cell::keyed(calls.to_string(), Key::Num(calls as f64)).dim(),
            when(cx.clock, synced),
        ],
        status: status.into(),
        title: i.name.as_str().into(),
        details: d,
        archived: false,
    })
}

fn server_row(cx: &Ctx<'_>) -> Item {
    let at = client::connected(cx.db);
    let trouble = at.as_ref().and_then(|_| client::trouble(cx.db));
    let (glyph, status) = match (&at, &trouble) {
        (None, _) => (("○", Tone::Dim), "Off"),
        (_, Some(_)) => (("!", Tone::Error), "Failing"),
        _ => (("●", Tone::Ok), "Working"),
    };
    let purpose = "The phone app and alerts";
    let key = if at.is_some() { "Saved" } else { "Missing" };
    let mut d = vec![Detail::Kv("Status".into(), status.into(), glyph.1), kv("Used for", purpose)];
    d.extend(trouble.map(|t| Detail::Kv("Problem".into(), t, Tone::Error)));
    if let Some(at) = &at {
        d.push(kv("Address", at.clone()));
    }
    d.push(kv("Key", key));
    if at.is_none() {
        d.push(kv("How to get one", "Run idazmahai-server on a computer that is always on (see docs/SERVER.md)"));
    }
    Item {
        id: SERVER,
        record: "",
        glyph,
        cells: vec![
            Cell::text(SERVER_NAME),
            Cell::text(purpose).dim(),
            Cell::text(status).tone(glyph.1),
            Cell::text(key).tone(Tone::Dim),
            Cell::text("").dim(),
            Cell::text("").dim(),
        ],
        status: status.into(),
        title: SERVER_NAME.into(),
        details: d,
        archived: false,
    }
}

fn integration(cx: &Ctx<'_>, id: Id) -> Option<Integration> {
    get::<Integration>(cx, id).ok().flatten()
}

impl View for Integrations {
    fn name(&self) -> &'static str {
        "Integrations"
    }
    fn columns(&self) -> Vec<Col> {
        vec![
            always("Provider", W::Flex(10)).about("The service the data comes from"),
            on("Used for", W::Flex(10)).about("What it feeds"),
            always("Status", W::Fixed(13)).badge().about("Working, failing, off, or waiting for a key"),
            always("Key", W::Fixed(11)).about("Whether a key is saved. The key itself is never shown"),
            off("Calls", W::Fixed(6)).number().about("Calls to the provider today"),
            off("Last sync", W::Fixed(17)).number().about("When its data was last fetched"),
        ]
    }
    fn load(&self, cx: &Ctx<'_>, _archived: bool) -> StoreResult<Vec<Item>> {
        let jobs = crate::feeds::jobs::jobs(cx.db);
        let mut v: Vec<Integration> = all(cx, false)?;
        v.sort_by_key(|i| i.name.as_str().to_lowercase());
        let mut rows = v.iter().map(|i| row(cx, i, &jobs)).collect::<StoreResult<Vec<_>>>()?;
        if !rows.is_empty() {
            rows.push(server_row(cx));
        }
        Ok(rows)
    }
    fn actions(&self) -> Vec<(Action, &'static str)> {
        vec![
            (Action::SetKey, "set key"),
            (Action::ToggleIntegration, "on/off"),
            (Action::TestKey, "test"),
            (Action::RevokeKey, "revoke key"),
            (Action::Sync, "sync now"),
        ]
    }
    fn empty(&self) -> &'static str {
        "providers appear after unlocking"
    }
    fn lifecycle(&self) -> bool {
        false
    }
    fn act(&self, cx: &Ctx<'_>, action: Action, it: Option<&Item>) -> Act {
        if action == Action::Sync {
            // The selected provider's feed only.
            let src = it.and_then(|it| integration(cx, it.id)).and_then(|i| Source::of(&i));
            return Act::Sync(src);
        }
        let Some(it) = it else { return Act::Unhandled };
        if it.id == SERVER {
            return match (action, cx.net) {
                (Action::TestKey, _) => tested(Check::new(cx, SERVER).and_then(|c| c.run_on(cx))),
                (Action::RevokeKey, Some(net)) => tested(
                    client::disconnect(cx.db, &net.key, net.http.clone())
                        .map(|()| format!("{SERVER_NAME} disconnected")),
                ),
                _ => Act::Unhandled,
            };
        }
        let Some(i) = integration(cx, it.id) else { return Act::Unhandled };
        let id = i.meta.id;
        match action {
            Action::SetKey if i.auth == AuthScheme::None => Act::Ok(format!("{} needs no key", i.name.as_str())),
            Action::SetKey => Act::Ask(Ask::new(format!("{} API key", i.name.as_str()), Kind::Text, "key").masked()),
            Action::ToggleIntegration if i.enabled => Act::from(
                cx.db.write(async |tx| tx.disable_integration(id).await.map(|_| ())),
                format!("{} off", i.name.as_str()),
            ),
            Action::ToggleIntegration if i.auth != AuthScheme::None && key_ending(cx, id).is_none() => {
                Act::Err(format!("{} needs an API key before it can be on", i.name.as_str()))
            }
            Action::ToggleIntegration => Act::from(
                cx.db.write(async |tx| tx.enable_integration(id).await.map(|_| ())),
                format!("{} on", i.name.as_str()),
            ),
            Action::TestKey => tested(Check::new(cx, id).and_then(|c| c.run_on(cx))),
            Action::RevokeKey if key_ending(cx, id).is_none() => Act::Err("no key to revoke".into()),
            Action::RevokeKey => {
                tested(revoke_key(cx, id).map(|()| format!("key revoked; {} is off", i.name.as_str())))
            }
            _ => Act::Unhandled,
        }
    }
    fn answer(&self, cx: &Ctx<'_>, tag: &'static str, it: Option<&Item>, text: &str) -> Act {
        let (Some(it), "key") = (it, tag) else { return Act::Unhandled };
        let key = SecretString::from(text.trim().to_string());
        tested(save_key(cx, it.id, &key).and_then(|()| Check::new(cx, it.id)).and_then(|c| c.run_on(cx)))
    }
}

/// Saves `key` for integration `id` in place of any it had, and turns the integration on. Test it
/// next, with [`Check`].
pub fn save_key(cx: &Ctx<'_>, id: Id, key: &SecretString) -> Result<(), String> {
    let i = integration(cx, id).ok_or("this provider is gone")?;
    let net = cx.net.ok_or("unlock first")?;
    if key.expose_secret().trim().is_empty() {
        return Err("API key is required".into());
    }
    let sealed = idazmahai_vault::seal_secret(&net.key, key).map_err(|e| plain(&e))?;
    let (now, c) = (cx.clock.now(), cx.clock);
    cx.db
        .write(async |tx| {
            match default_credential(tx.conn(), id, now).await? {
                Some(old) => {
                    let AnyCredential::Active(cred) = tx.load_credential(old.meta.id).await? else {
                        return Err(idazmahai_core::DomainError::invalid("key", "revoked").into());
                    };
                    let after = cred.try_rotate(c, sealed)?;
                    tx.save_credential("rotate", &old, after.data()).await?;
                }
                None => {
                    let label = NonEmptyString::parse("API key")?;
                    let cred = Credential::try_new(c, &i, label, CredentialKind::ApiKey, sealed, None)?;
                    tx.create_credential(&cred).await?;
                }
            }
            if !tx.load::<Integration>(id).await?.enabled {
                tx.enable_integration(id).await?;
            }
            Ok(())
        })
        .map_err(|e| store_msg(&e))
}

/// Forgets the key of integration `id` and turns the integration off.
pub fn revoke_key(cx: &Ctx<'_>, id: Id) -> Result<(), String> {
    let now = cx.clock.now();
    cx.db
        .write(async |tx| {
            tx.disable_integration(id).await?;
            match default_credential(tx.conn(), id, now).await? {
                Some(c) => tx.revoke_credential(c.meta.id).await,
                None => Ok(()),
            }
        })
        .map_err(|e| store_msg(&e))
}

fn tested(r: Result<String, String>) -> Act {
    r.map_or_else(Act::Err, Act::Ok)
}

/// One cheap call to check a provider's key and connection. It waits for the provider, so an
/// interface runs it on another thread: [`Check::run`] opens a database connection of its own.
pub struct Check {
    what: What,
    net: Net,
    path: PathBuf,
    clock: Arc<dyn Clock>,
}

enum What {
    /// Call a provider, which has this name.
    Provider(Source, String),
    /// Ask the server for news.
    Server,
    /// Log in to the server at this address with its password.
    Connect(String, SecretString),
}

impl Check {
    /// A check of integration `id`.
    pub fn new(cx: &Ctx<'_>, id: Id) -> Result<Self, String> {
        if id == SERVER {
            return Self::of(cx, What::Server);
        }
        let i = integration(cx, id).ok_or("this provider is gone")?;
        let source = Source::of(&i).ok_or("nothing to test")?;
        Self::of(cx, What::Provider(source, i.name.as_str().into()))
    }

    /// Logs in to the user's server at `address`, and keeps the connection if it works.
    pub fn connect(cx: &Ctx<'_>, address: &str, password: SecretString) -> Result<Self, String> {
        let address = client::address(address)?;
        if password.expose_secret().is_empty() {
            return Err("the server's password is required".into());
        }
        Self::of(cx, What::Connect(address, password))
    }

    fn of(cx: &Ctx<'_>, what: What) -> Result<Self, String> {
        let net = cx.net.ok_or("unlock first")?;
        Ok(Self {
            what,
            net: Net::new(net.http.clone(), net.key.clone()),
            path: cx.db.path().to_path_buf(),
            clock: cx.db.store().clock_arc(),
        })
    }

    /// Calls the provider and says how it went. For another thread than the interface's.
    pub fn run(self) -> Result<String, String> {
        let db = Db::open(&self.path, self.clock.clone()).map_err(|e| format!("{e:#}"))?;
        self.call(&db)
    }

    fn run_on(self, cx: &Ctx<'_>) -> Result<String, String> {
        self.call(cx.db)
    }

    fn call(&self, db: &Db) -> Result<String, String> {
        let (source, name) = match &self.what {
            What::Provider(source, name) => (*source, name),
            What::Server => return client::test(db, &self.net.key, &*self.net.http),
            What::Connect(address, password) => {
                let l = client::connect(db, &self.net.key, &*self.net.http, address, password)?;
                return Ok(format!("connected to {}", l.address));
            }
        };
        let (path, query) = source.probe();
        let started = std::time::Instant::now();
        let f = get_json(db, &self.net, source, crate::feeds::call::TEST, path, path, &query)?;
        match crate::feeds::omdb::error(&f.json) {
            Some(e) => Err(format!("{name}: {e}")),
            None => Ok(format!("{name} works ({} ms)", started.elapsed().as_millis())),
        }
    }
}
