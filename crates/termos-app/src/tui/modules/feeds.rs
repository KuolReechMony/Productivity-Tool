//! Feeds (`design/01-ui.md` §10.10): Soccer · F1 · Watchlist · Watched · Weather.
//!
//! Soccer, F1 and weather data are fetched caches; this version has no provider clients yet,
//! so those views show whatever is stored and say where the data would come from. The film
//! lists are your own records and work offline: `n` adds a film by IMDb id, `l` logs a viewing,
//! `-` removes the last one, `e` sets rating, notes and tags.

use std::cell::Cell as Slot;
use std::collections::HashMap;

use termos_core::feeds::{
    AnyFilmEntry, F1WeekendStatus, FilmEntry, FilmEntryData, FilmEntryStatus, Match, MatchStatus, Watched,
};
use termos_core::time::{Clock, Date, Timestamp};
use termos_core::types::NonEmptyString;
use termos_core::{DomainError, DomainResult, Id};
use termos_store::StoreResult;
use termos_store::queries::{
    competition_names, f1_weekend_ids, film_titles, match_ids, primary_weather_location, team_names, weather_hours,
};

use super::common::*;
use crate::save_steps;
use crate::tui::form::{Creates, Field, Form, Kind, save, split_camel};
use crate::tui::screen::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Which {
    Soccer,
    F1,
    Watchlist,
    Watched,
    Weather,
}

/// One Feeds sub-view.
pub struct Feeds {
    which: Which,
    /// `l` on a film: the viewing date, kept while asking for the rating.
    watched_on: Slot<Option<Date>>,
}

/// The Feeds sub-views.
pub fn views() -> Vec<Box<dyn View>> {
    [Which::Soccer, Which::F1, Which::Watchlist, Which::Watched, Which::Weather]
        .into_iter()
        .map(|w| Box::new(Feeds { which: w, watched_on: Slot::new(None) }) as Box<dyn View>)
        .collect()
}

/// A cached film: IMDb id, title, year, runtime in minutes.
type FilmRow = (String, String, Option<i64>, Option<i64>);

const NO_PROVIDER: &str = "no data yet: syncing needs a data provider, which this version can't connect to";

fn match_item(m: &Match, teams: &HashMap<Id, String>, comps: &HashMap<Id, String>, c: &dyn Clock) -> Item {
    let name = |id: &Id| teams.get(id).cloned().unwrap_or_else(|| "?".into());
    let (home, away) = (name(&m.home_team_id), name(&m.away_team_id));
    let live = matches!(m.status, MatchStatus::Live | MatchStatus::HalfTime);
    let time = match m.status {
        MatchStatus::Live => m.minute.map(|x| format!("{x}'")).unwrap_or_else(|| "LIVE".into()),
        MatchStatus::HalfTime => "HT".into(),
        MatchStatus::FullTime => "FT".into(),
        MatchStatus::Postponed => "PP".into(),
        MatchStatus::Cancelled => "CANC".into(),
        MatchStatus::Abandoned => "ABD".into(),
        MatchStatus::Scheduled => ts(c, m.kickoff)[5..].to_string(),
    };
    let score = m.score.map(|s| format!("{} – {}", s.home, s.away)).unwrap_or_else(|| "–".into());
    let list = m.shown_under().map(|k| format!("{k:?}").to_uppercase()).unwrap_or_default();
    let comp = comps.get(&m.competition_id).cloned().unwrap_or_default();
    let mut d = vec![Detail::Heading(format!("{home} – {away}")), Detail::Gap];
    d.push(Detail::Kv(
        "Status".into(),
        split_camel(&format!("{:?}", m.status)),
        if live { Tone::Ok } else { Tone::Fg },
    ));
    d.push(kv("Score", score.clone()));
    if let Some((h, a)) = m.score.and_then(|s| s.penalties) {
        d.push(kv("Penalties", format!("{h} – {a}")));
    }
    d.push(kv("Kickoff", ts(c, m.kickoff)));
    d.push(kv(
        "Competition",
        format!("{comp}{}", m.stage.as_ref().map(|s| format!(" · {}", s.as_str())).unwrap_or_default()),
    ));
    if let Some(v) = &m.venue {
        d.push(kv("Venue", v.as_str()));
    }
    d.push(kv("Shown under", list.clone()));
    d.push(kv("Last sync", ts(c, m.source.fetched_at)));
    Item {
        id: m.id,
        record: "",
        glyph: (if live { "●" } else { "○" }, if live { Tone::Ok } else { Tone::Fg }),
        cells: vec![
            Cell::keyed(time, Key::Num(m.kickoff.as_second() as f64)).tone(if live { Tone::Ok } else { Tone::Fg }),
            Cell::text(home),
            Cell::text(score),
            Cell::text(away),
            Cell::text(comp).dim(),
            Cell::text(list).dim(),
        ],
        status: split_camel(&format!("{:?}", m.status)),
        title: format!("{} – {}", name(&m.home_team_id), name(&m.away_team_id)),
        details: d,
        archived: false,
    }
}

fn film_item(e: &FilmEntryData, titles: &HashMap<String, FilmRow>, n: &Names, c: &dyn Clock) -> Item {
    let cached = titles.get(e.imdb_id.as_str());
    let title = cached.map(|t| t.1.clone()).unwrap_or_else(|| e.imdb_id.as_str().to_string());
    let year = cached.and_then(|t| t.2).map(|y| y.to_string()).unwrap_or_default();
    let runtime = cached.and_then(|t| t.3).map(|m| format!("{}h{:02}", m / 60, m % 60)).unwrap_or_default();
    let last = e.viewings.last().map(|v| v.on);
    let mut d = vec![Detail::Heading(title.clone()), Detail::Gap];
    d.push(kv("IMDb", format!("{}  (https://www.imdb.com/title/{}/)", e.imdb_id.as_str(), e.imdb_id.as_str())));
    if cached.is_none() {
        d.push(Detail::Kv(
            "Details".into(),
            "title, year and runtime come from a provider (not connected)".into(),
            Tone::Dim,
        ));
    }
    d.push(kv("Added", ts(c, e.added_at)));
    if let Some(r) = e.my_rating {
        d.push(kv("My rating", format!("{r}/10")));
    }
    if !e.viewings.is_empty() {
        d.push(Detail::Gap);
        d.push(Detail::Heading("Viewings".into()));
        d.push(Detail::Text(
            e.viewings
                .iter()
                .map(|v| format!("{}{}", v.on, v.rating.map(|r| format!("  {r}/10")).unwrap_or_default()))
                .collect::<Vec<_>>()
                .join("\n"),
        ));
    }
    d.extend(ref_details(n, &e.tags, &[]));
    if let Some(x) = &e.notes {
        d.push(Detail::Gap);
        d.push(Detail::Markdown(x.as_str().into()));
    }
    Item {
        id: e.meta.id,
        record: "FilmEntry",
        glyph: if e.status == FilmEntryStatus::Watched { ("✓", Tone::Ok) } else { ("◌", Tone::Fg) },
        cells: vec![
            Cell::text(title.clone()),
            Cell::text(year).dim(),
            Cell::text(runtime).dim(),
            Cell::keyed(
                e.my_rating.map(|r| format!("{r}/10")).unwrap_or_default(),
                Key::Num(e.my_rating.unwrap_or(0) as f64),
            ),
            Cell::keyed(
                last.map(|d| d.to_string()).unwrap_or_else(|| ts(c, e.added_at)[..10].to_string()),
                last.map_or(Key::Num(e.added_at.as_second() as f64), date_key),
            )
            .dim(),
        ],
        status: format!("{:?}", e.status),
        title,
        details: d,
        archived: e.meta.archived_at.is_some(),
    }
}

impl View for Feeds {
    fn name(&self) -> &'static str {
        match self.which {
            Which::Soccer => "Soccer",
            Which::F1 => "F1",
            Which::Watchlist => "Watchlist",
            Which::Watched => "Watched",
            Which::Weather => "Weather",
        }
    }
    fn columns(&self) -> Vec<Col> {
        match self.which {
            Which::Soccer => vec![
                col("TIME", W::Fixed(11), 0),
                col("HOME", W::Flex(10), 0),
                col("SCORE", W::Fixed(7), 0),
                col("AWAY", W::Flex(10), 0),
                col("COMP", W::Fixed(14), 80),
                col("LIST", W::Fixed(9), 100),
            ],
            Which::F1 => vec![
                col("RND", W::Fixed(4), 0),
                col("GRAND PRIX", W::Flex(14), 0),
                col("RACE", W::Fixed(16), 0),
                col("CIRCUIT", W::Fixed(18), 80),
            ],
            Which::Watchlist | Which::Watched => vec![
                col("TITLE", W::Flex(16), 0),
                col("YEAR", W::Fixed(4), 50),
                col("TIME", W::Fixed(5), 70),
                col("MINE", W::Fixed(5), 0),
                col(if self.which == Which::Watched { "WATCHED" } else { "ADDED" }, W::Fixed(10), 60),
            ],
            Which::Weather => vec![
                col("HOUR", W::Fixed(11), 0),
                col("TEMP", W::Fixed(7), 0),
                col("RAIN %", W::Fixed(6), 0),
                col("MM", W::Fixed(6), 0),
                col("", W::Flex(4), 60),
            ],
        }
    }
    fn load(&self, cx: &Ctx<'_>, archived: bool) -> StoreResult<Vec<Item>> {
        let c = cx.clock;
        match self.which {
            Which::Soccer => {
                // From 3 hours ago, so live and just-finished matches stay visible.
                let from = c.now().as_microsecond() - 3 * 3600 * 1_000_000;
                let (ms, teams, comps) = cx.db.read(async |conn| {
                    let mut ms = vec![];
                    for id in match_ids(conn, from).await? {
                        ms.extend(termos_store::feeds::get_match(conn, id).await?);
                    }
                    Ok((ms, team_names(conn).await?, competition_names(conn).await?))
                })?;
                let (teams, comps): (HashMap<_, _>, HashMap<_, _>) =
                    (teams.into_iter().collect(), comps.into_iter().collect());
                let mut ms: Vec<Match> = ms.into_iter().filter(|m| m.shown_under().is_some()).collect();
                // Grouped by list in priority order (TL5), then by kickoff.
                ms.sort_by_key(|m| (m.shown_under().map(|k| k.rank()).unwrap_or(u8::MAX), m.kickoff));
                Ok(ms.iter().map(|m| match_item(m, &teams, &comps, c)).collect())
            }
            Which::F1 => {
                let ws = cx.db.read(async |conn| {
                    let mut ws = vec![];
                    for id in f1_weekend_ids(conn).await? {
                        ws.extend(termos_store::feeds::get_f1_weekend(conn, id).await?);
                    }
                    Ok(ws)
                })?;
                let now = c.now();
                Ok(ws
                    .iter()
                    .map(|w| {
                        let race = w.sessions.iter().find(|s| s.kind == termos_core::feeds::F1SessionKind::Race);
                        let next = w.sessions.iter().filter(|s| s.start > now).min_by_key(|s| s.start);
                        let cancelled = w.status == F1WeekendStatus::Cancelled;
                        let done = race.is_some_and(|r| r.start < now);
                        let tone = if cancelled || done {
                            Tone::Dim
                        } else if next.is_some() {
                            Tone::Fg
                        } else {
                            Tone::Accent
                        };
                        let mut d = vec![
                            Detail::Heading(format!("{} {} — {}", w.season, w.name.as_str(), w.country.as_str())),
                            Detail::Gap,
                        ];
                        d.push(kv("Circuit", w.circuit.as_str()));
                        d.push(kv("Status", format!("{:?}", w.status)));
                        d.push(Detail::Gap);
                        d.push(Detail::Heading("Sessions (your time)".into()));
                        d.push(Detail::Text(
                            w.sessions
                                .iter()
                                .map(|s| format!("{:<18} {}", split_camel(&format!("{:?}", s.kind)), ts(c, s.start)))
                                .collect::<Vec<_>>()
                                .join("\n"),
                        ));
                        Item {
                            id: w.id,
                            record: "",
                            glyph: (
                                if cancelled {
                                    "✗"
                                } else if done {
                                    "✓"
                                } else {
                                    "○"
                                },
                                tone,
                            ),
                            cells: vec![
                                Cell::keyed(w.round.to_string(), Key::Num(w.round as f64)),
                                Cell::text(w.name.as_str()).tone(tone),
                                Cell::keyed(
                                    race.map(|r| ts(c, r.start)).unwrap_or_default(),
                                    Key::Num(race.map_or(0.0, |r| r.start.as_second() as f64)),
                                ),
                                Cell::text(w.circuit.as_str()).dim(),
                            ],
                            status: format!("{:?}", w.status),
                            title: w.name.as_str().into(),
                            details: d,
                            archived: false,
                        }
                    })
                    .collect())
            }
            Which::Watchlist | Which::Watched => {
                let n = Names::load(cx)?;
                let titles: HashMap<String, _> =
                    cx.db.read(async |conn| film_titles(conn).await)?.into_iter().map(|t| (t.0.clone(), t)).collect();
                let want =
                    if self.which == Which::Watched { FilmEntryStatus::Watched } else { FilmEntryStatus::Watchlist };
                let mut v: Vec<FilmEntryData> =
                    all::<FilmEntryData>(cx, archived)?.into_iter().filter(|e| e.status == want).collect();
                match want {
                    FilmEntryStatus::Watched => v.sort_by_key(|e| std::cmp::Reverse(e.viewings.last().map(|x| x.on))),
                    FilmEntryStatus::Watchlist => v.sort_by_key(|e| std::cmp::Reverse(e.added_at)),
                }
                Ok(v.iter().map(|e| film_item(e, &titles, &n, c)).collect())
            }
            Which::Weather => {
                let now = c.now().as_microsecond();
                let hour = 3600 * 1_000_000;
                let start = now - now.rem_euclid(hour);
                let rows = cx.db.read(async |conn| {
                    let Some((loc, name)) = primary_weather_location(conn).await? else { return Ok(None) };
                    let mut rows = vec![];
                    for h in weather_hours(conn, loc, start, start + 48 * hour).await? {
                        let t =
                            Timestamp::from_microsecond(h).map_err(|e| DomainError::invalid("hour", e.to_string()))?;
                        rows.extend(termos_store::feeds::get_hourly(conn, loc, t).await?);
                    }
                    let spells = termos_store::feeds::spells(conn, loc).await?;
                    Ok(Some((name, rows, spells)))
                })?;
                let Some((name, rows, spells)) = rows else { return Ok(vec![]) };
                let spell_text: Vec<String> = spells
                    .iter()
                    .map(|s| {
                        format!(
                            "{} {}–{}",
                            format!("{:?}", s.peak_intensity).to_lowercase(),
                            ts(c, s.starts_at),
                            s.ends_at.map(|e| ts(c, e)[11..].to_string()).unwrap_or_else(|| "…".into())
                        )
                    })
                    .collect();
                Ok(rows
                    .iter()
                    .map(|h| {
                        let wet = !h.precipitation_mm.is_zero();
                        let mut d = vec![Detail::Heading(format!("{name} — {}", ts(c, h.hour))), Detail::Gap];
                        d.push(kv("Temperature", format!("{} °C", h.temperature_c.round_dp(1))));
                        d.push(kv("Chance of rain", format!("{}%", h.precipitation_probability)));
                        d.push(kv("Rain", format!("{} mm", h.precipitation_mm.round_dp(1))));
                        d.push(kv("Issued", ts(c, h.issued_at)));
                        if !spell_text.is_empty() {
                            d.push(Detail::Gap);
                            d.push(Detail::Heading("Rain spells".into()));
                            d.push(Detail::Text(spell_text.join("\n")));
                        }
                        let bar = "▇".repeat(
                            ((h.precipitation_mm.to_string().parse::<f64>().unwrap_or(0.0)) * 2.0).ceil().min(20.0)
                                as usize,
                        );
                        Item {
                            id: Id(uuid::Uuid::from_u64_pair(0, h.hour.as_second() as u64)),
                            record: "",
                            glyph: (if wet { "☂" } else { "·" }, if wet { Tone::Accent } else { Tone::Dim }),
                            cells: vec![
                                Cell::keyed(ts(c, h.hour)[5..].to_string(), Key::Num(h.hour.as_second() as f64)),
                                Cell::text(format!("{}°", h.temperature_c.round_dp(1))),
                                Cell::text(format!("{}%", h.precipitation_probability)).dim(),
                                Cell::text(h.precipitation_mm.round_dp(1).to_string()).tone(if wet {
                                    Tone::Accent
                                } else {
                                    Tone::Dim
                                }),
                                Cell::text(bar).tone(Tone::Accent),
                            ],
                            status: if wet { "Rain".into() } else { "Dry".into() },
                            title: ts(c, h.hour),
                            details: d,
                            archived: false,
                        }
                    })
                    .collect())
            }
        }
    }
    fn keys(&self) -> Vec<(&'static str, &'static str)> {
        match self.which {
            Which::Watchlist => vec![("l", "watched it")],
            Which::Watched => vec![("l", "watched again"), ("-", "remove last viewing")],
            _ => vec![],
        }
    }
    fn empty(&self) -> &'static str {
        match self.which {
            Which::Watchlist => "watchlist empty: [n] add a film by IMDb id (tt…)",
            Which::Watched => "nothing watched yet: [l] on a watchlist film, or [n]",
            Which::Weather => {
                "no forecast: weather needs a primary weather location and a data provider (not available in this version)"
            }
            _ => NO_PROVIDER,
        }
    }
    fn lifecycle(&self) -> bool {
        matches!(self.which, Which::Watchlist | Which::Watched)
    }
    fn new_form(&self, cx: &Ctx<'_>) -> StoreResult<Option<Form>> {
        match self.which {
            Which::Watchlist | Which::Watched => film_new_form(cx, self.which == Which::Watched).map(Some),
            _ => Ok(None),
        }
    }
    fn edit_form(&self, cx: &Ctx<'_>, it: &Item) -> StoreResult<Option<Form>> {
        if !self.lifecycle() {
            return Ok(None);
        }
        let id = it.id;
        film_edit_form(cx, cx.db.peek(async |tx| tx.load_film_entry(id).await)?, &it.title).map(Some)
    }
    fn act(&self, cx: &Ctx<'_>, key: char, it: Option<&Item>) -> Act {
        let (Some(it), true) = (it, self.lifecycle()) else { return Act::Unhandled };
        let c = cx.clock;
        match key {
            'l' => Act::Ask(Ask::new("watched on", Kind::Date, "watched").prefill(c.today().to_string())),
            '-' => film_step(cx, it.id, "remove_last_viewing", |e| match e {
                AnyFilmEntry::Watched(e) => Ok(e.try_remove_last_viewing(c)?.data().clone()),
                AnyFilmEntry::Watchlist(_) => Err(DomainError::invalid("film", "no viewings to remove")),
            }),
            _ => Act::Unhandled,
        }
    }
    fn answer(&self, cx: &Ctx<'_>, tag: &'static str, it: Option<&Item>, text: &str) -> Act {
        let Some(it) = it else { return Act::Unhandled };
        let c = cx.clock;
        match tag {
            "watched" => match crate::input::parse_date(text, c.now_civil()) {
                Ok(d) => {
                    self.watched_on.set(Some(d));
                    Act::Ask(Ask::new("your rating 1–10 (empty = none)", Kind::Int, "rating"))
                }
                Err(e) => Act::Err(e.to_string()),
            },
            "rating" => {
                let Some(on) = self.watched_on.take() else { return Act::Unhandled };
                let rating = match rating(text) {
                    Ok(r) => r,
                    Err(e) => return Act::Err(e),
                };
                film_step(cx, it.id, "log_watched", |e| match e {
                    AnyFilmEntry::Watchlist(e) => Ok(e.try_log_watched(c, on, rating)?.into_data()),
                    AnyFilmEntry::Watched(e) => Ok(e.try_log_watched(c, on, rating)?.into_data()),
                })
            }
            _ => Act::Unhandled,
        }
    }
}

fn rating(s: &str) -> Result<Option<u8>, String> {
    match s.trim() {
        "" => Ok(None),
        t => match t.parse::<u8>() {
            Ok(r @ 1..=10) => Ok(Some(r)),
            _ => Err("a rating is a whole number from 1 to 10".into()),
        },
    }
}

fn film_step(
    cx: &Ctx<'_>,
    id: Id,
    action: &'static str,
    f: impl FnOnce(AnyFilmEntry) -> DomainResult<FilmEntryData>,
) -> Act {
    let r = cx.db.write(async |tx| {
        let e = tx.load_film_entry(id).await?;
        let before = e.data().clone();
        let after = f(e)?;
        tx.save_film_entry(action, &before, &after).await
    });
    Act::from(r, action.replace('_', " "))
}

/// `n`: a film by IMDb id; on the Watched view it is logged as watched straight away.
fn film_new_form(cx: &Ctx<'_>, watched: bool) -> StoreResult<Form> {
    let mut f = Form::new(if watched { "Log a film you watched" } else { "Add to watchlist" }, "film", true)
        .field(Field::new("IMDb id", Kind::Text).req())
        .field(Field::new("Watched on", Kind::Date))
        .field(Field::new("Rating 1–10", Kind::Int))
        .field(Field::new("Notes", Kind::Long))
        .field(Field::new("Tags", Kind::Multi).opts(tag_opts(cx)?).creates(Creates::Tag));
    if watched {
        f.fields[1] = f.fields[1].clone().req().prefill(cx.clock.today().to_string());
    }
    Ok(f.rules(&[("FE1", 0), ("FE2", 1), ("FE3", 2)]).plan(cx.clock, move |v| {
        let c = v.clock;
        let imdb = v.raw(0).map(|s| {
            // Accept a full IMDb link too.
            s.split('/').find(|p| p.starts_with("tt")).unwrap_or(s).to_string()
        });
        if let Some(i) = &imdb
            && !termos_core::feeds::is_imdb_id(i)
        {
            v.problem(Some(0), "expected an IMDb id like tt0111161 (or its imdb.com link)");
        }
        let on = v.date(1);
        let r = v.raw(2).and_then(|s| rating(s).map_err(|e| v.problem(Some(2), e)).ok().flatten());
        let notes = v.markdown(3);
        let tags = refs(v.ids(4));
        v.stop()?;
        let imdb = v.at(0, NonEmptyString::parse(&imdb?))?;
        let mut data = match on {
            Some(on) => v.ok(Some(1), FilmEntry::<Watched>::try_log_watched_directly(c, imdb, on, r))?.into_data(),
            None => {
                let e = v.ok(Some(0), FilmEntry::try_add_to_watchlist(c, imdb))?;
                let e = if r.is_some() { v.at(2, e.try_set_rating(c, r))? } else { e };
                e.into_data()
            }
        };
        if notes.is_some() || !tags.is_empty() {
            let any = AnyFilmEntry::from_data(data.clone());
            data = match any {
                AnyFilmEntry::Watchlist(e) => {
                    v.at(3, e.try_set_notes(c, notes).and_then(|e| e.try_set_tags(c, tags)))?.into_data()
                }
                AnyFilmEntry::Watched(e) => {
                    v.at(3, e.try_set_notes(c, notes).and_then(|e| e.try_set_tags(c, tags)))?.into_data()
                }
            };
        }
        let id = data.meta.id;
        Some(save(move |tx| {
            Box::pin(async move {
                tx.create_film_entry(&data).await?;
                Ok(Some(id))
            })
        }))
    }))
}

fn film_edit_form(cx: &Ctx<'_>, e: AnyFilmEntry, title: &str) -> StoreResult<Form> {
    let d = e.data().clone();
    let f = Form::new(format!("Edit film — {title}"), "film", false)
        .field(Field::new("Rating 1–10", Kind::Int).saved(d.my_rating.map(|r| r.to_string())))
        .field(Field::new("Notes", Kind::Long).saved(d.notes.as_ref().map(|n| n.as_str())))
        .field(Field::new("Tags", Kind::Multi).opts(tag_opts(cx)?).creates(Creates::Tag).saved(keys(&d.tags)));
    Ok(f.rules(&[("FE3", 0)]).plan(cx.clock, move |v| {
        let c = v.clock;
        let r = v.raw(0).and_then(|s| rating(s).map_err(|e| v.problem(Some(0), e)).ok().flatten());
        let notes = v.markdown(1);
        let tags = refs(v.ids(2));
        v.stop()?;
        let before = e.data().clone();
        let mut out: Vec<(&'static str, FilmEntryData)> = vec![];
        macro_rules! go {
            ($x:expr) => {{
                let mut x = $x;
                if v.changed(0) {
                    x = v.at(0, x.try_set_rating(c, r))?;
                    out.push(("set_rating", x.data().clone()));
                }
                if v.changed(1) {
                    x = v.at(1, x.try_set_notes(c, notes.clone()))?;
                    out.push(("set_notes", x.data().clone()));
                }
                if v.changed(2) {
                    x = v.at(2, x.try_set_tags(c, tags.clone()))?;
                    out.push(("set_tags", x.data().clone()));
                }
                let _ = x;
            }};
        }
        match e.clone() {
            AnyFilmEntry::Watchlist(x) => go!(x),
            AnyFilmEntry::Watched(x) => go!(x),
        }
        Some(save_steps!(before.clone(), out, before.meta.id, save_film_entry))
    }))
}
