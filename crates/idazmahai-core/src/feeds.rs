//! Feeds: F1 schedule, soccer matches and tracking lists, films, weather.
//!
//! Fetched records are caches (carry a [`SourceRef`], no Meta, not in the change log).
//! User-curated records (tracking lists, film entries, weather locations) are normal records.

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

str_enum! {
    /// A session of an F1 weekend.
    pub enum F1SessionKind {
        /// First practice.
        Practice1,
        /// Second practice.
        Practice2,
        /// Third practice.
        Practice3,
        /// Sprint qualifying.
        SprintQualifying,
        /// Sprint race.
        Sprint,
        /// Qualifying.
        Qualifying,
        /// The Grand Prix.
        Race,
    }
}
str_enum! {
    /// Whether a race weekend goes ahead.
    pub enum F1WeekendStatus {
        /// On the calendar.
        Scheduled,
        /// Called off.
        Cancelled,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// One session of a race weekend.
pub struct F1Session {
    /// The provider's id for the session (its results are fetched by it).
    pub provider_id: Option<NonEmptyString>,
    /// Which session.
    pub kind: F1SessionKind,
    /// Start time.
    pub start: Timestamp,
    /// End time, when the provider gives one.
    pub end: Option<Timestamp>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// A Formula 1 race weekend (fetched cache).
pub struct F1Weekend {
    /// Local id.
    pub id: Id,
    /// Where it was fetched from.
    pub source: SourceRef,
    /// Season (year).
    pub season: u16,
    /// Round number within the season; unique with `season` (**F1-1**).
    pub round: u8,
    /// Grand Prix name.
    pub name: NonEmptyString,
    /// Circuit name.
    pub circuit: NonEmptyString,
    /// Country.
    pub country: NonEmptyString,
    /// Sessions, sorted by start, the race last (**F1-1**).
    pub sessions: Vec<F1Session>,
    /// Scheduled or cancelled.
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

str_enum! {
    /// Club or national team.
    pub enum TeamKind {
        /// A club.
        Club,
        /// A national team.
        National,
    }
}
str_enum! {
    /// Kind of competition.
    pub enum CompetitionKind {
        /// A domestic league.
        League,
        /// A cup (domestic or continental).
        Cup,
        /// A tournament or qualifier between national teams.
        International,
        /// A friendly (only followed for the favourite, **TL2**).
        Friendly,
    }
}
str_enum! {
    /// Match status, as set by the provider.
    pub enum MatchStatus {
        /// Not started.
        Scheduled,
        /// In play.
        Live,
        /// Half-time break.
        HalfTime,
        /// Finished.
        FullTime,
        /// Moved to a later date.
        Postponed,
        /// Won't be played.
        Cancelled,
        /// Stopped and not finished.
        Abandoned,
    }
}
str_enum! {
    /// The tracking lists, in display priority (**TL5**).
    pub enum TrackingListKind {
        /// The one favourite team: all its matches, with full details.
        Favourite,
        /// English clubs.
        England,
        /// German clubs.
        Germany,
        /// Spanish clubs.
        Spain,
        /// Italian clubs.
        Italy,
        /// French clubs.
        France,
        /// Champions League matches between clubs on the club lists (**TL6**); holds no teams of
        /// its own.
        Europe,
        /// National teams.
        National,
    }
}

impl TrackingListKind {
    /// Display priority (TL5): Favourite > England > Germany > Spain > Italy > France > Europe > National.
    pub fn rank(self) -> u8 {
        Self::ALL.iter().position(|k| *k == self).unwrap_or(0) as u8
    }
    /// A list of clubs from one country (England … France).
    pub fn is_country(self) -> bool {
        matches!(self, Self::England | Self::Germany | Self::Spain | Self::Italy | Self::France)
    }
    /// The kind of team the list holds (**TL3**); `None` for Europe, which holds none.
    pub fn team_kind(self) -> Option<TeamKind> {
        match self {
            Self::Europe => None,
            Self::National => Some(TeamKind::National),
            _ => Some(TeamKind::Club),
        }
    }
}

/// A team the app follows by default: its usual name and other names the provider may use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DefaultTeam {
    /// The name shown when the provider doesn't know the team.
    pub name: &'static str,
    /// Three-letter code shown before each event of a match.
    pub code: &'static str,
    /// Other names to match (folded: lower case, no accents).
    pub aliases: &'static [&'static str],
}

/// The built-in teams of each list (**TL7**). Europe has none: it is the union of the club lists.
pub fn default_teams(kind: TrackingListKind) -> &'static [DefaultTeam] {
    use TrackingListKind::*;
    match kind {
        Favourite => &[DefaultTeam { name: "Liverpool", code: "LIV", aliases: &["liverpool fc"] }],
        England => &[
            DefaultTeam { name: "Arsenal", code: "ARS", aliases: &["arsenal fc"] },
            DefaultTeam { name: "Manchester City", code: "MCI", aliases: &["man city", "manchester city fc"] },
            DefaultTeam {
                name: "Manchester United",
                code: "MUN",
                aliases: &["man united", "man utd", "manchester united fc"],
            },
            DefaultTeam { name: "Chelsea", code: "CHE", aliases: &["chelsea fc"] },
            DefaultTeam { name: "Tottenham Hotspur", code: "TOT", aliases: &["tottenham", "spurs"] },
            DefaultTeam {
                name: "Brighton & Hove Albion",
                code: "BHA",
                aliases: &["brighton", "brighton and hove albion"],
            },
            DefaultTeam { name: "Newcastle United", code: "NEW", aliases: &["newcastle"] },
            DefaultTeam { name: "Aston Villa", code: "AVL", aliases: &["aston villa fc"] },
            DefaultTeam { name: "Brentford", code: "BRE", aliases: &["brentford fc"] },
        ],
        Germany => &[
            DefaultTeam {
                name: "Bayern Munich",
                code: "BAY",
                aliases: &["bayern munchen", "fc bayern munchen", "bayern", "fc bayern"],
            },
            DefaultTeam { name: "Borussia Dortmund", code: "BVB", aliases: &["dortmund", "bvb"] },
        ],
        Spain => &[
            DefaultTeam { name: "Barcelona", code: "BAR", aliases: &["fc barcelona", "barca"] },
            DefaultTeam { name: "Real Madrid", code: "RMA", aliases: &["real madrid cf"] },
            DefaultTeam {
                name: "Atletico Madrid",
                code: "ATM",
                aliases: &["atletico de madrid", "club atletico de madrid", "atleti"],
            },
        ],
        Italy => &[
            DefaultTeam { name: "Juventus", code: "JUV", aliases: &["juventus fc", "juve"] },
            DefaultTeam {
                name: "Inter Milan",
                code: "INT",
                aliases: &["inter", "internazionale", "fc internazionale milano", "inter milano"],
            },
            DefaultTeam { name: "AC Milan", code: "MIL", aliases: &["milan", "ac milan"] },
            DefaultTeam { name: "Roma", code: "ROM", aliases: &["as roma"] },
            DefaultTeam { name: "Napoli", code: "NAP", aliases: &["ssc napoli"] },
            DefaultTeam { name: "Lazio", code: "LAZ", aliases: &["ss lazio"] },
            DefaultTeam { name: "Como", code: "COM", aliases: &["como 1907"] },
        ],
        France => &[DefaultTeam {
            name: "Paris Saint-Germain",
            code: "PSG",
            aliases: &["psg", "paris sg", "paris saint germain"],
        }],
        Europe => &[],
        National => &[
            DefaultTeam { name: "Spain", code: "ESP", aliases: &[] },
            DefaultTeam { name: "Argentina", code: "ARG", aliases: &[] },
            DefaultTeam { name: "France", code: "FRA", aliases: &[] },
            DefaultTeam { name: "England", code: "ENG", aliases: &[] },
            DefaultTeam { name: "Portugal", code: "POR", aliases: &[] },
            DefaultTeam { name: "Brazil", code: "BRA", aliases: &[] },
            DefaultTeam { name: "Morocco", code: "MAR", aliases: &[] },
            DefaultTeam { name: "Belgium", code: "BEL", aliases: &[] },
            DefaultTeam { name: "Netherlands", code: "NED", aliases: &["holland"] },
            DefaultTeam { name: "Colombia", code: "COL", aliases: &[] },
            DefaultTeam { name: "Germany", code: "GER", aliases: &[] },
            DefaultTeam { name: "Switzerland", code: "SUI", aliases: &[] },
            DefaultTeam { name: "Mexico", code: "MEX", aliases: &[] },
            DefaultTeam { name: "Italy", code: "ITA", aliases: &[] },
            DefaultTeam { name: "Croatia", code: "CRO", aliases: &[] },
            DefaultTeam { name: "Senegal", code: "SEN", aliases: &[] },
            DefaultTeam { name: "Egypt", code: "EGY", aliases: &[] },
            DefaultTeam {
                name: "Côte d'Ivoire",
                code: "CIV",
                aliases: &["ivory coast", "cote divoire", "cote d ivoire"],
            },
            DefaultTeam { name: "Nigeria", code: "NGA", aliases: &[] },
            DefaultTeam { name: "Algeria", code: "ALG", aliases: &[] },
            DefaultTeam {
                name: "DR Congo",
                code: "COD",
                aliases: &["congo dr", "democratic republic of the congo", "dr congo"],
            },
            DefaultTeam { name: "Cameroon", code: "CMR", aliases: &[] },
            DefaultTeam { name: "United States", code: "USA", aliases: &["usa", "united states of america", "us"] },
            DefaultTeam { name: "Kenya", code: "KEN", aliases: &[] },
            DefaultTeam { name: "South Sudan", code: "SSD", aliases: &[] },
            DefaultTeam { name: "Uruguay", code: "URU", aliases: &[] },
            DefaultTeam { name: "Norway", code: "NOR", aliases: &[] },
            DefaultTeam { name: "Turkey", code: "TUR", aliases: &["turkiye"] },
            DefaultTeam { name: "Poland", code: "POL", aliases: &[] },
            DefaultTeam { name: "Serbia", code: "SRB", aliases: &[] },
            DefaultTeam { name: "Sweden", code: "SWE", aliases: &[] },
            DefaultTeam { name: "Scotland", code: "SCO", aliases: &[] },
            DefaultTeam { name: "Japan", code: "JPN", aliases: &[] },
        ],
    }
}

/// Lower case, accents and punctuation removed, single spaces: how names are compared.
pub fn fold_name(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars().flat_map(char::to_lowercase) {
        let c = match c {
            'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ø' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            'ş' | 'ș' => 's',
            'ğ' => 'g',
            c if c.is_alphanumeric() => c,
            _ => ' ',
        };
        out.push(c);
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The flag of a national team, by its code in the app's flags (`es`, `gb-eng`): the built-in
/// nations and some they often meet. `None` for any other.
pub fn nation_flag(name: &str) -> Option<&'static str> {
    const FLAGS: &[(&str, &str)] = &[
        ("Spain", "es"),
        ("Argentina", "ar"),
        ("France", "fr"),
        ("England", "gb-eng"),
        ("Portugal", "pt"),
        ("Brazil", "br"),
        ("Morocco", "ma"),
        ("Belgium", "be"),
        ("Netherlands", "nl"),
        ("Colombia", "co"),
        ("Germany", "de"),
        ("Switzerland", "ch"),
        ("Mexico", "mx"),
        ("Italy", "it"),
        ("Croatia", "hr"),
        ("Senegal", "sn"),
        ("Egypt", "eg"),
        ("Côte d'Ivoire", "ci"),
        ("Nigeria", "ng"),
        ("Algeria", "dz"),
        ("DR Congo", "cd"),
        ("Cameroon", "cm"),
        ("United States", "us"),
        ("Kenya", "ke"),
        ("South Sudan", "ss"),
        ("Uruguay", "uy"),
        ("Norway", "no"),
        ("Turkey", "tr"),
        ("Poland", "pl"),
        ("Serbia", "rs"),
        ("Sweden", "se"),
        ("Scotland", "gb-sct"),
        ("Japan", "jp"),
        ("Denmark", "dk"),
        ("Austria", "at"),
        ("Ecuador", "ec"),
        ("Wales", "gb-wls"),
        ("Ukraine", "ua"),
        ("South Korea", "kr"),
        ("Korea Republic", "kr"),
        ("Australia", "au"),
        ("Canada", "ca"),
        ("Ghana", "gh"),
        ("Tunisia", "tn"),
        ("South Africa", "za"),
        ("Chile", "cl"),
        ("Peru", "pe"),
        ("Paraguay", "py"),
    ];
    let known = default_teams(TrackingListKind::National).iter().find(|d| d.score(name) == 2).map(|d| d.name);
    let name = known.map_or_else(|| fold_name(name), fold_name);
    FLAGS.iter().find(|(n, _)| fold_name(n) == name).map(|(_, f)| *f)
}

/// The three-letter code of a team: its built-in code, else a 3-letter short name from the
/// provider, else the first letters of its name ("Burnley" → "BUR", "West Ham United" → "WHU").
pub fn team_code(name: &str, short: Option<&str>) -> String {
    let built_in = TrackingListKind::ALL.iter().flat_map(|k| default_teams(*k)).find(|d| d.score(name) == 2);
    if let Some(d) = built_in {
        return d.code.into();
    }
    if let Some(s) = short.map(str::trim).filter(|s| s.chars().count() == 3 && s.chars().all(char::is_alphanumeric)) {
        return s.to_uppercase();
    }
    let words: Vec<String> = fold_name(name)
        .split(' ')
        .filter(|w| !["fc", "cf", "afc", "sc", "ac", "as", "ss", "ssc", "the", "de", "of"].contains(w))
        .map(str::to_string)
        .collect();
    let code: String = if words.len() >= 3 {
        words.iter().take(3).filter_map(|w| w.chars().next()).collect()
    } else if words.len() == 2 {
        words[0].chars().take(1).chain(words[1].chars().take(2)).collect()
    } else {
        words.first().map(|w| w.chars().take(3).collect()).unwrap_or_default()
    };
    if code.is_empty() { "???".into() } else { code.to_uppercase() }
}

impl DefaultTeam {
    /// How well a provider name matches: 2 exactly (name or alias, ignoring "FC" and the like),
    /// 1 as its first words ("Brentford" in "Brentford B"), 0 not at all.
    pub fn score(&self, provider_name: &str) -> u8 {
        // "FC", "CF", "AFC" around a name don't tell teams apart
        let p = fold_name(provider_name)
            .split(' ')
            .filter(|w| !["fc", "cf", "afc"].contains(w))
            .collect::<Vec<_>>()
            .join(" ");
        let names = std::iter::once(fold_name(self.name)).chain(self.aliases.iter().map(|a| fold_name(a)));
        let mut best = 0;
        for n in names {
            if p == n {
                return 2;
            }
            if p.starts_with(&format!("{n} ")) || n.starts_with(&format!("{p} ")) {
                best = 1;
            }
        }
        best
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
/// A soccer team (fetched cache).
pub struct Team {
    /// Local id.
    pub id: Id,
    /// Where it was fetched from.
    pub source: SourceRef,
    /// Full name.
    pub name: NonEmptyString,
    /// Short name, when the provider has one.
    pub short_name: Option<NonEmptyString>,
    /// Country (for national teams, the nation).
    pub country: NonEmptyString,
    /// Club or national team.
    pub kind: TeamKind,
    /// Badge image URL.
    pub logo: Option<Url>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// A soccer competition (fetched cache).
pub struct Competition {
    /// Local id.
    pub id: Id,
    /// Where it was fetched from.
    pub source: SourceRef,
    /// Name.
    pub name: NonEmptyString,
    /// Country, for domestic competitions.
    pub country: Option<NonEmptyString>,
    /// League, cup, international or friendly.
    pub kind: CompetitionKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
/// A match score.
pub struct Score {
    /// Home goals.
    pub home: u8,
    /// Away goals.
    pub away: u8,
    /// Penalty shoot-out (home, away), if there was one.
    pub penalties: Option<(u8, u8)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// A player in a lineup.
pub struct Player {
    /// Name.
    pub name: NonEmptyString,
    /// Shirt number.
    pub number: Option<u8>,
    /// Position (e.g. `GK`).
    pub position: Option<NonEmptyString>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// One team's lineup.
pub struct TeamLineup {
    /// Formation (e.g. `4-3-3`).
    pub formation: Option<NonEmptyString>,
    /// Starting players (normally 11; **M3** warns otherwise).
    pub starting: Vec<Player>,
    /// Substitutes.
    pub bench: Vec<Player>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// Both lineups of a match.
pub struct Lineups {
    /// Home team.
    pub home: TeamLineup,
    /// Away team.
    pub away: TeamLineup,
    /// When they were fetched.
    pub fetched_at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// A soccer match (fetched cache), kept only while some list tracks it (**M4**).
pub struct Match {
    /// Local id.
    pub id: Id,
    /// Where it was fetched from.
    pub source: SourceRef,
    /// Competition (local id).
    pub competition_id: Id,
    /// Season label (e.g. `2026/27`).
    pub season: NonEmptyString,
    /// Stage or round (e.g. `Quarter-final`).
    pub stage: Option<NonEmptyString>,
    /// Whether this is a competition final.
    pub is_final: bool,
    /// Home team (local id).
    pub home_team_id: Id,
    /// Away team (local id; differs from home, **M1**).
    pub away_team_id: Id,
    /// Kickoff time.
    pub kickoff: Timestamp,
    /// Stadium.
    pub venue: Option<NonEmptyString>,
    /// Provider status; only moves forward.
    pub status: MatchStatus,
    /// Score; present exactly once the match has started (**M2**).
    pub score: Option<Score>,
    /// Minute, while live.
    pub minute: Option<u8>,
    /// **M4**: why the match is in the app.
    pub tracked_by: Vec<TrackingListKind>,
    /// Lineups, when published.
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
    /// Provider's team id.
    pub provider_id: NonEmptyString,
    /// Name, for display.
    pub name: NonEmptyString,
    /// Club or national team (**TL3**).
    pub kind: TeamKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// One of the built-in lists, with its teams as the provider knows them (**TL7**).
pub struct TrackingList {
    /// Record header.
    pub meta: Meta,
    /// **TL1**: one list per kind (unique in the DB).
    pub kind: TrackingListKind,
    /// The default teams the provider knows (one for Favourite, **TL1**; no duplicates, **TL4**).
    pub teams: Vec<ExternalTeamRef>,
    /// Default teams the provider doesn't know (yet), by their default name (**TL7**).
    pub missing: Vec<NonEmptyString>,
}
impl_record!(TrackingList, "TrackingList");

impl TrackingList {
    /// An empty list of `kind` (its teams are matched to the provider later).
    pub fn new(clock: &dyn Clock, kind: TrackingListKind) -> Self {
        Self { meta: Meta::new(clock), kind, teams: vec![], missing: vec![] }
    }

    /// TL1 (Favourite has at most one team), TL3, TL4.
    pub fn validate(&self, clock: &dyn Clock) -> DomainResult<()> {
        let mut c = Checks::new();
        c.extend(self.meta.validate(clock.now()));
        c.require(self.kind != TrackingListKind::Favourite || self.teams.len() <= 1, "TL1", || {
            "the favourite list holds one team".into()
        });
        let ok = match self.kind.team_kind() {
            None => self.teams.is_empty(),
            Some(want) => self.teams.iter().all(|t| t.kind == want),
        };
        c.require(ok, "TL3", || match self.kind.team_kind() {
            None => "the Europe list holds no teams of its own".into(),
            Some(k) => format!("the {} list holds {} teams only", self.kind.as_str(), k.as_str()),
        });
        let mut ids: Vec<&str> = self.teams.iter().map(|t| t.provider_id.as_str()).collect();
        ids.sort_unstable();
        ids.dedup();
        c.require(ids.len() == self.teams.len(), "TL4", || "a team is on the list twice".into());
        c.finish()
    }

    /// **TL7**: sets the list to the default teams the provider knows, and the names it doesn't.
    pub fn try_set_teams(
        self,
        clock: &dyn Clock,
        teams: Vec<ExternalTeamRef>,
        missing: Vec<NonEmptyString>,
    ) -> DomainResult<Self> {
        edit_record(self, clock, Self::validate, |v| {
            v.teams = teams;
            v.missing = missing;
            Ok(())
        })
    }

    /// Whether the list has the team with this provider id.
    pub fn has_team(&self, provider_id: &str) -> bool {
        self.teams.iter().any(|t| t.provider_id.as_str() == provider_id)
    }
}

/// What list matching needs to know about a match (provider ids).
#[derive(Debug, Clone, Copy)]
pub struct MatchView<'a> {
    /// Competition name (to recognise the Champions League).
    pub competition_name: &'a str,
    /// Competition kind.
    pub competition_kind: CompetitionKind,
    /// Provider id of the home team.
    pub home: &'a str,
    /// Provider id of the away team.
    pub away: &'a str,
    /// Whether it's a final.
    pub is_final: bool,
}

/// The men's UEFA Champions League (by name).
pub fn is_champions_league(name: &str) -> bool {
    let n = fold_name(name);
    n.contains("champions league")
        && !n.contains("women")
        && !["afc", "caf", "concacaf"].iter().any(|x| n.starts_with(x))
}

/// **TL2**, **TL5**, **TL6**, **TL8**: every list that tracks the match, by priority.
///
/// - Favourite: any match of the favourite team, friendlies included.
/// - Friendlies count for nobody else (TL2).
/// - Both teams on the club lists (Favourite included): a Champions League match (final
///   included) is Europe's (TL6); a league match or a domestic cup final belongs to the country
///   lists of its teams (TL8).
/// - Both teams on the National list: an official tournament or qualifier (TL8).
pub fn tracked_by(lists: &[TrackingList], m: &MatchView<'_>) -> Vec<TrackingListKind> {
    use TrackingListKind::*;
    let live: Vec<&TrackingList> = lists.iter().filter(|l| l.meta.is_live()).collect();
    let on = |kind: TrackingListKind, id: &str| live.iter().any(|l| l.kind == kind && l.has_team(id));
    let club = |id: &str| live.iter().any(|l| (l.kind == Favourite || l.kind.is_country()) && l.has_team(id));
    let mut out = vec![];
    if on(Favourite, m.home) || on(Favourite, m.away) {
        out.push(Favourite);
    }
    if m.competition_kind != CompetitionKind::Friendly {
        if club(m.home) && club(m.away) {
            if is_champions_league(m.competition_name) {
                out.push(Europe);
            } else if m.competition_kind == CompetitionKind::League
                || (m.competition_kind == CompetitionKind::Cup && m.is_final)
            {
                for l in live.iter().filter(|l| l.kind.is_country()) {
                    if l.has_team(m.home) || l.has_team(m.away) {
                        out.push(l.kind);
                    }
                }
            }
        }
        if m.competition_kind == CompetitionKind::International && on(National, m.home) && on(National, m.away) {
            out.push(National);
        }
    }
    out.sort_by_key(|k| k.rank());
    out.dedup();
    out
}

// ───────────────────────────── Match details ─────────────────────────────

str_enum! {
    /// Which side of a match.
    pub enum Side {
        /// The home team.
        Home,
        /// The away team.
        Away,
    }
}

str_enum! {
    /// What happened in a match event.
    pub enum EventKind {
        /// A goal.
        Goal,
        /// A penalty scored.
        PenaltyGoal,
        /// An own goal (credited to the other side).
        OwnGoal,
        /// A penalty missed or saved.
        MissedPenalty,
        /// A yellow card.
        YellowCard,
        /// A second yellow, so a sending-off.
        SecondYellow,
        /// A straight red card.
        RedCard,
        /// A substitution: `player` on, `related` off.
        Substitution,
        /// A video review decision.
        Var,
        /// Anything else the provider reports.
        Other,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// One event of a match, in order.
pub struct MatchEvent {
    /// Minute (`45` in `45+2'`).
    pub minute: Option<u16>,
    /// Added time (`2` in `45+2'`).
    pub added: Option<u16>,
    /// The side it is for.
    pub side: Option<Side>,
    /// What happened.
    pub kind: EventKind,
    /// The player (the scorer, the one booked, the one coming on).
    pub player: Option<String>,
    /// The other player (the assist, the one going off).
    pub related: Option<String>,
    /// More words from the provider.
    pub detail: Option<String>,
    /// The score after the event, when it changed it.
    pub score: Option<(u8, u8)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// One team statistic of a match ("Possession", "54%", "46%").
pub struct TeamStat {
    /// What it is.
    pub name: String,
    /// The home team's value.
    pub home: String,
    /// The away team's value.
    pub away: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// A player missing the match.
pub struct Injury {
    /// The side.
    pub side: Option<Side>,
    /// The player.
    pub player: String,
    /// Why (injury, suspension), when given.
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// Everything stored about a finished favourite-team match, fetched once so it can be read
/// offline (**MD1**).
pub struct MatchDetails {
    /// The match (local id).
    pub match_id: Id,
    /// Goals, cards, substitutions … in order.
    pub events: Vec<MatchEvent>,
    /// Whether `events` is the full stream (cards, substitutions) or goals only (the plan
    /// decides).
    pub full_events: bool,
    /// Team statistics.
    pub stats: Vec<TeamStat>,
    /// Lineups, when the provider has them.
    pub lineups: Option<Lineups>,
    /// Players missing the match.
    pub injuries: Vec<Injury>,
    /// When it was last fetched.
    pub fetched_at: Timestamp,
    /// How many times it has been fetched.
    pub attempts: u8,
    /// Nothing more to fetch (the statistics are in, or it was tried long enough).
    pub complete: bool,
}

impl MatchDetails {
    /// **MD1**: whether to fetch again at `now`, for a match that ended at `ended`. Statistics
    /// post about 30 minutes after full time, so the first fetch is then; while they are missing
    /// it is tried again after 2 and 6 hours, then left as it is.
    pub fn due(existing: Option<&MatchDetails>, ended: Timestamp, now: Timestamp) -> bool {
        let at = |mins: i64| ended + SignedDuration::from_mins(mins);
        match existing {
            None => now >= at(30),
            Some(d) if d.complete => false,
            Some(d) => [120, 360].iter().any(|m| now >= at(*m) && d.fetched_at < at(*m)),
        }
    }
}

// ───────────────────────────── F1 results ─────────────────────────────

str_enum! {
    /// Which results of a session.
    pub enum ResultKind {
        /// Practice, qualifying, sprint qualifying and sprint results, fetched once after the
        /// session.
        Session,
        /// The race order at the flag, polled every minute for ten minutes after the race.
        FinishOrder,
        /// The race result after the stewards, fetched 6 and 9 hours after the race.
        Classification,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// One driver's line in a session's results.
pub struct ResultRow {
    /// Finishing or classified position (`None` when not classified).
    pub position: Option<u8>,
    /// Driver.
    pub driver: String,
    /// Team.
    pub team: Option<String>,
    /// Best lap in seconds.
    pub best_lap_seconds: Option<Decimal>,
    /// Gap to the leader in seconds.
    pub gap_seconds: Option<Decimal>,
    /// Laps completed.
    pub laps: Option<u16>,
    /// Did not finish.
    pub dnf: bool,
    /// Points given for it, once known. A race cut short gives fewer than the usual scale.
    #[serde(default)]
    pub points: Option<Decimal>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// A session's results as stored (**F1-2**).
pub struct SessionResults {
    /// The weekend (local id).
    pub weekend_id: Id,
    /// The session.
    pub session: F1SessionKind,
    /// Which results.
    pub kind: ResultKind,
    /// The lines, by position.
    pub rows: Vec<ResultRow>,
    /// When they were fetched.
    pub fetched_at: Timestamp,
    /// How many times they have been fetched.
    pub attempts: u8,
}

/// When a session is taken to have ended: its end, or for sessions without one, its start plus
/// two hours for a race and one hour otherwise.
pub fn session_end(s: &F1Session) -> Timestamp {
    s.end.unwrap_or_else(|| {
        let hours = if s.kind == F1SessionKind::Race { 2 } else { 1 };
        s.start + SignedDuration::from_hours(hours)
    })
}

/// **F1-2**: which results of a session to fetch at `now`, given what is stored.
///
/// - Every session but the race: its results once, 10 minutes after it ends; while they come
///   back empty, again each hour, up to 4 tries.
/// - The race: the finish order every minute from 1 to 10 minutes after it ends, and the
///   classification 6 and 9 hours after it ends.
pub fn results_due(s: &F1Session, stored: &[SessionResults], now: Timestamp) -> Vec<ResultKind> {
    let end = session_end(s);
    let at = |mins: i64| end + SignedDuration::from_mins(mins);
    let get = |k: ResultKind| stored.iter().find(|r| r.session == s.kind && r.kind == k);
    let mut out = vec![];
    if s.kind == F1SessionKind::Race {
        if now >= at(1)
            && now <= at(10)
            && get(ResultKind::FinishOrder).is_none_or(|r| r.fetched_at + SignedDuration::from_secs(55) <= now)
        {
            out.push(ResultKind::FinishOrder);
        }
        let c = get(ResultKind::Classification);
        if [360, 540].iter().any(|m| now >= at(*m) && c.is_none_or(|r| r.fetched_at < at(*m))) {
            out.push(ResultKind::Classification);
        }
    } else {
        let due = match get(ResultKind::Session) {
            None => now >= at(10),
            Some(r) => r.rows.is_empty() && r.attempts < 4 && r.fetched_at + SignedDuration::from_hours(1) <= now,
        };
        if due {
            out.push(ResultKind::Session);
        }
    }
    out
}

// ───────────────────────────── Films ─────────────────────────────

/// **FE1**: `tt` followed by at least 7 digits.
pub fn is_imdb_id(s: &str) -> bool {
    s.strip_prefix("tt").is_some_and(|d| d.len() >= 7 && d.bytes().all(|b| b.is_ascii_digit()))
}

str_enum! {
    /// Whether a title is one film or a series.
    pub enum FilmKind {
        /// A film.
        Movie,
        /// A series, watched by the episode.
        Series,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
/// How many episodes a season of a series has.
pub struct Season {
    /// Its number, from 1.
    pub number: u16,
    /// How many episodes it has.
    pub episodes: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
/// One episode of a series.
pub struct Episode {
    /// The season, from 1.
    pub season: u16,
    /// Its number in the season, from 1.
    pub episode: u16,
}

/// How much of a season has been watched: shown as `2/10`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeasonProgress {
    /// The season's number.
    pub season: u16,
    /// Episodes watched.
    pub watched: u16,
    /// Episodes there are.
    pub total: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// A film or series (fetched cache) from the IMDb API.
pub struct Film {
    /// Local id.
    pub id: Id,
    /// Where it was fetched from.
    pub source: SourceRef,
    /// IMDb id (`tt` + 7 or more digits, **FE1**).
    pub imdb_id: NonEmptyString,
    /// Title.
    pub title: NonEmptyString,
    /// Release year.
    pub year: Option<u16>,
    /// Runtime in minutes.
    pub runtime_mins: Option<u16>,
    /// Genres.
    pub genres: Vec<NonEmptyString>,
    /// Poster image URL.
    pub poster: Option<Url>,
    /// IMDb rating (0–10).
    pub imdb_rating: Option<Decimal>,
    /// A film or a series.
    pub kind: FilmKind,
    /// The seasons of a series; none for a film.
    pub seasons: Vec<Season>,
    /// Where to watch the trailer.
    pub trailer: Option<Url>,
}

impl Film {
    /// **FE1**: the IMDb id format.
    pub fn validate(&self) -> DomainResult<()> {
        if !is_imdb_id(self.imdb_id.as_str()) {
            return Err(DomainError::rule("FE1", "an IMDb id looks like tt0123456"));
        }
        Ok(())
    }
}

str_enum! {
    /// Whether a film has been watched. The stored names stay as they are; [`FilmEntryStatus::label`]
    /// is what to show.
    pub enum FilmEntryStatus {
        /// Not watched yet.
        Watchlist,
        /// Watched at least once.
        Watched,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
/// One time the film was watched.
pub struct Viewing {
    /// Date watched.
    pub on: Date,
    /// Rating given that time (1–10, **FE3**).
    pub rating: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// The user's entry for a film. There is one kind of entry, and [`FilmEntry::status`] says whether
/// it has been watched; logging and removing viewings moves it.
pub struct FilmEntry {
    /// Record header.
    pub meta: Meta,
    /// IMDb id; one entry per film (**FE1**).
    pub imdb_id: NonEmptyString,
    /// To watch, or watched: watched exactly when there are viewings (**FE2**).
    pub status: FilmEntryStatus,
    /// When it was added.
    pub added_at: Timestamp,
    /// Viewings, in date order (**FE2**).
    pub viewings: Vec<Viewing>,
    /// The user's rating (1–10, **FE3**).
    pub my_rating: Option<u8>,
    /// Notes.
    pub notes: Option<Markdown>,
    /// Tags (no duplicates, **TG2**).
    pub tags: Vec<Ref<Tag>>,
    /// The episodes of a series that were watched, in order (**FE4**).
    #[serde(default)]
    pub episodes: Vec<Episode>,
}
impl_record!(FilmEntry, "FilmEntry");

/// Every episode of `seasons`, in order.
fn every_episode(seasons: &[Season]) -> Vec<Episode> {
    let of = |s: &Season| {
        let season = s.number;
        (1..=s.episodes).map(move |episode| Episode { season, episode })
    };
    let mut all: Vec<Episode> = seasons.iter().flat_map(of).collect();
    all.sort_unstable();
    all.dedup();
    all
}

fn rating_ok(r: Option<u8>) -> bool {
    r.is_none_or(|r| (1..=10).contains(&r))
}

impl FilmEntry {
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
        c.require(self.episodes.is_sorted_by(|a, b| a < b), "FE4", || {
            "watched episodes are in order, each of them once".into()
        });
        c.require(
            self.episodes.iter().all(|e| (1..=999).contains(&e.season) && (1..=9999).contains(&e.episode)),
            "FE4",
            || "seasons and episodes are numbered from 1".into(),
        );
        c.finish()
    }
    /// Whether `e` was watched. A series logged as watched without choosing episodes counts as
    /// watched in full.
    pub fn has_watched(&self, e: Episode) -> bool {
        if self.episodes.is_empty() { !self.viewings.is_empty() } else { self.episodes.binary_search(&e).is_ok() }
    }
    /// How much of each season was watched, in order.
    pub fn progress(&self, seasons: &[Season]) -> Vec<SeasonProgress> {
        let count = |s: &Season| {
            let season = s.number;
            (1..=s.episodes).filter(move |n| self.has_watched(Episode { season, episode: *n }))
        };
        seasons
            .iter()
            .map(|s| SeasonProgress { season: s.number, watched: count(s).count() as u16, total: s.episodes })
            .collect()
    }
    /// How a series stands: from its episodes, and from its viewings while none was chosen.
    pub fn series_state(&self, seasons: &[Season]) -> SeriesState {
        if self.episodes.is_empty() {
            return if self.viewings.is_empty() { SeriesState::ToWatch } else { SeriesState::Watched };
        }
        let done = self.progress(seasons);
        match !done.is_empty() && done.iter().all(|p| p.watched >= p.total) {
            true => SeriesState::Watched,
            false => SeriesState::Watching,
        }
    }
    /// Days from adding to the first viewing (insight).
    pub fn days_to_watch(&self) -> Option<i64> {
        let first = self.viewings.first()?;
        let added = self.added_at.to_zoned(jiff::tz::TimeZone::UTC).date();
        Some(i64::from((first.on - added).get_days()))
    }
}

/// How a series stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeriesState {
    /// Nothing watched yet.
    ToWatch,
    /// Some episodes watched.
    Watching,
    /// Every episode there is was watched.
    Watched,
}

impl SeriesState {
    /// The state in plain words.
    pub fn label(self) -> &'static str {
        match self {
            Self::ToWatch => "To watch",
            Self::Watching => "Watching",
            Self::Watched => "Watched",
        }
    }
}

impl FilmEntryStatus {
    /// The status in plain words: `To watch` or `Watched`.
    pub fn label(self) -> &'static str {
        match self {
            Self::Watchlist => "To watch",
            Self::Watched => "Watched",
        }
    }
}

impl FilmEntry {
    fn build(
        clock: &dyn Clock,
        imdb_id: NonEmptyString,
        viewings: Vec<Viewing>,
        rating: Option<u8>,
    ) -> DomainResult<Self> {
        let meta = Meta::new(clock);
        let mut d = Self {
            added_at: meta.created_at,
            meta,
            imdb_id,
            status: FilmEntryStatus::Watchlist,
            viewings,
            my_rating: rating,
            notes: None,
            tags: vec![],
            episodes: vec![],
        };
        d.set_status();
        d.validate(clock)?;
        Ok(d)
    }
    /// **FE2**: the status follows the viewings.
    fn set_status(&mut self) {
        self.status = if self.viewings.is_empty() { FilmEntryStatus::Watchlist } else { FilmEntryStatus::Watched };
    }
    fn edit(self, clock: &dyn Clock, f: impl FnOnce(&mut Self)) -> DomainResult<Self> {
        self.meta.ensure_active()?;
        let mut d = self;
        f(&mut d);
        d.set_status();
        d.meta.touch(clock);
        d.validate(clock)?;
        Ok(d)
    }
    /// A film to watch.
    pub fn try_new(clock: &dyn Clock, imdb_id: NonEmptyString) -> DomainResult<Self> {
        Self::build(clock, imdb_id, vec![], None)
    }
    /// A film already watched on `on`.
    pub fn try_new_watched(
        clock: &dyn Clock,
        imdb_id: NonEmptyString,
        on: Date,
        rating: Option<u8>,
    ) -> DomainResult<Self> {
        Self::build(clock, imdb_id, vec![Viewing { on, rating }], rating)
    }
    /// `log_watched(on, rating)`: first viewing or a rewatch.
    pub fn try_log_watched(self, clock: &dyn Clock, on: Date, rating: Option<u8>) -> DomainResult<Self> {
        self.edit(clock, |d| {
            d.viewings.push(Viewing { on, rating });
            d.viewings.sort_by_key(|v| v.on);
            if rating.is_some() {
                d.my_rating = rating;
            }
        })
    }
    /// `remove_last_viewing()`: back to "to watch" when none remain.
    pub fn try_remove_last_viewing(self, clock: &dyn Clock) -> DomainResult<Self> {
        if self.viewings.is_empty() {
            return Err(DomainError::rule("FE2", "there is no viewing to remove"));
        }
        self.edit(clock, |d| {
            d.viewings.pop();
        })
    }
    /// The whole of a series was watched on `on`: a viewing, and every episode there is.
    pub fn try_log_series_watched(
        self,
        clock: &dyn Clock,
        seasons: &[Season],
        on: Date,
        rating: Option<u8>,
    ) -> DomainResult<Self> {
        let mut e = self.try_log_watched(clock, on, rating)?;
        e.episodes = every_episode(seasons);
        Ok(e)
    }
    /// Sets which episodes of season `season` were watched (**FE4**); the other seasons stay.
    /// `seasons` are the seasons there are: a series logged as watched in full starts from all of
    /// their episodes. With no episode left, nothing of it was watched.
    pub fn try_set_season(
        self,
        clock: &dyn Clock,
        seasons: &[Season],
        season: u16,
        watched: &[u16],
    ) -> DomainResult<Self> {
        let mut episodes: Vec<Episode> = match self.episodes.is_empty() && !self.viewings.is_empty() {
            true => every_episode(seasons),
            false => self.episodes.clone(),
        };
        episodes.retain(|e| e.season != season);
        episodes.extend(watched.iter().map(|episode| Episode { season, episode: *episode }));
        episodes.sort_unstable();
        episodes.dedup();
        self.edit(clock, |d| {
            if episodes.is_empty() {
                d.viewings.clear();
            }
            d.episodes = episodes;
        })
    }
    /// Sets the notes.
    pub fn try_set_notes(self, clock: &dyn Clock, notes: Option<Markdown>) -> DomainResult<Self> {
        self.edit(clock, |d| d.notes = notes)
    }
    /// Sets the user's rating (1–10, **FE3**).
    pub fn try_set_rating(self, clock: &dyn Clock, rating: Option<u8>) -> DomainResult<Self> {
        self.edit(clock, |d| d.my_rating = rating)
    }
    /// Sets the tags.
    pub fn try_set_tags(self, clock: &dyn Clock, tags: Vec<Ref<Tag>>) -> DomainResult<Self> {
        self.edit(clock, |d| d.tags = tags)
    }
}

// ───────────────────────────── Weather ─────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// A location the weather is fetched for.
pub struct WeatherLocation {
    /// Record header.
    pub meta: Meta,
    /// The location (must have coordinates, **W2**).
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
    /// Record-header checks.
    pub fn validate(&self, clock: &dyn Clock) -> DomainResult<()> {
        let mut c = Checks::new();
        c.extend(self.meta.validate(clock.now()));
        c.finish()
    }
    /// Marks this the primary location or not (the store keeps exactly one, **W2**).
    pub fn set_primary(self, clock: &dyn Clock, on: bool) -> DomainResult<Self> {
        edit_record(self, clock, Self::validate, |v| {
            v.is_primary = on;
            Ok(())
        })
    }
}

str_enum! {
    /// The sky in one hour, from the WMO weather code the forecast gives (Open-Meteo `weather_code`).
    pub enum Sky {
        /// Code 0.
        Clear,
        /// Codes 1–2.
        PartlyCloudy,
        /// Code 3.
        Cloudy,
        /// Codes 45, 48.
        Fog,
        /// Codes 51–55.
        Drizzle,
        /// Codes 61–65 and 80–82 (showers).
        Rain,
        /// Freezing drizzle or rain: codes 56, 57, 66, 67.
        Sleet,
        /// Codes 71–77, 85, 86.
        Snow,
        /// Codes 95–99 (with or without hail).
        Thunderstorm,
    }
}

str_enum! {
    /// What falls, for the rain bars.
    pub enum PrecipKind {
        /// Rain, drizzle or sleet.
        Rain,
        /// Snow.
        Snow,
        /// Rain with thunder.
        Thunder,
    }
}

impl Sky {
    /// The sky for a WMO weather code; `None` for codes outside the table.
    pub fn from_wmo(code: i64) -> Option<Sky> {
        Some(match code {
            0 => Sky::Clear,
            1 | 2 => Sky::PartlyCloudy,
            3 => Sky::Cloudy,
            45 | 48 => Sky::Fog,
            51..=55 => Sky::Drizzle,
            56 | 57 | 66 | 67 => Sky::Sleet,
            61..=65 | 80..=82 => Sky::Rain,
            71..=77 | 85 | 86 => Sky::Snow,
            95..=99 => Sky::Thunderstorm,
            _ => return None,
        })
    }

    /// What falls, if anything.
    pub fn precipitation(self) -> Option<PrecipKind> {
        match self {
            Sky::Drizzle | Sky::Rain | Sky::Sleet => Some(PrecipKind::Rain),
            Sky::Snow => Some(PrecipKind::Snow),
            Sky::Thunderstorm => Some(PrecipKind::Thunder),
            _ => None,
        }
    }

    /// Plain words for the UI ("partly cloudy").
    pub fn words(self) -> &'static str {
        match self {
            Sky::Clear => "clear",
            Sky::PartlyCloudy => "partly cloudy",
            Sky::Cloudy => "cloudy",
            Sky::Fog => "fog",
            Sky::Drizzle => "drizzle",
            Sky::Rain => "rain",
            Sky::Sleet => "sleet",
            Sky::Snow => "snow",
            Sky::Thunderstorm => "thunderstorm",
        }
    }
}

impl HourlyWeather {
    /// What falls this hour: from the sky when known; otherwise rain if any precipitation is
    /// forecast (older rows have no sky).
    pub fn precipitation(&self) -> Option<PrecipKind> {
        match self.sky {
            Some(s) => s.precipitation().or_else(|| (!self.precipitation_mm.is_zero()).then_some(PrecipKind::Rain)),
            None => (!self.precipitation_mm.is_zero()).then_some(PrecipKind::Rain),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// Weather for one hour at one location (fetched cache).
pub struct HourlyWeather {
    /// Weather location.
    pub weather_location_id: Id,
    /// Start of the hour.
    pub hour: Timestamp,
    /// Temperature in °C.
    pub temperature_c: Decimal,
    /// Chance of precipitation.
    pub precipitation_probability: Percent,
    /// Precipitation in mm.
    pub precipitation_mm: Decimal,
    /// The sky (None in rows fetched before it was stored).
    pub sky: Option<Sky>,
    /// Feels-like temperature in °C.
    pub apparent_c: Option<Decimal>,
    /// Relative humidity.
    pub humidity: Option<Percent>,
    /// Wind speed at 10 m in km/h.
    pub wind_kmh: Option<Decimal>,
    /// When the forecast was issued (**W1**).
    pub issued_at: Timestamp,
    /// The fetch that supplied it.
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
/// Sunrise and sunset for one day.
pub struct SunTimes {
    /// Date.
    pub date: Date,
    /// Sunrise.
    pub sunrise: Timestamp,
    /// Sunset.
    pub sunset: Timestamp,
}

str_enum! {
    /// Precipitation intensity.
    pub enum Intensity {
        /// Under 2.5 mm/h.
        Light,
        /// 2.5–7.6 mm/h.
        Moderate,
        /// 7.6–50 mm/h.
        Heavy,
        /// Over 50 mm/h.
        Violent,
    }
}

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
/// A continuous period of rain or snow (**W3**).
pub struct PrecipitationSpell {
    /// Weather location.
    pub weather_location_id: Id,
    /// Start.
    pub starts_at: Timestamp,
    /// None = continues past the forecast window.
    pub ends_at: Option<Timestamp>,
    /// Highest rate in mm/h.
    pub peak_rate_mm_h: Decimal,
    /// Intensity at the peak.
    pub peak_intensity: Intensity,
    /// Whether it is still ahead (a forecast) rather than observed.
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
