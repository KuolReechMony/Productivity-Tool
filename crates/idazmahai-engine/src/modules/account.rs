//! Account: Profile · Security · Tags · Places · Contacts ·
//! Links · Trash. Tags, Places, Contacts and Links are the shared records other modules point at.

use idazmahai_core::Id;
use idazmahai_core::primitives::{Contact, Location, Resource, Tag};
use idazmahai_core::settings::UserSettings;
use idazmahai_core::tasks::TzName;
use idazmahai_core::types::NonEmptyString;
use idazmahai_store::StoreResult;

use super::common::*;
use crate::action::Action;
use crate::form::{Field, Form, Kind, Opt, Out, Vals, save};
use crate::limits::{At, Limits};
use crate::records::{self, Op};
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
        Box::new(Trash),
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

/// Username, time zone, active hours, record counts.
pub struct Profile;

impl View for Profile {
    fn name(&self) -> &'static str {
        "Profile"
    }
    fn columns(&self) -> Vec<Col> {
        vec![always("", W::Fixed(18)), always("", W::Flex(10))]
    }
    fn load(&self, cx: &Ctx<'_>, _archived: bool) -> StoreResult<Vec<Item>> {
        let auth = cx.db.read(async |c| idazmahai_store::auth::load_auth(c).await)?;
        let s = settings(cx)?;
        let stats = cx.db.read(async |c| idazmahai_store::queries::stats(c).await)?;
        let mut v = vec![];
        if let Some(a) = &auth {
            v.push(row("Username", a.username.as_str()));
            v.push(row("Password changed", ts(cx.clock, a.password_changed_at)));
        }
        if let Some(s) = &s {
            v.push(row("Home time zone", s.home_tz.as_str()));
            v.push(row("Active hours", s.active_hours.as_str()));
            v.push(row("Using Idazmahai since", ts(cx.clock, s.app_started_at)));
        }
        v.push(row("Clock time zone", cx.clock.tz().iana_name().unwrap_or("fixed offset")));
        for (k, n) in stats {
            v.push(row(k, n.to_string()));
        }
        Ok(v)
    }
    fn actions(&self) -> Vec<(Action, &'static str)> {
        vec![(Action::Edit, "edit settings")]
    }
    fn lifecycle(&self) -> bool {
        false
    }
    fn edit_form(&self, cx: &Ctx<'_>, _it: &Item) -> StoreResult<Option<Form>> {
        let Some(s) = settings(cx)? else { return Ok(None) };
        let f = Form::new("Edit settings", "settings", false)
            .field(Field::new("Home time zone", Kind::Text).req().saved(Some(s.home_tz.as_str().to_string())))
            .field(Field::new("Active hours", Kind::Hours).req().saved(Some(s.active_hours.as_str().to_string())));
        Ok(Some(f.plan(cx.clock, move |v| {
            let c = v.clock;
            let tz = v.raw(0).and_then(|t| TzName::parse(t).map_err(|_| ()).ok());
            if v.raw(0).is_some() && tz.is_none() {
                v.problem(Some(0), "unknown time zone (e.g. Europe/Berlin or +01:00)");
            }
            let hours = v.hours(1);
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

fn lib_item(id: Id, record: &'static str, name: String, det: String, archived: bool, details: Vec<Detail>) -> Item {
    Item {
        id,
        record,
        glyph: ("·", Tone::Dim),
        cells: vec![Cell::text(name.clone()), Cell::text(det).dim()],
        status: record.to_string(),
        title: name,
        details,
        archived,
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
        let det = match self.0 {
            Lib::Tags => "",
            Lib::Places => "ADDRESS",
            Lib::Contacts => "E-MAIL · PHONE",
            Lib::Links => "LINK",
        };
        vec![always("Name", W::Flex(14)), on(det, W::Flex(14))]
    }
    fn load(&self, cx: &Ctx<'_>, archived: bool) -> StoreResult<Vec<Item>> {
        let mut v = vec![];
        match self.0 {
            Lib::Tags => {
                for t in all::<Tag>(cx, archived)? {
                    let name = format!("#{}", t.name.as_str());
                    v.push(lib_item(
                        t.meta.id,
                        "Tag",
                        name.clone(),
                        String::new(),
                        t.meta.archived_at.is_some(),
                        vec![Detail::Heading(name)],
                    ));
                }
            }
            Lib::Places => {
                for l in all::<Location>(cx, archived)? {
                    let det = format!(
                        "{}{}",
                        l.address.as_str(),
                        l.unit.as_ref().map(|u| format!(", {}", u.as_str())).unwrap_or_default()
                    );
                    let mut d = vec![Detail::Heading(l.name.as_str().into()), kv("Address", det.clone())];
                    match &l.coordinates {
                        Some(c) => d.push(kv("Coordinates", latlon(c))),
                        None => d.push(Detail::Kv("Coordinates".into(), "none (needed for weather)".into(), Tone::Dim)),
                    }
                    v.push(lib_item(
                        l.meta.id,
                        "Location",
                        l.name.as_str().into(),
                        det,
                        l.meta.archived_at.is_some(),
                        d,
                    ));
                }
            }
            Lib::Contacts => {
                for p in all::<Contact>(cx, archived)? {
                    let det = [
                        p.email.as_ref().map(|e| e.as_str().to_string()),
                        p.phone_no().map(|x| x.as_str().to_string()),
                    ]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" · ");
                    let mut d = vec![Detail::Heading(p.name.as_str().into())];
                    if let Some(e) = &p.email {
                        d.push(kv("E-mail", e.as_str()));
                    }
                    if let Some(ph) = p.phone_no() {
                        d.push(kv("Phone", ph.as_str()));
                    }
                    if let Some(h) = p.phone_availability() {
                        d.push(kv("Reachable", h.as_str()));
                    }
                    v.push(lib_item(
                        p.meta.id,
                        "Contact",
                        p.name.as_str().into(),
                        det,
                        p.meta.archived_at.is_some(),
                        d,
                    ));
                }
            }
            Lib::Links => {
                for r in all::<Resource>(cx, archived)? {
                    let mut d = vec![Detail::Heading(r.title.as_str().into()), kv("Link", r.link.to_string())];
                    if let Some(e) = r.expiry {
                        d.push(Detail::Kv(
                            "Expires".into(),
                            e.to_string(),
                            if r.is_expired(cx.clock) { Tone::Error } else { Tone::Fg },
                        ));
                    }
                    v.push(lib_item(
                        r.meta.id,
                        "Resource",
                        r.title.as_str().into(),
                        r.link.to_string(),
                        r.meta.archived_at.is_some(),
                        d,
                    ));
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
        let existing: Vec<idazmahai_core::feeds::WeatherLocation> = match all(cx, false) {
            Ok(v) => v,
            Err(e) => return Act::Err(store_msg(&e)),
        };
        let name = place.name.as_str().to_string();
        let r = match existing.iter().find(|w| w.location_id.id == place.meta.id) {
            Some(w) => {
                let id = w.meta.id;
                cx.db.write(async |tx| tx.set_primary_weather_location(id).await)
            }
            None => match idazmahai_core::feeds::WeatherLocation::try_new(cx.clock, &place, true) {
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
    let [lat, lon] = parts[..] else { return Err("expected latitude, longitude (e.g. 52.52, 13.405)".into()) };
    let num = |x: &str| x.parse::<rust_decimal::Decimal>().map_err(|_| format!("not a number: {x}"));
    idazmahai_core::primitives::LatLon::new(num(lat)?, num(lon)?).map_err(|e| crate::form::plain(&e))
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
    let f = Form::new(
        t.as_ref().map_or("New tag".into(), |t| format!("Edit tag — #{}", t.name.as_str())),
        "tag",
        t.is_none(),
    )
    .field(Field::new("Name", Kind::Text).req().saved(t.as_ref().map(|t| t.name.as_str().to_string())));
    Ok(f.plan(cx.clock, move |v: &mut Vals<'_>| {
        let c = v.clock;
        let name = v.text(0)?;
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
        let (name, email, phone, hours) = (v.text(0), v.email(1), v.phone(2), v.hours(3));
        v.stop()?;
        let name = name?;
        let phone = match (phone, hours) {
            (Some(p), Some(h)) => Some((p, h)),
            (Some(p), None) => Some((p, idazmahai_core::types::Availability::parse("24/7").ok()?)),
            (None, Some(_)) => {
                v.problem(Some(2), "add the phone number for these hours");
                return None;
            }
            (None, None) => None,
        };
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
    let f = Form::new(
        r.as_ref().map_or("New link".into(), |r| format!("Edit link — {}", r.title.as_str())),
        "link",
        r.is_none(),
    )
    .field(Field::new("Title", Kind::Text).req().saved(g(|r| Some(r.title.as_str().into()))))
    .field(Field::new("Link", Kind::Url).req().saved(g(|r| Some(r.link.to_string()))))
    .field(Field::new("Expires", Kind::Date).saved(g(|r| r.expiry.map(|d| d.to_string()))));
    let f = f.limit(2, |p| match p.fresh {
        true => Limits::any().after(At::Today, "must be after today"),
        false => Limits::any(),
    });
    Ok(f.rules(&[("RS1", 1), ("RS2", 2)]).plan(cx.clock, move |v| {
        let c = v.clock;
        let (title, link, exp) = (v.text(0), v.url(1), v.date(2));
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
    r.map_err(|e| match store_msg(&e) {
        // Neither the list nor the search showed it, so it is probably in the trash.
        m if m.contains("UNIQUE constraint") => {
            "you have this one already: pick it in the list, or look in the trash".into()
        }
        m => m,
    })
}

// ───────────────────────────── Trash ─────────────────────────────

/// Everything trashed, across modules.
pub struct Trash;

impl View for Trash {
    fn name(&self) -> &'static str {
        "Trash"
    }
    fn columns(&self) -> Vec<Col> {
        vec![always("Type", W::Fixed(14)), always("Title", W::Flex(14)), on("Trashed on", W::Fixed(16))]
    }
    fn load(&self, cx: &Ctx<'_>, _archived: bool) -> StoreResult<Vec<Item>> {
        let v = cx.db.read(async |c| records::trashed(c).await)?;
        Ok(v.into_iter()
            .map(|t| Item {
                id: t.id,
                record: t.record,
                glyph: ("🗑", Tone::Dim),
                cells: vec![
                    Cell::text(crate::form::split_camel(t.record.trim_end_matches("Data"))).dim(),
                    Cell::text(t.title.clone()),
                    Cell::keyed(ts(cx.clock, idazmahai_core::time::from_micros(t.at)), Key::Num(t.at as f64)).dim(),
                ],
                status: t.record.to_string(),
                title: t.title.clone(),
                details: vec![
                    Detail::Heading(t.title),
                    kv("Type", t.record),
                    kv("Trashed", ts(cx.clock, idazmahai_core::time::from_micros(t.at))),
                ],
                archived: false,
            })
            .collect())
    }
    fn actions(&self) -> Vec<(Action, &'static str)> {
        vec![(Action::Restore, "restore"), (Action::DeleteForever, "delete forever")]
    }
    fn empty(&self) -> &'static str {
        "the trash is empty"
    }
    fn lifecycle(&self) -> bool {
        false
    }
    fn act(&self, cx: &Ctx<'_>, action: Action, it: Option<&Item>) -> Act {
        let Some(it) = it else { return Act::Unhandled };
        let (rec, id) = (it.record, it.id);
        match action {
            Action::Restore => Act::from(
                cx.db.write(async |tx| records::apply(tx, Op::Restore, rec, id).await),
                format!("restored \"{}\"", it.title),
            ),
            Action::DeleteForever => Act::Flow(Flow::Purge(rec, id, it.title.clone())),
            _ => Act::Unhandled,
        }
    }
}
