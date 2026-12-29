//! Me → Integrations: the data providers. A provider's API key can be set or
//! replaced (stored encrypted, shown only as `…abcd`), tested and revoked, and the provider
//! turned on or off and synced.

use idazmahai_core::Id;
use idazmahai_core::integrations::{
    AnyCredential, AuthScheme, Credential, CredentialData, CredentialKind, FetchJob, Integration,
};
use idazmahai_core::time::Timestamp;
use idazmahai_core::types::NonEmptyString;
use idazmahai_store::StoreResult;
use idazmahai_store::integrations::{calls_since, default_credential};
use secrecy::SecretString;

use super::common::*;
use crate::action::Action;
use crate::feeds::call::{Source, get_json};
use crate::form::{Kind, plain};
use crate::screen::*;

/// The Integrations sub-view.
pub struct Integrations;

fn row(cx: &Ctx<'_>, i: &Integration, jobs: &[FetchJob]) -> StoreResult<Item> {
    let (id, now) = (i.meta.id, cx.clock.now());
    let cred: Option<CredentialData> = cx.db.read(async |c| default_credential(c, id, now).await)?;
    let day = cx.clock.today().to_zoned(cx.clock.tz()).map(|z| z.timestamp()).unwrap_or(Timestamp::UNIX_EPOCH);
    let calls = cx.db.read(async |c| calls_since(c, id, day).await)?;
    let needs_key = i.auth != AuthScheme::None;
    let key = match (&cred, needs_key) {
        (_, false) => "not needed".to_string(),
        (Some(c), true) => format!("set {}", c.fingerprint.as_str()),
        (None, true) => "missing".into(),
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
    let mut d = vec![
        Detail::Heading(format!("{} — {}", i.name.as_str(), Source::of(i).map_or("", Source::purpose))),
        Detail::Gap,
    ];
    d.push(Detail::Kv("Status".into(), status.into(), glyph.1));
    d.push(kv("Address", i.base_url.as_str()));
    d.push(Detail::Kv("API key".into(), key.clone(), if needs_key && cred.is_none() { Tone::Warn } else { Tone::Fg }));
    if needs_key {
        d.push(Detail::Kv("".into(), Source::of(i).map_or("", Source::key_help).into(), Tone::Dim));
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
            Cell::text(Source::of(i).map_or("", Source::purpose)).dim(),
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
            always("Provider", W::Fixed(14)),
            on("Used for", W::Flex(10)),
            always("Status", W::Fixed(12)).badge(),
            always("Key", W::Fixed(18)),
            off("Calls", W::Fixed(6)).number(),
        ]
    }
    fn load(&self, cx: &Ctx<'_>, _archived: bool) -> StoreResult<Vec<Item>> {
        let jobs = crate::feeds::jobs::jobs(cx.db);
        let mut v: Vec<Integration> = all(cx, false)?;
        v.sort_by_key(|i| i.name.as_str().to_lowercase());
        v.iter().map(|i| row(cx, i, &jobs)).collect()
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
        let Some(i) = integration(cx, it.id) else { return Act::Unhandled };
        let id = i.meta.id;
        match action {
            Action::SetKey if i.auth == AuthScheme::None => Act::Ok(format!("{} needs no key", i.name.as_str())),
            Action::SetKey => Act::Ask(Ask::new(format!("{} API key", i.name.as_str()), Kind::Text, "key").masked()),
            Action::ToggleIntegration if i.enabled => Act::from(
                cx.db.write(async |tx| tx.disable_integration(id).await.map(|_| ())),
                format!("{} off", i.name.as_str()),
            ),
            Action::ToggleIntegration => Act::from(
                cx.db.write(async |tx| tx.enable_integration(id).await.map(|_| ())),
                format!("{} on", i.name.as_str()),
            ),
            Action::TestKey => test(cx, &i),
            Action::RevokeKey => {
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
    let Some(src) = Source::of(i) else { return Act::Err("nothing to test".into()) };
    let (path, query) = src.probe();
    let started = std::time::Instant::now();
    match get_json(cx.db, net, src, "test", path, path, &query) {
        Ok(f) => {
            if let Some(e) = crate::feeds::omdb::error(&f.json) {
                return Act::Err(format!("{}: {e}", i.name.as_str()));
            }
            Act::Ok(format!("{} works ({} ms)", i.name.as_str(), started.elapsed().as_millis()))
        }
        Err(e) => Act::Err(e),
    }
}
