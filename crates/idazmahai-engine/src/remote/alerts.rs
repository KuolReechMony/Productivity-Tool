//! What to tell the user now. The server asks this every few seconds and sends what it hasn't
//! sent before.

use idazmahai_core::feeds::{F1SessionKind, F1WeekendStatus, MatchStatus, TrackingListKind, session_end};
use idazmahai_core::time::{Timestamp, to_micros};
use idazmahai_store::StoreResult;

use super::Snapshot;
use crate::form::split_camel;
use crate::modules::feeds::{place, race_results, season, weekends};
use crate::screen::Ctx;

const MINUTE: i64 = 60;
const HOUR: i64 = 60 * MINUTE;
/// How long before something starts.
const BEFORE_START: i64 = 15 * MINUTE;
/// How long before something is due.
const BEFORE_DUE: i64 = HOUR;
/// When what is on that day, but not at a time, is told.
const MORNING: i8 = 8;
/// An alert this late isn't one any more: the server was off.
const LATE: i64 = 2 * HOUR;

/// Something to tell now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Told {
    /// The same for the same thing, so that it is told once.
    pub key: String,
    /// What it is about (`Tasks`, `Soccer`).
    pub kind: String,
    /// The first line.
    pub title: String,
    /// The second line.
    pub body: String,
}

fn told(key: String, kind: &str, title: String, body: &[&str]) -> Told {
    let body: Vec<&str> = body.iter().copied().filter(|s| !s.is_empty()).collect();
    Told { key, kind: kind.into(), title, body: body.join(" · ") }
}

/// Everything there is to tell now, told before or not.
pub fn now(cx: &Ctx<'_>, from_desktop: &Snapshot) -> StoreResult<Vec<Told>> {
    let mut out = from_calendar(cx, from_desktop);
    out.extend(soccer(cx)?);
    out.extend(races(cx)?);
    Ok(out)
}

fn hm(cx: &Ctx<'_>, at: i64) -> String {
    let t = Timestamp::from_second(at).unwrap_or_default();
    t.to_zoned(cx.clock.tz()).strftime("%H:%M").to_string()
}

/// Now is `lead` or less before `at`, and not much later than that.
fn soon(now: i64, at: i64, lead: i64) -> bool {
    now >= at - lead && now < at - lead + LATE
}

fn from_calendar(cx: &Ctx<'_>, s: &Snapshot) -> Vec<Told> {
    let now = cx.clock.now().as_second();
    let entries = s.agenda.iter().filter(|e| !e.done && !s.muted.contains(&e.module));
    let (days, times): (Vec<_>, Vec<_>) = entries.partition(|e| e.all_day);
    let mut out = vec![];
    for e in times {
        // What takes time starts; the rest is due.
        let (lead, word) = if e.end.is_some() { (BEFORE_START, "at") } else { (BEFORE_DUE, "due at") };
        if soon(now, e.start, lead) && (e.end.is_none() || now < e.start + BEFORE_START) {
            let when = format!("{} {word} {}", e.kind, hm(cx, e.start));
            out.push(told(format!("{}:{}:{}", e.id, e.kind, e.start), &e.module, e.title.clone(), &[&when, &e.place]));
        }
    }
    let today = cx.clock.today();
    let on = |at: i64| Timestamp::from_second(at).is_ok_and(|t| t.to_zoned(cx.clock.tz()).date() == today);
    let lines: Vec<String> = days.iter().filter(|e| on(e.start)).map(|e| format!("{}: {}", e.kind, e.title)).collect();
    if !lines.is_empty() && (MORNING..MORNING + 4).contains(&cx.clock.now_civil().hour()) {
        let title = if lines.len() == 1 { "Today".to_string() } else { format!("{} things today", lines.len()) };
        out.push(Told { key: format!("day:{today}"), kind: "Today".into(), title, body: lines.join("\n") });
    }
    out
}

/// The favourite's matches: soon, each goal, and the end.
fn soccer(cx: &Ctx<'_>) -> StoreResult<Vec<Told>> {
    let now = cx.clock.now();
    let (all, teams, competitions, _) = season(cx, to_micros(now) - 6 * HOUR * 1_000_000)?;
    let mut out = vec![];
    for m in all.iter().filter(|m| m.tracked_by.contains(&TrackingListKind::Favourite)) {
        let name = |id| teams.get(id).map_or("?", |t| t.name.as_str());
        let (home, away) = (name(&m.home_team_id), name(&m.away_team_id));
        let competition = competitions.get(&m.competition_id).map_or("", String::as_str);
        let (id, at, now) = (m.id, m.kickoff.as_second(), now.as_second());
        match (m.status, m.score) {
            (MatchStatus::Scheduled, _) if soon(now, at, BEFORE_START) && now < at + BEFORE_START => {
                let when = format!("Kick-off at {}", hm(cx, at));
                let venue = m.venue.as_ref().map_or("", |v| v.as_str());
                let title = format!("{home} – {away}");
                out.push(told(format!("{id}:soon:{at}"), "Soccer", title, &[&when, competition, venue]));
            }
            (MatchStatus::Live | MatchStatus::HalfTime, Some(s)) if s.home + s.away > 0 => {
                let minute = m.minute.map_or("Half-time".into(), |n| format!("{n}'"));
                let title = format!("{home} {}–{} {away}", s.home, s.away);
                out.push(told(format!("{id}:{}-{}", s.home, s.away), "Soccer", title, &[&minute, competition]));
            }
            (MatchStatus::FullTime, Some(s)) => {
                let penalties = s.penalties.map_or(String::new(), |(h, a)| format!("{h}–{a} on penalties"));
                let title = format!("{home} {}–{} {away}", s.home, s.away);
                out.push(told(format!("{id}:end"), "Soccer", title, &["Full time", &penalties, competition]));
            }
            _ => {}
        }
    }
    Ok(out)
}

/// Qualifying and races: soon, and who won.
fn races(cx: &Ctx<'_>) -> StoreResult<Vec<Told>> {
    let now = cx.clock.now().as_second();
    let mut out = vec![];
    for (w, results) in weekends(cx)?.iter().filter(|(w, _)| w.status != F1WeekendStatus::Cancelled) {
        for s in &w.sessions {
            let at = s.start.as_second();
            let told_of = matches!(s.kind, F1SessionKind::Qualifying | F1SessionKind::Sprint | F1SessionKind::Race);
            if told_of && soon(now, at, BEFORE_START) && now < at + BEFORE_START {
                let kind = split_camel(s.kind.as_str());
                let when = format!("{kind} at {}", hm(cx, at));
                out.push(told(format!("{}:{kind}:{at}", w.id), "F1", w.name.as_str().into(), &[&when, &place(w)]));
            }
            let ended = session_end(s).as_second();
            if s.kind == F1SessionKind::Race
                && (ended..ended + 12 * HOUR).contains(&now)
                && let Some(r) = race_results(results)
            {
                let mut first: Vec<_> = r.rows.iter().filter(|r| !r.dnf && r.position.is_some()).collect();
                first.sort_by_key(|r| r.position);
                let line = |r: &&idazmahai_core::feeds::ResultRow| format!("{} {}", r.position.unwrap_or(0), r.driver);
                let podium: Vec<String> = first.iter().take(3).map(line).collect();
                if let Some(winner) = first.first() {
                    let title = format!("{} wins the {}", winner.driver, w.name.as_str());
                    out.push(told(format!("{}:result", w.id), "F1", title, &[&podium.join(", ")]));
                }
            }
        }
    }
    Ok(out)
}
