//! Me → Integrations (`design/01-ui.md` §10.11): the data providers. `K` sets or replaces the
//! API key (stored encrypted, shown only as `…abcd`), `e` turns a provider on or off, `t`
//! tests it, `X` revokes the key, `r` syncs every feed now.

use idazmahai_core::Id;
use idazmahai_core::integrations::{
    AnyCredential, AuthScheme, Credential, CredentialData, CredentialKind, FetchJob, Integration, Provider,
};
use idazmahai_core::time::Timestamp;
use idazmahai_core::types::NonEmptyString;
use idazmahai_store::StoreResult;
use idazmahai_store::integrations::{calls_since, default_credential};
use secrecy::SecretString;

use super::common::*;
use crate::feeds::call::get_json;
use crate::tui::form::{Kind, plain};
use crate::tui::screen::*;

/// The Integrations sub-view.
pub struct Integrations;

/// Where to get a key, per provider.
fn key_help(p: Provider) -> &'static str {
    match p {
        Provider::BigBallsData => "get a key at bigballsdata.com (starts with bbs_)",
        Provider::ImdbUnofficial => "get a free key at omdbapi.com/apikey.aspx",
        Provider::OpenMeteo => "no key needed",
        _ => "",
    }
}

fn what(p: Provider) -> &'static str {
    match p {
        Provider::BigBallsData => "soccer and F1",
        Provider::OpenMeteo => "weather",
        Provider::ImdbUnofficial => "film details and search",
        _ => "",
    }
}

fn row(cx: &Ctx<'_>, i: &Integration, jobs: &[FetchJob]) -> StoreResult<Item> {
    let (id, now) = (i.meta.id, cx.clock.now());
    let cred: Option<CredentialData> = cx.db.read(async |c| default_credential(c, id, now).await)?;
    let day = cx.clock.today().to_zoned(cx.clock.tz()).map(|z| z.timestamp()).unwrap_or(Timestamp::UNIX_EPOCH);
    let calls = cx.db.read(async |c| calls_since(c, id, day).await)?;
    let needs_key = i.auth != AuthScheme::None;
    let key = match (&cred, needs_key) {
        (_, false) => "not needed".to_string(),
        (Some(c), true) => format!("set {}", c.fingerprint.as_str()),
        (None, true) => "missing: [K] add".into(),
    };
    let mine: Vec<&FetchJob> = jobs.iter().filter(|j| j.integration_id.id == id).collect();
    let last_err = mine
        .iter()
        .filter(|j| j.consecutive_failures > 0)
        .find_map(|j| j.last_outcome.as_ref().map(|o| o.as_str().to_string()));
    let (glyph, status) = if !i.enabled {
        (("○", Tone::Dim), if needs_key && cred.is_none() { "needs a key" } else { "off" })
    } else if last_err.is_some() {
        (("!", Tone::Error), "failing")
    } else {
        (("●", Tone::Ok), "on")
    };
    let mut d = vec![Detail::Heading(format!("{} — {}", i.name.as_str(), what(i.provider))), Detail::Gap];
    d.push(Detail::Kv("Status".into(), status.into(), glyph.1));
    d.push(kv("Address", i.base_url.as_str()));
    d.push(Detail::Kv("API key".into(), key.clone(), if needs_key && cred.is_none() { Tone::Warn } else { Tone::Fg }));
    if needs_key {
        d.push(Detail::Kv("".into(), key_help(i.provider).into(), Tone::Dim));
    }
    if let Some(c) = &cred
        && let Some(t) = c.last_used_at
    {
        d.push(kv("Key last used", ts(cx.clock, t)));
    }
    d.push(kv("Calls today", calls.to_string()));
    if !mine.is_empty() {
        d.push(Detail::Gap);
        d.push(Detail::Heading("Sync jobs".into()));
        for j in mine {
            let next = j.next_run_at.map(|t| ts(cx.clock, t)).unwrap_or_else(|| "—".into());
            let tone = if j.consecutive_failures > 0 { Tone::Error } else { Tone::Fg };
            d.push(Detail::Kv(j.name.as_str().into(), format!("next {next}"), Tone::Fg));
            if let Some(o) = &j.last_outcome {
                let when = j.last_run_at.map(|t| ts(cx.clock, t)).unwrap_or_default();
                d.push(Detail::Kv("".into(), format!("{when}: {}", o.as_str()), tone));
            }
        }
    }
    Ok(Item {
        id,
        record: "",
        glyph,
        cells: vec![
            Cell::text(i.name.as_str()),
            Cell::text(what(i.provider)).dim(),
            Cell::text(status).tone(glyph.1),
            Cell::text(key).tone(if needs_key && cred.is_none() { Tone::Warn } else { Tone::Dim }),
            Cell::keyed(calls.to_string(), Key::Num(calls as f64)).dim(),
        ],
        status: status.into(),
        title: i.name.as_str().into(),
        details: d,
        archived: false,
    })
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
            col("PROVIDER", W::Fixed(14), 0),
            col("FOR", W::Flex(10), 70),
            col("STATUS", W::Fixed(12), 0),
            col("KEY", W::Fixed(18), 0),
            col("CALLS", W::Fixed(6), 90),
        ]
    }
    fn load(&self, cx: &Ctx<'_>, _archived: bool) -> StoreResult<Vec<Item>> {
        let jobs = crate::feeds::jobs::jobs(cx.db);
        let mut v: Vec<Integration> = all(cx, false)?;
        v.sort_by_key(|i| i.name.as_str().to_lowercase());
        v.iter().map(|i| row(cx, i, &jobs)).collect()
    }
    fn keys(&self) -> Vec<(&'static str, &'static str)> {
        vec![("K", "set key"), ("e", "on/off"), ("t", "test"), ("X", "revoke key"), ("r", "sync now")]
    }
    fn empty(&self) -> &'static str {
        "providers appear after unlocking"
    }
    fn lifecycle(&self) -> bool {
        false
    }
    fn act(&self, cx: &Ctx<'_>, key: char, it: Option<&Item>) -> Act {
        if key == 'r' {
            return Act::App(AppCmd::Sync);
        }
        let Some(it) = it else { return Act::Unhandled };
        let Some(i) = integration(cx, it.id) else { return Act::Unhandled };
        let id = i.meta.id;
        match key {
            'K' if i.auth == AuthScheme::None => Act::Ok(format!("{} needs no key", i.name.as_str())),
            'K' => Act::Ask(Ask::new(format!("{} API key", i.name.as_str()), Kind::Text, "key").masked()),
            'e' if i.enabled => Act::from(
                cx.db.write(async |tx| tx.disable_integration(id).await.map(|_| ())),
                format!("{} off", i.name.as_str()),
            ),
            'e' => Act::from(
                cx.db.write(async |tx| tx.enable_integration(id).await.map(|_| ())),
                format!("{} on", i.name.as_str()),
            ),
            't' => test(cx, &i),
            'X' => {
                let now = cx.clock.now();
                let cred = cx.db.read(async |c| default_credential(c, id, now).await);
                match cred {
                    Ok(Some(c)) => {
                        let cid = c.meta.id;
                        let r = cx.db.write(async |tx| {
                            tx.disable_integration(id).await?;
                            tx.revoke_credential(cid).await
                        });
                        Act::from(r, format!("key revoked; {} is off", i.name.as_str()))
                    }
                    Ok(None) => Act::Err("no key to revoke".into()),
                    Err(e) => Act::Err(store_msg(&e)),
                }
            }
            _ => Act::Unhandled,
        }
    }
    fn answer(&self, cx: &Ctx<'_>, tag: &'static str, it: Option<&Item>, text: &str) -> Act {
        let (Some(it), "key") = (it, tag) else { return Act::Unhandled };
        let Some(i) = integration(cx, it.id) else { return Act::Unhandled };
        let Some(net) = cx.net else { return Act::Err("unlock first".into()) };
        let secret = SecretString::from(text.trim().to_string());
        let sealed = match idazmahai_vault::seal_secret(&net.key, &secret) {
            Ok(s) => s,
            Err(e) => return Act::Err(plain(&e)),
        };
        let (id, now, c) = (i.meta.id, cx.clock.now(), cx.clock);
        let r = cx.db.write(async |tx| {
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
        });
        match r {
            Ok(()) => test(cx, &i),
            Err(e) => Act::Err(store_msg(&e)),
        }
    }
}

/// One cheap call to check the key and connection.
fn test(cx: &Ctx<'_>, i: &Integration) -> Act {
    let Some(net) = cx.net else { return Act::Err("unlock first".into()) };
    let (path, query): (&str, Vec<(&str, String)>) = match i.provider {
        Provider::BigBallsData => ("/v1/leagues", vec![("sport", "football".into())]),
        Provider::OpenMeteo => (
            "/v1/forecast",
            vec![("latitude", "52.52".into()), ("longitude", "13.41".into()), ("current", "temperature_2m".into())],
        ),
        Provider::ImdbUnofficial => ("/", vec![("i", "tt0111161".into())]),
        _ => return Act::Err("nothing to test".into()),
    };
    let started = std::time::Instant::now();
    match get_json(cx.db, net, i.provider, "test", path, path, &query) {
        Ok(f) => {
            if let Some(e) = crate::feeds::omdb::error(&f.json) {
                return Act::Err(format!("{}: {e}", i.name.as_str()));
            }
            Act::Ok(format!("{} works ({} ms)", i.name.as_str(), started.elapsed().as_millis()))
        }
        Err(e) => Act::Err(e),
    }
}
