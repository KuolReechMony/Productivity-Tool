//! Feeds: Soccer · F1 · Calendar · Films (Following and Weather
//! are in their own files).
//!
//! Soccer and F1 are fetched caches (keys in Me → Integrations), read from the
//! database so they work offline: Soccer lists this season's matches (all, the
//! favourite's, the others'), F1 this season's weekends with their stored results. Films is
//! your own list and works offline: add a film by title or IMDb id, log a viewing,
//! remove the last one, or edit the rating, notes and tags.

use std::cell::Cell as Slot;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use idazmahai_core::feeds::{
    F1Session, F1SessionKind, F1Weekend, F1WeekendStatus, FilmEntry, FilmEntryStatus, FilmKind, Match, MatchStatus,
    ResultKind, ResultRow, Season as Episodes, SeriesState, SessionResults, TrackingListKind,
};
use idazmahai_core::time::{Clock, Date, Timestamp};
use idazmahai_core::types::NonEmptyString;
use idazmahai_core::{DomainResult, Id};
use idazmahai_store::StoreResult;
use idazmahai_store::queries::{competition_names, f1_weekend_ids, match_ids, matches_with_details, team_labels};

use super::match_view::{TeamName, is_over, match_item, match_state, team_names};

use super::common::*;
use crate::action::Action;
use crate::data::Db;
use crate::feeds::call::Source;
use crate::feeds::images;
use crate::form::{Creates, Field, Form, Kind, Opt, Peers, save, split_camel};
use crate::limits::{At, Limits};
use crate::save_steps;
use crate::screen::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Which {
    Soccer,
    F1,
    Calendar,
    Films,
}

/// One Feeds sub-view.
pub struct Feeds {
    which: Which,
    /// Logging a viewing: its date, kept while asking for the rating.
    watched_on: Slot<Option<Date>>,
    /// Soccer: which matches are listed.
    filter: Slot<MatchFilter>,
}

/// Which soccer matches are listed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum MatchFilter {
    /// Every tracked match.
    All,
    /// The favourite's.
    Favourite,
    /// Every other tracked match.
    Others,
}

impl MatchFilter {
    fn next(self) -> Self {
        match self {
            Self::All => Self::Favourite,
            Self::Favourite => Self::Others,
            Self::Others => Self::All,
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::All => "all matches",
            Self::Favourite => "favourite",
            Self::Others => "other matches",
        }
    }
    fn keeps(self, m: &Match) -> bool {
        let fav = m.tracked_by.contains(&TrackingListKind::Favourite);
        match self {
            Self::All => !m.tracked_by.is_empty(),
            Self::Favourite => fav,
            Self::Others => !fav && !m.tracked_by.is_empty(),
        }
    }
}

/// Stored soccer data for this season: matches, team names, competition names, details.
pub(crate) type Season =
    (Vec<Match>, HashMap<Id, TeamName>, HashMap<Id, String>, HashMap<Id, idazmahai_core::feeds::MatchDetails>);

/// The stored matches from `from` (µs) on.
pub(crate) fn season(cx: &Ctx<'_>, from: i64) -> StoreResult<Season> {
    let (ms, teams, comps, details) = cx.db.read(async |conn| {
        let mut ms = vec![];
        for id in match_ids(conn, from).await? {
            ms.extend(idazmahai_store::feeds::get_match(conn, id).await?);
        }
        let mut details = HashMap::new();
        for id in matches_with_details(conn).await? {
            if let Some(d) = idazmahai_store::feeds::match_details(conn, id).await? {
                details.insert(id, d);
            }
        }
        Ok((ms, team_labels(conn).await?, competition_names(conn).await?, details))
    })?;
    Ok((ms, team_names(cx.db, teams), comps.into_iter().collect(), details))
}

/// The Feeds sub-views.
pub fn views() -> Vec<Box<dyn View>> {
    let v = |w| {
        Box::new(Feeds { which: w, watched_on: Slot::new(None), filter: Slot::new(MatchFilter::All) }) as Box<dyn View>
    };
    vec![
        v(Which::Soccer),
        Box::new(super::following::Following),
        v(Which::F1),
        v(Which::Calendar),
        v(Which::Films),
        Box::new(super::weather::Weather::default()),
    ]
}

/// One entry of the calendar: when, and the row.
struct Entry {
    at: Timestamp,
    item: Item,
}

/// Feeds → Calendar: every upcoming tracked match and F1 session, in order. Details are only what the provider has confirmed: kickoff or session
/// time, competition and round, venue or circuit, and the status (postponed, cancelled).
fn calendar(cx: &Ctx<'_>) -> StoreResult<Vec<Item>> {
    let c = cx.clock;
    let now = c.now();
    let from = now.as_microsecond() - 3 * 3600 * 1_000_000;
    let (ms, teams, comps, _) = season(cx, from)?;
    let ws: Vec<F1Weekend> = weekends(cx)?.into_iter().map(|(w, _)| w).collect();
    let hm = |t: Timestamp| {
        let z = t.to_zoned(c.tz());
        format!("{:02}:{:02}", z.hour(), z.minute())
    };
    let mut entries = vec![];
    for m in ms.iter().filter(|m| m.shown_under().is_some()) {
        if matches!(m.status, MatchStatus::FullTime | MatchStatus::Abandoned) {
            continue;
        }
        let base = match_item(m, &teams, &comps, None, c);
        let name = |id: &Id| teams.get(id).map_or_else(|| "?".to_string(), |t| t.name.clone());
        let what = match m.score.filter(|_| matches!(m.status, MatchStatus::Live | MatchStatus::HalfTime)) {
            Some(s) => format!("{} {}–{} {}", name(&m.home_team_id), s.home, s.away, name(&m.away_team_id)),
            None => format!("{} – {}", name(&m.home_team_id), name(&m.away_team_id)),
        };
        let time = match m.status {
            MatchStatus::Scheduled => hm(m.kickoff),
            _ => match_state(m).0,
        };
        let comp = comps.get(&m.competition_id).cloned().unwrap_or_default();
        let comp = format!("{comp}{}", m.stage.as_ref().map(|s| format!(" · {}", s.as_str())).unwrap_or_default());
        let dim = matches!(m.status, MatchStatus::Postponed | MatchStatus::Cancelled);
        entries.push(Entry {
            at: m.kickoff,
            item: Item {
                cells: vec![
                    Cell::text(""),
                    Cell::text(time).tone(base.glyph.1),
                    Cell::text(what).tone(if dim { Tone::Dim } else { Tone::Fg }),
                    Cell::text(comp).dim(),
                    Cell::text(m.venue.as_ref().map(|v| v.as_str().to_string()).unwrap_or_default()).dim(),
                ],
                status: "Soccer".into(),
                ..base
            },
        });
    }
    for w in ws.iter().filter(|w| w.status != F1WeekendStatus::Cancelled) {
        for (i, s) in w.sessions.iter().enumerate() {
            if s.end.unwrap_or(s.start).as_second() + 3600 < now.as_second() {
                continue;
            }
            let kind = split_camel(&format!("{:?}", s.kind));
            let mut d = vec![Detail::Heading(format!("{} · {kind}", w.name.as_str())), Detail::Gap];
            d.push(kv("Starts", ts(c, s.start)));
            if let Some(e) = s.end {
                d.push(kv("Ends", ts(c, e)));
            }
            d.push(kv("Round", format!("{} of the {} season", w.round, w.season)));
            d.extend(Some(place(w)).filter(|p| !p.is_empty()).map(|p| kv("Circuit", p)));
            d.push(kv("Last sync", ts(c, w.source.fetched_at)));
            let race = s.kind == idazmahai_core::feeds::F1SessionKind::Race;
            entries.push(Entry {
                at: s.start,
                item: Item {
                    id: Id(uuid::Uuid::from_u128(w.id.0.as_u128() ^ (i as u128 + 1))),
                    record: "",
                    glyph: ("◆", if race { Tone::Accent } else { Tone::Fg }),
                    cells: vec![
                        Cell::text(""),
                        Cell::text(hm(s.start)),
                        Cell::text(format!("{} · {kind}", w.name.as_str())).tone(if race {
                            Tone::Accent
                        } else {
                            Tone::Fg
                        }),
                        Cell::text(format!("F1 round {}", w.round)).dim(),
                        Cell::text(known(w.circuit.as_str())).dim(),
                    ],
                    status: "F1".into(),
                    title: format!("{} · {kind}", w.name.as_str()),
                    details: d,
                    archived: false,
                },
            });
        }
    }
    entries.sort_by_key(|e| e.at);
    let today = c.today();
    Ok(entries
        .into_iter()
        .map(|mut e| {
            let day = e.at.to_zoned(c.tz()).date();
            let label = match (day - today).get_days() {
                0 => "Today".to_string(),
                1 => "Tomorrow".to_string(),
                _ => day.strftime("%a %-d %b").to_string(),
            };
            e.item.cells[0] = Cell::keyed(label, Key::Num(e.at.as_second() as f64)).dim();
            e.item
        })
        .collect())
}

/// What the film provider said about a film.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FilmFacts {
    /// Title.
    pub title: String,
    /// Release year.
    pub year: Option<i64>,
    /// Length in minutes.
    pub minutes: Option<i64>,
    /// Genres.
    pub genres: Vec<String>,
    /// IMDb rating (0–10).
    pub imdb_rating: Option<String>,
    /// Whether it is a series.
    pub series: bool,
    /// The seasons of a series, with how many episodes each has.
    pub seasons: Vec<Episodes>,
    /// Where to watch the trailer, once it is known.
    pub trailer: Option<String>,
    /// The poster, once it is fetched.
    pub poster: Option<Arc<Path>>,
}

impl FilmFacts {
    /// How long it is, `2h 16m`; for a series, one episode.
    pub fn length(&self) -> Option<String> {
        let m = self.minutes?;
        Some(match (m / 60, m % 60) {
            (0, m) => format!("{m}m"),
            (h, 0) => format!("{h}h"),
            (h, m) => format!("{h}h {m}m"),
        })
    }
    /// How a series stands by its episodes; `None` for a film.
    pub fn state(&self, e: &FilmEntry) -> Option<SeriesState> {
        self.series.then(|| e.series_state(&self.seasons))
    }
    /// How much of each season was watched: `[10/10, 2/10, 0/10]`. Empty for a film.
    pub fn progress(&self, e: &FilmEntry) -> String {
        let done: Vec<String> =
            e.progress(&self.seasons).iter().map(|p| format!("{}/{}", p.watched, p.total)).collect();
        if done.is_empty() { String::new() } else { format!("[{}]", done.join(", ")) }
    }
    /// The trailer, or a search for it while none is known.
    pub fn trailer_link(&self) -> String {
        self.trailer.clone().unwrap_or_else(|| {
            let what = format!("{} {} trailer", self.title, self.year.map(|y| y.to_string()).unwrap_or_default());
            url::Url::parse_with_params("https://www.youtube.com/results", [("search_query", what)])
                .map(String::from)
                .unwrap_or_default()
        })
    }
}

/// The stored facts of every film, by IMDb id.
pub(crate) fn film_facts(db: &Db) -> StoreResult<HashMap<String, FilmFacts>> {
    #[derive(sqlx::FromRow)]
    struct Row {
        imdb_id: String,
        title: String,
        year: Option<i64>,
        runtime_mins: Option<i64>,
        genres: String,
        imdb_rating: Option<String>,
        kind: String,
        seasons: String,
        trailer: Option<String>,
        poster: Option<String>,
    }
    let rows: Vec<Row> = db.read(async |c| {
        Ok(sqlx::query_as(
            "SELECT imdb_id, title, year, runtime_mins, genres, imdb_rating, kind, seasons, trailer, poster FROM films",
        )
        .fetch_all(c)
        .await?)
    })?;
    Ok(rows
        .into_iter()
        .map(|r| {
            let facts = FilmFacts {
                title: r.title,
                year: r.year,
                minutes: r.runtime_mins,
                // The table only takes valid JSON; anything but such a list reads as none.
                genres: serde_json::from_str(&r.genres).unwrap_or_default(),
                imdb_rating: r.imdb_rating,
                series: r.kind == FilmKind::Series.as_str(),
                seasons: serde_json::from_str(&r.seasons).unwrap_or_default(),
                trailer: r.trailer,
                poster: r.poster.and_then(|u| images::find(db, &u)),
            };
            (r.imdb_id, facts)
        })
        .collect())
}

/// The film entry `id` with what is known about the film (`None` until it is fetched).
pub fn film_card(db: &Db, id: Id) -> StoreResult<Option<(FilmEntry, Option<FilmFacts>)>> {
    let Some(e) = db.get::<FilmEntry>(id)? else { return Ok(None) };
    let facts = film_facts(db)?.remove(e.imdb_id.as_str());
    Ok(Some((e, facts)))
}

/// The race weekend `id` with its stored results.
pub fn weekend_card(db: &Db, id: Id) -> StoreResult<Option<(F1Weekend, Vec<SessionResults>)>> {
    db.read(async |c| {
        let Some(w) = idazmahai_store::feeds::get_f1_weekend(c, id).await? else { return Ok(None) };
        let r = idazmahai_store::feeds::session_results(c, id).await?;
        Ok(Some((w, r)))
    })
}

/// The race's results: the classification, or the order at the flag until there is one.
pub fn race_results(results: &[SessionResults]) -> Option<&SessionResults> {
    [ResultKind::Classification, ResultKind::FinishOrder]
        .iter()
        .find_map(|k| results.iter().find(|r| r.session == F1SessionKind::Race && r.kind == *k && !r.rows.is_empty()))
}

/// The points of a line of `session`: what was given for it once that is known, else the usual
/// scale, which is too much for a race that was cut short.
pub fn points(session: F1SessionKind, r: &ResultRow) -> rust_decimal::Decimal {
    let usual = || r.position.filter(|_| !r.dnf).map_or(0, |p| f1_points(session, p)).into();
    r.points.map_or_else(usual, |p| p.normalize())
}

/// Points for finishing at `position` in a full race: the top ten, or the top eight of a sprint.
fn f1_points(session: F1SessionKind, position: u8) -> u8 {
    let scale: &[u8] = match session {
        F1SessionKind::Race => &[25, 18, 15, 12, 10, 8, 6, 4, 2, 1],
        F1SessionKind::Sprint => &[8, 7, 6, 5, 4, 3, 2, 1],
        _ => &[],
    };
    usize::from(position).checked_sub(1).and_then(|i| scale.get(i)).copied().unwrap_or(0)
}

/// When the feeds `sources` last fetched without an error.
pub fn updated(db: &Db, sources: &[Source]) -> Option<Timestamp> {
    crate::feeds::jobs::jobs(db)
        .iter()
        .filter(|j| j.consecutive_failures == 0)
        .filter(|j| crate::feeds::jobs::source_of(j.name.as_str()).is_some_and(|s| sources.contains(&s)))
        .filter_map(|j| j.last_run_at)
        .max()
}

const NO_PROVIDER: &str = "no matches yet: set the BigBallsData Soccer key in Me → Integrations, then sync (the teams are built in: see Following)";

/// Every stored race weekend with its results.
pub(crate) fn weekends(cx: &Ctx<'_>) -> StoreResult<Vec<(F1Weekend, Vec<SessionResults>)>> {
    cx.db.read(async |conn| {
        let mut ws = vec![];
        for id in f1_weekend_ids(conn).await? {
            if let Some(w) = idazmahai_store::feeds::get_f1_weekend(conn, id).await? {
                let r = idazmahai_store::feeds::session_results(conn, id).await?;
                ws.push((w, r));
            }
        }
        Ok(ws)
    })
}

/// A session's results as lines: `1  Max Verstappen  Red Bull  +0.000`.
fn result_lines(r: &SessionResults, race: bool) -> Vec<Detail> {
    r.rows
        .iter()
        .map(|x| {
            let pos = x.position.map_or("–".to_string(), |p| p.to_string());
            let extra = if x.dnf {
                "DNF".to_string()
            } else if race {
                match (x.position, x.gap_seconds) {
                    (Some(1), _) => x.laps.map(|l| format!("{l} laps")).unwrap_or_default(),
                    (_, Some(g)) => format!("+{g}s"),
                    _ => String::new(),
                }
            } else {
                x.best_lap_seconds.map(lap).unwrap_or_default()
            };
            let tone = if x.position == Some(1) { Tone::Accent } else { Tone::Fg };
            Detail::Spans(vec![
                (format!("{pos:>3}  "), Tone::Dim, false),
                (format!("{:<22}", x.driver), tone, x.position == Some(1)),
                (format!("{:<16}", x.team.clone().unwrap_or_default()), Tone::Dim, false),
                (extra, if x.dnf { Tone::Error } else { Tone::Fg }, false),
            ])
        })
        .collect()
}

/// `83.456` seconds as `1:23.456`.
pub fn lap(s: rust_decimal::Decimal) -> String {
    let total = s.round_dp(3);
    let mins = (total / rust_decimal::Decimal::from(60)).trunc();
    let rest = total - mins * rust_decimal::Decimal::from(60);
    if mins.is_zero() { format!("{rest:.3}") } else { format!("{mins}:{:06.3}", rest) }
}

/// What the provider said, or nothing where it didn't know (stored as `?`).
fn known(s: &str) -> &str {
    if s == "?" { "" } else { s }
}

/// The track and the country of a weekend, as far as they are known. A provider without the
/// track gives the race's own name instead, which says nothing.
pub fn place(w: &F1Weekend) -> String {
    let parts = [w.circuit.as_str(), w.country.as_str()].map(known);
    parts.into_iter().filter(|p| !p.is_empty() && *p != w.name.as_str()).collect::<Vec<_>>().join(", ")
}

/// The F1 weekend's details: sessions, then the stored results of each (**F1-2**), the race's
/// classification and finish order first.
fn weekend_details(w: &F1Weekend, results: &[SessionResults], c: &dyn Clock) -> Vec<Detail> {
    let mut d = vec![Detail::Heading(format!("{} {}", w.season, w.name.as_str())), Detail::Gap];
    d.extend(Some(place(w)).filter(|p| !p.is_empty()).map(|p| kv("Circuit", p)));
    d.push(kv("Status", format!("{:?}", w.status)));
    d.push(Detail::Gap);
    d.push(Detail::Heading("Sessions (your time)".into()));
    let label = |s: &F1Session| split_camel(&format!("{:?}", s.kind));
    d.push(Detail::Text(
        w.sessions.iter().map(|s| format!("{:<18} {}", label(s), ts(c, s.start))).collect::<Vec<_>>().join("\n"),
    ));
    let get =
        |s: F1SessionKind, k: ResultKind| results.iter().find(|r| r.session == s && r.kind == k && !r.rows.is_empty());
    let mut block = |title: String, r: &SessionResults, race: bool| {
        d.push(Detail::Gap);
        d.push(Detail::Spans(vec![
            (title, Tone::Fg, true),
            (format!("  fetched {}", ts(c, r.fetched_at)), Tone::Dim, false),
        ]));
        d.extend(result_lines(r, race));
    };
    if let Some(r) = get(F1SessionKind::Race, ResultKind::Classification) {
        block("Race · final classification".into(), r, true);
    }
    if let Some(r) = get(F1SessionKind::Race, ResultKind::FinishOrder) {
        block("Race · finish order".into(), r, true);
    }
    for s in w.sessions.iter().rev().filter(|s| s.kind != F1SessionKind::Race) {
        if let Some(r) = get(s.kind, ResultKind::Session) {
            block(label(s), r, s.kind == F1SessionKind::Sprint);
        }
    }
    d
}

/// The columns of [`film_item`] that say what can be done with a film.
const EPISODES_COL: usize = 4;
const TIMES_COL: usize = 10;

fn film_item(e: &FilmEntry, facts: Option<&FilmFacts>, n: &Names, c: &dyn Clock) -> Item {
    let watched = e.status == FilmEntryStatus::Watched;
    let series = facts.and_then(|f| f.state(e));
    let (state, done) = match series {
        Some(s) => (s.label(), s == SeriesState::Watched),
        None => (e.status.label(), watched),
    };
    let progress = facts.map(|f| f.progress(e)).unwrap_or_default();
    // A rating is of a viewing, so it doesn't count while there is none.
    let my_rating = e.my_rating.filter(|_| watched);
    let title = facts.map_or_else(|| e.imdb_id.as_str().to_string(), |f| f.title.clone());
    let dash = |text: Option<String>, key: Key| match text {
        Some(t) => Cell::keyed(t, key),
        None => Cell::keyed("—", Key::None).dim(),
    };
    let num = |x: Option<i64>| x.map_or(Key::None, |x| Key::Num(x as f64));
    let minutes = facts.and_then(|f| f.minutes);
    let last = e.viewings.last().map(|v| v.on);
    let imdb = facts.and_then(|f| f.imdb_rating.clone());
    let genres = facts.map(|f| f.genres.join(", ")).unwrap_or_default();
    let mut d = vec![Detail::Heading(title.clone()), Detail::Gap];
    d.push(kv("IMDb", format!("https://www.imdb.com/title/{}/", e.imdb_id.as_str())));
    match facts {
        None => d.push(Detail::Kv("Details".into(), "title, year and length come from OMDb".into(), Tone::Dim)),
        Some(f) => {
            d.extend(f.year.map(|y| kv("Year", y.to_string())));
            d.extend(f.length().map(|l| kv(if f.series { "Episode length" } else { "Length" }, l)));
            d.extend(e.progress(&f.seasons).iter().map(|p| {
                Detail::Kv(
                    format!("Season {}", p.season),
                    format!("{} / {}", p.watched, p.total),
                    if p.watched >= p.total { Tone::Ok } else { Tone::Fg },
                )
            }));
            d.extend((!genres.is_empty()).then(|| kv("Genres", genres.clone())));
            d.extend(imdb.as_ref().map(|r| kv("IMDb rating", format!("{r} / 10"))));
            d.push(kv("Trailer", f.trailer_link()));
        }
    }
    d.push(kv("Added", ts(c, e.added_at)));
    if let Some(r) = my_rating {
        d.push(kv("My rating", format!("{r} / 10")));
    }
    if !e.viewings.is_empty() {
        d.push(Detail::Gap);
        d.push(Detail::Heading("Viewings".into()));
        d.extend(
            e.viewings
                .iter()
                .rev()
                .map(|v| Detail::Kv(v.on.to_string(), v.rating.map_or("—".into(), |r| format!("{r} / 10")), Tone::Fg)),
        );
    }
    d.push(n.attached("Tags", &e.tags));
    if let Some(x) = &e.notes {
        d.push(Detail::Gap);
        d.push(Detail::Markdown(x.as_str().into()));
    }
    let tone = if done { Tone::Ok } else { Tone::Accent };
    Item {
        id: e.meta.id,
        record: "FilmEntry",
        glyph: (if done { "✓" } else { "◌" }, tone),
        cells: vec![
            Cell::text(title.clone()),
            Cell::text(state).tone(tone),
            dash(facts.and_then(|f| f.year).map(|y| y.to_string()), num(facts.and_then(|f| f.year))).dim(),
            dash(facts.and_then(FilmFacts::length), num(minutes)).dim(),
            Cell::text(progress),
            dash(my_rating.map(|r| format!("{r}/10")), num(my_rating.map(i64::from))),
            dash(last.map(|d| d.to_string()), last.map_or(Key::None, date_key)).dim(),
            Cell::text(genres).dim(),
            dash(imdb.clone(), imdb.and_then(|r| r.parse().ok()).map_or(Key::None, Key::Num)).dim(),
            when(c, Some(e.added_at)),
            Cell::keyed(e.viewings.len().to_string(), Key::Num(e.viewings.len() as f64)).dim(),
            Cell::text(n.list(&e.tags)).dim(),
        ],
        status: state.into(),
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
            Which::Calendar => "Calendar",
            Which::Films => "Films",
        }
    }
    fn columns(&self) -> Vec<Col> {
        match self.which {
            Which::Soccer => vec![
                always("Time", W::Fixed(16)).about("Kickoff in your time; only the day once a match is over"),
                always("Home", W::Flex(10)).about("The home team"),
                always("Score", W::Fixed(5)).about("The score, live or final"),
                always("Away", W::Flex(10)).about("The away team"),
                on("Status", W::Fixed(9)).badge().about("Upcoming, the minute while it is live, or FT when it is over"),
                on("Competition", W::Flex(10)).about("The league, cup or tournament"),
                off("List", W::Fixed(9)).about("The followed list the match is shown for"),
                off("Venue", W::Flex(10)).about("The stadium, when the provider names it"),
            ],
            Which::F1 => vec![
                always("Round", W::Fixed(5)).about("The round of the season"),
                always("Grand Prix", W::Flex(14)).about("The race weekend"),
                always("Race date", W::Fixed(10)).about("The day of the race, in your time"),
                on("Winner", W::Flex(10)).about("Who won the race"),
                off("Circuit", W::Flex(12)).about("The track"),
                off("Country", W::Fixed(14)).about("Where the track is"),
            ],
            Which::Calendar => vec![
                always("Day", W::Fixed(10)).about("The day, in your time"),
                always("Time", W::Fixed(9)).about("When it starts, or the minute of a live match"),
                always("What", W::Flex(18)).about("The match, or the race weekend and its session"),
                on("Competition", W::Flex(12)).about("The competition and its round"),
                off("Where", W::Flex(12)).about("The stadium or the track"),
            ],
            Which::Films => vec![
                always("Title", W::Flex(16)).about("The film's title, from OMDb"),
                always("Status", W::Fixed(9)).badge().about("To watch, Watching (a series), or Watched"),
                on("Year", W::Fixed(4)).number().about("The year it came out"),
                on("Length", W::Fixed(7)).number().about("How long it is; for a series, one episode"),
                on("Episodes", W::Flex(10)).about("Of a series: how many episodes of each season you have watched"),
                on("My rating", W::Fixed(9)).number().about("Your rating from 1 to 10, once you have watched it"),
                on("Last watched", W::Fixed(12)).number().about("The day of your last viewing"),
                off("Genres", W::Flex(12)).about("Its genres, from OMDb"),
                off("IMDb rating", W::Fixed(11)).number().about("Its rating on IMDb, from OMDb"),
                off("Added", W::Fixed(16)).number().about("When you added it to the list"),
                off("Times watched", W::Fixed(13)).number().about("How many viewings you logged"),
                off("Tags", W::Flex(10)).about("The tags on it"),
            ],
        }
    }
    fn load(&self, cx: &Ctx<'_>, archived: bool) -> StoreResult<Vec<Item>> {
        let c = cx.clock;
        match self.which {
            Which::Soccer => {
                // This season's matches, live and coming first, then the finished ones, latest first.
                let from = crate::feeds::jobs::season_start(cx.db).as_microsecond();
                let (ms, teams, comps, details) = season(cx, from)?;
                let f = self.filter.get();
                let mut ms: Vec<&Match> = ms.iter().filter(|m| f.keeps(m)).collect();
                ms.sort_by_key(|m| {
                    let t = m.kickoff.as_second();
                    if is_over(m.status) { (1, -t) } else { (0, t) }
                });
                Ok(ms.iter().map(|m| match_item(m, &teams, &comps, details.get(&m.id), c)).collect())
            }
            Which::F1 => {
                let ws = weekends(cx)?;
                let now = c.now();
                let year = c.today().year();
                Ok(ws
                    .iter()
                    .filter(|(w, _)| i32::from(w.season) == i32::from(year))
                    .map(|(w, results)| {
                        let race = w.sessions.iter().find(|s| s.kind == F1SessionKind::Race);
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
                        let winner = race_results(results)
                            .and_then(|r| r.rows.first())
                            .map(|x| x.driver.clone())
                            .unwrap_or_default();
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
                                    race.map(|r| r.start.to_zoned(c.tz()).date().to_string()).unwrap_or_default(),
                                    Key::Num(race.map_or(0.0, |r| r.start.as_second() as f64)),
                                ),
                                Cell::text(winner),
                                Cell::text(known(w.circuit.as_str())).dim(),
                                Cell::text(known(w.country.as_str())).dim(),
                            ],
                            status: format!("{:?}", w.status),
                            title: w.name.as_str().into(),
                            details: weekend_details(w, results, c),
                            archived: false,
                        }
                    })
                    .collect())
            }
            Which::Calendar => calendar(cx),
            Which::Films => {
                let n = Names::load(cx)?;
                let facts = film_facts(cx.db)?;
                // What is still to watch first (the newest first), then the latest watched.
                let mut v = all::<FilmEntry>(cx, archived)?;
                v.sort_by_key(|e| {
                    let last = e.viewings.last().map(|x| x.on);
                    (last.is_some(), std::cmp::Reverse((last, e.added_at)))
                });
                Ok(v.iter().map(|e| film_item(e, facts.get(e.imdb_id.as_str()), &n, c)).collect())
            }
        }
    }
    fn actions(&self) -> Vec<(Action, &'static str)> {
        match self.which {
            Which::Films => vec![
                (Action::LogWatched, "watched it"),
                (Action::PickEpisodes, "episodes"),
                (Action::OpenTrailer, "trailer"),
                (Action::Edit, "edit"),
                (Action::RemoveLastViewing, "remove last viewing"),
                (Action::New, "add film"),
                (Action::Sync, "sync"),
            ],
            Which::Calendar => vec![(Action::Filter, "soccer or F1 only"), (Action::Sync, "sync")],
            Which::Soccer => vec![(Action::CycleMatches, "all / favourite / others"), (Action::Sync, "sync")],
            _ => vec![(Action::Sync, "sync")],
        }
    }
    fn actions_for(&self, it: Option<&Item>) -> Vec<(Action, &'static str)> {
        let mut v = self.actions();
        if self.which == Which::Films {
            let cell = |i: usize| it.and_then(|x| x.cells.get(i)).map_or("", |c| c.text.as_str());
            let watched = !matches!(cell(TIMES_COL), "" | "0");
            v.retain(|(a, _)| match a {
                Action::LogWatched | Action::Edit | Action::OpenTrailer => it.is_some(),
                Action::PickEpisodes => !cell(EPISODES_COL).is_empty(),
                Action::RemoveLastViewing => watched,
                _ => true,
            });
            for (a, label) in &mut v {
                if *a == Action::LogWatched && watched {
                    *label = "watched again";
                }
            }
        }
        v
    }
    fn empty(&self) -> &'static str {
        match self.which {
            Which::Films => "no films yet: add one by title (needs an OMDb key), IMDb id or link",
            Which::F1 => "no F1 calendar yet: set the BigBallsData F1 key in Me → Integrations, then sync",
            Which::Calendar => "nothing coming up: set the Soccer or F1 key in Me → Integrations, then sync",
            _ => NO_PROVIDER,
        }
    }
    fn lifecycle(&self) -> bool {
        self.which == Which::Films
    }
    fn title_extra(&self) -> Option<String> {
        (self.which == Which::Soccer).then(|| self.filter.get().label().to_string())
    }
    fn new_form(&self, cx: &Ctx<'_>) -> StoreResult<Option<Form>> {
        if self.which == Which::Films { film_new_form(cx).map(Some) } else { Ok(None) }
    }
    fn created(&self, cx: &Ctx<'_>, id: Id) -> Option<String> {
        if self.which != Which::Films {
            return None;
        }
        let film = get::<FilmEntry>(cx, id).ok().flatten()?;
        use crate::feeds::jobs;
        let Some(net) = cx.net.filter(|_| jobs::ready(cx.db, Source::Films)) else {
            return Some("title and year appear once OMDb is set up".into());
        };
        if let Some(w) = cx.worker {
            w.run(Some(Source::Films));
            return Some("fetching its title and year".into());
        }
        let r = jobs::fetch_film(cx.db, net, "films.details", film.imdb_id.as_str());
        r.err().map(|e| format!("details later: {e}"))
    }
    fn edit_form(&self, cx: &Ctx<'_>, it: &Item) -> StoreResult<Option<Form>> {
        if !self.lifecycle() {
            return Ok(None);
        }
        let id = it.id;
        film_edit_form(cx, cx.db.peek(async |tx| tx.load_film_entry(id).await)?, &it.title).map(Some)
    }
    fn act(&self, cx: &Ctx<'_>, action: Action, it: Option<&Item>) -> Act {
        match action {
            Action::Sync => {
                let src = match self.which {
                    Which::Soccer => Source::Soccer,
                    Which::F1 => Source::F1,
                    // The calendar shows both sports, so it refreshes both.
                    Which::Calendar => return Act::Sync(None),
                    Which::Films => Source::Films,
                };
                return Act::Sync(Some(src));
            }
            Action::CycleMatches if self.which == Which::Soccer => {
                let f = self.filter.get().next();
                self.filter.set(f);
                return Act::Ok(format!("showing {}", f.label()));
            }
            _ => {}
        }
        let (Some(it), true) = (it, self.lifecycle()) else { return Act::Unhandled };
        let c = cx.clock;
        match action {
            Action::LogWatched => {
                let l = Limits::any().not_future(At::Today);
                Act::Ask(Ask::new("watched on", Kind::Date, "watched").prefill(c.today().to_string()).limits(l))
            }
            Action::RemoveLastViewing => film_step(cx, it.id, "remove_last_viewing", |e| e.try_remove_last_viewing(c)),
            _ => Act::Unhandled,
        }
    }
    fn answer(&self, cx: &Ctx<'_>, tag: &'static str, it: Option<&Item>, text: &str) -> Act {
        let Some(it) = it else { return Act::Unhandled };
        let c = cx.clock;
        match tag {
            "watched" => match crate::input::parse_date(text, c.now_civil()) {
                Ok(d) if d > c.today() => Act::Err("can't be in the future".into()),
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
                let seasons = match film_card(cx.db, it.id) {
                    Ok(card) => card.and_then(|(_, f)| f).map(|f| f.seasons).unwrap_or_default(),
                    Err(e) => return Act::Err(e.to_string()),
                };
                film_step(cx, it.id, "log_watched", |e| match seasons.is_empty() {
                    true => e.try_log_watched(c, on, rating),
                    false => e.try_log_series_watched(c, &seasons, on, rating),
                })
            }
            _ => Act::Unhandled,
        }
    }
}

/// The IMDb id in `text`: the id itself or an imdb.com link.
pub fn imdb_id(text: &str) -> Option<&str> {
    let t = text.trim();
    let id = t.split(['/', '?']).find(|p| p.starts_with("tt")).unwrap_or(t);
    idazmahai_core::feeds::is_imdb_id(id).then_some(id)
}

/// The fields of the form for a new film, for an interface that arranges them itself.
pub mod film_field {
    /// What to add: an IMDb id or link, or a chosen search result.
    pub const FILM: usize = 0;
    /// To watch, or watched.
    pub const STATUS: usize = 1;
    /// The day of the viewing (only when watched).
    pub const ON: usize = 2;
    /// Its rating (only when watched).
    pub const RATING: usize = 3;
    /// Notes.
    pub const NOTES: usize = 4;
    /// Tags.
    pub const TAGS: usize = 5;
}
use film_field::*;

/// The form for adding a film, to watch or already watched. The date and rating belong to a
/// viewing, so they count only when the status is Watched.
fn film_new_form(cx: &Ctx<'_>) -> StoreResult<Form> {
    let have: HashSet<String> =
        all::<FilmEntry>(cx, true)?.into_iter().map(|e| e.imdb_id.as_str().to_string()).collect();
    let statuses = FilmEntryStatus::ALL.iter().map(|s| Opt::new(s.as_str(), s.label())).collect();
    let mut film = Field::new("Title, IMDb ID or link", Kind::Text).req();
    film.film_search = true;
    let f = Form::new("New film", "film", true)
        .field(film)
        .field(Field::new("Status", Kind::Choice).req().opts(statuses).prefill(FilmEntryStatus::Watchlist.as_str()))
        .field(Field::new("Watched on", Kind::Date).req().prefill(cx.clock.today().to_string()))
        .field(Field::new("My rating (1–10)", Kind::Int))
        .field(Field::new("Notes", Kind::Long))
        .field(Field::new("Tags", Kind::Multi).opts(tag_opts(cx)?).creates(Creates::Tag));
    let watched = |p: &Peers<'_>| p.choice(STATUS) == Some(FilmEntryStatus::Watched.as_str());
    let f = f.limit(ON, |_| Limits::any().not_future(At::Today)).show_if(ON, watched).show_if(RATING, watched);
    Ok(f.rules(&[("FE1", FILM), ("FE2", ON), ("FE3", RATING)]).plan(cx.clock, move |v| {
        let c = v.clock;
        let id = v.raw(FILM).and_then(|t| {
            let id = imdb_id(t);
            match id {
                None => v.problem(Some(FILM), "pick a film from the search, or give its IMDb id or link"),
                Some(i) if have.contains(i) => v.problem(Some(FILM), "this film is already in your list"),
                _ => {}
            }
            id
        });
        let watched = v.choice_as(STATUS, FilmEntryStatus::parse)? == FilmEntryStatus::Watched;
        let (mut on, mut stars) = (None, None);
        if watched {
            on = v.date(ON);
            stars = v.raw(RATING).and_then(|s| rating(s).map_err(|e| v.problem(Some(RATING), e)).ok().flatten());
        }
        let notes = v.markdown(NOTES);
        let tags = refs(v.ids(TAGS));
        v.stop()?;
        let id = v.ok(Some(FILM), NonEmptyString::parse(id?))?;
        let mut e = match on {
            Some(on) => v.ok(None, FilmEntry::try_new_watched(c, id, on, stars))?,
            None => v.ok(None, FilmEntry::try_new(c, id))?,
        };
        e.notes = notes;
        e.tags = tags;
        let id = e.meta.id;
        Some(save(move |tx| {
            Box::pin(async move {
                tx.create_film_entry(&e).await?;
                Ok(Some(id))
            })
        }))
    }))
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

fn film_step(cx: &Ctx<'_>, id: Id, action: &'static str, f: impl FnOnce(FilmEntry) -> DomainResult<FilmEntry>) -> Act {
    let r = cx.db.write(async |tx| {
        let before = tx.load_film_entry(id).await?;
        let after = f(before.clone())?;
        tx.save_film_entry(action, &before, &after).await
    });
    Act::from(r, action.replace('_', " "))
}

/// Saves which episodes of a season were watched.
pub(crate) fn set_episodes(cx: &Ctx<'_>, id: Id, season: u16, watched: &[u16]) -> Result<(), String> {
    let seasons = film_card(cx.db, id).map_err(|e| e.to_string())?.and_then(|(_, f)| f).map(|f| f.seasons);
    let act = film_step(cx, id, "set_episodes", |e| {
        e.try_set_season(cx.clock, &seasons.unwrap_or_default(), season, watched)
    });
    match act {
        Act::Err(e) => Err(e),
        _ => Ok(()),
    }
}

fn film_edit_form(cx: &Ctx<'_>, d: FilmEntry, title: &str) -> StoreResult<Form> {
    // A film that isn't watched has nothing to rate. A rating it still has from a removed viewing
    // is left alone.
    let watched = d.status == FilmEntryStatus::Watched;
    let f = Form::new(format!("Edit film — {title}"), "film", false)
        .field(Field::new("My rating (1–10)", Kind::Int).saved(d.my_rating.filter(|_| watched).map(|r| r.to_string())))
        .field(Field::new("Notes", Kind::Long).saved(d.notes.as_ref().map(|n| n.as_str())))
        .field(Field::new("Tags", Kind::Multi).opts(tag_opts(cx)?).creates(Creates::Tag).saved(keys(&d.tags)))
        .show_if(0, move |_| watched);
    Ok(f.rules(&[("FE3", 0)]).plan(cx.clock, move |v| {
        let c = v.clock;
        let r = v.raw(0).and_then(|s| rating(s).map_err(|e| v.problem(Some(0), e)).ok().flatten());
        let notes = v.markdown(1);
        let tags = refs(v.ids(2));
        v.stop()?;
        let mut x = d.clone();
        let mut out = vec![];
        if v.changed(0) {
            x = v.at(0, x.try_set_rating(c, r))?;
            out.push(("set_rating", x.clone()));
        }
        if v.changed(1) {
            x = v.at(1, x.try_set_notes(c, notes))?;
            out.push(("set_notes", x.clone()));
        }
        if v.changed(2) {
            x = v.at(2, x.try_set_tags(c, tags))?;
            out.push(("set_tags", x));
        }
        Some(save_steps!(d.clone(), out, d.meta.id, save_film_entry))
    }))
}
