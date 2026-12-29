//! Feeds: Soccer · F1 · Watchlist · Watched (Following and Weather
//! are in their own files).
//!
//! Soccer and F1 are fetched caches (keys in Me → Integrations), read from the
//! database so they work offline: Soccer lists this season's matches (all, the
//! favourite's, the others'), F1 this season's weekends with their stored results. The film
//! lists are your own records and work offline: add a film by title or IMDb id, log a viewing,
//! remove the last one, or edit the rating, notes and tags.

use std::cell::Cell as Slot;
use std::collections::HashMap;

use idazmahai_core::feeds::{
    AnyFilmEntry, F1Session, F1SessionKind, F1Weekend, F1WeekendStatus, FilmEntry, FilmEntryData, FilmEntryStatus,
    Match, MatchStatus, ResultKind, SessionResults, TrackingListKind, Watched,
};
use idazmahai_core::time::{Clock, Date, Timestamp};
use idazmahai_core::types::NonEmptyString;
use idazmahai_core::{DomainError, DomainResult, Id};
use idazmahai_store::StoreResult;
use idazmahai_store::queries::{
    competition_names, f1_weekend_ids, film_titles, match_ids, matches_with_details, team_short_names,
};

use super::match_view::{TeamName, is_over, match_item, team_names};

use super::common::*;
use crate::action::Action;
use crate::form::{Creates, Field, Form, Kind, split_camel};
use crate::save_steps;
use crate::screen::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Which {
    Soccer,
    F1,
    Calendar,
    Watchlist,
    Watched,
}

/// One Feeds sub-view.
pub struct Feeds {
    which: Which,
    /// Logging a viewing: its date, kept while asking for the rating.
    watched_on: Slot<Option<Date>>,
    /// Film search results offered in the picker.
    hits: std::cell::RefCell<Vec<crate::feeds::omdb::Hit>>,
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
type Season =
    (Vec<Match>, HashMap<Id, TeamName>, HashMap<Id, String>, HashMap<Id, idazmahai_core::feeds::MatchDetails>);

fn season(cx: &Ctx<'_>, from: i64) -> StoreResult<Season> {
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
        Ok((ms, team_short_names(conn).await?, competition_names(conn).await?, details))
    })?;
    Ok((ms, team_names(teams), comps.into_iter().collect(), details))
}

/// The Feeds sub-views.
pub fn views() -> Vec<Box<dyn View>> {
    let v = |w| {
        Box::new(Feeds {
            which: w,
            watched_on: Slot::new(None),
            hits: Default::default(),
            filter: Slot::new(MatchFilter::All),
        }) as Box<dyn View>
    };
    vec![
        v(Which::Soccer),
        Box::new(super::following::Following),
        v(Which::F1),
        v(Which::Calendar),
        v(Which::Watchlist),
        v(Which::Watched),
        Box::new(super::weather::Weather::default()),
    ]
}

/// One entry of the calendar: when, the row, and its day.
struct Entry {
    at: Timestamp,
    item: Item,
}

/// Feeds → Calendar: every upcoming tracked match and F1 session, by day (the day is written on
/// each day's first row). Details are only what the provider has confirmed: kickoff or session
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
            MatchStatus::Live => m.minute.map(|x| format!("{x}'")).unwrap_or_else(|| "LIVE".into()),
            MatchStatus::HalfTime => "HT".into(),
            MatchStatus::Postponed => "PP".into(),
            MatchStatus::Cancelled => "CANC".into(),
            _ => hm(m.kickoff),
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
            d.push(kv("Circuit", format!("{}, {}", w.circuit.as_str(), w.country.as_str())));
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
                        Cell::text(w.circuit.as_str()).dim(),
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
    let mut last_day = None;
    Ok(entries
        .into_iter()
        .map(|mut e| {
            let day = e.at.to_zoned(c.tz()).date();
            if last_day != Some(day) {
                let today = c.today();
                let label = match (day - today).get_days() {
                    0 => "Today".to_string(),
                    1 => "Tomorrow".to_string(),
                    _ => day.strftime("%a %-d %b").to_string(),
                };
                e.item.cells[0] = Cell::keyed(label, Key::Num(e.at.as_second() as f64)).tone(Tone::Accent);
                last_day = Some(day);
            } else {
                e.item.cells[0] = Cell::keyed("", Key::Num(e.at.as_second() as f64));
            }
            e
        })
        .map(|e| e.item)
        .collect())
}

/// A cached film: IMDb id, title, year, runtime in minutes.
type FilmRow = (String, String, Option<i64>, Option<i64>);

const NO_PROVIDER: &str = "no matches yet: set the BigBallsData Soccer key in Me → Integrations, then sync (the teams are built in: see Following)";

fn weekends(cx: &Ctx<'_>) -> StoreResult<Vec<(F1Weekend, Vec<SessionResults>)>> {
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
fn lap(s: rust_decimal::Decimal) -> String {
    let total = s.round_dp(3);
    let mins = (total / rust_decimal::Decimal::from(60)).trunc();
    let rest = total - mins * rust_decimal::Decimal::from(60);
    if mins.is_zero() { format!("{rest:.3}") } else { format!("{mins}:{:06.3}", rest) }
}

/// The F1 weekend's details: sessions, then the stored results of each (**F1-2**), the race's
/// classification and finish order first.
fn weekend_details(w: &F1Weekend, results: &[SessionResults], c: &dyn Clock) -> Vec<Detail> {
    let mut d =
        vec![Detail::Heading(format!("{} {} — {}", w.season, w.name.as_str(), w.country.as_str())), Detail::Gap];
    d.push(kv("Circuit", w.circuit.as_str()));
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
            Which::Calendar => "Calendar",
            Which::Watchlist => "Watchlist",
            Which::Watched => "Watched",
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
                col("WINNER", W::Flex(10), 60),
                col("CIRCUIT", W::Fixed(18), 90),
            ],
            Which::Calendar => vec![
                col("DAY", W::Fixed(10), 0),
                col("TIME", W::Fixed(5), 0),
                col("WHAT", W::Flex(18), 0),
                col("COMPETITION", W::Flex(14), 70),
                col("WHERE", W::Flex(12), 110),
            ],
            Which::Watchlist | Which::Watched => vec![
                col("TITLE", W::Flex(16), 0),
                col("YEAR", W::Fixed(4), 50),
                col("TIME", W::Fixed(5), 70),
                col("MINE", W::Fixed(5), 0),
                col(if self.which == Which::Watched { "WATCHED" } else { "ADDED" }, W::Fixed(10), 60),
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
                        let winner = [ResultKind::Classification, ResultKind::FinishOrder]
                            .iter()
                            .find_map(|k| {
                                results
                                    .iter()
                                    .find(|r| r.session == F1SessionKind::Race && r.kind == *k && !r.rows.is_empty())
                            })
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
                                    race.map(|r| ts(c, r.start)).unwrap_or_default(),
                                    Key::Num(race.map_or(0.0, |r| r.start.as_second() as f64)),
                                ),
                                Cell::text(winner),
                                Cell::text(w.circuit.as_str()).dim(),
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
        }
    }
    fn actions(&self) -> Vec<(Action, &'static str)> {
        match self.which {
            Which::Watchlist => {
                vec![(Action::New, "add film"), (Action::LogWatched, "watched it"), (Action::Sync, "sync")]
            }
            Which::Watched => {
                vec![
                    (Action::New, "add film"),
                    (Action::LogWatched, "watched again"),
                    (Action::RemoveLastViewing, "remove last viewing"),
                    (Action::Sync, "sync"),
                ]
            }
            Which::Calendar => vec![(Action::Filter, "soccer or F1 only"), (Action::Sync, "sync")],
            Which::Soccer => vec![(Action::CycleMatches, "all / favourite / others"), (Action::Sync, "sync")],
            _ => vec![(Action::Sync, "sync")],
        }
    }
    fn empty(&self) -> &'static str {
        match self.which {
            Which::Watchlist => "watchlist empty: add a film by title (needs an OMDb key) or IMDb id",
            Which::Watched => "nothing watched yet: log a viewing of a watchlist film, or add one here",
            Which::F1 => "no F1 calendar yet: set the BigBallsData F1 key in Me → Integrations, then sync",
            Which::Calendar => "nothing coming up: set the Soccer or F1 key in Me → Integrations, then sync",
            _ => NO_PROVIDER,
        }
    }
    fn lifecycle(&self) -> bool {
        matches!(self.which, Which::Watchlist | Which::Watched)
    }
    fn title_extra(&self) -> Option<String> {
        (self.which == Which::Soccer).then(|| self.filter.get().label().to_string())
    }
    fn new_form(&self, _cx: &Ctx<'_>) -> StoreResult<Option<Form>> {
        // New asks for a title or IMDb id instead (see `act`).
        Ok(None)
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
                use crate::feeds::call::Source;
                let src = match self.which {
                    Which::Soccer => Source::Soccer,
                    Which::F1 => Source::F1,
                    // The calendar shows both sports, so it refreshes both.
                    Which::Calendar => return Act::Sync(None),
                    Which::Watchlist | Which::Watched => Source::Films,
                };
                return Act::Sync(Some(src));
            }
            Action::CycleMatches if self.which == Which::Soccer => {
                let f = self.filter.get().next();
                self.filter.set(f);
                return Act::Ok(format!("showing {}", f.label()));
            }
            Action::New if self.lifecycle() => {
                return Act::Ask(Ask::new("film title, IMDb id or imdb.com link", Kind::Text, "film_q"));
            }
            _ => {}
        }
        let (Some(it), true) = (it, self.lifecycle()) else { return Act::Unhandled };
        let c = cx.clock;
        match action {
            Action::LogWatched => {
                Act::Ask(Ask::new("watched on", Kind::Date, "watched").prefill(c.today().to_string()))
            }
            Action::RemoveLastViewing => film_step(cx, it.id, "remove_last_viewing", |e| match e {
                AnyFilmEntry::Watched(e) => Ok(e.try_remove_last_viewing(c)?.data().clone()),
                AnyFilmEntry::Watchlist(_) => Err(DomainError::invalid("film", "no viewings to remove")),
            }),
            _ => Act::Unhandled,
        }
    }
    fn answer(&self, cx: &Ctx<'_>, tag: &'static str, it: Option<&Item>, text: &str) -> Act {
        let watched = self.which == Which::Watched;
        match tag {
            "film_q" => {
                let t = text.trim();
                let id = t.split('/').find(|p| p.starts_with("tt")).unwrap_or(t);
                if idazmahai_core::feeds::is_imdb_id(id) {
                    return add_film(cx, id, watched);
                }
                let Some(net) = cx.net.filter(|_| crate::feeds::jobs::ready(cx.db, crate::feeds::call::Source::Films))
                else {
                    return Act::Err(
                        "to search by title add an OMDb key (Me → Integrations); or paste an IMDb id like tt0111161"
                            .into(),
                    );
                };
                return match crate::feeds::jobs::search_films(cx.db, net, t) {
                    Ok(h) if h.is_empty() => Act::Err(format!("no film called \"{t}\"")),
                    Ok(h) => {
                        let opts = h
                            .iter()
                            .map(|x| crate::form::Opt::new(x.imdb_id.clone(), format!("{} ({})", x.title, x.year)))
                            .collect();
                        *self.hits.borrow_mut() = h;
                        Act::Ask(Ask::new("film", Kind::Choice, "film_pick").opts(opts))
                    }
                    Err(e) => Act::Err(e),
                };
            }
            "film_pick" => return add_film(cx, text.trim(), watched),
            _ => {}
        }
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

/// Adds a film by IMDb id (to the watchlist, or as watched today) and fetches its details
/// when OMDb is set up.
fn add_film(cx: &Ctx<'_>, imdb: &str, watched: bool) -> Act {
    let c = cx.clock;
    let Ok(id) = NonEmptyString::parse(imdb) else { return Act::Err("empty IMDb id".into()) };
    let entry = if watched {
        FilmEntry::<Watched>::try_log_watched_directly(c, id, c.today(), None).map(FilmEntry::into_data)
    } else {
        FilmEntry::try_add_to_watchlist(c, id).map(FilmEntry::into_data)
    };
    let entry = match entry {
        Ok(e) => e,
        Err(e) => return Act::Err(crate::form::plain(&e)),
    };
    if let Err(e) = cx.db.write(async |tx| tx.create_film_entry(&entry).await) {
        return Act::Err(store_msg(&e));
    }
    let note = match cx.net.filter(|_| crate::feeds::jobs::ready(cx.db, crate::feeds::call::Source::Films)) {
        Some(net) => match crate::feeds::jobs::fetch_film(cx.db, net, "films.details", imdb) {
            Ok(()) => String::new(),
            Err(e) => format!(" (details later: {e})"),
        },
        None => " (title and year appear once OMDb is set up)".into(),
    };
    Act::Ok(format!("{} {imdb}{note}", if watched { "logged" } else { "added" }))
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
