//! BigBallsData (`api.bigballsdata.com`): soccer teams, leagues and matches, and the F1
//! calendar. Auth: `x-api-key` header. Every response is `{ data, meta, error }`.
//!
//! Endpoints used (from the provider's OpenAPI document):
//! - `GET /v1/teams?sport=football&league=…&tournament=wc2026&limit&offset` (no name search, so
//!   team search filters the listing locally; national teams come from `tournament=wc2026`)
//! - `GET /v1/leagues?sport=football`
//! - `GET /v1/teams/{id}/matches` (fixtures and results of one team)
//! - `GET /v1/matches?sport=football&status=live` (live poll)
//! - `GET /v1/matches?sport=formula1` (2026 calendar: one row per session)
//!
//! The response bodies are not documented field by field, so parsing goes through
//! [`super::json`] and accepts several shapes; rows that can't be read are skipped and counted.

use idazmahai_core::Id;
use idazmahai_core::feeds::{
    CompetitionCandidate, CompetitionKind, ExternalCompetitionRef, ExternalTeamRef, F1Session, F1SessionKind,
    F1WeekendStatus, MatchStatus, Score, TeamCandidate, TeamKind,
};
use idazmahai_core::time::Timestamp;
use idazmahai_core::types::NonEmptyString;
use serde_json::Value;

use super::json::{bool_, int, list, str_, time};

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

/// Lower-cases and strips accents so "Atletico" finds "Atlético".
pub fn fold(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' | 'Á' | 'À' | 'Â' | 'Ä' | 'Ã' | 'Å' => 'a',
            'é' | 'è' | 'ê' | 'ë' | 'É' | 'È' | 'Ê' | 'Ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' | 'Í' | 'Ì' | 'Î' | 'Ï' => 'i',
            'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ø' | 'Ó' | 'Ò' | 'Ô' | 'Ö' | 'Õ' | 'Ø' => 'o',
            'ú' | 'ù' | 'û' | 'ü' | 'Ú' | 'Ù' | 'Û' | 'Ü' => 'u',
            'ñ' | 'Ñ' => 'n',
            'ç' | 'Ç' => 'c',
            c => c.to_ascii_lowercase(),
        })
        .collect()
}

/// Rows whose name or short name contains `query` (accent- and case-insensitive), best first.
pub fn search(rows: &[TeamRow], query: &str) -> Vec<TeamRow> {
    let q = fold(query.trim());
    let mut hits: Vec<(usize, &TeamRow)> = rows
        .iter()
        .filter_map(|r| {
            let n = fold(&r.name);
            let s = r.short.as_deref().map(fold).unwrap_or_default();
            if n == q || s == q {
                Some((0, r))
            } else if n.starts_with(&q) {
                Some((1, r))
            } else if n.contains(&q) || s.contains(&q) {
                Some((2, r))
            } else {
                None
            }
        })
        .collect();
    hits.sort_by_key(|(rank, r)| (*rank, r.name.len()));
    let mut seen = std::collections::HashSet::new();
    hits.into_iter().filter(|(_, r)| seen.insert(r.id.clone())).map(|(_, r)| r.clone()).collect()
}

/// A search hit as the candidate a tracking list accepts (**TL7**).
pub fn candidate(r: &TeamRow, call: Id) -> Option<TeamCandidate> {
    Some(TeamCandidate {
        team: ExternalTeamRef { provider_id: nes(&r.id)?, name: nes(&r.name)?, kind: r.kind },
        country: nes(&r.country).or_else(|| nes("?"))?,
        api_call_id: call,
    })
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

/// Reads `/v1/leagues` (football rows only, when the sport is given).
pub fn leagues(v: &Value, call: Id) -> Vec<CompetitionCandidate> {
    list(v)
        .into_iter()
        .filter(|l| str_(l, &["sport"]).is_none_or(|s| s == "football" || s == "soccer"))
        .filter_map(|l| {
            let id = str_(l, &["id", "code", "key", "slug"])?;
            let name = str_(l, &["name", "display_name"])?;
            Some(CompetitionCandidate {
                kind: competition_kind(&name),
                competition: ExternalCompetitionRef { provider_id: nes(&id)?, name: nes(&name)? },
                api_call_id: call,
            })
        })
        .collect()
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
    for r in rows {
        let key = r.round.map(|x| format!("r{x:03}")).unwrap_or_else(|| fold(&r.event));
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
                .map(|(_, s)| F1Session { kind: s.kind, start: s.start, end: s.end.filter(|e| *e > s.start) })
                .collect();
            let race_row = g[race];
            Some(WeekendRow {
                round: race_row.round.unwrap_or(0),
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_teams_and_searches_without_accents() {
        let v = json!({"data": [
            {"id": "t1", "sport": "football", "name": "Atlético Madrid", "short_name": "ATM", "country": "ESP"},
            {"id": "t2", "sport": "football", "name": "Real Madrid", "country": "ESP"},
            {"id": "t3", "sport": "football", "name": "Liverpool", "country": "ENG"}
        ], "pagination": {"total": 3}});
        let rows = teams(&v, false);
        assert_eq!(rows.len(), 3);
        let hits = search(&rows, "atletico");
        assert_eq!(hits[0].id, "t1");
        assert_eq!(search(&rows, "madrid").len(), 2);
        assert!(teams(&v, true).iter().all(|t| t.kind == TeamKind::National));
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
}
