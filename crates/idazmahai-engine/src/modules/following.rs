//! Feeds → Following: the built-in soccer lists (**TL1**, **TL7**) and their teams, read-only.
//! A team the provider hasn't been matched to yet shows as "not found" and is tried again at
//! the next sync.

use std::cmp::Ordering;
use std::collections::HashMap;

use idazmahai_core::Id;
use idazmahai_core::feeds::{Match, MatchStatus, TrackingList, TrackingListKind, default_teams};
use idazmahai_core::time::Clock;
use idazmahai_store::StoreResult;
use idazmahai_store::feeds::tracking_lists;

use super::common::ts;
use super::feeds::season;
use super::match_view::TeamName;
use crate::action::Action;
use crate::screen::*;

/// How many finished matches a team's details list.
const RESULTS: usize = 5;

/// The Following sub-view.
#[derive(Default)]
pub struct Following;

/// What each list follows, for its rows' details.
fn about(kind: TrackingListKind) -> &'static str {
    use TrackingListKind::*;
    match kind {
        Favourite => "every match, friendlies included, with full details once it ends",
        England | Germany | Spain | Italy | France => "league matches and domestic cup finals between two listed clubs",
        Europe => "Champions League matches (the final included) between two listed clubs",
        National => "official tournaments and qualifiers between two listed national teams",
    }
}

/// One row: a built-in team on a list, found at the provider or not.
struct Entry {
    list: TrackingListKind,
    name: String,
    code: &'static str,
    provider_id: Option<String>,
}

fn entries(lists: &[TrackingList]) -> Vec<Entry> {
    let mut v = vec![];
    let mut sorted: Vec<&TrackingList> = lists.iter().collect();
    sorted.sort_by_key(|l| l.kind.rank());
    for l in sorted {
        for d in default_teams(l.kind) {
            let missing = l.missing.iter().any(|m| m.as_str() == d.name);
            let found = l.teams.iter().find(|t| d.score(t.name.as_str()) > 0);
            v.push(Entry {
                list: l.kind,
                name: found.filter(|_| !missing).map_or(d.name.to_string(), |t| t.name.as_str().to_string()),
                code: d.code,
                provider_id: found.filter(|_| !missing).map(|t| t.provider_id.as_str().to_string()),
            });
        }
        if l.kind == TrackingListKind::Europe {
            v.push(Entry { list: l.kind, name: "every club on the lists above".into(), code: "", provider_id: None });
        }
    }
    v
}

fn entry_id(e: &Entry) -> Id {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (e.list.as_str(), &e.name).hash(&mut h);
    Id(uuid::Uuid::from_u64_pair(0x666f_6c6c_6f77, h.finish()))
}

/// The other side of a match of `team`, as `Chelsea (away)`.
fn against(m: &Match, team: Id, names: &HashMap<Id, TeamName>) -> String {
    let home = m.home_team_id == team;
    let other = names.get(if home { &m.away_team_id } else { &m.home_team_id });
    format!("{} ({})", other.map_or("?", |t| t.name.as_str()), if home { "home" } else { "away" })
}

/// A finished match as a line: `W  2 – 1  Arsenal (home)  Sun 6 Dec`.
fn result(m: &Match, team: Id, names: &HashMap<Id, TeamName>, c: &dyn Clock) -> Option<Detail> {
    let s = m.score?;
    let (own, other) = if m.home_team_id == team { (s.home, s.away) } else { (s.away, s.home) };
    let (letter, tone) = match own.cmp(&other) {
        Ordering::Greater => ("W", Tone::Ok),
        Ordering::Equal => ("D", Tone::Dim),
        Ordering::Less => ("L", Tone::Error),
    };
    Some(Detail::Spans(vec![
        (format!("{letter}   "), tone, true),
        (format!("{} – {}   ", s.home, s.away), Tone::Fg, true),
        (against(m, team, names), Tone::Fg, false),
        (format!("   {}", m.kickoff.to_zoned(c.tz()).strftime("%a %-d %b")), Tone::Dim, false),
    ]))
}

/// A team's row. `on` are the lists it is on, `team` its stored id once the provider knows it.
fn row(
    e: &Entry,
    on: &[&str],
    team: Option<Id>,
    games: &[Match],
    names: &HashMap<Id, TeamName>,
    c: &dyn Clock,
) -> Item {
    let union = e.list == TrackingListKind::Europe;
    let mut d = vec![Detail::Heading(e.name.clone()), Detail::Gap];
    if !e.code.is_empty() {
        d.push(kv("Code", e.code));
    }
    d.push(kv(if on.len() > 1 { "Lists" } else { "List" }, if union { e.list.as_str().into() } else { on.join(", ") }));
    d.push(kv("Follows", about(e.list)));
    match &e.provider_id {
        Some(id) => d.push(Detail::Kv("Provider id".into(), id.clone(), Tone::Dim)),
        None if !union => d.push(Detail::Kv(
            "Provider".into(),
            "not found yet: tried again at the next soccer sync".into(),
            Tone::Warn,
        )),
        None => {}
    }
    let mut next = Cell::text("");
    if let Some(team) = team {
        let its = || games.iter().filter(|m| m.home_team_id == team || m.away_team_id == team);
        let coming = its()
            .filter(|m| matches!(m.status, MatchStatus::Scheduled | MatchStatus::Live | MatchStatus::HalfTime))
            .min_by_key(|m| m.kickoff);
        d.extend([Detail::Gap, Detail::Heading("Next match".into())]);
        match coming {
            Some(m) => {
                let who = against(m, team, names);
                next = Cell::keyed(who.clone(), Key::Num(m.kickoff.as_second() as f64)).dim();
                d.push(kv("Against", who));
                d.push(kv("Kickoff", ts(c, m.kickoff)));
                d.extend(m.venue.as_ref().map(|v| kv("Venue", v.as_str())));
            }
            None => d.push(Detail::Kv("".into(), "none known yet".into(), Tone::Dim)),
        }
        let mut done: Vec<&Match> = its().filter(|m| m.status == MatchStatus::FullTime).collect();
        done.sort_by_key(|m| std::cmp::Reverse(m.kickoff));
        // Only matches that a list tracks are stored, so for most teams these aren't all of them.
        d.extend([Detail::Gap, Detail::Heading("Last results among followed matches".into())]);
        if done.is_empty() {
            d.push(Detail::Kv("".into(), "none this season".into(), Tone::Dim));
        }
        d.extend(done.iter().take(RESULTS).filter_map(|m| result(m, team, names, c)));
    }
    let state = match (union, e.provider_id.is_some()) {
        (true, _) => Cell::text("—").dim(),
        (false, true) => Cell::text("Found").tone(Tone::Ok),
        (false, false) => Cell::text("Not found yet").tone(Tone::Warn),
    };
    Item {
        id: entry_id(e),
        record: "",
        glyph: if e.list == TrackingListKind::Favourite { ("★", Tone::Accent) } else { ("◆", Tone::Fg) },
        cells: vec![Cell::text(e.list.as_str()), Cell::text(e.name.clone()), Cell::text(e.code).dim(), state, next],
        status: e.list.as_str().into(),
        title: e.name.clone(),
        details: d,
        archived: false,
    }
}

impl View for Following {
    fn name(&self) -> &'static str {
        "Following"
    }
    fn columns(&self) -> Vec<Col> {
        vec![
            always("List", W::Fixed(10)).about("The followed list the team is on"),
            always("Team", W::Flex(14)).about("The team"),
            on("Code", W::Fixed(5)).about("Its three letters, used in match timelines"),
            on("Matched", W::Fixed(14)).badge().about("Whether the match provider knows the team"),
            off("Next match", W::Flex(16)).about("The next match shown in Soccer"),
        ]
    }
    fn load(&self, cx: &Ctx<'_>, _archived: bool) -> StoreResult<Vec<Item>> {
        let ls = cx.db.read(async |c| tracking_lists(c).await)?;
        let known: HashMap<String, uuid::Uuid> = cx
            .db
            .read(async |c| {
                Ok(sqlx::query_as::<_, (String, uuid::Uuid)>("SELECT source_external_id, id FROM soccer_teams")
                    .fetch_all(c)
                    .await?)
            })?
            .into_iter()
            .collect();
        let from = crate::feeds::jobs::season_start(cx.db).as_microsecond();
        let (games, names, _, _) = season(cx, from)?;
        let all = entries(&ls);
        Ok(all
            .iter()
            .map(|e| {
                let team = e.provider_id.as_ref().and_then(|p| known.get(p)).map(|u| Id(*u));
                let on: Vec<&str> =
                    all.iter().filter(|x| x.code == e.code && !e.code.is_empty()).map(|x| x.list.as_str()).collect();
                row(e, &on, team, &games, &names, cx.clock)
            })
            .collect())
    }
    fn actions(&self) -> Vec<(Action, &'static str)> {
        vec![(Action::Sync, "sync")]
    }
    fn lifecycle(&self) -> bool {
        false
    }
    fn empty(&self) -> &'static str {
        "the built-in lists appear here once the app has started the sync worker"
    }
    fn act(&self, _cx: &Ctx<'_>, action: Action, _it: Option<&Item>) -> Act {
        match action {
            Action::Sync => Act::Sync(Some(crate::feeds::call::Source::Soccer)),
            _ => Act::Unhandled,
        }
    }
}
