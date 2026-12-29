//! Helpers shared by the module screens: loading pickers' options, showing references by
//! name, and formatting.

use std::collections::HashMap;

use idazmahai_core::primitives::{Contact, Location, Resource, Tag};
use idazmahai_core::time::{Clock, Date, DateTime, Timestamp};
use idazmahai_core::types::Money;
use idazmahai_core::{Id, Ref};
use idazmahai_store::queries::live;
use idazmahai_store::{Repo, StoreResult};

use crate::form::Opt;
use crate::input::fmt_dt;
use crate::screen::{Cell, Ctx, Detail, Key, Linked, Tone};

/// Live records of `T` as picker options.
pub fn opts<T: Repo>(cx: &Ctx<'_>, label: impl Fn(&T) -> String) -> StoreResult<Vec<Opt>> {
    let mut v: Vec<Opt> = cx
        .db
        .read(async |c| live::<T>(c, false).await)?
        .iter()
        .map(|r| Opt::new(r.meta().id.to_string(), label(r)))
        .collect();
    v.sort_by_key(|o| o.label.to_lowercase());
    Ok(v)
}

/// All live records of `T` (archived too with `archived`).
pub fn all<T: Repo>(cx: &Ctx<'_>, archived: bool) -> StoreResult<Vec<T>> {
    cx.db.read(async |c| live::<T>(c, archived).await)
}

/// One record of `T` by id.
pub fn get<T: Repo>(cx: &Ctx<'_>, id: Id) -> StoreResult<Option<T>> {
    cx.db.get::<T>(id)
}

/// Names of tags, locations, contacts and resources, for showing references.
#[derive(Debug, Default)]
pub struct Names {
    map: HashMap<Id, (String, String)>,
}

impl Names {
    /// Loads every tag, location, contact and resource name (including archived).
    pub fn load(cx: &Ctx<'_>) -> StoreResult<Self> {
        let mut map = HashMap::new();
        cx.db.read(async |c| {
            for t in live::<Tag>(c, true).await? {
                map.insert(t.meta.id, (format!("#{}", t.name.as_str()), String::new()));
            }
            for l in live::<Location>(c, true).await? {
                map.insert(l.meta.id, (l.name.as_str().to_string(), l.address.as_str().to_string()));
            }
            for p in live::<Contact>(c, true).await? {
                map.insert(p.meta.id, (p.name.as_str().to_string(), String::new()));
            }
            for r in live::<Resource>(c, true).await? {
                map.insert(r.meta.id, (r.title.as_str().to_string(), r.link.to_string()));
            }
            Ok(())
        })?;
        Ok(Self { map })
    }
    /// Adds names for other records (accounts, courses, …).
    pub fn add(&mut self, id: Id, name: impl Into<String>) {
        self.map.insert(id, (name.into(), String::new()));
    }
    /// The name of one id.
    pub fn of(&self, id: Id) -> String {
        self.map.get(&id).map(|x| x.0.clone()).unwrap_or_else(|| "(removed)".into())
    }
    /// The name of one id, if it is a known one.
    pub fn known(&self, id: Id) -> Option<String> {
        self.map.get(&id).map(|x| x.0.clone())
    }
    /// Names of references, joined.
    pub fn list<T>(&self, refs: &[Ref<T>]) -> String {
        refs.iter().map(|r| self.of(r.id)).collect::<Vec<_>>().join(", ")
    }
    /// The records behind `refs` as attachments called `kind`.
    pub fn attached<T>(&self, kind: &'static str, refs: &[Ref<T>]) -> Detail {
        let one = |id| {
            let (title, detail) = self.map.get(&id).cloned().unwrap_or_else(|| ("(removed)".into(), String::new()));
            Linked { id, title, detail }
        };
        Detail::Attached(kind, refs.iter().map(|r| one(r.id)).collect())
    }
    /// Name of an optional reference.
    pub fn opt<T>(&self, r: &Option<Ref<T>>) -> String {
        r.as_ref().map(|r| self.of(r.id)).unwrap_or_default()
    }
}

/// Stored form of a Multi field.
pub fn keys<T>(refs: &[Ref<T>]) -> Option<String> {
    (!refs.is_empty()).then(|| refs.iter().map(|r| r.id.to_string()).collect::<Vec<_>>().join(","))
}

/// Stored form of a Choice field holding a reference.
pub fn key<T>(r: &Option<Ref<T>>) -> Option<String> {
    r.as_ref().map(|r| r.id.to_string())
}

/// Ids to references.
pub fn refs<T>(ids: Vec<Id>) -> Vec<Ref<T>> {
    ids.into_iter().map(Ref::new).collect()
}

/// Tag options (`#name`).
pub fn tag_opts(cx: &Ctx<'_>) -> StoreResult<Vec<Opt>> {
    opts::<Tag>(cx, |t| format!("#{}", t.name.as_str()))
}
/// Location options.
pub fn location_opts(cx: &Ctx<'_>) -> StoreResult<Vec<Opt>> {
    opts::<Location>(cx, |l| format!("{} — {}", l.name.as_str(), l.address.as_str()))
}
/// Contact options.
pub fn contact_opts(cx: &Ctx<'_>) -> StoreResult<Vec<Opt>> {
    opts::<Contact>(cx, |c| c.name.as_str().to_string())
}
/// Resource options.
pub fn resource_opts(cx: &Ctx<'_>) -> StoreResult<Vec<Opt>> {
    opts::<Resource>(cx, |r| format!("{} <{}>", r.title.as_str(), r.link))
}

/// `2026-12-19 17:00`.
pub fn dt(d: DateTime) -> String {
    fmt_dt(d)
}
/// `Fri 12-19 17:00`.
pub fn dt_short(d: DateTime) -> String {
    d.strftime("%a %m-%d %H:%M").to_string()
}
/// Sort key for a date-time.
pub fn dt_key(d: DateTime) -> Key {
    Key::Text(fmt_dt(d))
}
/// Sort key for a date.
pub fn date_key(d: Date) -> Key {
    Key::Text(d.to_string())
}
/// A timestamp in the clock's zone.
pub fn ts(clock: &dyn Clock, t: Timestamp) -> String {
    fmt_dt(t.to_zoned(clock.tz()).datetime())
}
/// `1 234.50 EUR`.
pub fn money(m: &Money) -> String {
    format!("{:.2} {}", m.amount(), m.currency().code())
}
/// Typed form of money (`42.5 EUR`), as accepted by the Money field.
pub fn money_input(m: &Money) -> String {
    format!("{} {}", m.amount(), m.currency().code())
}
/// Sort key for money (amount only).
pub fn money_key(m: &Money) -> Key {
    Key::Num(m.amount().to_string().parse().unwrap_or(0.0))
}
/// Red for negative amounts, green for positive.
pub fn money_tone(m: &Money) -> Tone {
    if m.amount().is_sign_negative() { Tone::Error } else { Tone::Ok }
}

/// The tags and links attached to a record.
pub fn ref_details(n: &Names, tags: &[Ref<Tag>], resources: &[Ref<Resource>]) -> Vec<Detail> {
    vec![n.attached("Tags", tags), n.attached("Links", resources)]
}

/// Days from `today` to `d` as `in 3d` / `2d ago` / `today`.
pub fn rel_days(today: Date, d: Date) -> String {
    let n = (d - today).get_days();
    match n {
        0 => "today".into(),
        1 => "tomorrow".into(),
        -1 => "yesterday".into(),
        n if n > 0 => format!("in {n}d"),
        n => format!("{}d ago", -n),
    }
}

/// A dimmed cell with a moment in local time, empty if there is none.
pub fn when(c: &dyn Clock, t: Option<Timestamp>) -> Cell {
    Cell::keyed(t.map(|t| ts(c, t)).unwrap_or_default(), t.map_or(Key::None, |t| Key::Num(t.as_second() as f64))).dim()
}

/// The titles the other records of a kind have, for telling at once that one is taken. Archived
/// and trashed records keep theirs.
pub struct Taken(Vec<(Id, String, bool)>);

impl Taken {
    /// Reads them with `sql`, which selects `id, title, trashed_at IS NOT NULL`.
    pub fn load(cx: &Ctx<'_>, sql: &'static str) -> StoreResult<Self> {
        let rows: Vec<(uuid::Uuid, String, bool)> =
            cx.db.read(async |c| Ok(sqlx::query_as(sql).fetch_all(c).await?))?;
        Ok(Self(rows.into_iter().map(|(id, t, trashed)| (Id(id), t, trashed)).collect()))
    }
    /// What is wrong with `title` for the record `me` (`None`: a new one), which is `what` (`a page`).
    pub fn problem(&self, title: &str, me: Option<Id>, what: &str) -> Option<String> {
        // The same comparison as the store's: only ASCII letters match in either case.
        let (_, _, trashed) =
            self.0.iter().find(|(id, t, _)| Some(*id) != me && t.eq_ignore_ascii_case(title.trim()))?;
        Some(if *trashed {
            format!("{what} in the trash has this title: rename or restore that one")
        } else {
            format!("you already have {what} with this title")
        })
    }
}
