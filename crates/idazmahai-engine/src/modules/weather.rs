//! Feeds → Weather: one day per page. Each day has a graph
//! ([`DayChart`]: temperature line, rain bars, night and day shading); the details show the
//! current conditions on today's page and a summary on later days, with when the data was last
//! updated. The unit switches between °C and °F for display only.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use idazmahai_core::Id;
use idazmahai_core::feeds::{HourlyWeather, PrecipKind, PrecipitationSpell, Sky, SunTimes, WeatherLocation};
use idazmahai_core::primitives::Location;
use idazmahai_core::settings::Module;
use idazmahai_core::time::{Clock, Date, Timestamp, from_micros, to_micros};
use idazmahai_core::{DomainError, DomainResult};
use idazmahai_store::StoreResult;
use idazmahai_store::feeds::{get_hourly, spells, sun_times};
use idazmahai_store::queries::{primary_weather_location, weather_hours};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;

use super::common::{all, get};
use crate::action::Action;
use crate::charts::{Chart, DayChart, Hour};
use crate::form::{Kind, Opt};
use crate::icon::Icon;
use crate::options::{Allowed, Choice};
use crate::screen::*;

/// Forecast data older than this is shown as stale.
const STALE_SECS: i64 = 3 * 3600;
/// Days shown, starting today.
const DAYS: i64 = 7;

/// Key of the option for °C or °F. Stored values stay °C.
pub(crate) const UNIT: &str = "temperature";
/// The tag of the question for the place of the forecast.
pub(crate) const PLACE: &str = "weather-place";

/// The options of Feeds.
pub(crate) fn options() -> Vec<Choice> {
    let units = Allowed::Pick(vec!["°C".into(), "°F".into()]);
    vec![Choice::new(UNIT, "Temperature unit", "What the Weather tab shows temperatures in.", units)]
}

/// The Weather sub-view.
#[derive(Default)]
pub struct Weather {
    /// The graph of each day page, by row id.
    charts: RefCell<HashMap<Id, Rc<DayChart>>>,
}

fn f(d: Decimal) -> f64 {
    d.to_f64().unwrap_or(0.0)
}

fn bad(e: impl std::fmt::Display) -> DomainError {
    DomainError::invalid("date", e.to_string())
}

fn day_start(d: Date, tz: &jiff::tz::TimeZone) -> DomainResult<Timestamp> {
    Ok(d.to_zoned(tz.clone()).map_err(bad)?.timestamp())
}

/// Display units.
#[derive(Clone, Copy)]
struct Units {
    fahrenheit: bool,
}

impl Units {
    fn temp(self, c: f64) -> f64 {
        if self.fahrenheit { c * 9.0 / 5.0 + 32.0 } else { c }
    }
    fn unit(self) -> &'static str {
        if self.fahrenheit { "°F" } else { "°C" }
    }
    fn deg(self, c: f64) -> String {
        format!("{:.1}°", self.temp(c))
    }
}

/// What the day was like overall: the most severe precipitation, else the most common sky.
fn day_sky(hours: &[&HourlyWeather]) -> Option<Sky> {
    let kinds: Vec<PrecipKind> = hours.iter().filter_map(|h| h.precipitation()).collect();
    if kinds.contains(&PrecipKind::Thunder) {
        return Some(Sky::Thunderstorm);
    }
    if kinds.contains(&PrecipKind::Snow) {
        return Some(Sky::Snow);
    }
    let mm: f64 = hours.iter().map(|h| f(h.precipitation_mm)).sum();
    if mm >= 1.0 {
        return Some(Sky::Rain);
    }
    let mut count: HashMap<Sky, usize> = HashMap::new();
    for s in hours.iter().filter_map(|h| h.sky) {
        *count.entry(s).or_default() += 1;
    }
    count.into_iter().max_by_key(|(s, n)| (*n, *s as u8)).map(|(s, _)| s)
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|x| x.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

fn hm(clock: &dyn Clock, t: Timestamp) -> String {
    let z = t.to_zoned(clock.tz());
    format!("{:02}:{:02}", z.hour(), z.minute())
}

fn ago(clock: &dyn Clock, t: Timestamp) -> String {
    let mins = (clock.now().as_second() - t.as_second()).max(0) / 60;
    match mins {
        0 => "just now".into(),
        1..=59 => format!("{mins} min ago"),
        _ if mins < 48 * 60 => format!("{} h {} min ago", mins / 60, mins % 60),
        _ => format!("{} days ago", mins / (24 * 60)),
    }
}

/// The next spell that hasn't ended, in words.
fn next_spell(clock: &dyn Clock, spells: &[PrecipitationSpell]) -> Option<String> {
    let now = clock.now();
    let s = spells.iter().find(|s| s.ends_at.is_none_or(|e| e > now))?;
    let kind = format!("{:?}", s.peak_intensity).to_lowercase();
    let end = s.ends_at.map_or_else(|| "later".into(), |e| hm(clock, e));
    Some(if s.starts_at <= now {
        format!("{kind}, now until {end}")
    } else {
        format!("{kind}, {}–{end}", hm(clock, s.starts_at))
    })
}

struct Loaded {
    place: String,
    hours: Vec<HourlyWeather>,
    sun: Vec<SunTimes>,
    spells: Vec<PrecipitationSpell>,
}

impl Weather {
    fn read(&self, cx: &Ctx<'_>, from: Timestamp, to: Timestamp, days: (Date, Date)) -> StoreResult<Option<Loaded>> {
        cx.db.read(async |conn| {
            let Some((loc, place)) = primary_weather_location(conn).await? else { return Ok(None) };
            let mut hours = vec![];
            for h in weather_hours(conn, loc, to_micros(from), to_micros(to)).await? {
                hours.extend(get_hourly(conn, loc, from_micros(h)).await?);
            }
            let sun = sun_times(conn, loc, days.0, days.1).await?;
            let spells = spells(conn, loc).await?;
            Ok(Some(Loaded { place, hours, sun, spells }))
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn day(
        &self,
        cx: &Ctx<'_>,
        d: &Loaded,
        date: Date,
        hours: &[&HourlyWeather],
        start: Timestamp,
        end: Timestamp,
        updated: Option<Timestamp>,
    ) -> (Item, DayChart) {
        let (c, u) = (cx.clock, Units { fahrenheit: cx.options.get(Module::Feeds, UNIT) == Some("°F") });
        let now = c.now();
        let first = hours[0].hour;
        let pos = |t: Timestamp| (t.as_second() - first.as_second()) as f64 / 3600.0;
        let sun = d.sun.iter().find(|s| s.sunrise >= start && s.sunrise < end);
        let today = date == c.today();
        let night_at = |t: Timestamp| sun.is_some_and(|s| t < s.sunrise || t >= s.sunset);

        let chart = DayChart {
            hours: hours
                .iter()
                .map(|h| Hour {
                    label: h.hour.to_zoned(c.tz()).hour() as u8,
                    temp: u.temp(f(h.temperature_c)),
                    mm: f(h.precipitation_mm),
                    prob: f(h.precipitation_probability.value()).round() as u8,
                    kind: h.precipitation(),
                })
                .collect(),
            sunrise: sun.map(|s| pos(s.sunrise)),
            sunset: sun.map(|s| pos(s.sunset)),
            now: (today && now >= first && now < end).then(|| pos(now)),
            unit: u.unit(),
        };

        let high = hours.iter().map(|h| h.temperature_c).max().unwrap_or_default();
        let low = hours.iter().map(|h| h.temperature_c).min().unwrap_or_default();
        let total: Decimal = hours.iter().map(|h| h.precipitation_mm).sum();
        let max_prob = hours.iter().map(|h| h.precipitation_probability.value()).max().unwrap_or_default();
        let sky = day_sky(hours);
        let title = date.strftime("%a %-d %b").to_string();
        let icon_kv = |i: Icon, k: &str, v: String| Detail::IconKv(i, k.into(), v, Tone::Fg);

        let mut det = vec![];
        if today {
            let cur = hours
                .iter()
                .find(|h| h.hour <= now && now.as_second() < h.hour.as_second() + 3600)
                .unwrap_or(&hours[0]);
            det.push(Detail::Heading(format!("Now · {}", d.place)));
            det.push(Detail::Gap);
            let mut side = vec![cur.sky.map_or_else(|| "—".into(), |s| capital(s.words()))];
            if let Some(feels) = cur.apparent_c {
                side.push(format!("feels like {}", u.deg(f(feels))));
            }
            det.push(Detail::Big {
                value: format!("{:.1}", u.temp(f(cur.temperature_c))),
                unit: u.unit(),
                icon: cur.sky.map(|sky| Icon::Sky { sky, night: night_at(now) }),
                side,
                tone: Tone::Accent,
            });
            det.push(Detail::Gap);
            det.push(icon_kv(Icon::Rain, "Rain chance", format!("{}%", cur.precipitation_probability)));
            det.push(icon_kv(Icon::Rain, "Rain this hour", format!("{} mm", cur.precipitation_mm.round_dp(1))));
            if let Some(w) = cur.wind_kmh {
                det.push(icon_kv(Icon::Wind, "Wind", format!("{} km/h", w.round())));
            }
            if let Some(hu) = cur.humidity {
                det.push(icon_kv(Icon::Humidity, "Humidity", format!("{hu}%")));
            }
            det.push(Detail::Gap);
            det.push(Detail::Heading("Today".into()));
        } else {
            det.push(Detail::Heading(format!("{title} · {}", d.place)));
            det.push(Detail::Gap);
            let side = vec![sky.map_or_else(|| "—".into(), |s| capital(s.words())), format!("low {}", u.deg(f(low)))];
            det.push(Detail::Big {
                value: format!("{:.0}", u.temp(f(high))),
                unit: u.unit(),
                icon: sky.map(|sky| Icon::Sky { sky, night: false }),
                side,
                tone: Tone::Accent,
            });
            det.push(Detail::Gap);
        }
        det.push(Detail::Kv("High · low".into(), format!("{} · {}", u.deg(f(high)), u.deg(f(low))), Tone::Fg));
        det.push(icon_kv(Icon::Rain, "Rain", format!("{} mm · up to {max_prob}%", total.round_dp(1))));
        if !today && let Some(w) = hours.iter().filter_map(|h| h.wind_kmh).max() {
            det.push(icon_kv(Icon::Wind, "Wind", format!("up to {} km/h", w.round())));
        }
        if let Some(s) = sun {
            det.push(icon_kv(Icon::Sunrise, "Sunrise", hm(c, s.sunrise)));
            det.push(icon_kv(Icon::Sunset, "Sunset", hm(c, s.sunset)));
        }
        if today {
            match next_spell(c, &d.spells) {
                Some(s) => det.push(Detail::Kv("Next rain".into(), s, Tone::Accent)),
                None if total.is_zero() => det.push(Detail::Kv("Next rain".into(), "none expected".into(), Tone::Dim)),
                None => {}
            }
        }
        if let Some(at) = updated {
            det.push(Detail::Gap);
            let stale = c.now().as_second() - at.as_second() > STALE_SECS;
            det.push(Detail::IconKv(
                Icon::Updated,
                "Updated".into(),
                format!("{} · {}{}", hm(c, at), ago(c, at), if stale { " (stale: sync to refresh)" } else { "" }),
                if stale { Tone::Warn } else { Tone::Dim },
            ));
        }

        let status = match sky.and_then(Sky::precipitation) {
            Some(PrecipKind::Thunder) => "Thunder",
            Some(PrecipKind::Snow) => "Snow",
            _ if !total.is_zero() => "Rain",
            _ => "Dry",
        };
        let n = date.year() as u64 * 10_000 + date.month() as u64 * 100 + date.day() as u64;
        let item = Item {
            id: Id(uuid::Uuid::from_u64_pair(0x7765_6174_6865_7200, n)),
            record: "",
            glyph: (
                sky.map_or("·", |sky| Icon::Sky { sky, night: false }.plain()),
                if total.is_zero() { Tone::Dim } else { Tone::Accent },
            ),
            cells: vec![
                Cell::keyed(title.clone(), Key::Num(n as f64)),
                Cell::text(u.deg(f(high))),
                Cell::text(u.deg(f(low))).dim(),
                Cell::text(format!("{} mm", total.round_dp(1))).dim(),
                Cell::text(format!("{max_prob}%")).dim(),
            ],
            status: status.into(),
            title,
            details: det,
            archived: false,
        };
        (item, chart)
    }
}

/// A saved place that has coordinates, so that it can have a forecast.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// The place.
    pub id: Id,
    /// Its name.
    pub name: String,
    /// The forecast is for this one.
    pub used: bool,
}

/// The places the forecast can be for, by name.
pub fn places(cx: &Ctx<'_>) -> StoreResult<Vec<Place>> {
    let used = all::<WeatherLocation>(cx, false)?.into_iter().find(|w| w.is_primary).map(|w| w.location_id.id);
    let mut v: Vec<Place> = all::<Location>(cx, false)?
        .into_iter()
        .filter(|l| l.coordinates.is_some())
        .map(|l| Place { id: l.meta.id, name: l.name.as_str().into(), used: used == Some(l.meta.id) })
        .collect();
    v.sort_by_key(|p| p.name.to_lowercase());
    Ok(v)
}

/// Asks which place the forecast is for.
pub(crate) fn ask_place(cx: &Ctx<'_>) -> Act {
    let all = match places(cx) {
        Ok(v) if v.is_empty() => return Act::Err("in Me → Places, give a place coordinates first".into()),
        Ok(v) => v,
        Err(e) => return Act::Err(store_msg(&e)),
    };
    let now = all.iter().find(|p| p.used).map(|p| p.id.to_string()).unwrap_or_default();
    let opts = all.iter().map(|p| Opt::new(p.id.to_string(), p.name.clone())).collect();
    Act::Ask(Ask::new("Weather place", Kind::Choice, PLACE).prefill(now).opts(opts).button("Use"))
}

/// Makes the forecast be for place `id`.
pub fn use_place(cx: &Ctx<'_>, id: Id) -> Act {
    let Ok(Some(place)) = get::<Location>(cx, id) else { return Act::Unhandled };
    let name = place.name.as_str();
    if place.coordinates.is_none() {
        return Act::Err(format!("{name} needs coordinates first: edit it and add them, e.g. 52.52, 13.405"));
    }
    let existing = match all::<WeatherLocation>(cx, false) {
        Ok(v) => v.into_iter().find(|w| w.location_id.id == id),
        Err(e) => return Act::Err(store_msg(&e)),
    };
    let r = match existing {
        Some(w) => cx.db.write(async |tx| tx.set_primary_weather_location(w.meta.id).await),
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

impl View for Weather {
    fn name(&self) -> &'static str {
        "Weather"
    }
    fn columns(&self) -> Vec<Col> {
        vec![
            always("Day", W::Fixed(11)),
            always("High", W::Fixed(7)),
            always("Low", W::Fixed(7)),
            always("Rain", W::Flex(8)),
            always("Chance", W::Fixed(7)),
        ]
    }
    fn load(&self, cx: &Ctx<'_>, _archived: bool) -> StoreResult<Vec<Item>> {
        let (c, tz) = (cx.clock, cx.clock.tz());
        let today = c.today();
        let date = |d: i64| today.checked_add(jiff::Span::new().days(d)).map_err(bad);
        let from = day_start(today, &tz)?;
        let to = day_start(date(DAYS)?, &tz)?;
        let Some(d) = self.read(cx, from, to, (date(-1)?, date(DAYS + 1)?))? else {
            self.charts.borrow_mut().clear();
            return Ok(vec![]);
        };
        let updated = d.hours.iter().map(|h| h.issued_at).max();
        let mut items = vec![];
        let mut charts = HashMap::new();
        for i in 0..DAYS {
            let (day, next) = (date(i)?, date(i + 1)?);
            let (start, end) = (day_start(day, &tz)?, day_start(next, &tz)?);
            let hours: Vec<&HourlyWeather> = d.hours.iter().filter(|h| h.hour >= start && h.hour < end).collect();
            if hours.is_empty() {
                continue;
            }
            let (item, chart) = self.day(cx, &d, day, &hours, start, end, updated);
            charts.insert(item.id, Rc::new(chart));
            items.push(item);
        }
        *self.charts.borrow_mut() = charts;
        Ok(items)
    }
    fn actions(&self) -> Vec<(Action, &'static str)> {
        vec![(Action::ToggleUnits, "°C/°F"), (Action::Sync, "sync")]
    }
    fn empty(&self) -> &'static str {
        "no forecast: in Me → Places give a place coordinates and use it for weather, then sync"
    }
    fn lifecycle(&self) -> bool {
        false
    }
    fn paged(&self) -> bool {
        true
    }
    fn chart(&self, it: &Item) -> Option<Chart> {
        self.charts.borrow().get(&it.id).map(|c| Chart::Weather(c.clone()))
    }
    fn act(&self, _cx: &Ctx<'_>, action: Action, _it: Option<&Item>) -> Act {
        match action {
            Action::Sync => Act::Sync(Some(crate::feeds::call::Source::Weather)),
            _ => Act::Unhandled,
        }
    }
}
