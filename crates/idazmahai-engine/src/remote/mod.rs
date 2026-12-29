//! The server: one place, on a computer that is always on, that the desktop app and the phone
//! share. The desktop sends it a [`Snapshot`] (what is due, the calendar and the film list) and
//! the providers' keys; it fetches the feeds once for everyone and sends alerts. What is changed
//! on the phone comes back as [`Command`]s.
//!
//! This is what they say to each other. [`client`] is the desktop's side of it, and [`phone`] and
//! [`alerts`] are what the server makes of it all.

pub mod alerts;
pub mod client;
pub mod phone;

use idazmahai_core::Id;
use idazmahai_core::feeds::{FilmEntry, WeatherLocation};
use idazmahai_core::primitives::Location;
use idazmahai_core::settings::Module;
use idazmahai_core::time::{Date, Span, Timestamp};
use idazmahai_core::types::NonEmptyString;
use idazmahai_store::StoreResult;
use idazmahai_store::queries::live;
use serde::{Deserialize, Serialize};

use crate::data::Db;
use crate::feeds::call::Source;
use crate::modules::agenda;
use crate::modules::common::all;
use crate::modules::feeds::film_card;
use crate::modules::notifications;
use crate::screen::{Ctx, store_msg};

/// How many days back and ahead of today the calendar in a [`Snapshot`] goes. Far enough that the
/// phone's calendar is still right after the desktop was off for weeks.
const BACK: i64 = 14;
const AHEAD: i64 = 120;

/// Something that needs handling, as in Notifications.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Due {
    /// The record.
    pub id: Id,
    /// The module it is from (`Tasks`).
    pub module: String,
    /// What is due (`Bill due`).
    pub what: String,
    /// The record's name.
    pub title: String,
    /// When, in seconds since 1970.
    pub at: i64,
    /// On a day rather than at a time.
    pub all_day: bool,
}

/// Something in the calendar: what, when, of which type and where, and nothing more.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dated {
    /// The record.
    pub id: Id,
    /// The module it is from (`School`).
    pub module: String,
    /// Its type (`Lecture`).
    pub kind: String,
    /// Its name.
    pub title: String,
    /// Where it is; empty if nothing says so.
    pub place: String,
    /// When it is due or starts, in seconds since 1970.
    pub start: i64,
    /// When it ends, if it takes time.
    pub end: Option<i64>,
    /// On a day rather than at a time.
    pub all_day: bool,
    /// Nothing left to do about it.
    pub done: bool,
}

impl From<agenda::Entry> for Dated {
    fn from(e: agenda::Entry) -> Self {
        Self {
            id: e.id,
            module: agenda::group(e.module).into(),
            kind: e.kind,
            title: e.title,
            place: e.place,
            start: e.start.as_second(),
            end: e.end.map(|t| t.as_second()),
            all_day: e.all_day,
            done: e.done,
        }
    }
}

/// The place the forecast is for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WeatherPlace {
    /// The place, without its address.
    pub location: Location,
}

/// What the desktop sends: everything the phone shows that isn't from a feed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    /// The time zone days are in.
    pub tz: String,
    /// Temperatures are shown in °F.
    pub fahrenheit: bool,
    /// Weeks start on Sunday.
    pub sunday_first: bool,
    /// The modules whose items Notifications leaves out: no alerts for those either.
    pub muted: Vec<String>,
    /// What needs handling, oldest first.
    pub due: Vec<Due>,
    /// The calendar, without matches and races: the server has newer ones.
    pub agenda: Vec<Dated>,
    /// The film list, without notes and tags.
    pub films: Vec<FilmEntry>,
    /// The place the forecast is for.
    pub place: Option<WeatherPlace>,
    /// The last [`Command`] that is in it.
    pub applied_through: i64,
}

/// A change to the film list made on the phone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum FilmChange {
    /// Put a film or series on the list.
    Add {
        /// The new entry's id, so that both sides call it the same.
        entry: Id,
        /// Its IMDb id.
        imdb: String,
    },
    /// Watched on a day; of a series, all of it.
    Watched {
        /// The entry.
        entry: Id,
        /// The day.
        on: Date,
        /// Stars from 1 to 10.
        rating: Option<u8>,
    },
    /// The last viewing was a mistake.
    Unwatched {
        /// The entry.
        entry: Id,
    },
    /// These episodes of a season were watched, and no others of it.
    Episodes {
        /// The entry.
        entry: Id,
        /// The season's number.
        season: u16,
        /// The episodes' numbers.
        watched: Vec<u16>,
    },
}

/// A [`FilmChange`] in the order the server got it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Command {
    /// Its place in the order.
    pub seq: i64,
    /// The change.
    pub change: FilmChange,
}

/// Something to tell the user now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Alert {
    /// Counts up.
    pub id: i64,
    /// When it was sent, in seconds since 1970.
    pub at: i64,
    /// What it is about (`School`, `Soccer`).
    pub kind: String,
    /// The first line.
    pub title: String,
    /// The second line.
    pub body: String,
}

/// What the server has for the desktop.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct News {
    /// Changes made on the phone.
    pub commands: Vec<Command>,
    /// Alerts since the last one it knew.
    pub alerts: Vec<Alert>,
    /// The number of the last alert there is.
    pub last_alert: i64,
}

/// What the desktop has for the server now.
pub fn snapshot(cx: &Ctx<'_>, applied_through: i64) -> StoreResult<Snapshot> {
    let c = cx.clock;
    let title = |id: Id, entries: &[agenda::Entry]| entries.iter().find(|e| e.id == id).map(|e| e.title.clone());
    let day = |days: i64| {
        let d = c.today().saturating_add(Span::new().days(days));
        d.to_zoned(c.tz()).map_or(Timestamp::MAX, |z| z.timestamp())
    };
    // Names of what is due come from the calendar, whatever its date.
    let entries =
        agenda::between(cx, Timestamp::MIN, day(crate::modules::notifications::look_ahead(cx.options).max(AHEAD) + 1))?;
    let due = notifications::pending(cx)?
        .into_iter()
        .map(|p| Due {
            id: p.id,
            module: agenda::group(p.module).into(),
            what: p.what.into(),
            title: title(p.id, &entries).unwrap_or_default(),
            at: p.when.as_second(),
            all_day: p.all_day,
        })
        .collect();
    let from = day(-BACK);
    let agenda = entries
        .into_iter()
        .filter(|e| e.module != Module::Feeds && e.end.unwrap_or(e.start) >= from)
        .map(Dated::from)
        .collect();
    let mut films = all::<FilmEntry>(cx, false)?;
    for f in &mut films {
        f.notes = None;
        f.tags.clear();
    }
    let used = all::<WeatherLocation>(cx, false)?.into_iter().find(|w| w.is_primary);
    let place = match used {
        Some(w) => cx.db.get::<Location>(w.location_id.id)?,
        None => None,
    };
    let place = place.map(|mut l| {
        // Where it is on the map is all the forecast needs.
        l.address = l.name.clone();
        l.unit = None;
        WeatherPlace { location: l }
    });
    let muted = crate::modules::NAMES.iter().filter(|(m, _)| !notifications::listed(cx.options, *m));
    Ok(Snapshot {
        muted: muted.map(|(_, n)| (*n).to_string()).collect(),
        tz: c.tz().iana_name().unwrap_or("UTC").into(),
        fahrenheit: cx.options.get(Module::Feeds, crate::modules::weather::UNIT) == Some("°F"),
        sunday_first: crate::modules::events::week_of(Date::constant(2026, 12, 27), cx.options)
            == Date::constant(2026, 12, 27),
        due,
        agenda,
        films,
        place,
        applied_through,
    })
}

/// Takes in what the desktop sent, on the server: its film list and place become the ones here.
/// Matches and forecasts belong to the server. Returns which feeds have something new to fetch.
pub fn take(db: &Db, s: &Snapshot) -> Result<Vec<Source>, String> {
    let have = db.read(async |x| live::<FilmEntry>(x, true).await).map_err(|e| store_msg(&e))?;
    let place = db.read(async |x| live::<Location>(x, true).await).map_err(|e| store_msg(&e))?.pop();
    let mut news = vec![];
    db.write(async |tx| {
        // The old ones go first: a film can be on the list once.
        for old in have.iter().filter(|h| !s.films.contains(h)) {
            tx.purge::<FilmEntry>(old.meta.id).await?;
        }
        for new in s.films.iter().filter(|n| !have.contains(n)) {
            tx.create_film_entry(new).await?;
            if !have.iter().any(|h| h.imdb_id == new.imdb_id) {
                news.push(Source::Films);
            }
        }
        let Some(WeatherPlace { location: new }) = &s.place else { return Ok(()) };
        // There is one place here, which changes.
        match &place {
            None => {
                tx.create(new).await?;
                tx.create_weather_location(&WeatherLocation::try_new(db.clock(), new, true)?).await?;
                news.push(Source::Weather);
            }
            Some(old) if old.name != new.name || old.coordinates != new.coordinates => {
                let after = Location { name: new.name.clone(), coordinates: new.coordinates, ..old.clone() };
                tx.save("edit", old, &after).await?;
                news.push(Source::Weather);
            }
            Some(_) => {}
        }
        Ok(())
    })
    .map_err(|e| store_msg(&e))?;
    news.dedup();
    if news.contains(&Source::Films) {
        news.push(Source::Trailers);
    }
    Ok(news)
}

/// Makes a change from the phone. One that is there already is fine, and so is one for a film that
/// is gone.
pub fn apply(db: &Db, change: &FilmChange) -> Result<(), String> {
    let c = db.clock();
    let step = |id: Id, action: &'static str, f: &dyn Fn(FilmEntry) -> idazmahai_core::DomainResult<FilmEntry>| {
        if db.get::<FilmEntry>(id).map_err(|e| store_msg(&e))?.is_none() {
            return Ok(());
        }
        db.write(async |tx| {
            let before = tx.load_film_entry(id).await?;
            let after = f(before.clone())?;
            tx.save_film_entry(action, &before, &after).await
        })
        .map_err(|e| store_msg(&e))
    };
    let seasons = |id: Id| -> Result<Vec<_>, String> {
        let card = film_card(db, id).map_err(|e| store_msg(&e))?;
        Ok(card.and_then(|(_, f)| f).map(|f| f.seasons).unwrap_or_default())
    };
    match change {
        FilmChange::Add { entry, imdb } => {
            let imdb = crate::modules::feeds::imdb_id(imdb).ok_or("that isn't an IMDb id")?;
            let have = db.read(async |x| live::<FilmEntry>(x, true).await);
            if have.map_err(|e| store_msg(&e))?.iter().any(|e| e.meta.id == *entry || e.imdb_id.as_str() == imdb) {
                return Ok(());
            }
            let plain = |e| crate::form::plain(&e);
            let mut e = FilmEntry::try_new(c, NonEmptyString::parse(imdb).map_err(plain)?).map_err(plain)?;
            e.meta.id = *entry;
            db.write(async |tx| tx.create_film_entry(&e).await).map_err(|e| store_msg(&e))
        }
        FilmChange::Watched { entry, on, rating } => {
            let seasons = seasons(*entry)?;
            step(*entry, "log_watched", &|e| match seasons.is_empty() {
                true => e.try_log_watched(c, *on, *rating),
                false => e.try_log_series_watched(c, &seasons, *on, *rating),
            })
        }
        FilmChange::Unwatched { entry } => step(*entry, "remove_last_viewing", &|e| match e.viewings.is_empty() {
            true => Ok(e),
            false => e.try_remove_last_viewing(c),
        }),
        FilmChange::Episodes { entry, season, watched } => {
            let seasons = seasons(*entry)?;
            step(*entry, "set_episodes", &|e| e.try_set_season(c, &seasons, *season, watched))
        }
    }
}
