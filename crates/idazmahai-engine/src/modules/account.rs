//! Account: Profile · Security · Tags · Places · Contacts ·
//! Links · Integrations · Trash. Tags, Places, Contacts and Links are the shared records other modules point at.

use idazmahai_core::feeds::WeatherLocation;
use idazmahai_core::primitives::{Contact, Location, Resource, Tag, normalize_link, normalize_text};
use idazmahai_core::settings::UserSettings;
use idazmahai_core::tasks::TzName;
use idazmahai_core::types::{Availability, Email, NonEmptyString};
use idazmahai_core::{Id, Record};
use idazmahai_store::{Repo, StoreResult};

use super::common::*;
use super::usage::{Shared, Usage};
use crate::action::Action;
use crate::form::{Field, Form, Kind, Opt, Out, Vals, save};
use crate::limits::{At, Limits};
use crate::screen::*;

/// The Account sub-views.
pub fn views() -> Vec<Box<dyn View>> {
    vec![
        Box::new(Profile),
        Box::new(Security),
        Box::new(Library(Lib::Tags)),
        Box::new(Library(Lib::Places)),
        Box::new(Library(Lib::Contacts)),
        Box::new(Library(Lib::Links)),
        Box::new(super::integrations::Integrations),
        Box::new(super::trash::Trash),
    ]
}

fn row(label: &str, value: impl Into<String>) -> Item {
    let v = value.into();
    Item {
        id: Id(uuid::Uuid::nil()),
        record: "",
        glyph: ("·", Tone::Dim),
        cells: vec![Cell::text(label).dim(), Cell::text(v.clone())],
        status: String::new(),
        title: format!("{label}: {v}"),
        details: vec![],
        archived: false,
    }
}

fn settings(cx: &Ctx<'_>) -> StoreResult<Option<UserSettings>> {
    cx.db.read(async |c| idazmahai_store::settings::load_settings(c).await)
}

// ───────────────────────────── Profile ─────────────────────────────

/// Username, time zone, active hours.
pub struct Profile;

/// How many records of each kind there are, trashed ones left out.
pub fn counts(cx: &Ctx<'_>) -> StoreResult<Vec<(&'static str, i64)>> {
    const TABLES: [(&str, &str); 7] = [
        ("Tasks", "tasks"),
        ("Events", "events"),
        ("Transactions", "finance_transactions"),
        ("Recipes", "recipes"),
        ("Pages", "wikis"),
        ("Films", "film_entries"),
        ("Belongings", "assets"),
    ];
    cx.db.read(async |c| {
        let mut out = vec![];
        for (name, table) in TABLES {
            // Only the constants above go into the SQL.
            let sql = format!("SELECT count(*) FROM {table} WHERE trashed_at IS NULL");
            out.push((name, sqlx::query_scalar(sqlx::AssertSqlSafe(sql)).fetch_one(&mut *c).await?));
        }
        Ok(out)
    })
}

/// `Europe/Madrid (UTC+01:00)`: a zone and its offset now.
fn zone_label(cx: &Ctx<'_>, tz: &TzName) -> String {
    let s = tz.tz().to_offset(cx.clock.now()).seconds();
    let (sign, a) = if s < 0 { ('-', -s) } else { ('+', s) };
    let utc = format!("UTC{sign}{:02}:{:02}", a / 3600, a % 3600 / 60);
    if tz.as_str().starts_with(['+', '-']) { utc } else { format!("{} ({utc})", tz.as_str()) }
}

/// Every time zone by name, then the plain offsets, then `current` if it is neither.
fn zone_opts(cx: &Ctx<'_>, current: &TzName) -> Vec<Opt> {
    let mut names: Vec<String> = jiff::tz::db().available().map(|n| n.to_string()).collect();
    names.sort_unstable();
    names.extend((-12..=14).map(|h: i32| format!("{}{:02}:00", if h < 0 { '-' } else { '+' }, h.abs())));
    names.extend(["-09:30", "-03:30", "+03:30", "+04:30", "+05:30", "+05:45", "+06:30", "+09:30"].map(String::from));
    if !names.iter().any(|n| n == current.as_str()) {
        names.push(current.as_str().to_string());
    }
    names.iter().filter_map(|n| TzName::parse(n).ok()).map(|tz| Opt::new(tz.as_str(), zone_label(cx, &tz))).collect()
}

/// `today`, `3 months ago`.
fn ago(cx: &Ctx<'_>, t: idazmahai_core::time::Timestamp) -> String {
    let days = (cx.clock.today() - t.to_zoned(cx.clock.tz()).date()).get_days();
    let some = |n: i32, unit: &str| format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" });
    match days {
        ..=0 => "today".into(),
        1 => "yesterday".into(),
        2..=59 => some(days, "day"),
        60..=729 => some(days / 30, "month"),
        _ => some(days / 365, "year"),
    }
}

impl View for Profile {
    fn name(&self) -> &'static str {
        "Profile"
    }
    fn columns(&self) -> Vec<Col> {
        vec![always("", W::Fixed(22)), always("", W::Flex(10))]
    }
    fn load(&self, cx: &Ctx<'_>, _archived: bool) -> StoreResult<Vec<Item>> {
        let auth = cx.db.read(async |c| idazmahai_store::auth::load_auth(c).await)?;
        let mut v = vec![];
        if let Some(a) = &auth {
            v.push(row("Username", a.username.as_str()));
        }
        if let Some(s) = &settings(cx)? {
            v.push(row("Home time zone", zone_label(cx, &s.home_tz)));
            v.push(row("Active hours", s.active_hours.as_str()));
            let since = s.app_started_at.to_zoned(cx.clock.tz()).date();
            v.push(row("Using Idazmahai since", since.to_string()));
        }
        if let Some(a) = &auth {
            let t = a.password_changed_at;
            let day = t.to_zoned(cx.clock.tz()).date();
            v.push(row("Password changed", format!("{day} · {}", ago(cx, t))));
        }
        // Each line has an id of its own, so that the selection stays where it is.
        for (i, it) in v.iter_mut().enumerate() {
            it.id = Id(uuid::Uuid::from_u64_pair(0x5052_4F46_494C_4500, i as u64));
        }
        Ok(v)
    }
    fn actions(&self) -> Vec<(Action, &'static str)> {
        vec![(Action::Edit, "edit")]
    }
    fn lifecycle(&self) -> bool {
        false
    }
    fn edit_form(&self, cx: &Ctx<'_>, _it: &Item) -> StoreResult<Option<Form>> {
        let Some(s) = settings(cx)? else { return Ok(None) };
        let zones = zone_opts(cx, &s.home_tz);
        let f = Form::new("Edit profile", "settings", false)
            .field(Field::new("Home time zone", Kind::Choice).req().opts(zones).saved(Some(s.home_tz.as_str())))
            .field(Field::new("Active hours", Kind::Hours).req().saved(Some(s.active_hours.as_str())));
        Ok(Some(f.plan(cx.clock, move |v| {
            let c = v.clock;
            let tz = v.raw(0).and_then(|t| TzName::parse(t).ok());
            if v.raw(0).is_some() && tz.is_none() {
                v.problem(Some(0), "unknown time zone. Try Europe/Berlin or +01:00");
            }
            let hours = hours(v, 1);
            v.stop()?;
            let (tz, hours) = (tz?, hours?);
            let mut cur = s.clone();
            let mut steps = vec![];
            if v.changed(0) {
                cur = v.at(0, cur.set_home_tz(c, tz))?;
                steps.push(("set_home_tz", cur.clone()));
            }
            if v.changed(1) {
                cur = v.at(1, cur.set_active_hours(c, hours))?;
                steps.push(("set_active_hours", cur.clone()));
            }
            Some(crate::save_steps!(s.clone(), steps, s.meta.id, save_settings))
        })))
    }
}

/// Opening hours, with an example instead of the parser's own words when they can't be read.
fn hours(v: &mut Vals<'_>, i: usize) -> Option<Availability> {
    let text = v.raw(i)?;
    let read = Availability::parse(text).ok();
    if read.is_none() {
        v.problem(Some(i), "write days and hours, such as Mo-Fr 09:00-18:00");
    }
    read
}

// ───────────────────────────── Security ─────────────────────────────

/// Password, two-factor, recovery: names only, until one is peeked at.
pub struct Security;

/// The row id of a secret.
fn secret_id(s: Secret) -> Id {
    Id(uuid::Uuid::from_u64_pair(0x5345_4352_4554_0000, s as u64))
}

/// The state and actions of one secret.
pub fn peek(cx: &Ctx<'_>, secret: Secret) -> StoreResult<Option<Peek>> {
    let Some(a) = cx.db.read(async |c| idazmahai_store::auth::load_auth(c).await)? else { return Ok(None) };
    let (lines, actions) = match (secret, &a.totp) {
        (Secret::Password, _) => {
            (vec![("Changed", ts(cx.clock, a.password_changed_at))], vec![(Action::ChangePassword, "change password")])
        }
        (Secret::TwoFactor, Some(t)) => (
            vec![("Two-factor", format!("on since {}", ts(cx.clock, t.enabled_at)))],
            vec![(Action::DisableTwoFactor, "turn off")],
        ),
        (Secret::TwoFactor, None) => (vec![("Two-factor", "off".into())], vec![(Action::EnableTwoFactor, "turn on")]),
        (Secret::RecoveryCodes, Some(t)) => {
            let left = t.recovery_codes.iter().filter(|c| c.used_at.is_none()).count();
            (
                vec![("Unused", format!("{left} of {}", t.recovery_codes.len()))],
                vec![(Action::NewRecoveryCodes, "make new")],
            )
        }
        (Secret::RecoveryCodes, None) => {
            (vec![("Recovery codes", "none: they are made when two-factor is turned on".into())], vec![])
        }
        (Secret::RecoveryKey, _) => {
            (vec![("Made", ts(cx.clock, a.recovery_key_created_at))], vec![(Action::NewRecoveryKey, "make new")])
        }
    };
    Ok(Some(Peek { secret, lines, actions }))
}

impl View for Security {
    fn name(&self) -> &'static str {
        "Security"
    }
    fn columns(&self) -> Vec<Col> {
        vec![always("Name", W::Flex(10))]
    }
    fn load(&self, _cx: &Ctx<'_>, _archived: bool) -> StoreResult<Vec<Item>> {
        Ok(Secret::ALL
            .iter()
            .map(|s| {
                let mut it = row(s.name(), "");
                it.id = secret_id(*s);
                it.cells = vec![Cell::text(s.name())];
                it.title = s.name().into();
                it
            })
            .collect())
    }
    fn actions(&self) -> Vec<(Action, &'static str)> {
        vec![(Action::Open, "peek")]
    }
    fn secret(&self, it: &Item) -> Option<Secret> {
        Secret::ALL.into_iter().find(|s| secret_id(*s) == it.id)
    }
    fn enter(&self, _cx: &Ctx<'_>, it: &Item) -> Act {
        self.secret(it).map_or(Act::Unhandled, Act::Peek)
    }
    fn lifecycle(&self) -> bool {
        false
    }
    fn act(&self, _cx: &Ctx<'_>, action: Action, _it: Option<&Item>) -> Act {
        match action {
            Action::ChangePassword => Act::Flow(Flow::ChangePassword),
            Action::EnableTwoFactor => Act::Flow(Flow::EnableTwoFactor),
            Action::DisableTwoFactor => Act::Flow(Flow::DisableTwoFactor),
            Action::NewRecoveryCodes => Act::Flow(Flow::NewRecoveryCodes),
            Action::NewRecoveryKey => Act::Flow(Flow::NewRecoveryKey),
            _ => Act::Unhandled,
        }
    }
}

// ───────────────────────────── Library ─────────────────────────────

/// Which shared records a Library sub-view shows.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Lib {
    /// Tags.
    Tags,
    /// Places (locations).
    Places,
    /// Contacts.
    Contacts,
    /// Links (resources).
    Links,
}

/// One Library sub-view: tags, places, contacts or links (shared by every picker).
pub struct Library(pub Lib);

/// A row: its state (empty for most), cells and saved values, then what uses it.
fn lib_item<T: Record>(r: &T, name: &str, cells: Vec<Cell>, mut details: Vec<Detail>, usage: &Usage) -> Item {
    let m = r.meta();
    details.extend(usage.details(m.id));
    Item {
        id: m.id,
        record: T::RECORD_TYPE,
        glyph: ("·", Tone::Dim),
        cells,
        status: String::new(),
        title: name.to_string(),
        details,
        archived: m.archived_at.is_some(),
    }
}

/// A saved value, if there is one.
fn some(k: &str, v: Option<impl Into<String>>) -> Option<Detail> {
    v.map(|v| kv(k, v))
}

impl Library {
    fn usage(&self, cx: &Ctx<'_>) -> StoreResult<Usage> {
        Usage::load(
            cx,
            match self.0 {
                Lib::Tags => Shared::Tags,
                Lib::Places => Shared::Places,
                Lib::Contacts => Shared::Contacts,
                Lib::Links => Shared::Links,
            },
        )
    }
}

impl View for Library {
    fn name(&self) -> &'static str {
        match self.0 {
            Lib::Tags => "Tags",
            Lib::Places => "Places",
            Lib::Contacts => "Contacts",
            Lib::Links => "Links",
        }
    }
    fn columns(&self) -> Vec<Col> {
        let used = |c: Col| c.number().about("How many records in all modules use it");
        match self.0 {
            Lib::Tags => vec![
                always("Name", W::Flex(14)).about("The tag, as you pick it in every form"),
                used(on("Used by", W::Fixed(8))),
                off("Created", W::Fixed(11)).number().about("The day you made it"),
            ],
            Lib::Places => vec![
                always("Name", W::Flex(10)).about("What you call the place"),
                on("Address", W::Flex(16)).about("Street and city"),
                on("Weather", W::Fixed(12)).badge().about("Which place the weather in Feeds is for"),
                off("Unit", W::Fixed(10)).about("Flat, floor or room, for several places at one address"),
                off("Coordinates", W::Fixed(18)).number().about("Latitude and longitude, needed for the weather"),
            ],
            Lib::Contacts => vec![
                always("Name", W::Flex(12)).about("Who it is"),
                on("E-mail", W::Flex(14)).about("Where to write"),
                on("Phone", W::Fixed(16)).number().about("The number, with its country code"),
                off("Reachable", W::Fixed(18)).about("When the phone is answered"),
                used(off("Used by", W::Fixed(8))),
            ],
            Lib::Links => vec![
                always("Title", W::Flex(12)).about("What the link is"),
                on("Link", W::Flex(18)).about("The web address"),
                off("Expires", W::Fixed(11)).number().about("The day it stops working. Red once it has passed"),
                used(off("Used by", W::Fixed(8))),
            ],
        }
    }
    fn load(&self, cx: &Ctx<'_>, archived: bool) -> StoreResult<Vec<Item>> {
        let usage = self.usage(cx)?;
        let used = |id: Id| {
            let n = usage.count(id);
            Cell::keyed(n.to_string(), Key::Num(n as f64)).dim()
        };
        let mut v = vec![];
        match self.0 {
            Lib::Tags => {
                for t in all::<Tag>(cx, archived)? {
                    let day = t.meta.created_at.to_zoned(cx.clock.tz()).date().to_string();
                    let cells = vec![Cell::text(t.name.as_str()), used(t.meta.id), Cell::text(day.clone()).dim()];
                    v.push(lib_item(&t, t.name.as_str(), cells, vec![kv("Created", day)], &usage));
                }
            }
            Lib::Places => {
                let weather = cx.db.read(async |c| idazmahai_store::queries::primary_weather_location(c).await)?;
                let on: Option<Id> =
                    weather.and_then(|(id, _)| get::<WeatherLocation>(cx, id).ok().flatten()).map(|w| w.location_id.id);
                for l in all::<Location>(cx, archived)? {
                    let unit = l.unit.as_ref().map(|u| u.as_str().to_string());
                    let at = l.coordinates.as_ref().map(latlon);
                    let (weather, tone) = if on == Some(l.meta.id) { ("In use", Tone::Ok) } else { ("", Tone::Dim) };
                    let cells = vec![
                        Cell::text(l.name.as_str()),
                        Cell::text(l.address.as_str()).dim(),
                        Cell::text(weather).tone(tone),
                        Cell::text(unit.clone().unwrap_or_default()).dim(),
                        Cell::text(at.clone().unwrap_or_default()).dim(),
                    ];
                    let mut d = vec![kv("Address", l.address.as_str())];
                    d.extend(some("Unit", unit));
                    d.push(match at {
                        Some(at) => kv("Coordinates", at),
                        None => Detail::Kv("Coordinates".into(), "none (needed for weather)".into(), Tone::Dim),
                    });
                    if !weather.is_empty() {
                        d.push(Detail::Kv("Weather".into(), "used in Feeds".into(), Tone::Ok));
                    }
                    v.push(lib_item(&l, l.name.as_str(), cells, d, &usage));
                }
            }
            Lib::Contacts => {
                for p in all::<Contact>(cx, archived)? {
                    let email = p.email.as_ref().map(|e| e.as_str().to_string());
                    let phone = p.phone_no().map(|x| x.as_str().to_string());
                    let hours = p.phone_availability().map(|x| x.as_str().to_string());
                    let text = |x: &Option<String>| Cell::text(x.clone().unwrap_or_default()).dim();
                    let cells =
                        vec![Cell::text(p.name.as_str()), text(&email), text(&phone), text(&hours), used(p.meta.id)];
                    let d = [some("E-mail", email), some("Phone", phone), some("Reachable", hours)];
                    v.push(lib_item(&p, p.name.as_str(), cells, d.into_iter().flatten().collect(), &usage));
                }
            }
            Lib::Links => {
                for r in all::<Resource>(cx, archived)? {
                    let old = r.is_expired(cx.clock);
                    let day = r.expiry.map(|e| e.to_string());
                    let cells = vec![
                        Cell::text(r.title.as_str()),
                        Cell::text(r.link.to_string()).dim(),
                        Cell::text(day.clone().unwrap_or_default()).tone(if old { Tone::Error } else { Tone::Dim }),
                        used(r.meta.id),
                    ];
                    let mut d = vec![kv("Link", r.link.to_string())];
                    let tone = if old { Tone::Error } else { Tone::Fg };
                    d.extend(day.map(|e| Detail::Kv("Expires".into(), e, tone)));
                    let mut it = lib_item(&r, r.title.as_str(), cells, d, &usage);
                    if old {
                        (it.status, it.glyph) = ("Expired".into(), ("!", Tone::Error));
                    }
                    v.push(it);
                }
            }
        }
        v.sort_by_key(|i| i.title.to_lowercase());
        Ok(v)
    }
    fn empty(&self) -> &'static str {
        match self.0 {
            Lib::Tags => "no tags yet (you can also create them from any Tags field)",
            Lib::Places => "no places yet",
            Lib::Contacts => "no contacts yet",
            Lib::Links => "no links yet",
        }
    }
    fn new_form(&self, cx: &Ctx<'_>) -> StoreResult<Option<Form>> {
        Ok(Some(match self.0 {
            Lib::Tags => tag_form(cx, None)?,
            Lib::Places => location_form(cx, None)?,
            Lib::Contacts => contact_form(cx, None)?,
            Lib::Links => resource_form(cx, None)?,
        }))
    }
    fn actions(&self) -> Vec<(Action, &'static str)> {
        if self.0 == Lib::Places { vec![(Action::UseForWeather, "use for weather")] } else { vec![] }
    }
    fn act(&self, cx: &Ctx<'_>, action: Action, it: Option<&Item>) -> Act {
        let (Lib::Places, Action::UseForWeather, Some(it)) = (self.0, action, it) else { return Act::Unhandled };
        let Ok(Some(place)) = get::<Location>(cx, it.id) else { return Act::Unhandled };
        if place.coordinates.is_none() {
            return Act::Err(format!(
                "{} needs coordinates first: edit it and add them, e.g. 52.52, 13.405",
                place.name.as_str()
            ));
        }
        let existing: Vec<WeatherLocation> = match all(cx, false) {
            Ok(v) => v,
            Err(e) => return Act::Err(store_msg(&e)),
        };
        let name = place.name.as_str().to_string();
        let r = match existing.iter().find(|w| w.location_id.id == place.meta.id) {
            Some(w) => {
                let id = w.meta.id;
                cx.db.write(async |tx| tx.set_primary_weather_location(id).await)
            }
            None => match WeatherLocation::try_new(cx.clock, &place, true) {
                Ok(w) => cx.db.write(async |tx| {
                    let w = tx.create_weather_location(&w).await?;
                    tx.set_primary_weather_location(w.meta.id).await
                }),
                Err(e) => return Act::Err(crate::form::plain(&e)),
            },
        };
        Act::from(r, format!("weather now for {name}; sync Feeds to fetch it"))
    }
    fn edit_form(&self, cx: &Ctx<'_>, it: &Item) -> StoreResult<Option<Form>> {
        Ok(Some(match self.0 {
            Lib::Tags => tag_form(cx, get(cx, it.id)?)?,
            Lib::Places => location_form(cx, get(cx, it.id)?)?,
            Lib::Contacts => contact_form(cx, get(cx, it.id)?)?,
            Lib::Links => resource_form(cx, get(cx, it.id)?)?,
        }))
    }
}

/// `52.52, 13.405`.
pub fn latlon(c: &idazmahai_core::primitives::LatLon) -> String {
    format!("{}, {}", c.lat().normalize(), c.lon().normalize())
}

/// Reads `lat, lon` in degrees (`52.52, 13.405` or `52.52 13.405`).
pub fn parse_latlon(s: &str) -> Result<idazmahai_core::primitives::LatLon, String> {
    let parts: Vec<&str> = s.split([',', ' ']).filter(|p| !p.is_empty()).collect();
    let [lat, lon] = parts[..] else { return Err("write latitude, longitude, such as 52.52, 13.405".into()) };
    let num = |x: &str, name: &str, max: i64| {
        let n: rust_decimal::Decimal = x.parse().map_err(|_| format!("{x} is not a number"))?;
        let ok = n.abs() <= max.into();
        ok.then_some(n).ok_or_else(|| format!("{name} must be between -{max} and {max}"))
    };
    let (lat, lon) = (num(lat, "latitude", 90)?, num(lon, "longitude", 180)?);
    idazmahai_core::primitives::LatLon::new(lat, lon).map_err(|e| crate::form::plain(&e))
}

/// What must be unique among records of one kind, to say so while it is typed. The store has
/// the last word when saving.
struct Taken(Vec<(String, String, bool)>);

impl Taken {
    /// `key` of every record but `me` (archived and trashed ones count too), beside its name.
    fn load<T: Repo>(
        cx: &Ctx<'_>,
        me: Option<Id>,
        name: impl Fn(&T) -> String,
        key: impl Fn(&T) -> Option<String>,
    ) -> StoreResult<Self> {
        let (live, trashed) = cx.db.read(async |c| {
            let mut gone = vec![];
            for (id, _) in idazmahai_store::queries::trashed_ids::<T>(c).await? {
                gone.extend(T::get(c, id).await?);
            }
            Ok((idazmahai_store::queries::live::<T>(c, true).await?, gone))
        })?;
        let all = live.iter().map(|r| (r, false)).chain(trashed.iter().map(|r| (r, true)));
        Ok(Self(
            all.filter(|(r, _)| Some(r.meta().id) != me)
                .filter_map(|(r, gone)| Some((key(r)?.to_ascii_lowercase(), name(r), gone)))
                .collect(),
        ))
    }

    /// Records a problem on field `i` if `value` is taken: `what` says by whom.
    fn check(&self, v: &mut Vals<'_>, i: usize, value: Option<&str>, what: impl Fn(&str) -> String) {
        let Some(value) = value.map(str::to_ascii_lowercase) else { return };
        if let Some((_, name, gone)) = self.0.iter().find(|(k, ..)| *k == value) {
            let end = if *gone { ". It is in the trash" } else { "" };
            v.problem(Some(i), format!("{}{end}", what(name)));
        }
    }
}

macro_rules! simple_save {
    ($v:expr, $before:expr, $after:expr, $new:expr) => {{
        let after = $after;
        let id = after.meta.id;
        match $before {
            None => Some(save(move |tx| {
                Box::pin(async move {
                    tx.create(&after).await?;
                    Ok(Some(id))
                })
            })),
            Some(b) => {
                if b == &after {
                    return Some(Out::NoChange);
                }
                let b = b.clone();
                Some(save(move |tx| {
                    Box::pin(async move {
                        tx.save("update", &b, &after).await?;
                        Ok(Some(id))
                    })
                }))
            }
        }
    }};
}

fn tag_form(cx: &Ctx<'_>, t: Option<Tag>) -> StoreResult<Form> {
    let taken = Taken::load::<Tag>(
        cx,
        t.as_ref().map(|t| t.meta.id),
        |t| t.name.as_str().into(),
        |t| Some(t.name.as_str().into()),
    )?;
    let f = Form::new(
        t.as_ref().map_or("New tag".into(), |t| format!("Edit tag — {}", t.name.as_str())),
        "tag",
        t.is_none(),
    )
    .field(Field::new("Name", Kind::Text).req().saved(t.as_ref().map(|t| t.name.as_str().to_string())));
    Ok(f.plan(cx.clock, move |v: &mut Vals<'_>| {
        let c = v.clock;
        // `#travel` is the tag `travel`, as in the pickers.
        let name = v.raw(0)?.trim_start_matches('#');
        let name = v.at(0, NonEmptyString::parse(name))?;
        taken.check(v, 0, Some(name.as_str()), |n| format!("you already have a tag called {n}"));
        v.stop()?;
        let after = match &t {
            None => v.at(0, Tag::try_new(c, name))?,
            Some(t) if v.changed(0) => v.at(0, t.clone().rename(c, name))?,
            Some(t) => t.clone(),
        };
        simple_save!(v, t.as_ref(), after, ())
    }))
}

fn location_form(cx: &Ctx<'_>, l: Option<Location>) -> StoreResult<Form> {
    let g = |f: fn(&Location) -> Option<String>| l.as_ref().and_then(f);
    let me = l.as_ref().map(|l| l.meta.id);
    let title = |l: &Location| l.name.as_str().to_string();
    let names = Taken::load::<Location>(cx, me, title, |l| Some(l.name.as_str().into()))?;
    let whole = |a: String, u: Option<String>| format!("{a}\n{}", u.unwrap_or_default());
    let addresses = Taken::load::<Location>(cx, me, title, |l| Some(whole(l.address_norm(), l.unit_norm())))?;
    let f = Form::new(
        l.as_ref().map_or("New place".into(), |l| format!("Edit place — {}", l.name.as_str())),
        "place",
        l.is_none(),
    )
    .field(Field::new("Name", Kind::Text).req().saved(g(|l| Some(l.name.as_str().into()))))
    .field(Field::new("Address", Kind::Text).req().saved(g(|l| Some(l.address.as_str().into()))))
    .field(Field::new("Unit", Kind::Text).saved(g(|l| l.unit.as_ref().map(|u| u.as_str().into()))))
    .field(Field::new("Coordinates", Kind::Text).saved(g(|l| l.coordinates.as_ref().map(latlon))));
    Ok(f.rules(&[("LO1", 1)]).plan(cx.clock, move |v| {
        let c = v.clock;
        let (name, addr, unit) = (v.text(0), v.text(1), v.text(2));
        let coords = v.raw(3).and_then(|s| parse_latlon(s).map_err(|e| v.problem(Some(3), e)).ok());
        names.check(v, 0, name.as_ref().map(|n| n.as_str()), |n| format!("you already have a place called {n}"));
        let at =
            addr.as_ref().map(|a| whole(normalize_text(a.as_str()), unit.as_ref().map(|u| normalize_text(u.as_str()))));
        addresses.check(v, 1, at.as_deref(), |n| format!("{n} has this address and unit already"));
        v.stop()?;
        let (name, addr) = (name?, addr?);
        let after = match &l {
            None => v.ok(None, Location::try_new(c, name, addr, unit, coords))?,
            Some(l) => {
                let mut x = l.clone();
                if v.changed(0) {
                    x = v.at(0, x.rename(c, name))?;
                }
                if v.changed(1) || v.changed(2) {
                    x = v.at(1, x.set_address(c, addr, unit))?;
                }
                if v.changed(3) {
                    x = v.at(3, x.set_coordinates(c, coords))?;
                }
                x
            }
        };
        simple_save!(v, l.as_ref(), after, ())
    }))
}

fn contact_form(cx: &Ctx<'_>, p: Option<Contact>) -> StoreResult<Form> {
    let g = |f: fn(&Contact) -> Option<String>| p.as_ref().and_then(f);
    let me = p.as_ref().map(|p| p.meta.id);
    let title = |p: &Contact| p.name.as_str().to_string();
    let names = Taken::load::<Contact>(cx, me, title, |p| Some(p.name.as_str().into()))?;
    let emails = Taken::load::<Contact>(cx, me, title, |p| p.email.as_ref().map(|e| e.as_str().into()))?;
    let phones = Taken::load::<Contact>(cx, me, title, |p| p.phone_no().map(|x| x.as_str().into()))?;
    let f = Form::new(
        p.as_ref().map_or("New contact".into(), |p| format!("Edit contact — {}", p.name.as_str())),
        "contact",
        p.is_none(),
    )
    .field(Field::new("Name", Kind::Text).req().saved(g(|p| Some(p.name.as_str().into()))))
    .field(Field::new("E-mail", Kind::Email).saved(g(|p| p.email.as_ref().map(|e| e.as_str().into()))))
    .field(Field::new("Phone", Kind::Phone).saved(g(|p| p.phone_no().map(|x| x.as_str().into()))))
    .field(Field::new("Reachable", Kind::Hours).saved(g(|p| p.phone_availability().map(|x| x.as_str().into()))));
    Ok(f.plan(cx.clock, move |v| {
        let c = v.clock;
        let (name, phone, hours) = (v.text(0), v.phone(2), hours(v, 3));
        let email = v.raw(1).and_then(|s| {
            let e = Email::parse(s).ok();
            if e.is_none() {
                v.problem(Some(1), "this is not a valid e-mail address");
            }
            e
        });
        names.check(v, 0, name.as_ref().map(|n| n.as_str()), |n| format!("you already have a contact called {n}"));
        emails.check(v, 1, email.as_ref().map(|e| e.as_str()), |n| format!("{n} has this e-mail address already"));
        phones.check(v, 2, phone.as_ref().map(|p| p.as_str()), |n| format!("{n} has this phone number already"));
        // A number and its hours go together.
        match (v.raw(2), v.raw(3)) {
            (Some(_), None) => v.problem(Some(3), "add reachable hours for this phone number"),
            (None, Some(_)) => v.problem(Some(2), "add the phone number for these hours"),
            _ => {}
        }
        v.stop()?;
        let name = name?;
        let phone = phone.zip(hours);
        let after = match &p {
            None => v.ok(None, Contact::try_new(c, name, email, phone))?,
            Some(p) => {
                let mut x = p.clone();
                if v.changed(0) {
                    x = v.at(0, x.rename(c, name))?;
                }
                if v.changed(1) {
                    x = v.at(1, x.set_email(c, email))?;
                }
                if v.changed(2) || v.changed(3) {
                    x = v.at(2, x.set_phone(c, phone))?;
                }
                x
            }
        };
        simple_save!(v, p.as_ref(), after, ())
    }))
}

fn resource_form(cx: &Ctx<'_>, r: Option<Resource>) -> StoreResult<Form> {
    let g = |f: fn(&Resource) -> Option<String>| r.as_ref().and_then(f);
    let taken = Taken::load::<Resource>(
        cx,
        r.as_ref().map(|r| r.meta.id),
        |r| r.title.as_str().into(),
        |r| Some(r.link_norm()),
    )?;
    let f = Form::new(
        r.as_ref().map_or("New link".into(), |r| format!("Edit link — {}", r.title.as_str())),
        "link",
        r.is_none(),
    )
    .field(Field::new("Title", Kind::Text).req().saved(g(|r| Some(r.title.as_str().into()))))
    .field(Field::new("Link", Kind::Url).req().saved(g(|r| Some(r.link.to_string()))))
    .field(Field::new("Expires", Kind::Date).saved(g(|r| r.expiry.map(|d| d.to_string()))));
    let f = f.limit(2, |p| match p.fresh {
        true => Limits::any().after(At::Today, "expires must be after today"),
        false => Limits::any(),
    });
    Ok(f.rules(&[("RS1", 1), ("RS2", 2)]).plan(cx.clock, move |v| {
        let c = v.clock;
        let (title, exp) = (v.text(0), v.date(2));
        let link = v.raw(1).and_then(|s| {
            let u = url::Url::parse(s).ok().filter(|u| u.has_host() || !matches!(u.scheme(), "http" | "https"));
            if u.is_none() {
                v.problem(Some(1), "enter a full address starting with https://");
            }
            u
        });
        let norm = link.as_ref().map(normalize_link);
        taken.check(v, 1, norm.as_deref(), |n| format!("you already have this link as {n}"));
        v.stop()?;
        let (title, link) = (title?, link?);
        let after = match &r {
            None => v.ok(None, Resource::try_new(c, title, link, exp))?,
            Some(r) => {
                let mut x = r.clone();
                if v.changed(0) {
                    x = v.at(0, x.retitle(c, title))?;
                }
                if v.changed(1) {
                    x = v.at(1, x.relink(c, link))?;
                }
                if v.changed(2) {
                    x = v.at(2, x.set_expiry(c, exp))?;
                }
                x
            }
        };
        simple_save!(v, r.as_ref(), after, ())
    }))
}

/// Creates a tag, place, contact or link from a picker's "+ create" row.
pub fn quick_create(cx: &Ctx<'_>, kind: crate::form::Creates, text: &str) -> Result<Opt, String> {
    use crate::form::Creates;
    let c = cx.clock;
    let bad = |e: idazmahai_core::DomainError| crate::form::plain(&e);
    let ne = |s: &str| NonEmptyString::parse(s.trim()).map_err(bad);
    let r = match kind {
        Creates::Tag => {
            let t = Tag::try_new(c, ne(text.trim_start_matches('#'))?).map_err(bad)?;
            let o = Opt::new(t.meta.id.to_string(), format!("#{}", t.name.as_str()));
            cx.db.write(async |tx| tx.create(&t).await).map(|_| o)
        }
        Creates::Contact => {
            let p = Contact::try_new(c, ne(text)?, None, None).map_err(bad)?;
            let o = Opt::new(p.meta.id.to_string(), p.name.as_str());
            cx.db.write(async |tx| tx.create(&p).await).map(|_| o)
        }
        Creates::Location => {
            let (name, addr) = text.split_once(',').ok_or("type \"name, address\"")?;
            let l = Location::try_new(c, ne(name)?, ne(addr)?, None, None).map_err(bad)?;
            let o = Opt::new(l.meta.id.to_string(), format!("{} — {}", l.name.as_str(), l.address.as_str()));
            cx.db.write(async |tx| tx.create(&l).await).map(|_| o)
        }
        Creates::Resource => {
            let (title, link) = text.trim().rsplit_once(' ').ok_or("type \"title https://…\"")?;
            let url = url::Url::parse(link).map_err(|_| "the link must start with https://".to_string())?;
            let r = Resource::try_new(c, ne(title)?, url, None).map_err(bad)?;
            let o = Opt::new(r.meta.id.to_string(), format!("{} <{}>", r.title.as_str(), r.link));
            cx.db.write(async |tx| tx.create(&r).await).map(|_| o)
        }
    };
    r.map_err(|e| store_msg(&e))
}
