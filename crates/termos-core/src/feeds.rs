//! Feeds (core spec §12): F1 schedule, soccer matches and tracking lists, films, weather.
//!
//! Fetched records are caches (carry a [`SourceRef`], no Meta, not in the change log).
//! User-curated records (tracking lists, film entries, weather locations) are normal records.

use std::marker::PhantomData;

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::ids::{Id, Ref};
use crate::integrations::SourceRef;
use crate::meta::{Meta, edit_record};
use crate::primitives::{Location, Tag, check_no_duplicate_refs};
use crate::rules::{Checks, DomainError, DomainResult};
use crate::time::{Clock, Date, SignedDuration, Timestamp};
use crate::types::{Markdown, NonEmptyString, Percent};
use crate::{impl_record, str_enum};

// ───────────────────────────── F1 ─────────────────────────────

str_enum! { pub enum F1SessionKind { Practice1, Practice2, Practice3, SprintQualifying, Sprint, Qualifying, Race } }
str_enum! { pub enum F1WeekendStatus { Scheduled, Cancelled } }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct F1Session {
    pub kind: F1SessionKind,
    pub start: Timestamp,
    pub end: Option<Timestamp>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct F1Weekend {
    pub id: Id,
    pub source: SourceRef,
    pub season: u16,
    pub round: u8,
    pub name: NonEmptyString,
    pub circuit: NonEmptyString,
    pub country: NonEmptyString,
    pub sessions: Vec<F1Session>,
    pub status: F1WeekendStatus,
}

impl F1Weekend {
    /// **F1-1** (sessions part; `(season, round)` uniqueness is a DB constraint).
    pub fn validate(&self) -> DomainResult<()> {
        let mut c = Checks::new();
        c.require(self.sessions.windows(2).all(|w| w[0].start <= w[1].start), "F1-1", || {
            "sessions must be sorted by start".into()
        });
        c.require(self.sessions.last().is_none_or(|s| s.kind == F1SessionKind::Race), "F1-1", || {
            "the race is the last session".into()
        });
        c.require(self.sessions.iter().filter(|s| s.kind == F1SessionKind::Race).count() <= 1, "F1-1", || {
            "one race per weekend".into()
        });
        c.require(self.sessions.iter().all(|s| s.end.is_none_or(|e| e > s.start)), "F1-1", || {
            "a session ends after it starts".into()
        });
        c.finish()
    }
}

// ───────────────────────────── Soccer ─────────────────────────────

str_enum! { pub enum TeamKind { Club, National } }
str_enum! { pub enum CompetitionKind { League, Cup, International, Friendly } }
str_enum! { pub enum MatchStatus { Scheduled, Live, HalfTime, FullTime, Postponed, Cancelled, Abandoned } }
str_enum! { pub enum TrackingListKind { Favourite, England, Europe, National } }
str_enum! { pub enum MatchRule { AnyListTeam, BothListTeams } }

impl TrackingListKind {
    /// Display priority (TL5): Favourite > England > Europe > National.
    pub fn rank(self) -> u8 {
        Self::ALL.iter().position(|k| *k == self).unwrap_or(0) as u8
    }
}

impl MatchStatus {
    /// Status flow: the provider sets it; the app only checks it moves forward.
    pub fn may_become(self, next: Self) -> bool {
        use MatchStatus::*;
        self == next
            || matches!(
                (self, next),
                // a missed live poll can jump straight to a later state
                (Scheduled | Postponed, Live | HalfTime | FullTime | Abandoned)
                    | (Scheduled, Postponed | Cancelled)
                    | (Live, HalfTime | FullTime | Abandoned)
                    | (HalfTime, Live | FullTime | Abandoned)
                    | (Postponed, Scheduled | Cancelled)
            )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Team {
    pub id: Id,
    pub source: SourceRef,
    pub name: NonEmptyString,
    pub short_name: Option<NonEmptyString>,
    pub country: NonEmptyString,
    pub kind: TeamKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Competition {
    pub id: Id,
    pub source: SourceRef,
    pub name: NonEmptyString,
    pub country: Option<NonEmptyString>,
    pub kind: CompetitionKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Score {
    pub home: u8,
    pub away: u8,
    pub penalties: Option<(u8, u8)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Player {
    pub name: NonEmptyString,
    pub number: Option<u8>,
    pub position: Option<NonEmptyString>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamLineup {
    pub formation: Option<NonEmptyString>,
    pub starting: Vec<Player>,
    pub bench: Vec<Player>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lineups {
    pub home: TeamLineup,
    pub away: TeamLineup,
    pub fetched_at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Match {
    pub id: Id,
    pub source: SourceRef,
    pub competition_id: Id,
    pub season: NonEmptyString,
    pub stage: Option<NonEmptyString>,
    pub is_final: bool,
    pub home_team_id: Id,
    pub away_team_id: Id,
    pub kickoff: Timestamp,
    pub venue: Option<NonEmptyString>,
    pub status: MatchStatus,
    pub score: Option<Score>,
    pub minute: Option<u8>,
    /// **M4**: why the match is in the app.
    pub tracked_by: Vec<TrackingListKind>,
    pub lineups: Option<Lineups>,
}

impl Match {
    /// M1, M2, M4. Returns M3 warnings (partial lineups are allowed).
    pub fn validate(&self) -> DomainResult<Vec<String>> {
        use MatchStatus::*;
        let mut c = Checks::new();
        c.require(self.home_team_id != self.away_team_id, "M1", || "a team can't play itself".into());
        c.require(self.score.is_some() == matches!(self.status, Live | HalfTime | FullTime | Abandoned), "M2", || {
            "a score exists exactly once the match has started".into()
        });
        c.require(self.minute.is_none() || matches!(self.status, Live | HalfTime), "M2", || {
            "a minute only while live".into()
        });
        c.require(!self.tracked_by.is_empty(), "M4", || "no list tracks this match".into());
        c.finish()?;
        let mut warnings = vec![];
        if let Some(l) = &self.lineups {
            for (side, t) in [("home", &l.home), ("away", &l.away)] {
                if t.starting.len() != 11 {
                    warnings.push(format!("M3: {side} lineup has {} starters", t.starting.len()));
                }
            }
        }
        Ok(warnings)
    }

    /// The list a match is shown under (TL5).
    pub fn shown_under(&self) -> Option<TrackingListKind> {
        self.tracked_by.iter().copied().min_by_key(|k| k.rank())
    }

    /// Applies a provider update, checking the status only moves forward.
    pub fn check_update(&self, next: &Match) -> DomainResult<()> {
        if !self.status.may_become(next.status) {
            return Err(DomainError::rule(
                "M2",
                format!("{} can't go back to {}", self.status.as_str(), next.status.as_str()),
            ));
        }
        Ok(())
    }
}

/// A team as the provider knows it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ExternalTeamRef {
    pub provider_id: NonEmptyString,
    pub name: NonEmptyString,
    pub kind: TeamKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ExternalCompetitionRef {
    pub provider_id: NonEmptyString,
    pub name: NonEmptyString,
}

/// A search result from the provider (**TL7**/**TL8**): only these can be added to a list,
/// so free text can never become a team. The `api_call_id` is the lookup that found it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamCandidate {
    pub team: ExternalTeamRef,
    pub country: NonEmptyString,
    pub api_call_id: Id,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompetitionCandidate {
    pub competition: ExternalCompetitionRef,
    pub kind: CompetitionKind,
    pub api_call_id: Id,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScopedCompetition {
    pub competition: ExternalCompetitionRef,
    pub rule: MatchRule,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackingList {
    pub meta: Meta,
    /// **TL1**: one list per kind (unique in the DB).
    pub kind: TrackingListKind,
    pub teams: Vec<ExternalTeamRef>,
    pub competitions: Vec<ScopedCompetition>,
    pub include_cup_finals: bool,
}
impl_record!(TrackingList, "TrackingList");

impl TrackingList {
    pub fn new(clock: &dyn Clock, kind: TrackingListKind) -> Self {
        Self { meta: Meta::new(clock), kind, teams: vec![], competitions: vec![], include_cup_finals: true }
    }

    /// TL1 (Favourite has exactly one team, once set up), TL3, TL4.
    pub fn validate(&self, clock: &dyn Clock) -> DomainResult<()> {
        let mut c = Checks::new();
        c.extend(self.meta.validate(clock.now()));
        c.require(self.kind != TrackingListKind::Favourite || self.teams.len() <= 1, "TL1", || {
            "the favourite list holds one team".into()
        });
        let want = if self.kind == TrackingListKind::National { TeamKind::National } else { TeamKind::Club };
        c.require(self.kind == TrackingListKind::Favourite || self.teams.iter().all(|t| t.kind == want), "TL3", || {
            format!("the {} list holds {} teams only", self.kind.as_str(), want.as_str())
        });
        let mut ids: Vec<&str> = self.teams.iter().map(|t| t.provider_id.as_str()).collect();
        ids.sort_unstable();
        ids.dedup();
        c.require(ids.len() == self.teams.len(), "TL4", || "a team is on the list twice".into());
        let mut cs: Vec<&str> = self.competitions.iter().map(|x| x.competition.provider_id.as_str()).collect();
        cs.sort_unstable();
        cs.dedup();
        c.require(cs.len() == self.competitions.len(), "TL4", || "a competition is on the list twice".into());
        c.finish()
    }

    fn edit(self, clock: &dyn Clock, f: impl FnOnce(&mut Self) -> DomainResult<()>) -> DomainResult<Self> {
        edit_record(self, clock, Self::validate, f)
    }

    /// **TL7**: only a provider-verified candidate can be added (TL3, TL4 checked too).
    pub fn try_add_team(self, clock: &dyn Clock, candidate: TeamCandidate) -> DomainResult<Self> {
        if self.kind == TrackingListKind::Favourite {
            return Err(DomainError::rule("TL1", "use set_favourite on the favourite list"));
        }
        if self.teams.iter().any(|t| t.provider_id == candidate.team.provider_id) {
            return Err(DomainError::rule("TL4", format!("{} is already on the list", candidate.team.name.as_str())));
        }
        self.edit(clock, |v| {
            v.teams.push(candidate.team);
            Ok(())
        })
    }
    /// Favourite: replace only, never empty (**TL1**).
    pub fn try_set_favourite(self, clock: &dyn Clock, candidate: TeamCandidate) -> DomainResult<Self> {
        if self.kind != TrackingListKind::Favourite {
            return Err(DomainError::rule("TL1", "only the favourite list has a favourite"));
        }
        self.edit(clock, |v| {
            v.teams = vec![candidate.team];
            Ok(())
        })
    }
    pub fn try_remove_team(self, clock: &dyn Clock, provider_id: &str) -> DomainResult<Self> {
        if self.kind == TrackingListKind::Favourite {
            return Err(DomainError::rule("TL1", "the favourite can only be replaced"));
        }
        self.edit(clock, |v| {
            v.teams.retain(|t| t.provider_id.as_str() != provider_id);
            Ok(())
        })
    }
    /// **TL8**.
    pub fn try_add_competition(
        self,
        clock: &dyn Clock,
        c: CompetitionCandidate,
        rule: MatchRule,
    ) -> DomainResult<Self> {
        if c.kind == CompetitionKind::Friendly && self.kind != TrackingListKind::Favourite {
            return Err(DomainError::rule("TL2", "friendlies are only followed for the favourite team"));
        }
        if self.competitions.iter().any(|x| x.competition.provider_id == c.competition.provider_id) {
            return Err(DomainError::rule("TL4", format!("{} is already in scope", c.competition.name.as_str())));
        }
        self.edit(clock, |v| {
            v.competitions.push(ScopedCompetition { competition: c.competition, rule });
            Ok(())
        })
    }
    pub fn try_remove_competition(self, clock: &dyn Clock, provider_id: &str) -> DomainResult<Self> {
        self.edit(clock, |v| {
            v.competitions.retain(|c| c.competition.provider_id.as_str() != provider_id);
            Ok(())
        })
    }
    pub fn set_include_cup_finals(self, clock: &dyn Clock, on: bool) -> DomainResult<Self> {
        self.edit(clock, |v| {
            v.include_cup_finals = on;
            Ok(())
        })
    }

    fn has_team(&self, provider_id: &str) -> bool {
        self.teams.iter().any(|t| t.provider_id.as_str() == provider_id)
    }

    /// Whether this list tracks a match (TL2, TL6, the rules table in 12.2).
    pub fn tracks(&self, m: &MatchView<'_>) -> bool {
        let (home, away) = (self.has_team(m.home), self.has_team(m.away));
        if self.kind == TrackingListKind::Favourite {
            return home || away; // all competitions, friendlies included (TL2)
        }
        if m.competition_kind == CompetitionKind::Friendly {
            return false; // TL2
        }
        let Some(scope) = self.competitions.iter().find(|c| c.competition.provider_id.as_str() == m.competition) else {
            return false;
        };
        if self.include_cup_finals && m.is_final {
            return true;
        }
        match scope.rule {
            MatchRule::AnyListTeam => home || away,
            MatchRule::BothListTeams => home && away,
        }
    }
}

/// What list matching needs to know about a match (provider ids).
#[derive(Debug, Clone, Copy)]
pub struct MatchView<'a> {
    pub competition: &'a str,
    pub competition_kind: CompetitionKind,
    pub home: &'a str,
    pub away: &'a str,
    pub is_final: bool,
}

/// **TL5**: every list that tracks the match (stored once with all of them).
pub fn tracked_by(lists: &[TrackingList], m: &MatchView<'_>) -> Vec<TrackingListKind> {
    let mut out: Vec<TrackingListKind> =
        lists.iter().filter(|l| l.meta.is_live() && l.tracks(m)).map(|l| l.kind).collect();
    out.sort_by_key(|k| k.rank());
    out.dedup();
    out
}

// ───────────────────────────── Films ─────────────────────────────

/// **FE1**: `tt` followed by at least 7 digits.
pub fn is_imdb_id(s: &str) -> bool {
    s.strip_prefix("tt").is_some_and(|d| d.len() >= 7 && d.bytes().all(|b| b.is_ascii_digit()))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Film {
    pub id: Id,
    pub source: SourceRef,
    pub imdb_id: NonEmptyString,
    pub title: NonEmptyString,
    pub year: Option<u16>,
    pub runtime_mins: Option<u16>,
    pub genres: Vec<NonEmptyString>,
    pub poster: Option<Url>,
    pub imdb_rating: Option<Decimal>,
}

impl Film {
    pub fn validate(&self) -> DomainResult<()> {
        if !is_imdb_id(self.imdb_id.as_str()) {
            return Err(DomainError::rule("FE1", "an IMDb id looks like tt0123456"));
        }
        Ok(())
    }
}

str_enum! { pub enum FilmEntryStatus { Watchlist, Watched } }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Viewing {
    pub on: Date,
    pub rating: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilmEntryData {
    pub meta: Meta,
    pub imdb_id: NonEmptyString,
    pub status: FilmEntryStatus,
    pub added_at: Timestamp,
    pub viewings: Vec<Viewing>,
    pub my_rating: Option<u8>,
    pub notes: Option<Markdown>,
    pub tags: Vec<Ref<Tag>>,
}
impl_record!(FilmEntryData, "FilmEntry");

fn rating_ok(r: Option<u8>) -> bool {
    r.is_none_or(|r| (1..=10).contains(&r))
}

impl FilmEntryData {
    /// FE1 (format; uniqueness is a DB constraint), FE2, FE3.
    pub fn validate(&self, clock: &dyn Clock) -> DomainResult<()> {
        let mut c = Checks::new();
        c.extend(self.meta.validate(clock.now()));
        c.require(is_imdb_id(self.imdb_id.as_str()), "FE1", || "an IMDb id looks like tt0123456".into());
        c.require((self.status == FilmEntryStatus::Watched) == !self.viewings.is_empty(), "FE2", || {
            "a film is Watched exactly when it has viewings".into()
        });
        c.require(self.viewings.windows(2).all(|w| w[0].on <= w[1].on), "FE2", || "viewings are in date order".into());
        c.require(self.viewings.iter().all(|v| v.on <= clock.today()), "FE2", || {
            "a viewing can't be in the future".into()
        });
        c.require(rating_ok(self.my_rating) && self.viewings.iter().all(|v| rating_ok(v.rating)), "FE3", || {
            "ratings are 1 to 10".into()
        });
        c.extend(check_no_duplicate_refs("TG2", &self.tags));
        c.finish()
    }
    /// Days from adding to the first viewing (insight).
    pub fn days_to_watch(&self) -> Option<i64> {
        let first = self.viewings.first()?;
        let added = self.added_at.to_zoned(jiff::tz::TimeZone::UTC).date();
        Some(i64::from((first.on - added).get_days()))
    }
}

pub trait FilmState {
    const STATUS: FilmEntryStatus;
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OnWatchlist;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Watched;
impl FilmState for OnWatchlist {
    const STATUS: FilmEntryStatus = FilmEntryStatus::Watchlist;
}
impl FilmState for Watched {
    const STATUS: FilmEntryStatus = FilmEntryStatus::Watched;
}

#[derive(Debug, Clone, PartialEq)]
pub struct FilmEntry<S: FilmState> {
    data: FilmEntryData,
    _s: PhantomData<S>,
}

impl<S: FilmState> FilmEntry<S> {
    fn wrap(data: FilmEntryData) -> Self {
        Self { data, _s: PhantomData }
    }
    pub fn data(&self) -> &FilmEntryData {
        &self.data
    }
    pub fn into_data(self) -> FilmEntryData {
        self.data
    }
    fn to<T: FilmState>(self, clock: &dyn Clock, f: impl FnOnce(&mut FilmEntryData)) -> DomainResult<FilmEntry<T>> {
        self.data.meta.ensure_active()?;
        let mut d = self.data;
        f(&mut d);
        d.status = T::STATUS;
        d.meta.touch(clock);
        d.validate(clock)?;
        Ok(FilmEntry::wrap(d))
    }
    fn new(
        clock: &dyn Clock,
        imdb_id: NonEmptyString,
        viewings: Vec<Viewing>,
        rating: Option<u8>,
    ) -> DomainResult<Self> {
        let meta = Meta::new(clock);
        let d = FilmEntryData {
            added_at: meta.created_at,
            meta,
            imdb_id,
            status: S::STATUS,
            viewings,
            my_rating: rating,
            notes: None,
            tags: vec![],
        };
        d.validate(clock)?;
        Ok(Self::wrap(d))
    }
    /// `log_watched(on, rating)`: first viewing or a rewatch.
    pub fn try_log_watched(self, clock: &dyn Clock, on: Date, rating: Option<u8>) -> DomainResult<FilmEntry<Watched>> {
        self.to(clock, |d| {
            d.viewings.push(Viewing { on, rating });
            d.viewings.sort_by_key(|v| v.on);
            if rating.is_some() {
                d.my_rating = rating;
            }
        })
    }
    pub fn try_set_notes(self, clock: &dyn Clock, notes: Option<Markdown>) -> DomainResult<Self> {
        self.to(clock, |d| d.notes = notes)
    }
    pub fn try_set_rating(self, clock: &dyn Clock, rating: Option<u8>) -> DomainResult<Self> {
        self.to(clock, |d| d.my_rating = rating)
    }
    pub fn try_set_tags(self, clock: &dyn Clock, tags: Vec<Ref<Tag>>) -> DomainResult<Self> {
        self.to(clock, |d| d.tags = tags)
    }
}

impl FilmEntry<OnWatchlist> {
    /// `add_to_watchlist(imdb_id)`.
    pub fn try_add_to_watchlist(clock: &dyn Clock, imdb_id: NonEmptyString) -> DomainResult<Self> {
        Self::new(clock, imdb_id, vec![], None)
    }
}

impl FilmEntry<Watched> {
    /// `log_watched_directly(imdb_id, on, rating)` for films never on the watchlist.
    pub fn try_log_watched_directly(
        clock: &dyn Clock,
        imdb_id: NonEmptyString,
        on: Date,
        rating: Option<u8>,
    ) -> DomainResult<Self> {
        Self::new(clock, imdb_id, vec![Viewing { on, rating }], rating)
    }
    /// `remove_last_viewing()`: back to the watchlist when none remain.
    pub fn try_remove_last_viewing(self, clock: &dyn Clock) -> DomainResult<AnyFilmEntry> {
        if self.data.viewings.len() > 1 {
            return self
                .to::<Watched>(clock, |d| {
                    d.viewings.pop();
                })
                .map(AnyFilmEntry::Watched);
        }
        self.to::<OnWatchlist>(clock, |d| {
            d.viewings.pop();
        })
        .map(AnyFilmEntry::Watchlist)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum AnyFilmEntry {
    Watchlist(FilmEntry<OnWatchlist>),
    Watched(FilmEntry<Watched>),
}

impl AnyFilmEntry {
    pub fn from_data(d: FilmEntryData) -> Self {
        match d.status {
            FilmEntryStatus::Watchlist => Self::Watchlist(FilmEntry::wrap(d)),
            FilmEntryStatus::Watched => Self::Watched(FilmEntry::wrap(d)),
        }
    }
    pub fn data(&self) -> &FilmEntryData {
        match self {
            Self::Watchlist(x) => x.data(),
            Self::Watched(x) => x.data(),
        }
    }
}

// ───────────────────────────── Weather ─────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WeatherLocation {
    pub meta: Meta,
    pub location_id: Ref<Location>,
    /// **W2**: exactly one primary (unique index + the store).
    pub is_primary: bool,
}
impl_record!(WeatherLocation, "WeatherLocation");

impl WeatherLocation {
    /// **W2**: the location must have coordinates.
    pub fn try_new(clock: &dyn Clock, location: &Location, is_primary: bool) -> DomainResult<Self> {
        location.meta.ensure_active()?;
        if location.coordinates.is_none() {
            return Err(DomainError::rule("W2", format!("{} has no coordinates", location.name.as_str())));
        }
        let v = Self { meta: Meta::new(clock), location_id: Ref::new(location.meta.id), is_primary };
        v.validate(clock)?;
        Ok(v)
    }
    pub fn validate(&self, clock: &dyn Clock) -> DomainResult<()> {
        let mut c = Checks::new();
        c.extend(self.meta.validate(clock.now()));
        c.finish()
    }
    pub fn set_primary(self, clock: &dyn Clock, on: bool) -> DomainResult<Self> {
        edit_record(self, clock, Self::validate, |v| {
            v.is_primary = on;
            Ok(())
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HourlyWeather {
    pub weather_location_id: Id,
    pub hour: Timestamp,
    pub temperature_c: Decimal,
    pub precipitation_probability: Percent,
    pub precipitation_mm: Decimal,
    pub issued_at: Timestamp,
    pub api_call_id: Id,
}

/// **W1**: which value to keep for an hour. Newer forecasts win for future hours; a past hour is
/// frozen at the last forecast issued before it began.
pub fn merge_hourly(
    existing: Option<&HourlyWeather>,
    incoming: HourlyWeather,
    now: Timestamp,
) -> Option<HourlyWeather> {
    let Some(old) = existing else { return Some(incoming) };
    if incoming.issued_at <= old.issued_at {
        return None;
    }
    if incoming.hour <= now && old.issued_at <= old.hour {
        // The hour has started and we already hold a forecast made before it: frozen.
        return None;
    }
    Some(incoming)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SunTimes {
    pub date: Date,
    pub sunrise: Timestamp,
    pub sunset: Timestamp,
}

str_enum! { pub enum Intensity { Light, Moderate, Heavy, Violent } }

impl Intensity {
    /// < 2.5, 2.5–7.6, 7.6–50, > 50 mm/h.
    pub fn of(rate_mm_h: Decimal) -> Self {
        if rate_mm_h < Decimal::new(25, 1) {
            Self::Light
        } else if rate_mm_h < Decimal::new(76, 1) {
            Self::Moderate
        } else if rate_mm_h <= Decimal::from(50) {
            Self::Heavy
        } else {
            Self::Violent
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrecipitationSpell {
    pub weather_location_id: Id,
    pub starts_at: Timestamp,
    /// None = continues past the forecast window.
    pub ends_at: Option<Timestamp>,
    pub peak_rate_mm_h: Decimal,
    pub peak_intensity: Intensity,
    pub forecast: bool,
}

/// **W3**: spells of one location don't overlap and start before they end.
pub fn check_spells(spells: &[PrecipitationSpell]) -> DomainResult<()> {
    let mut c = Checks::new();
    c.require(spells.iter().all(|s| s.ends_at.is_none_or(|e| s.starts_at < e)), "W3", || {
        "a spell ends after it starts".into()
    });
    let mut v: Vec<&PrecipitationSpell> = spells.iter().collect();
    v.sort_by_key(|s| (s.weather_location_id.0, s.starts_at));
    c.require(
        v.windows(2).all(|w| {
            w[0].weather_location_id != w[1].weather_location_id || w[0].ends_at.is_some_and(|e| e <= w[1].starts_at)
        }),
        "W3",
        || "spells overlap".into(),
    );
    c.finish()
}

/// Spell detection from 15-minute amounts (mm per step), sorted by time: a spell starts at the first
/// step above 0.1 mm and ends at the first step back at or below it; gaps of 30 minutes or less
/// are merged. `forecast` marks spells still ahead of `now`.
pub fn detect_spells(location: Id, steps: &[(Timestamp, Decimal)], now: Timestamp) -> Vec<PrecipitationSpell> {
    let threshold = Decimal::new(1, 1);
    let step = SignedDuration::from_mins(15);
    let mut raw: Vec<(Timestamp, Option<Timestamp>, Decimal)> = vec![];
    let mut open: Option<(Timestamp, Decimal)> = None;
    for (t, mm) in steps {
        let rate = *mm * Decimal::from(4);
        match (&mut open, *mm > threshold) {
            (None, true) => open = Some((*t, rate)),
            (Some((_, peak)), true) => *peak = (*peak).max(rate),
            (Some((s, peak)), false) => {
                raw.push((*s, Some(*t), *peak));
                open = None;
            }
            (None, false) => {}
        }
    }
    if let Some((s, peak)) = open {
        raw.push((s, None, peak));
    }
    let mut merged: Vec<(Timestamp, Option<Timestamp>, Decimal)> = vec![];
    for r in raw {
        if let Some(last) = merged.last_mut()
            && last.1.is_some_and(|e| r.0.duration_since(e) <= step * 2)
        {
            last.1 = r.1;
            last.2 = last.2.max(r.2);
            continue;
        }
        merged.push(r);
    }
    merged
        .into_iter()
        .map(|(s, e, peak)| PrecipitationSpell {
            weather_location_id: location,
            starts_at: s,
            ends_at: e,
            peak_rate_mm_h: peak,
            peak_intensity: Intensity::of(peak),
            forecast: e.is_none_or(|e| e > now),
        })
        .collect()
}
