//! BigBallsData (`api.bigballsdata.com`): soccer teams, leagues and matches, and the F1
//! calendar. Auth: `x-api-key` header. Every response is `{ data, meta, error }`.
//!
//! Endpoints used (from the provider's OpenAPI document):
//! - `GET /v1/teams?sport=football&tournament=wc2026&limit&offset` (there is no name search, so
//!   the built-in teams are found in the listing; national teams come from `tournament=wc2026`)
//! - `GET /v1/teams/{id}/matches` (fixtures and results of one team)
//! - `GET /v1/matches?sport=football&status=live` (live poll)
//! - `GET /v1/matches/{id}/events?type=all|goals` (`all` needs a paid plan; `goals` is free)
//! - `GET /v1/matches/{id}/statistics` (posted about 30 minutes after full time)
//! - `GET /v1/matches/{id}?fields=lineups,injuries`
//! - `GET /v1/matches?sport=formula1` (calendar: one row per session)
//! - `GET /v1/matches/{session id}?fields=sessions` (a session's results)
//!
//! The response bodies are not documented field by field, so parsing goes through
//! [`super::json`] and accepts several shapes; rows that can't be read are skipped and counted.

use idazmahai_core::feeds::{
    CompetitionKind, EventKind, F1Session, F1SessionKind, F1WeekendStatus, Injury, Lineups, MatchEvent, MatchStatus,
    Player, ResultRow, Score, Side, TeamKind, TeamLineup, TeamStat, fold_name,
};
use idazmahai_core::time::Timestamp;
use idazmahai_core::types::NonEmptyString;
use serde_json::Value;

use super::json::{at, bool_, dec, int, list, str_, time};

fn nes(s: &str) -> Option<NonEmptyString> {
    NonEmptyString::parse(s.trim()).ok()
}

/// A team row: provider id, name, short name, country, kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamRow {
    /// Provider id.
    pub id: String,
    /// Name.
    pub name: String,
    /// Short name.
    pub short: Option<String>,
    /// Country (may be a 3-letter code or empty).
    pub country: String,
    /// Club or national team.
    pub kind: TeamKind,
}

/// Reads `/v1/teams`. `national` marks every row as a national team (the `tournament=wc2026`
/// listing); otherwise a row is national if the provider says so.
pub fn teams(v: &Value, national: bool) -> Vec<TeamRow> {
    list(v)
        .into_iter()
        .filter_map(|t| {
            let id = str_(t, &["id", "team_id", "uuid"])?;
            let name = str_(t, &["name", "display_name", "full_name"])?;
            let flagged = bool_(t, &["is_national", "national"]).unwrap_or(false)
                || str_(t, &["type", "team_type", "kind"]).is_some_and(|k| k.to_lowercase().contains("nation"));
            Some(TeamRow {
                id,
                short: str_(t, &["short_name", "abbreviation", "code"]),
                country: str_(t, &["country", "country_code", "nation", "country.name"]).unwrap_or_default(),
                kind: if national || flagged { TeamKind::National } else { TeamKind::Club },
                name,
            })
        })
        .collect()
}

/// Lower-cases and strips accents so "Atletico" finds "Atlético" (punctuation kept).
pub fn fold(s: &str) -> String {
    s.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ø' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ñ' => 'n',
            'ç' => 'c',
            c => c,
        })
        .collect()
}

/// Youth, reserve and women's sides, which never stand for a built-in team.
pub fn is_other_side(name: &str) -> bool {
    let n = format!(" {} ", fold_name(name));
    [
        " u17 ",
        " u18 ",
        " u19 ",
        " u20 ",
        " u21 ",
        " u23 ",
        " women ",
        " w ",
        " ii ",
        " b ",
        " reserves ",
        " youth ",
        " olympic ",
    ]
    .iter()
    .any(|w| n.contains(w))
}
/// Guesses a competition's kind from its name (the listing has no kind field).
pub fn competition_kind(name: &str) -> CompetitionKind {
    let n = fold(name);
    if n.contains("friendl") || n.contains("club friendlies") {
        CompetitionKind::Friendly
    } else if [
        "world cup",
        "euro",
        "copa america",
        "nations league",
        "africa cup",
        "afcon",
        "qualif",
        "asian cup",
        "gold cup",
    ]
    .iter()
    .any(|k| n.contains(k))
        && !n.contains("europa")
        && !n.contains("club world")
    {
        CompetitionKind::International
    } else if [
        "cup",
        "pokal",
        "copa",
        "coppa",
        "coupe",
        "shield",
        "super",
        "trophee",
        "trophy",
        "champions league",
        "europa",
        "conference",
    ]
    .iter()
    .any(|k| n.contains(k))
    {
        CompetitionKind::Cup
    } else {
        CompetitionKind::League
    }
}

/// A match as read from the provider, before it is tied to stored teams and competitions.
#[derive(Debug, Clone, PartialEq)]
pub struct MatchRow {
    /// Provider match id.
    pub id: String,
    /// Competition id and name.
    pub league: (String, String),
    /// Home team id and name.
    pub home: (String, String),
    /// Away team id and name.
    pub away: (String, String),
    /// Kickoff.
    pub kickoff: Timestamp,
    /// Status.
    pub status: MatchStatus,
    /// Score, for live and finished matches (**M2**).
    pub score: Option<Score>,
    /// Minute, while live.
    pub minute: Option<u8>,
    /// Venue.
    pub venue: Option<String>,
    /// Round / matchday / stage.
    pub stage: Option<String>,
    /// Season label (`2026/27`).
    pub season: String,
    /// Whether it is a final.
    pub is_final: bool,
    /// Badge images of the home and away team.
    pub logos: [Option<String>; 2],
}

/// The provider's status in our terms (`in_progress` = live, `suspended` = abandoned).
pub fn status(s: &str) -> Option<MatchStatus> {
    Some(match s.to_lowercase().replace(['-', ' '], "_").as_str() {
        "scheduled" | "not_started" | "ns" | "timed" | "upcoming" => MatchStatus::Scheduled,
        "live" | "in_progress" | "inplay" | "in_play" | "1h" | "2h" | "et" | "pen" => MatchStatus::Live,
        "halftime" | "half_time" | "ht" | "break" => MatchStatus::HalfTime,
        "finished" | "full_time" | "ft" | "aet" | "final" | "completed" | "ended" => MatchStatus::FullTime,
        "postponed" | "pst" => MatchStatus::Postponed,
        "cancelled" | "canceled" | "canc" => MatchStatus::Cancelled,
        "suspended" | "abandoned" | "abd" | "interrupted" => MatchStatus::Abandoned,
        _ => return None,
    })
}

fn side(m: &Value, which: &str) -> Option<(String, String)> {
    let id = str_(
        m,
        &[&format!("{which}.id"), &format!("{which}_team.id"), &format!("{which}_team_id"), &format!("{which}_id")],
    );
    let name = str_(
        m,
        &[
            &format!("{which}.name"),
            &format!("{which}_team.name"),
            &format!("{which}_team_name"),
            &format!("{which}_name"),
            &format!("{which}_team"),
            which,
        ],
    )?;
    Some((id.unwrap_or_else(|| format!("name:{name}")), name))
}

/// `2026/27` for a kickoff in Aug 2026 – Jul 2027.
pub fn season_label(kickoff: Timestamp) -> String {
    let d = kickoff.to_zoned(jiff::tz::TimeZone::UTC).date();
    let start = if d.month() >= 7 { d.year() } else { d.year() - 1 };
    format!("{start}/{:02}", (start + 1) % 100)
}

/// Reads a list of soccer matches. Returns the readable rows and how many were skipped.
pub fn matches(v: &Value) -> (Vec<MatchRow>, usize) {
    let rows = list(v);
    let total = rows.len();
    let out: Vec<MatchRow> = rows.into_iter().filter_map(match_row).collect();
    let skipped = total - out.len();
    (out, skipped)
}

/// Reads one match (`/v1/matches/{id}`).
pub fn one_match(v: &Value) -> Option<MatchRow> {
    at(v, "data").filter(|d| d.is_object()).and_then(match_row).or_else(|| match_row(v))
}

fn match_row(m: &Value) -> Option<MatchRow> {
    let id = str_(m, &["id", "match_id", "fixture_id", "game_id"])?;
    let kickoff = time(m, &["kickoff_utc", "kickoff", "start_time", "date", "utc_date", "starts_at"])?;
    let status =
        status(&str_(m, &["status", "status.short", "status.long", "state"]).unwrap_or_else(|| "scheduled".into()))?;
    let home = side(m, "home")?;
    let away = side(m, "away")?;
    let league_id = str_(m, &["league.id", "league_id", "competition.id", "competition_id", "league"])
        .unwrap_or_else(|| "unknown".into());
    let league_name = str_(m, &["league.name", "league_name", "competition.name", "competition_name", "league"])
        .unwrap_or_else(|| league_id.clone());
    let h = int(m, &["score.home", "home_score", "scores.home", "home.score", "goals.home"]);
    let a = int(m, &["score.away", "away_score", "scores.away", "away.score", "goals.away"]);
    let pens = match (
        int(m, &["score.penalties.home", "penalties.home", "home_penalties"]),
        int(m, &["score.penalties.away", "penalties.away", "away_penalties"]),
    ) {
        (Some(x), Some(y)) => Some((x.clamp(0, 99) as u8, y.clamp(0, 99) as u8)),
        _ => None,
    };
    let needs_score =
        matches!(status, MatchStatus::Live | MatchStatus::HalfTime | MatchStatus::FullTime | MatchStatus::Abandoned);
    let score = match (needs_score, h, a) {
        (true, Some(h), Some(a)) => {
            Some(Score { home: h.clamp(0, 99) as u8, away: a.clamp(0, 99) as u8, penalties: pens })
        }
        (true, _, _) if matches!(status, MatchStatus::Live | MatchStatus::HalfTime) => {
            Some(Score { home: 0, away: 0, penalties: None })
        }
        (true, _, _) => return None, // a finished match without a score can't be stored (M2)
        (false, _, _) => None,
    };
    let minute = if matches!(status, MatchStatus::Live | MatchStatus::HalfTime) {
        int(m, &["minute", "elapsed", "status.elapsed", "clock"]).map(|x| x.clamp(0, 130) as u8)
    } else {
        None
    };
    let stage = str_(m, &["round", "stage", "matchday", "round_name"])
        .map(|r| if r.chars().all(|c| c.is_ascii_digit()) { format!("Matchday {r}") } else { r });
    let is_final = stage.as_deref().is_some_and(|s| {
        let f = fold(s);
        f == "final" || f.ends_with(" final") && !f.contains("semi") && !f.contains("quarter")
    });
    let season = int(m, &["season", "season_year"])
        .map(|y| format!("{y}/{:02}", (y + 1) % 100))
        .unwrap_or_else(|| season_label(kickoff));
    Some(MatchRow {
        id,
        league: (league_id, league_name),
        home,
        away,
        kickoff,
        status,
        score,
        minute,
        venue: str_(m, &["venue.name", "venue", "stadium"]),
        stage,
        season,
        is_final,
        logos: ["home", "away"].map(|s| {
            let paths =
                [format!("{s}.logo_url"), format!("{s}.logo"), format!("{s}_team.logo_url"), format!("{s}_logo_url")];
            str_(m, &paths.each_ref().map(String::as_str))
        }),
    })
}

/// One F1 session row read from `/v1/matches?sport=formula1`.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionRow {
    /// Provider id.
    pub id: String,
    /// Grand Prix name (`Monaco Grand Prix`).
    pub event: String,
    /// Round, when given.
    pub round: Option<u8>,
    /// Circuit or venue.
    pub circuit: Option<String>,
    /// Country.
    pub country: Option<String>,
    /// Session kind.
    pub kind: F1SessionKind,
    /// Start.
    pub start: Timestamp,
    /// End, when given.
    pub end: Option<Timestamp>,
    /// Cancelled.
    pub cancelled: bool,
}

/// The session kind from a type or name (`practice` + `FP2` / `Practice 2`, `sprint_qualifying`, …).
pub fn session_kind(kind: &str, name: &str) -> Option<F1SessionKind> {
    let t = fold(&format!("{kind} {name}")).replace(['_', '-'], " ");
    Some(if t.contains("sprint") && (t.contains("qualif") || t.contains("shootout")) {
        F1SessionKind::SprintQualifying
    } else if t.contains("sprint") {
        F1SessionKind::Sprint
    } else if t.contains("qualif") {
        F1SessionKind::Qualifying
    } else if t.contains("practice") || t.contains("fp") {
        if t.contains('3') {
            F1SessionKind::Practice3
        } else if t.contains('2') {
            F1SessionKind::Practice2
        } else {
            F1SessionKind::Practice1
        }
    } else if t.contains("race") || t.contains("grand prix") {
        F1SessionKind::Race
    } else {
        return None;
    })
}

/// Reads the F1 calendar rows.
pub fn f1_sessions(v: &Value) -> Vec<SessionRow> {
    list(v)
        .into_iter()
        .filter_map(|s| {
            let id = str_(s, &["id", "session_id"])?;
            let event = str_(
                s,
                &[
                    "event_name",
                    "event",
                    "grand_prix",
                    "race_name",
                    "meeting_name",
                    "league.name",
                    "league",
                    "competition",
                ],
            )?;
            let kind = session_kind(
                &str_(s, &["session_type", "type", "session"]).unwrap_or_default(),
                &str_(s, &["session_name", "name", "title"]).unwrap_or_default(),
            )?;
            let start = time(s, &["kickoff_utc", "start_time", "start", "date_start", "starts_at", "date"])?;
            Some(SessionRow {
                id,
                round: int(s, &["round", "round_number", "meeting_round"]).map(|r| r.clamp(0, 255) as u8),
                circuit: str_(s, &["circuit.name", "circuit", "venue.name", "venue", "location"]),
                country: str_(s, &["country.name", "country", "location.country"]),
                kind,
                start,
                end: time(s, &["end_time", "end", "date_end", "ends_at"]),
                cancelled: str_(s, &["status"]).is_some_and(|x| fold(&x).contains("cancel")),
                event: event.replace(" - Race", "").trim().to_string(),
            })
        })
        .collect()
}

/// A race weekend built from its sessions.
#[derive(Debug, Clone, PartialEq)]
pub struct WeekendRow {
    /// Round (provider's, or the order of the race in the season).
    pub round: u8,
    /// Grand Prix name.
    pub name: String,
    /// Circuit.
    pub circuit: String,
    /// Country.
    pub country: String,
    /// Sessions, sorted, race last (**F1-1**).
    pub sessions: Vec<F1Session>,
    /// Weekend status.
    pub status: F1WeekendStatus,
    /// Stable external id (`f1-<season>-<round>`).
    pub external_id: String,
}

/// Groups sessions into weekends: by round when given, else by event name. Weekends without
/// a race, and sessions after the race, are dropped (**F1-1**). Rounds missing from the
/// provider are numbered by race date.
pub fn weekends(rows: &[SessionRow], season: i16) -> Vec<WeekendRow> {
    use std::collections::BTreeMap;
    let mut groups: BTreeMap<String, Vec<&SessionRow>> = BTreeMap::new();
    // A session without a round takes the round of another session of the same event.
    let mut rounds: std::collections::HashMap<String, u8> = std::collections::HashMap::new();
    for r in rows {
        if let Some(x) = r.round {
            rounds.entry(fold(&r.event)).or_insert(x);
        }
    }
    for r in rows {
        let key = r
            .round
            .or_else(|| rounds.get(&fold(&r.event)).copied())
            .map(|x| format!("r{x:03}"))
            .unwrap_or_else(|| fold(&r.event));
        groups.entry(key).or_default().push(r);
    }
    let mut out: Vec<WeekendRow> = groups
        .into_values()
        .filter_map(|mut g| {
            g.sort_by_key(|s| s.start);
            let race = g.iter().rposition(|s| s.kind == F1SessionKind::Race)?;
            g.truncate(race + 1);
            // One session per kind; of several race rows only the last one counts (F1-1).
            let mut seen = std::collections::HashSet::new();
            let sessions: Vec<F1Session> = g
                .iter()
                .enumerate()
                .filter(|(i, s)| if s.kind == F1SessionKind::Race { *i == race } else { seen.insert(s.kind) })
                .map(|(_, s)| F1Session {
                    provider_id: nes(&s.id),
                    kind: s.kind,
                    start: s.start,
                    end: s.end.filter(|e| *e > s.start),
                })
                .collect();
            let race_row = g[race];
            Some(WeekendRow {
                round: g.iter().find_map(|s| s.round).unwrap_or(0),
                name: race_row.event.clone(),
                circuit: g.iter().find_map(|s| s.circuit.clone()).unwrap_or_else(|| race_row.event.clone()),
                country: g.iter().find_map(|s| s.country.clone()).unwrap_or_else(|| "?".into()),
                status: if race_row.cancelled { F1WeekendStatus::Cancelled } else { F1WeekendStatus::Scheduled },
                sessions,
                external_id: String::new(),
            })
        })
        .collect();
    out.sort_by_key(|w| w.sessions.last().map(|s| s.start));
    let numbered = out.iter().all(|w| w.round > 0);
    for (i, w) in out.iter_mut().enumerate() {
        if !numbered {
            w.round = u8::try_from(i + 1).unwrap_or(u8::MAX);
        }
        w.external_id = format!("f1-{season}-{}", w.round);
    }
    out
}

/// The two teams of a match, to tell which side an event, lineup or injury belongs to.
#[derive(Debug, Clone, Default)]
pub struct Sides {
    /// Home team provider id.
    pub home_id: String,
    /// Away team provider id.
    pub away_id: String,
    /// Home team name.
    pub home_name: String,
    /// Away team name.
    pub away_name: String,
}

impl Sides {
    /// The side of a row from its team id or name, or a plain `home` / `away`.
    pub fn of(&self, row: &Value) -> Option<Side> {
        if let Some(id) = str_(row, &["team_id", "team.id", "teamId"]) {
            if id == self.home_id {
                return Some(Side::Home);
            }
            if id == self.away_id {
                return Some(Side::Away);
            }
        }
        let t = fold(&str_(row, &["team", "team.name", "team_name", "side"])?);
        if t == "home" || t == fold(&self.home_name) {
            Some(Side::Home)
        } else if t == "away" || t == fold(&self.away_name) {
            Some(Side::Away)
        } else {
            None
        }
    }
}

fn small(v: &Value, paths: &[&str]) -> Option<u16> {
    int(v, paths).and_then(|x| u16::try_from(x).ok())
}

/// The event kind from the provider's type, detail and card class.
pub fn event_kind(kind: &str, detail: &str, card: &str) -> EventKind {
    let (k, d, c) = (fold(kind), fold(detail), fold(card));
    let all = format!("{k} {d} {c}");
    if all.contains("second_yellow") || all.contains("second yellow") || all.contains("yellow red") {
        EventKind::SecondYellow
    } else if c.contains("red") || (k.contains("card") && d.contains("red")) {
        EventKind::RedCard
    } else if c.contains("yellow") || k.contains("card") {
        EventKind::YellowCard
    } else if k.contains("subst") || k == "sub" {
        EventKind::Substitution
    } else if k.contains("var") {
        EventKind::Var
    } else if all.contains("missed") || all.contains("saved") {
        EventKind::MissedPenalty
    } else if k.contains("goal") || k.contains("penalty") {
        if all.contains("own") {
            EventKind::OwnGoal
        } else if all.contains("pen") {
            EventKind::PenaltyGoal
        } else {
            EventKind::Goal
        }
    } else {
        EventKind::Other
    }
}

/// Reads `/v1/matches/{id}/events`, in order.
pub fn events(v: &Value, sides: &Sides) -> Vec<MatchEvent> {
    let mut rows: Vec<(i64, MatchEvent)> = list(v)
        .into_iter()
        .enumerate()
        .map(|(i, e)| {
            let kind = event_kind(
                &str_(e, &["event_type", "type"]).unwrap_or_default(),
                &str_(e, &["event_detail", "detail"]).unwrap_or_default(),
                &str_(e, &["card_class", "card"]).unwrap_or_default(),
            );
            let score = match (int(e, &["home_score"]), int(e, &["away_score"])) {
                (Some(h), Some(a)) if matches!(kind, EventKind::Goal | EventKind::PenaltyGoal | EventKind::OwnGoal) => {
                    Some((h.clamp(0, 99) as u8, a.clamp(0, 99) as u8))
                }
                _ => None,
            };
            let ev = MatchEvent {
                minute: small(e, &["elapsed", "minute", "time.elapsed"]),
                added: small(e, &["elapsed_extra", "extra", "time.extra"]).filter(|x| *x > 0),
                side: sides.of(e),
                kind,
                player: str_(e, &["player_name", "player.name", "player"]),
                related: str_(e, &["assist_name", "assist.name", "related_player_name", "player_out", "assist"]),
                detail: str_(e, &["description", "event_detail", "detail"]),
                score,
            };
            (int(e, &["sequence_number", "sequence"]).unwrap_or(i as i64), ev)
        })
        .collect();
    rows.sort_by_key(|(seq, _)| *seq);
    rows.into_iter().map(|(_, e)| e).collect()
}

/// The statistic names, in the order they are shown.
const STATS: &[(&str, &str)] = &[
    ("ball_possession", "Possession"),
    ("expected_goals", "Expected goals"),
    ("total_shots", "Shots"),
    ("shots_on_target", "On target"),
    ("shots_off_target", "Off target"),
    ("blocked_shots", "Blocked"),
    ("shots_inside_box", "Inside the box"),
    ("shots_outside_box", "Outside the box"),
    ("corner_kicks", "Corners"),
    ("offsides", "Offsides"),
    ("fouls", "Fouls"),
    ("yellow_cards", "Yellow cards"),
    ("red_cards", "Red cards"),
    ("goalkeeper_saves", "Saves"),
    ("total_passes", "Passes"),
    ("accurate_passes", "Accurate passes"),
    ("pass_percentage", "Pass accuracy"),
];

fn stat_text(v: &Value) -> Option<String> {
    match v {
        Value::Number(n) => Some(n.to_string()),
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        _ => None,
    }
}

/// Reads `/v1/matches/{id}/statistics` (`data.home` and `data.away`).
pub fn statistics(v: &Value) -> Vec<TeamStat> {
    let side = |w: &str| at(v, &format!("data.{w}")).or_else(|| at(v, w)).filter(|x| x.is_object());
    let (Some(h), Some(a)) = (side("home"), side("away")) else { return vec![] };
    let pct = |k: &str, s: String| {
        if k.contains("possession") || k.contains("percentage") { format!("{s}%").replace("%%", "%") } else { s }
    };
    let mut out: Vec<TeamStat> = STATS
        .iter()
        .filter_map(|(k, label)| {
            let (x, y) = (stat_text(h.get(*k)?)?, stat_text(a.get(*k)?)?);
            Some(TeamStat { name: (*label).into(), home: pct(k, x), away: pct(k, y) })
        })
        .collect();
    // Anything else the provider adds, after the known ones.
    if let Some(obj) = h.as_object() {
        for (k, x) in obj {
            if STATS.iter().any(|(s, _)| s == k) || k.starts_with("team") {
                continue;
            }
            if let (Some(x), Some(y)) = (stat_text(x), a.get(k).and_then(stat_text)) {
                let mut label = k.replace('_', " ");
                label[..1].make_ascii_uppercase();
                out.push(TeamStat { name: label, home: x, away: y });
            }
        }
    }
    out
}

fn players(v: Option<&Value>) -> Vec<Player> {
    let Some(a) = v.and_then(Value::as_array) else { return vec![] };
    a.iter()
        .filter_map(|p| {
            Some(Player {
                name: nes(&str_(p, &["player_name", "name", "player.name", "player"])?)?,
                number: int(p, &["shirt_number", "number", "jersey_number", "player.number"])
                    .and_then(|n| u8::try_from(n).ok()),
                position: str_(p, &["position", "pos", "player.pos"]).and_then(|x| nes(&x)),
            })
        })
        .collect()
}

fn team_lineup(t: &Value) -> TeamLineup {
    TeamLineup {
        formation: str_(t, &["formation"]).and_then(|f| nes(&f)),
        starting: players(
            ["starting", "starting_xi", "startXI", "start_xi", "starters", "lineup", "players"]
                .iter()
                .find_map(|k| at(t, k)),
        ),
        bench: players(["bench", "substitutes", "subs"].iter().find_map(|k| at(t, k))),
    }
}

/// Reads lineups from `/v1/matches/{id}?fields=lineups`: `lineups.home` / `lineups.away`, or a
/// list of two teams told apart by team id or name.
pub fn lineups(v: &Value, sides: &Sides, fetched_at: Timestamp) -> Option<Lineups> {
    let l = ["data.lineups", "lineups", "data.match.lineups"].iter().find_map(|p| at(v, p))?;
    let (home, away) = if let (Some(h), Some(a)) = (l.get("home"), l.get("away")) {
        (team_lineup(h), team_lineup(a))
    } else {
        let teams = l.as_array()?;
        let pick =
            |s: Side, i: usize| teams.iter().find(|t| sides.of(t) == Some(s)).or_else(|| teams.get(i)).map(team_lineup);
        (pick(Side::Home, 0)?, pick(Side::Away, 1)?)
    };
    (!home.starting.is_empty() || !away.starting.is_empty()).then_some(Lineups { home, away, fetched_at })
}

/// Reads missing players from `/v1/matches/{id}?fields=injuries`.
pub fn injuries(v: &Value, sides: &Sides) -> Vec<Injury> {
    let Some(a) = ["data.injuries", "injuries", "data.match.injuries"].iter().find_map(|p| at(v, p)) else {
        return vec![];
    };
    let rows: Vec<&Value> = match a {
        Value::Array(x) => x.iter().collect(),
        // `{ home: [...], away: [...] }`
        Value::Object(o) => o.values().filter_map(Value::as_array).flatten().collect(),
        _ => vec![],
    };
    let side_of = |r: &Value| {
        sides.of(r).or_else(|| match a {
            Value::Object(o) if o.get("home").and_then(Value::as_array).is_some_and(|h| h.iter().any(|x| x == r)) => {
                Some(Side::Home)
            }
            Value::Object(_) => Some(Side::Away),
            _ => None,
        })
    };
    rows.into_iter()
        .filter_map(|r| {
            Some(Injury {
                side: side_of(r),
                player: str_(r, &["player_name", "name", "player.name", "player"])?,
                reason: str_(r, &["reason", "injury_type", "type", "status", "description"]),
            })
        })
        .collect()
}

fn result_row(r: &Value) -> Option<ResultRow> {
    let driver = str_(r, &["driver_name", "driver.name", "name", "driver", "full_name"])?;
    Some(ResultRow {
        position: int(r, &["position", "pos", "classified_position", "rank"]).and_then(|p| u8::try_from(p).ok()),
        driver,
        team: str_(r, &["team_name", "team.name", "constructor", "team"]),
        best_lap_seconds: dec(r, &["best_lap_seconds", "best_lap", "fastest_lap_seconds"]),
        gap_seconds: dec(r, &["gap_to_leader_seconds", "gap_seconds", "gap"]),
        laps: int(r, &["laps_completed", "laps"]).and_then(|l| u16::try_from(l).ok()),
        dnf: bool_(r, &["dnf", "did_not_finish"]).unwrap_or(false)
            || str_(r, &["status"]).is_some_and(|s| matches!(fold(&s).as_str(), "dnf" | "retired" | "dsq" | "dns")),
        points: None,
    })
}

/// Reads a session's results: the first list in the reply whose rows have a position and a
/// driver (the reply's shape isn't documented, so it is searched for). Sorted by position,
/// unclassified drivers last.
pub fn results(v: &Value) -> Vec<ResultRow> {
    fn find(v: &Value) -> Option<Vec<ResultRow>> {
        match v {
            Value::Array(a) if !a.is_empty() => {
                let rows: Vec<ResultRow> = a
                    .iter()
                    .filter(|r| r.get("position").is_some() || r.get("pos").is_some())
                    .filter_map(result_row)
                    .collect();
                if rows.len() * 2 >= a.len() && !rows.is_empty() {
                    return Some(rows);
                }
                a.iter().find_map(find)
            }
            Value::Object(o) => {
                // results first, so a list of sessions doesn't hide them
                for k in ["results", "classification", "result", "standings"] {
                    if let Some(r) = o.get(k).and_then(find) {
                        return Some(r);
                    }
                }
                o.values().find_map(find)
            }
            _ => None,
        }
    }
    let mut rows = find(v).unwrap_or_default();
    rows.sort_by_key(|r| (r.position.is_none(), r.position));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_teams_and_spots_other_sides() {
        let v = json!({"data": [
            {"id": "t1", "sport": "football", "name": "Atlético Madrid", "short_name": "ATM", "country": "ESP"},
            {"id": "t2", "sport": "football", "name": "Real Madrid", "country": "ESP"},
            {"id": "t3", "sport": "football", "name": "Liverpool", "country": "ENG"}
        ], "pagination": {"total": 3}});
        let rows = teams(&v, false);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].short.as_deref(), Some("ATM"));
        assert!(teams(&v, true).iter().all(|t| t.kind == TeamKind::National));
        assert!(is_other_side("England U21") && is_other_side("Arsenal Women") && is_other_side("Real Madrid B"));
        assert!(!is_other_side("Brentford") && !is_other_side("Inter Milan"));
    }

    #[test]
    fn reads_matches_in_nested_and_flat_shapes() {
        let v = json!({"data": [
            {"id": "m1", "league": {"id": "epl", "name": "Premier League"}, "kickoff_utc": "2026-12-19T15:00:00Z",
             "status": "scheduled", "home": {"id": "t3", "name": "Liverpool"}, "away": {"id": "t9", "name": "Chelsea"}, "round": 17},
            {"id": "m2", "league": "ucl", "kickoff_utc": "2026-12-10T20:00:00Z", "status": "finished",
             "home_team": "Real Madrid", "away_team": "Liverpool", "home_score": 1, "away_score": 2, "round": "Final"},
            {"id": "m3", "kickoff_utc": "2026-12-10T20:00:00Z", "status": "finished", "home": {"id": "a", "name": "A"},
             "away": {"id": "b", "name": "B"}}
        ]});
        let (rows, skipped) = matches(&v);
        assert_eq!(rows.len(), 2);
        assert_eq!(skipped, 1, "finished without a score can't be stored (M2)");
        assert_eq!(rows[0].stage.as_deref(), Some("Matchday 17"));
        assert_eq!(rows[0].season, "2026/27");
        assert_eq!(rows[1].score.unwrap().away, 2);
        assert!(rows[1].is_final);
        assert_eq!(rows[1].home.0, "name:Real Madrid", "no id: keyed by name");
        assert_eq!(status("in_progress"), Some(MatchStatus::Live));
        assert_eq!(status("suspended"), Some(MatchStatus::Abandoned));
    }

    #[test]
    fn groups_f1_sessions_into_weekends() {
        let v = json!({"data": [
            {"id": "s1", "league": "Monaco Grand Prix", "session_type": "practice", "name": "Practice 1", "kickoff_utc": "2026-06-05T11:30:00Z"},
            {"id": "s2", "league": "Monaco Grand Prix", "session_type": "qualifying", "kickoff_utc": "2026-06-06T14:00:00Z"},
            {"id": "s3", "league": "Monaco Grand Prix", "session_type": "race", "kickoff_utc": "2026-06-07T13:00:00Z"},
            {"id": "s4", "league": "Spanish Grand Prix", "session_type": "sprint", "name": "Sprint Qualifying", "kickoff_utc": "2026-06-12T15:30:00Z"},
            {"id": "s5", "league": "Spanish Grand Prix", "session_type": "race", "kickoff_utc": "2026-06-14T13:00:00Z"}
        ]});
        let w = weekends(&f1_sessions(&v), 2026);
        assert_eq!(w.len(), 2);
        assert_eq!(w[0].name, "Monaco Grand Prix");
        assert_eq!(w[0].round, 1);
        assert_eq!(w[0].sessions.len(), 3);
        assert_eq!(w[0].sessions.last().unwrap().kind, F1SessionKind::Race);
        assert_eq!(w[1].sessions[0].kind, F1SessionKind::SprintQualifying);
        assert_eq!(w[1].external_id, "f1-2026-2");
    }

    #[test]
    fn guesses_competition_kinds() {
        assert_eq!(competition_kind("Premier League"), CompetitionKind::League);
        assert_eq!(competition_kind("UEFA Champions League"), CompetitionKind::Cup);
        assert_eq!(competition_kind("FIFA World Cup"), CompetitionKind::International);
        assert_eq!(competition_kind("Club Friendlies"), CompetitionKind::Friendly);
        assert_eq!(competition_kind("DFB-Pokal"), CompetitionKind::Cup);
    }

    #[test]
    fn reads_match_details() {
        let sides = Sides {
            home_id: "t3".into(),
            away_id: "t9".into(),
            home_name: "Liverpool".into(),
            away_name: "Chelsea".into(),
        };
        let ev = json!({"data": [
            {"sequence_number": 2, "elapsed": 45, "elapsed_extra": 2, "team_id": "t9", "player_name": "Palmer",
             "event_type": "Card", "card_class": "yellow"},
            {"sequence_number": 1, "elapsed": 12, "team_id": "t3", "player_name": "Salah", "assist_name": "Szoboszlai",
             "event_type": "Goal", "event_detail": "Normal Goal", "home_score": 1, "away_score": 0},
            {"sequence_number": 3, "elapsed": 70, "team": "Chelsea", "player_name": "Jackson",
             "event_type": "Goal", "event_detail": "Penalty", "home_score": 1, "away_score": 1}
        ]});
        let e = events(&ev, &sides);
        assert_eq!(e.len(), 3);
        assert_eq!((e[0].kind, e[0].side, e[0].score), (EventKind::Goal, Some(Side::Home), Some((1, 0))));
        assert_eq!(e[0].related.as_deref(), Some("Szoboszlai"));
        assert_eq!((e[1].kind, e[1].added), (EventKind::YellowCard, Some(2)));
        assert_eq!((e[2].kind, e[2].side), (EventKind::PenaltyGoal, Some(Side::Away)));
        assert_eq!(event_kind("card", "", "second_yellow"), EventKind::SecondYellow);
        assert_eq!(event_kind("Goal", "Own Goal", ""), EventKind::OwnGoal);
        assert_eq!(event_kind("subst", "Substitution 1", ""), EventKind::Substitution);

        let st = json!({"data": {"home": {"team_id": "t3", "ball_possession": 61, "total_shots": 18, "touches": 700},
                                 "away": {"team_id": "t9", "ball_possession": 39, "total_shots": 7, "touches": 450}}});
        let s = statistics(&st);
        assert_eq!(s[0], TeamStat { name: "Possession".into(), home: "61%".into(), away: "39%".into() });
        assert_eq!(s[1].name, "Shots");
        assert_eq!(s.last().unwrap().name, "Touches");
        assert!(statistics(&json!({"data": {}})).is_empty());

        let m = json!({"data": {"lineups": [
            {"team_id": "t9", "formation": "4-2-3-1", "starting_xi": [{"player_name": "Sánchez", "shirt_number": 1}]},
            {"team_id": "t3", "formation": "4-3-3", "starting_xi": [{"player_name": "Alisson", "shirt_number": 1, "position": "G"}],
             "substitutes": [{"player_name": "Kelleher"}]}
        ], "injuries": [{"team_id": "t3", "player_name": "Alexander-Arnold", "reason": "Hamstring"}]}});
        let l = lineups(&m, &sides, Timestamp::UNIX_EPOCH).unwrap();
        assert_eq!(l.home.starting[0].name.as_str(), "Alisson");
        assert_eq!(l.home.bench.len(), 1);
        assert_eq!(l.away.formation.as_ref().unwrap().as_str(), "4-2-3-1");
        let i = injuries(&m, &sides);
        assert_eq!((i[0].side, i[0].reason.as_deref()), (Some(Side::Home), Some("Hamstring")));
    }

    #[test]
    fn finds_session_results_in_any_shape() {
        let v = json!({"data": {"id": "bb_session_1", "sessions": [{"type": "race", "results": [
            {"position": 2, "driver_name": "Lando Norris", "team_name": "McLaren", "gap_to_leader_seconds": 1.5, "laps_completed": 58},
            {"position": 1, "driver_name": "Max Verstappen", "team_name": "Red Bull", "laps_completed": 58},
            {"position": null, "driver_name": "Fernando Alonso", "dnf": true, "laps_completed": 30}
        ]}]}});
        let r = results(&v);
        assert_eq!(r.len(), 3);
        assert_eq!(r[0].driver, "Max Verstappen");
        assert_eq!(r[1].gap_seconds, Some(rust_decimal::Decimal::new(15, 1)));
        assert!(r[2].dnf && r[2].position.is_none());
        assert!(results(&json!({"data": {"sessions": []}})).is_empty());
    }
}
