//! What the phone shows, all of it in one piece: it keeps the last one, so that it works without
//! a connection. Times are in seconds since 1970, and pictures are the names of files the server
//! has.

use std::path::Path;

use idazmahai_core::Id;
use idazmahai_core::feeds::{
    Episode, F1SessionKind, F1WeekendStatus, FilmEntry, Match, MatchDetails, MatchStatus, Player, ResultKind, Side,
    Sky, TeamLineup, TrackingListKind, nation_flag,
};
use idazmahai_core::settings::Module;
use idazmahai_core::time::{Span, Timestamp, to_micros};
use idazmahai_store::StoreResult;
use idazmahai_store::feeds::{get_hourly, sun_times};
use idazmahai_store::queries::{primary_weather_location, weather_hours};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use serde::Serialize;

use super::{Dated, Due, Snapshot};
use crate::feeds::call::Source;
use crate::form::split_camel;
use crate::modules::agenda;
use crate::modules::common::all;
use crate::modules::feeds::{FilmFacts, film_facts, lap, place, points, season, weekends};
use crate::modules::match_view::{TeamName, event_word, is_over, match_state};
use crate::screen::{Ctx, Picture};

/// How many days of matches of any team there are, back and ahead. The favourite has the season.
const MATCHES: (i64, i64) = (30, 60);
/// How many days the calendar goes back and ahead for matches and races.
const AGENDA: (i64, i64) = (14, 120);

/// Everything the phone shows.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Phone {
    /// The time zone days are in.
    pub tz: String,
    /// Temperatures are shown in °F.
    pub fahrenheit: bool,
    /// Weeks start on Sunday.
    pub sunday_first: bool,
    /// What needs handling, oldest first.
    pub due: Vec<Due>,
    /// The calendar, in order.
    pub agenda: Vec<Dated>,
    /// Matches, in order.
    pub matches: Vec<Game>,
    /// This season's race weekends.
    pub races: Vec<Race>,
    /// The forecast, once a place is chosen on the desktop.
    pub weather: Option<Forecast>,
    /// The film list, newest first.
    pub films: Vec<FilmCard>,
    /// Films can be searched for and added.
    pub film_search: bool,
    /// Where the data comes from.
    pub credits: Vec<String>,
}

/// A team.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Club {
    /// Its name.
    pub name: String,
    /// Three letters.
    pub code: String,
    /// The code of a nation's flag.
    pub flag: Option<String>,
    /// The picture of a club's badge.
    pub badge: Option<String>,
}

impl From<&TeamName> for Club {
    fn from(t: &TeamName) -> Self {
        let (flag, badge) = match &t.picture {
            Some(Picture::Flag(f)) => (Some((*f).to_string()), None),
            Some(Picture::File(p)) => (None, file(p)),
            _ => (None, None),
        };
        Self { name: t.name.clone(), code: t.code.clone(), flag, badge }
    }
}

fn file(p: &Path) -> Option<String> {
    p.file_name()?.to_str().map(str::to_string)
}

/// A match.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Game {
    /// The match.
    pub id: Id,
    /// Kick-off.
    pub at: i64,
    /// How it stands: `Upcoming`, `63'`, `HT`, `FT`.
    pub state: String,
    /// It is being played.
    pub live: bool,
    /// It is over.
    pub over: bool,
    /// The home team.
    pub home: Club,
    /// The away team.
    pub away: Club,
    /// Goals.
    pub score: Option<(u8, u8)>,
    /// Goals in the penalty shoot-out.
    pub penalties: Option<(u8, u8)>,
    /// The competition.
    pub competition: String,
    /// The round (`Matchday 12`).
    pub stage: String,
    /// The ground.
    pub venue: String,
    /// The favourite plays.
    pub favourite: bool,
    /// Timeline, statistics and lineups, once there are any.
    pub details: Option<GameDetails>,
}

/// More about a match of the favourite.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GameDetails {
    /// Goals, cards and changes, in order.
    pub events: Vec<Moment>,
    /// Name, home and away.
    pub stats: Vec<(String, String, String)>,
    /// The home team's players.
    pub home: Option<Squad>,
    /// The away team's players.
    pub away: Option<Squad>,
}

/// Something that happened in a match.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Moment {
    /// `45+2'`.
    pub minute: String,
    /// The home team's; `None` if nobody's.
    pub home: Option<bool>,
    /// `Goal`.
    pub what: String,
    /// Who.
    pub player: String,
}

/// Who plays.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Squad {
    /// `4-3-3`.
    pub formation: String,
    /// The first eleven, with their numbers.
    pub starting: Vec<String>,
    /// The bench.
    pub bench: Vec<String>,
}

impl From<&TeamLineup> for Squad {
    fn from(l: &TeamLineup) -> Self {
        let names = |v: &[Player]| {
            let one = |p: &Player| p.number.map_or(p.name.as_str().into(), |n| format!("{n} {}", p.name.as_str()));
            v.iter().map(one).collect()
        };
        let formation = l.formation.as_ref().map_or(String::new(), |f| f.as_str().into());
        Self { formation, starting: names(&l.starting), bench: names(&l.bench) }
    }
}

/// A race weekend.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Race {
    /// The weekend.
    pub id: Id,
    /// Its number in the season.
    pub round: u8,
    /// `Monaco Grand Prix`.
    pub name: String,
    /// Circuit and country.
    pub place: String,
    /// The code of the country's flag, for a country whose flag there is.
    pub flag: Option<String>,
    /// It isn't held.
    pub cancelled: bool,
    /// Its sessions, in order.
    pub sessions: Vec<RaceSession>,
}

/// A session of a race weekend.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RaceSession {
    /// `Qualifying`.
    pub name: String,
    /// Its start.
    pub start: i64,
    /// Its end.
    pub end: Option<i64>,
    /// The order, once it is known.
    pub results: Vec<Finish>,
}

/// One line of a session's results.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Finish {
    /// The place; empty if there is none.
    pub position: String,
    /// Who.
    pub driver: String,
    /// The team.
    pub team: String,
    /// The gap, the best lap, or `DNF`.
    pub time: String,
    /// Points, if it gives any.
    pub points: String,
}

/// The forecast for a place.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Forecast {
    /// The place.
    pub place: String,
    /// The hours from the start of today on.
    pub hours: Vec<WeatherHour>,
    /// Sunrise and sunset of each day.
    pub sun: Vec<(i64, i64)>,
}

/// An hour of the forecast.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WeatherHour {
    /// Its start.
    pub at: i64,
    /// °C.
    pub temp: f64,
    /// What it feels like, in °C.
    pub feels: Option<f64>,
    /// The chance of rain in percent.
    pub chance: f64,
    /// Rain in mm.
    pub mm: f64,
    /// Wind in km/h.
    pub wind: Option<f64>,
    /// Humidity in percent.
    pub humidity: Option<f64>,
    /// The sky (`PartlyCloudy`).
    pub sky: Option<Sky>,
}

/// A film or series on the list.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FilmCard {
    /// The entry.
    pub id: Id,
    /// Its IMDb id.
    pub imdb: String,
    /// The title; the IMDb id until it is known.
    pub title: String,
    /// The year it came out.
    pub year: Option<i64>,
    /// It has episodes.
    pub series: bool,
    /// `To watch`, `Watching` or `Watched`.
    pub state: String,
    /// `2h 16m`; of a series, one episode.
    pub length: Option<String>,
    /// Genres.
    pub genres: Vec<String>,
    /// IMDb's rating.
    pub imdb_rating: Option<String>,
    /// The user's, from 1 to 10.
    pub rating: Option<u8>,
    /// The days it was watched.
    pub watched_on: Vec<String>,
    /// Which episodes were watched.
    pub seasons: Vec<SeasonCard>,
    /// The poster's picture.
    pub poster: Option<String>,
    /// Where to watch the trailer.
    pub trailer: String,
}

/// A season of a series.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SeasonCard {
    /// Its number.
    pub number: u16,
    /// How many episodes it has.
    pub episodes: u16,
    /// The numbers of those that were watched.
    pub watched: Vec<u16>,
}

/// Puts together what the phone shows: what the desktop sent, and the feeds of the server.
pub fn phone(cx: &Ctx<'_>, from_desktop: &Snapshot) -> StoreResult<Phone> {
    let c = cx.clock;
    let day = |days: i64| {
        let d = c.today().saturating_add(Span::new().days(days));
        d.to_zoned(c.tz()).map_or(Timestamp::MAX, |z| z.timestamp())
    };
    let sport = agenda::between(cx, day(-AGENDA.0), day(AGENDA.1))?;
    let sport = sport.into_iter().filter(|e| e.module == Module::Feeds).map(Dated::from);
    let mut agenda: Vec<Dated> = from_desktop.agenda.iter().cloned().chain(sport).collect();
    agenda.sort_by_key(|e| (e.start, !e.all_day));
    let ready = |s| crate::feeds::jobs::ready(cx.db, s);
    let mut credits: Vec<String> = vec![];
    for s in Source::ALL.into_iter().filter(|s| ready(*s)) {
        if !credits.iter().any(|c| c == s.credit()) {
            credits.push(s.credit().into());
        }
    }
    Ok(Phone {
        tz: from_desktop.tz.clone(),
        fahrenheit: from_desktop.fahrenheit,
        sunday_first: from_desktop.sunday_first,
        due: from_desktop.due.clone(),
        agenda,
        matches: matches(cx, day(-MATCHES.0), day(MATCHES.1))?,
        races: races(cx)?,
        weather: weather(cx)?,
        films: films(cx)?,
        film_search: ready(Source::Films),
        credits,
    })
}

fn text(s: Option<&idazmahai_core::types::NonEmptyString>) -> String {
    s.map_or(String::new(), |s| s.as_str().into())
}

fn matches(cx: &Ctx<'_>, from: Timestamp, to: Timestamp) -> StoreResult<Vec<Game>> {
    let (all, teams, competitions, mut details) = season(cx, to_micros(crate::feeds::jobs::season_start(cx.db)))?;
    let team = |id: &Id| {
        let unknown = Club { name: "?".into(), code: "???".into(), flag: None, badge: None };
        teams.get(id).map_or(unknown, Club::from)
    };
    let favourite = |m: &Match| m.tracked_by.contains(&TrackingListKind::Favourite);
    let mut out: Vec<Game> = all
        .iter()
        .filter(|m| favourite(m) || (m.shown_under().is_some() && m.kickoff >= from && m.kickoff < to))
        .map(|m| Game {
            id: m.id,
            at: m.kickoff.as_second(),
            state: match_state(m).0,
            live: matches!(m.status, MatchStatus::Live | MatchStatus::HalfTime),
            over: is_over(m.status),
            home: team(&m.home_team_id),
            away: team(&m.away_team_id),
            score: m.score.map(|s| (s.home, s.away)),
            penalties: m.score.and_then(|s| s.penalties),
            competition: competitions.get(&m.competition_id).cloned().unwrap_or_default(),
            stage: text(m.stage.as_ref()),
            venue: text(m.venue.as_ref()),
            favourite: favourite(m),
            details: details.remove(&m.id).filter(|_| favourite(m)).map(|d| about(&d, m)),
        })
        .collect();
    out.sort_by_key(|m| m.at);
    Ok(out)
}

fn about(d: &MatchDetails, m: &Match) -> GameDetails {
    let events = d.events.iter().map(|e| Moment {
        minute: match (e.minute, e.added) {
            (Some(m), Some(a)) => format!("{m}+{a}'"),
            (Some(m), None) => format!("{m}'"),
            _ => String::new(),
        },
        home: e.side.map(|s| s == Side::Home),
        what: Some(event_word(e.kind).0)
            .filter(|w| !w.is_empty())
            .map_or_else(|| e.detail.clone().unwrap_or_default(), str::to_string),
        player: match (&e.player, &e.related) {
            (Some(p), Some(r)) => format!("{p} ({r})"),
            (p, r) => p.clone().or_else(|| r.clone()).unwrap_or_default(),
        },
    });
    let lineups = d.lineups.as_ref().or(m.lineups.as_ref());
    GameDetails {
        events: events.collect(),
        stats: d.stats.iter().map(|s| (s.name.clone(), s.home.clone(), s.away.clone())).collect(),
        home: lineups.map(|l| (&l.home).into()),
        away: lineups.map(|l| (&l.away).into()),
    }
}

fn races(cx: &Ctx<'_>) -> StoreResult<Vec<Race>> {
    let all = weekends(cx)?;
    let this = all.iter().map(|(w, _)| w.season).max();
    let this = all.into_iter().filter(|(w, _)| Some(w.season) == this);
    Ok(this
        .map(|(w, results)| {
            let sessions = w.sessions.iter().map(|s| {
                let of = |k| results.iter().find(|r| r.session == s.kind && r.kind == k && !r.rows.is_empty());
                let order = [ResultKind::Classification, ResultKind::FinishOrder, ResultKind::Session];
                let rows = order.into_iter().find_map(of).map_or(&[][..], |r| &r.rows);
                RaceSession {
                    name: split_camel(s.kind.as_str()),
                    start: s.start.as_second(),
                    end: s.end.map(|t| t.as_second()),
                    results: rows.iter().map(|r| finish(s.kind, r)).collect(),
                }
            });
            Race {
                id: w.id,
                round: w.round,
                name: w.name.as_str().into(),
                place: place(&w),
                flag: nation_flag(w.country.as_str()).map(str::to_string),
                cancelled: w.status == F1WeekendStatus::Cancelled,
                sessions: sessions.collect(),
            }
        })
        .collect())
}

fn finish(session: F1SessionKind, r: &idazmahai_core::feeds::ResultRow) -> Finish {
    let counts = matches!(session, F1SessionKind::Race | F1SessionKind::Sprint);
    let time = match (counts, r.gap_seconds, r.best_lap_seconds) {
        _ if r.dnf => "DNF".into(),
        (true, Some(g), _) if !g.is_zero() => format!("+{:.3}", g),
        (false, _, Some(best)) => lap(best),
        _ => String::new(),
    };
    let won = Some(points(session, r)).filter(|p| counts && !p.is_zero());
    Finish {
        position: r.position.map_or(String::new(), |p| p.to_string()),
        driver: r.driver.clone(),
        team: r.team.clone().unwrap_or_default(),
        time,
        points: won.map_or(String::new(), |p| p.to_string()),
    }
}

fn weather(cx: &Ctx<'_>) -> StoreResult<Option<Forecast>> {
    let c = cx.clock;
    let today = c.today();
    let start = today.to_zoned(c.tz()).map_or(Timestamp::MIN, |z| z.timestamp());
    let f = |d: Decimal| d.to_f64().unwrap_or(0.0);
    cx.db.read(async |conn| {
        let Some((loc, place)) = primary_weather_location(conn).await? else { return Ok(None) };
        let end = today.saturating_add(Span::new().days(8));
        let mut hours = vec![];
        for h in weather_hours(conn, loc, to_micros(start), to_micros(start) + 8 * 86_400 * 1_000_000).await? {
            let Some(h) = get_hourly(conn, loc, idazmahai_core::time::from_micros(h)).await? else { continue };
            hours.push(WeatherHour {
                at: h.hour.as_second(),
                temp: f(h.temperature_c),
                feels: h.apparent_c.map(f),
                chance: f(h.precipitation_probability.value()),
                mm: f(h.precipitation_mm),
                wind: h.wind_kmh.map(f),
                humidity: h.humidity.map(|x| f(x.value())),
                sky: h.sky,
            });
        }
        let sun = sun_times(conn, loc, today, end).await?;
        let sun = sun.iter().map(|s| (s.sunrise.as_second(), s.sunset.as_second())).collect();
        Ok(Some(Forecast { place, hours, sun }))
    })
}

fn films(cx: &Ctx<'_>) -> StoreResult<Vec<FilmCard>> {
    let mut list = all::<FilmEntry>(cx, false)?;
    list.sort_by_key(|e| std::cmp::Reverse(e.added_at));
    let mut facts = film_facts(cx.db)?;
    Ok(list
        .into_iter()
        .map(|e| {
            let known = facts.remove(e.imdb_id.as_str());
            let state = known.as_ref().and_then(|f| f.state(&e)).map_or(e.status.label(), |s| s.label());
            let f = known.unwrap_or_else(|| FilmFacts { title: e.imdb_id.as_str().into(), ..Default::default() });
            let seasons = f.seasons.iter().map(|s| SeasonCard {
                number: s.number,
                episodes: s.episodes,
                watched: (1..=s.episodes)
                    .filter(|n| e.has_watched(Episode { season: s.number, episode: *n }))
                    .collect(),
            });
            FilmCard {
                id: e.meta.id,
                imdb: e.imdb_id.as_str().into(),
                series: f.series,
                state: state.into(),
                length: f.length(),
                rating: e.my_rating,
                watched_on: e.viewings.iter().map(|v| v.on.to_string()).collect(),
                seasons: seasons.collect(),
                poster: f.poster.as_deref().and_then(file),
                trailer: f.trailer_link(),
                title: f.title,
                year: f.year,
                genres: f.genres,
                imdb_rating: f.imdb_rating,
            }
        })
        .collect())
}
