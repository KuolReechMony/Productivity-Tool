//! A soccer match as a row, and its details: for a finished favourite match, the stored
//! timeline (**MD1**) in one flow, each action led by its team's 3-letter code in that team's
//! colour (home in the accent colour, away in pink), then statistics, lineups and missing
//! players. Everything here comes from the database, so it reads the same offline.

use std::collections::HashMap;

use idazmahai_core::Id;
use idazmahai_core::feeds::{
    EventKind, Match, MatchDetails, MatchEvent, MatchStatus, Side, TeamLineup, TrackingListKind, nation_flag, team_code,
};
use idazmahai_core::time::{Clock, Timestamp};
use idazmahai_store::StoreResult;
use idazmahai_store::queries::TeamLabel;

use super::common::*;
use crate::data::Db;
use crate::feeds::images;
use crate::form::split_camel;
use crate::screen::*;

/// A team's name and code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamName {
    /// Name.
    pub name: String,
    /// Three-letter code.
    pub code: String,
    /// The flag of a nation, or the club's badge once it is fetched.
    pub picture: Option<Picture>,
}

impl TeamName {
    /// Stands in for a team that isn't stored.
    fn unknown() -> Self {
        Self { name: "?".into(), code: "???".into(), picture: None }
    }
}

/// Names, codes and pictures of the stored teams, by local id.
pub fn team_names(db: &Db, rows: Vec<TeamLabel>) -> HashMap<Id, TeamName> {
    rows.into_iter()
        .map(|t| {
            let flag = t.national.then(|| nation_flag(&t.name)).flatten().map(Picture::Flag);
            let badge = || t.logo.as_deref().and_then(|u| images::find(db, u)).map(Picture::File);
            let picture = flag.or_else(badge);
            (t.id, TeamName { code: team_code(&t.name, t.short.as_deref()), name: t.name, picture })
        })
        .collect()
}

fn side_tone(s: Option<Side>) -> Tone {
    match s {
        Some(Side::Home) => Tone::Accent,
        Some(Side::Away) => Tone::Away,
        None => Tone::Fg,
    }
}

/// What an event is called on its line, and its colour.
pub fn event_word(k: EventKind) -> (&'static str, Tone) {
    match k {
        EventKind::Goal => ("Goal", Tone::Ok),
        EventKind::PenaltyGoal => ("Penalty goal", Tone::Ok),
        EventKind::OwnGoal => ("Own goal", Tone::Ok),
        EventKind::MissedPenalty => ("Missed penalty", Tone::Dim),
        EventKind::YellowCard => ("Yellow card", Tone::Warn),
        EventKind::SecondYellow => ("Second yellow", Tone::Error),
        EventKind::RedCard => ("Red card", Tone::Error),
        EventKind::Substitution => ("Substitution", Tone::Fg),
        EventKind::Var => ("VAR", Tone::Dim),
        EventKind::Other => ("", Tone::Dim),
    }
}

/// One timeline line: `45+2'  LIV  Goal  Salah (Szoboszlai)  1–0`.
pub fn event_line(e: &MatchEvent, home: &str, away: &str) -> Detail {
    let minute = match (e.minute, e.added) {
        (Some(m), Some(a)) => format!("{m}+{a}'"),
        (Some(m), None) => format!("{m}'"),
        _ => String::new(),
    };
    let code = match e.side {
        Some(Side::Home) => home,
        Some(Side::Away) => away,
        None => "   ",
    };
    let tone = side_tone(e.side);
    let (word, wt) = event_word(e.kind);
    let word = if word.is_empty() { e.detail.clone().unwrap_or_default() } else { word.to_string() };
    let mut parts = vec![
        (format!("{minute:>6}  "), Tone::Dim, false),
        (format!("{code}  "), tone, true),
        (format!("{word}  "), wt, matches!(e.kind, EventKind::Goal | EventKind::PenaltyGoal | EventKind::OwnGoal)),
        (e.player.clone().unwrap_or_default(), tone, false),
    ];
    if let Some(r) = &e.related {
        let r = match e.kind {
            EventKind::Substitution => format!(" ⇄ {r}"),
            _ => format!(" ({r})"),
        };
        parts.push((r, Tone::Dim, false));
    }
    if let Some((h, a)) = e.score {
        parts.push((format!("  {h}–{a}"), Tone::Fg, true));
    }
    Detail::Spans(parts)
}

fn lineup_lines(code: &str, tone: Tone, l: &TeamLineup) -> Vec<Detail> {
    let who = |p: &idazmahai_core::feeds::Player| match p.number {
        Some(n) => format!("{n} {}", p.name.as_str()),
        None => p.name.as_str().to_string(),
    };
    let mut v = vec![Detail::Spans(vec![
        (format!("{code}  "), tone, true),
        (l.formation.as_ref().map(|f| f.as_str().to_string()).unwrap_or_default(), Tone::Dim, false),
    ])];
    v.push(Detail::Spans(vec![(l.starting.iter().map(who).collect::<Vec<_>>().join(", "), tone, false)]));
    if !l.bench.is_empty() {
        v.push(Detail::Spans(vec![
            ("Bench: ".into(), Tone::Dim, false),
            (l.bench.iter().map(who).collect::<Vec<_>>().join(", "), Tone::Dim, false),
        ]));
    }
    v
}

/// The stored details as lines: timeline, statistics, lineups, missing players.
pub fn details_lines(d: &MatchDetails, home: &str, away: &str, c: &dyn Clock) -> Vec<Detail> {
    let mut v = vec![Detail::Gap, Detail::Heading("Timeline".into())];
    if d.events.is_empty() {
        v.push(Detail::Kv("".into(), "no events from the provider".into(), Tone::Dim));
    }
    v.extend(d.events.iter().map(|e| event_line(e, home, away)));
    if !d.full_events {
        v.push(Detail::Kv(
            "".into(),
            "goals only: cards and substitutions need a paid BigBallsData plan".into(),
            Tone::Dim,
        ));
    }
    if !d.stats.is_empty() {
        v.push(Detail::Gap);
        v.push(Detail::Spans(vec![
            ("Statistics  ".into(), Tone::Fg, true),
            (format!("{home:>6}"), Tone::Accent, true),
            (format!("  {:^16}  ", ""), Tone::Dim, false),
            (away.to_string(), Tone::Away, true),
        ]));
        for s in &d.stats {
            v.push(Detail::Spans(vec![
                (format!("{:>18}", s.home), Tone::Accent, false),
                (format!("  {:^16}  ", s.name), Tone::Dim, false),
                (s.away.clone(), Tone::Away, false),
            ]));
        }
    }
    if let Some(l) = &d.lineups {
        v.push(Detail::Gap);
        v.push(Detail::Heading("Lineups".into()));
        v.extend(lineup_lines(home, Tone::Accent, &l.home));
        v.extend(lineup_lines(away, Tone::Away, &l.away));
    }
    if !d.injuries.is_empty() {
        v.push(Detail::Gap);
        v.push(Detail::Heading("Missing".into()));
        for i in &d.injuries {
            let code = match i.side {
                Some(Side::Home) => home,
                Some(Side::Away) => away,
                None => "   ",
            };
            v.push(Detail::Spans(vec![
                (format!("{code}  "), side_tone(i.side), true),
                (i.player.clone(), side_tone(i.side), false),
                (i.reason.as_ref().map(|r| format!("  {r}")).unwrap_or_default(), Tone::Dim, false),
            ]));
        }
    }
    v.push(Detail::Gap);
    v.push(Detail::Kv("Details fetched".into(), ts(c, d.fetched_at), Tone::Dim));
    v
}

/// Whether a match has finished (its result won't change).
pub fn is_over(s: MatchStatus) -> bool {
    matches!(s, MatchStatus::FullTime | MatchStatus::Abandoned | MatchStatus::Cancelled)
}

/// Everything stored about one match, for an interface that draws it as a score card.
#[derive(Debug, Clone, PartialEq)]
pub struct MatchCard {
    /// The match.
    pub game: Match,
    /// The home team.
    pub home: TeamName,
    /// The away team.
    pub away: TeamName,
    /// The competition's name, empty if unknown.
    pub competition: String,
    /// Timeline, statistics and lineups, once they are fetched (favourite's matches only).
    pub details: Option<MatchDetails>,
}

/// The stored match `id`.
pub fn match_card(db: &Db, id: Id) -> StoreResult<Option<MatchCard>> {
    use idazmahai_store::{feeds, queries};
    db.read(async |c| {
        let Some(game) = feeds::get_match(c, id).await? else { return Ok(None) };
        let teams = team_names(db, queries::team_labels(c).await?);
        let name = |id: &Id| teams.get(id).cloned().unwrap_or_else(TeamName::unknown);
        let competition = queries::competition_names(c).await?.into_iter().find(|(i, _)| *i == game.competition_id);
        Ok(Some(MatchCard {
            home: name(&game.home_team_id),
            away: name(&game.away_team_id),
            competition: competition.map(|(_, n)| n).unwrap_or_default(),
            details: feeds::match_details(c, id).await?,
            game,
        }))
    })
}

/// Where a match stands, in a word or its minute, and the colour for it.
pub fn match_state(m: &Match) -> (String, Tone) {
    match m.status {
        MatchStatus::Live => (m.minute.map_or_else(|| "Live".into(), |x| format!("{x}'")), Tone::Ok),
        MatchStatus::HalfTime => ("HT".into(), Tone::Ok),
        MatchStatus::FullTime => ("FT".into(), Tone::Dim),
        MatchStatus::Scheduled => ("Upcoming".into(), Tone::Accent),
        MatchStatus::Postponed => ("Postponed".into(), Tone::Warn),
        MatchStatus::Cancelled => ("Cancelled".into(), Tone::Dim),
        MatchStatus::Abandoned => ("Abandoned".into(), Tone::Warn),
    }
}

/// A kickoff as short as it can be: `19:00` today, `Tomorrow 17:30`, `Sat 19 Dec 15:00`, and only
/// the day once it is past.
fn kickoff(c: &dyn Clock, t: Timestamp) -> String {
    let z = t.to_zoned(c.tz());
    let time = z.strftime("%H:%M");
    match (z.date() - c.today()).get_days() {
        0 => time.to_string(),
        1 => format!("Tomorrow {time}"),
        -1 => "Yesterday".into(),
        n if n < 0 => z.strftime("%a %-d %b").to_string(),
        _ => format!("{} {time}", z.strftime("%a %-d %b")),
    }
}

/// A match row, with its stored details when it has them.
pub fn match_item(
    m: &Match,
    teams: &HashMap<Id, TeamName>,
    comps: &HashMap<Id, String>,
    details: Option<&MatchDetails>,
    c: &dyn Clock,
) -> Item {
    let unknown = TeamName::unknown();
    let (h, a) = (teams.get(&m.home_team_id).unwrap_or(&unknown), teams.get(&m.away_team_id).unwrap_or(&unknown));
    let live = matches!(m.status, MatchStatus::Live | MatchStatus::HalfTime);
    let (state, state_tone) = match_state(m);
    let score = m.score.map(|s| format!("{} – {}", s.home, s.away)).unwrap_or_else(|| "–".into());
    let list = m.shown_under().map(|k| k.as_str().to_string()).unwrap_or_default();
    let comp = comps.get(&m.competition_id).cloned().unwrap_or_default();
    let title = match m.score {
        Some(s) => format!("{} {} – {} {}", h.name, s.home, s.away, a.name),
        None => format!("{} – {}", h.name, a.name),
    };
    let mut d = vec![
        Detail::Spans(vec![
            (format!("{} ", h.code), Tone::Accent, true),
            (h.name.clone(), Tone::Accent, false),
            (format!("  {score}  "), Tone::Fg, true),
            (a.name.clone(), Tone::Away, false),
            (format!(" {}", a.code), Tone::Away, true),
        ]),
        Detail::Gap,
    ];
    d.push(Detail::Kv(
        "Status".into(),
        split_camel(&format!("{:?}", m.status)),
        if live { Tone::Ok } else { Tone::Fg },
    ));
    if let Some((x, y)) = m.score.and_then(|s| s.penalties) {
        d.push(kv("Penalties", format!("{x} – {y}")));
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
    let favourite = m.tracked_by.contains(&TrackingListKind::Favourite);
    match details {
        Some(x) => d.extend(details_lines(x, &h.code, &a.code, c)),
        None if favourite && m.status == MatchStatus::FullTime => d.push(Detail::Kv(
            "Details".into(),
            "fetched 30 minutes after full time (BigBallsData Soccer key)".into(),
            Tone::Dim,
        )),
        None => {}
    }
    let tone = if live {
        Tone::Ok
    } else if is_over(m.status) {
        Tone::Dim
    } else {
        Tone::Fg
    };
    Item {
        id: m.id,
        record: "",
        glyph: (
            if live {
                "●"
            } else if details.is_some() {
                "◆"
            } else if is_over(m.status) {
                "✓"
            } else {
                "○"
            },
            tone,
        ),
        cells: vec![
            Cell::keyed(kickoff(c, m.kickoff), Key::Num(m.kickoff.as_second() as f64)).tone(tone),
            Cell::text(h.name.clone()).picture(h.picture.clone()),
            Cell::text(score).tone(if live { Tone::Ok } else { Tone::Fg }),
            Cell::text(a.name.clone()).picture(a.picture.clone()),
            Cell::text(state).tone(state_tone),
            Cell::text(comp).dim(),
            Cell::text(list).dim(),
            Cell::text(m.venue.as_ref().map(|v| v.as_str()).unwrap_or_default()).dim(),
        ],
        status: split_camel(&format!("{:?}", m.status)),
        title,
        details: d,
        archived: false,
    }
}
