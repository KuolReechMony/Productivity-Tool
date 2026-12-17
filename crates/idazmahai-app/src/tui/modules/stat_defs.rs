//! What each module's Stats sub-view counts. Every statistic is worked out for a period from
//! the records (loaded once per view load) or, for edits and activity, from the change log.
//! Times entered by the user (a transaction's date, an application's date) are taken in the
//! record's own time zone.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

use idazmahai_core::career::{JobApplicationData, JobApplicationStatus, JobProspectData, JobProspectStatus};
use idazmahai_core::checklists::ChecklistRunData;
use idazmahai_core::college::{AssignmentData, CourseSessionData, SessionKind, SessionStatus};
use idazmahai_core::events::{EventData, EventStatus};
use idazmahai_core::feeds::FilmEntryData;
use idazmahai_core::finance::{FinanceTransactionData, FinanceTransactionStatus, FinanceTransactionType};
use idazmahai_core::inventory::{Asset, Document, LendDirection, LentItemData};
use idazmahai_core::nutrition::Recipe;
use idazmahai_core::tasks::{TaskData, TzName};
use idazmahai_core::time::{DateTime, Timestamp, instant};
use idazmahai_core::wikis::Wiki;
use idazmahai_store::StoreResult;
use idazmahai_store::queries::{
    change_counts, primary_weather_location, records_changed, sessions_started, weather_summary,
};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;

use super::common::all;
use crate::tui::screen::Ctx;
use crate::tui::stats::{Period, Stat, Val};

const DAY: f64 = 86_400.0;

/// `(hours with data, mm, hours with rain, highest °C, lowest °C)` from the store.
type WeatherSummary = (i64, f64, i64, Option<f64>, Option<f64>);

fn secs(a: Timestamp, b: Timestamp) -> f64 {
    (b.as_second() - a.as_second()) as f64
}

fn at(dt: DateTime, tz: &TzName) -> Timestamp {
    instant(dt, &tz.tz())
}

/// Records of `T`, archived ones included (they still happened).
fn load<T: idazmahai_store::Repo>(cx: &Ctx<'_>) -> StoreResult<Rc<Vec<T>>> {
    Ok(Rc::new(all::<T>(cx, true)?))
}

/// A statistic over the records in `xs`.
fn over<T: 'static>(
    xs: &Rc<Vec<T>>,
    name: &'static str,
    about: &'static str,
    f: impl Fn(&[T], &Period) -> Val + 'static,
) -> Stat {
    let xs = xs.clone();
    Stat::new(name, about, move |_, p| Ok(f(&xs, p)))
}

/// Change-log rows of `record_type` with `action` in the period.
fn logged(cx: &Ctx<'_>, p: &Period, record_type: &str, action: Option<&str>) -> StoreResult<i64> {
    let (a, b) = p.micros();
    let rows = cx.db.read(async |c| change_counts(c, a, b).await)?;
    Ok(rows.iter().filter(|(t, act, _)| t == record_type && action.is_none_or(|x| act == x)).map(|(_, _, n)| n).sum())
}

/// Tasks.
pub fn tasks(cx: &Ctx<'_>) -> StoreResult<Vec<Stat>> {
    let ts = load::<TaskData>(cx)?;
    let done = |t: &TaskData, p: &Period| p.has_opt(t.completed_at);
    let late = move |t: &TaskData, p: &Period| done(t, p) && t.completed_at.is_some_and(|c| c > t.due_at());
    Ok(vec![
        over(&ts, "Created", "Tasks created in the period.", |ts, p| Val::count(ts, |t| p.has(t.meta.created_at))),
        over(&ts, "Started", "Tasks started in the period.", |ts, p| Val::count(ts, |t| p.has_opt(t.started_at))),
        over(&ts, "Completed", "Tasks completed in the period.", move |ts, p| Val::count(ts, |t| done(t, p))),
        over(&ts, "Completed on time", "Tasks completed in the period by their due date.", move |ts, p| {
            Val::count(ts, |t| done(t, p) && !late(t, p))
        }),
        over(&ts, "Completed late", "Tasks completed in the period after their due date.", move |ts, p| {
            Val::count(ts, |t| late(t, p))
        }),
        over(&ts, "Days late (average)", "How late the late ones were, on average.", move |ts, p| {
            Val::mean(
                ts.iter().filter(|t| late(t, p)).filter_map(|t| t.completed_at.map(|c| secs(t.due_at(), c) / DAY)),
                "d",
            )
        }),
        over(&ts, "Days to finish (average)", "From creating a task to completing it, on average.", move |ts, p| {
            Val::mean(
                ts.iter()
                    .filter(|t| done(t, p))
                    .filter_map(|t| t.completed_at.map(|c| secs(t.meta.created_at, c) / DAY)),
                "d",
            )
        }),
        over(&ts, "Rescheduled", "Tasks completed in the period whose due date had been moved.", move |ts, p| {
            Val::count(ts, |t| done(t, p) && t.due_at() != t.original_due_at())
        }),
        over(&ts, "Cancelled", "Tasks cancelled in the period.", |ts, p| Val::count(ts, |t| p.has_opt(t.cancelled_at))),
    ])
}

/// Events.
pub fn events(cx: &Ctx<'_>) -> StoreResult<Vec<Stat>> {
    let es = load::<EventData>(cx)?;
    let now = cx.clock.now();
    let held = |e: &EventData, p: &Period| e.status == EventStatus::Planned && p.has(e.start_at());
    Ok(vec![
        over(&es, "Events", "Planned events that start in the period.", move |es, p| Val::count(es, |e| held(e, p))),
        over(&es, "Attended", "Events in the period marked attended.", move |es, p| {
            Val::count(es, |e| held(e, p) && e.attended)
        }),
        over(&es, "Missed", "Events in the period that ended without being marked attended.", move |es, p| {
            Val::count(es, |e| held(e, p) && !e.attended && e.end_at() <= now)
        }),
        over(&es, "Hours attended", "Total length of the attended events.", move |es, p| {
            let h: f64 =
                es.iter().filter(|e| held(e, p) && e.attended).map(|e| secs(e.start_at(), e.end_at()) / 3600.0).sum();
            Val::Num(Some(h), "h")
        }),
        over(&es, "Cancelled", "Events cancelled in the period.", |es, p| {
            Val::count(es, |e| p.has_opt(e.cancelled_at))
        }),
    ])
}

/// Money: completed transactions, by currency. Reversals and the transactions they reverse
/// cancel out, so both are left out.
pub fn finance(cx: &Ctx<'_>) -> StoreResult<Vec<Stat>> {
    let all_tx = load::<FinanceTransactionData>(cx)?;
    let reversed: HashSet<_> = all_tx.iter().filter_map(|t| t.reverses.map(|r| r.id)).collect();
    let tx: Rc<Vec<FinanceTransactionData>> = Rc::new(
        all_tx
            .iter()
            .filter(|t| t.status == FinanceTransactionStatus::Completed)
            .filter(|t| t.reverses.is_none() && !reversed.contains(&t.meta.id))
            .cloned()
            .collect(),
    );
    let when = |t: &FinanceTransactionData| t.completed_at.map(|d| at(d, &t.tz));
    let sum = move |ts: &[FinanceTransactionData], p: &Period, kind: FinanceTransactionType| {
        let mut m: BTreeMap<String, Decimal> = BTreeMap::new();
        for t in ts.iter().filter(|t| t.transaction_type == kind && p.has_opt(when(t))) {
            *m.entry(t.money.currency().code().to_string()).or_default() += t.money.amount();
        }
        m
    };
    Ok(vec![
        over(&tx, "Income", "Completed income in the period.", move |ts, p| {
            Val::Money(sum(ts, p, FinanceTransactionType::Income))
        }),
        over(&tx, "Expenses", "Completed expenses in the period.", move |ts, p| {
            Val::Money(sum(ts, p, FinanceTransactionType::Expense))
        }),
        over(&tx, "Net", "Income minus expenses, per currency.", move |ts, p| {
            let mut m = sum(ts, p, FinanceTransactionType::Income);
            for (c, a) in sum(ts, p, FinanceTransactionType::Expense) {
                *m.entry(c).or_default() -= a;
            }
            Val::Money(m)
        }),
        over(&tx, "Largest expense", "The biggest single expense, per currency.", move |ts, p| {
            let mut m: BTreeMap<String, Decimal> = BTreeMap::new();
            for t in ts.iter().filter(|t| t.transaction_type == FinanceTransactionType::Expense && p.has_opt(when(t))) {
                let e = m.entry(t.money.currency().code().to_string()).or_default();
                *e = (*e).max(t.money.amount());
            }
            Val::Money(m)
        }),
        over(&tx, "Subscriptions paid", "Expenses for subscriptions in the period.", move |ts, p| {
            let subs: Vec<FinanceTransactionData> =
                ts.iter().filter(|t| t.subscription_id.is_some()).cloned().collect();
            Val::Money(sum(&subs, p, FinanceTransactionType::Expense))
        }),
        over(&tx, "Transactions", "Completed transactions in the period.", move |ts, p| {
            Val::count(ts, |t| p.has_opt(when(t)))
        }),
        over(&tx, "Transfers", "Completed transfers in the period.", move |ts, p| {
            Val::count(ts, |t| t.transaction_type == FinanceTransactionType::Transfer && p.has_opt(when(t)))
        }),
    ])
}

/// Career.
pub fn career(cx: &Ctx<'_>) -> StoreResult<Vec<Stat>> {
    let ps = load::<JobProspectData>(cx)?;
    let apps = load::<JobApplicationData>(cx)?;
    let reached = |a: &JobApplicationData, p: &Period, s: JobApplicationStatus| {
        a.status_log.iter().any(|e| e.status == s && p.has(at(e.on, &a.tz)))
    };
    let a2 = apps.clone();
    let step = move |name, about, s| over(&a2, name, about, move |xs, p| Val::count(xs, |a| reached(a, p, s)));
    Ok(vec![
        over(&ps, "Prospects added", "Job prospects added in the period.", |xs, p| {
            Val::count(xs, |x| p.has(x.meta.created_at))
        }),
        over(&apps, "Applications sent", "Applications made in the period.", |xs, p| {
            Val::count(xs, |a| p.has(at(a.applied_at, &a.tz)))
        }),
        step("Interviews", "Applications that reached interviewing in the period.", JobApplicationStatus::Interviewing),
        step("Offers", "Offers received in the period.", JobApplicationStatus::Offer),
        step("Accepted", "Offers accepted in the period.", JobApplicationStatus::Accepted),
        step("Rejected", "Applications rejected in the period.", JobApplicationStatus::Rejected),
        over(&ps, "Prospects abandoned", "Prospects abandoned in the period.", |xs, p| {
            Val::count(xs, |x| {
                x.status_log.iter().any(|e| e.status == JobProspectStatus::Abandoned && p.has(at(e.on, &x.tz)))
            })
        }),
    ])
}

/// School.
pub fn college(cx: &Ctx<'_>) -> StoreResult<Vec<Stat>> {
    let ss = load::<CourseSessionData>(cx)?;
    let asg = load::<AssignmentData>(cx)?;
    let now = cx.clock.now();
    let held = move |s: &CourseSessionData, p: &Period| {
        s.status == SessionStatus::Scheduled && p.has(at(s.start, &s.tz)) && s.end_at() <= now
    };
    let sub = |a: &AssignmentData, p: &Period| p.has_opt(a.submitted_at);
    Ok(vec![
        over(&ss, "Sessions held", "Scheduled sessions in the period that have ended.", move |xs, p| {
            Val::count(xs, |s| held(s, p))
        }),
        over(&ss, "Attended", "Sessions in the period marked attended.", move |xs, p| {
            Val::count(xs, |s| held(s, p) && s.attended)
        }),
        over(&ss, "Missed", "Sessions in the period not marked attended.", move |xs, p| {
            Val::count(xs, |s| held(s, p) && !s.attended)
        }),
        over(&ss, "Exams", "Exams scheduled in the period.", |xs, p| {
            Val::count(xs, |s| {
                s.kind == SessionKind::Exam && s.status == SessionStatus::Scheduled && p.has(at(s.start, &s.tz))
            })
        }),
        over(&asg, "Assignments submitted", "Assignments submitted in the period.", move |xs, p| {
            Val::count(xs, |a| sub(a, p))
        }),
        over(&asg, "Submitted on time", "Of those, submitted by the due date.", move |xs, p| {
            Val::count(xs, |a| sub(a, p) && a.submitted_at.is_some_and(|s| s <= a.due_at()))
        }),
        over(&asg, "Average grade", "The average grade of graded work submitted in the period.", move |xs, p| {
            Val::mean(xs.iter().filter(|a| sub(a, p)).filter_map(|a| a.grade.and_then(|g| g.value().to_f64())), "%")
        }),
    ])
}

/// Food.
pub fn nutrition(cx: &Ctx<'_>) -> StoreResult<Vec<Stat>> {
    let rs = load::<Recipe>(cx)?;
    Ok(vec![
        Stat::new("Times cooked", "Meals logged as cooked ([c] on a recipe) in the period.", |cx, p| {
            Ok(Val::Count(logged(cx, p, "Recipe", Some("log_cooked"))?))
        }),
        over(&rs, "Recipes added", "Recipes added in the period.", |xs, p| {
            Val::count(xs, |x| p.has(x.meta.created_at))
        }),
        Stat::new("Recipes edited", "Recipes changed in the period.", |cx, p| {
            let (a, b) = p.micros();
            let n = cx.db.read(async |c| records_changed(c, "Recipe", a, b).await)?;
            Ok(Val::Count(n))
        }),
    ])
}

/// Wikis.
pub fn wikis(cx: &Ctx<'_>) -> StoreResult<Vec<Stat>> {
    let ws = load::<Wiki>(cx)?;
    Ok(vec![
        over(&ws, "Pages created", "Wiki pages created in the period.", |xs, p| {
            Val::count(xs, |x| p.has(x.meta.created_at))
        }),
        Stat::new("Pages edited", "Different pages changed in the period.", |cx, p| {
            let (a, b) = p.micros();
            Ok(Val::Count(cx.db.read(async |c| records_changed(c, "Wiki", a, b).await)?))
        }),
        Stat::new("Edits", "Changes saved to pages in the period.", |cx, p| {
            Ok(Val::Count(logged(cx, p, "Wiki", None)? - logged(cx, p, "Wiki", Some("create"))?))
        }),
    ])
}

/// Lists.
pub fn checklists(cx: &Ctx<'_>) -> StoreResult<Vec<Stat>> {
    let rs = load::<ChecklistRunData>(cx)?;
    Ok(vec![
        over(&rs, "Runs started", "Checklist runs started in the period.", |xs, p| {
            Val::count(xs, |r| p.has(r.started_at))
        }),
        over(&rs, "Runs completed", "Runs completed in the period.", |xs, p| {
            Val::count(xs, |r| p.has_opt(r.completed_at))
        }),
        over(&rs, "Runs abandoned", "Runs abandoned in the period.", |xs, p| {
            Val::count(xs, |r| p.has_opt(r.abandoned_at))
        }),
        over(&rs, "Steps checked", "Steps checked off in the period.", |xs, p| {
            Val::Count(xs.iter().flat_map(|r| r.checked_at.iter()).filter(|t| p.has_opt(**t)).count() as i64)
        }),
        over(&rs, "Run time (average)", "From starting a run to completing it, on average.", |xs, p| {
            Val::mean(
                xs.iter()
                    .filter(|r| p.has_opt(r.completed_at))
                    .filter_map(|r| r.completed_at.map(|c| secs(r.started_at, c) / 3600.0)),
                "h",
            )
        }),
    ])
}

/// Items.
pub fn inventory(cx: &Ctx<'_>) -> StoreResult<Vec<Stat>> {
    let assets = load::<Asset>(cx)?;
    let docs = load::<Document>(cx)?;
    let lent = load::<LentItemData>(cx)?;
    let out = |l: &LentItemData, p: &Period, d: LendDirection| l.direction == d && p.has(at(l.checked_out_at, &l.tz));
    let back = |l: &LentItemData, p: &Period| p.has_opt(l.returned_at.map(|r| at(r, &l.tz)));
    Ok(vec![
        over(&assets, "Assets added", "Belongings added in the period.", |xs, p| {
            Val::count(xs, |x| p.has(x.meta.created_at))
        }),
        over(&docs, "Documents added", "Documents added in the period.", |xs, p| {
            Val::count(xs, |x| p.has(x.meta.created_at))
        }),
        over(&lent, "Lent out", "Things lent to someone in the period.", move |xs, p| {
            Val::count(xs, |l| out(l, p, LendDirection::LentOut))
        }),
        over(&lent, "Borrowed", "Things borrowed in the period.", move |xs, p| {
            Val::count(xs, |l| out(l, p, LendDirection::Borrowed))
        }),
        over(&lent, "Returned", "Lent or borrowed things returned in the period.", move |xs, p| {
            Val::count(xs, |l| back(l, p))
        }),
        over(&lent, "Returned late", "Of those, returned after they were due.", move |xs, p| {
            Val::count(xs, |l| back(l, p) && matches!((l.returned_at, l.due_date), (Some(r), Some(d)) if r > d))
        }),
    ])
}

/// Feeds: films and the weather at the primary place.
pub fn feeds(cx: &Ctx<'_>) -> StoreResult<Vec<Stat>> {
    let films = load::<FilmEntryData>(cx)?;
    let day = |d: idazmahai_core::time::Date, cx: &Ctx<'_>| {
        instant(d.to_datetime(jiff::civil::Time::midnight()), &cx.clock.tz())
    };
    let weather = |pick: fn(WeatherSummary) -> Val| {
        move |cx: &Ctx<'_>, p: &Period| -> StoreResult<Val> {
            let (a, b) = p.micros();
            let s = cx.db.read(async |c| match primary_weather_location(c).await? {
                Some((loc, _)) => Ok(Some(weather_summary(c, loc, a, b).await?)),
                None => Ok(None),
            })?;
            Ok(match s {
                Some(s) if s.0 > 0 => pick(s),
                _ => Val::Num(None, ""),
            })
        }
    };
    let f2 = films.clone();
    let f3 = films.clone();
    Ok(vec![
        Stat::new("Films watched", "Viewings logged in the period.", move |cx, p| {
            Ok(Val::Count(f2.iter().flat_map(|f| &f.viewings).filter(|v| p.has(day(v.on, cx))).count() as i64))
        }),
        Stat::new("Rating (average)", "The average rating of the viewings in the period.", move |cx, p| {
            Ok(Val::mean(
                f3.iter()
                    .flat_map(|f| &f.viewings)
                    .filter(|v| p.has(day(v.on, cx)))
                    .filter_map(|v| v.rating.map(f64::from)),
                "",
            ))
        }),
        over(&films, "Films added", "Films added to the lists in the period.", |xs, p| {
            Val::count(xs, |f| p.has(f.added_at))
        }),
        Stat::new("Rain", "Total precipitation at your weather place.", weather(|s| Val::Num(Some(s.1), "mm"))),
        Stat::new(
            "Hours with rain",
            "Hours with any precipitation at your weather place.",
            weather(|s| Val::Num(Some(s.2 as f64), "h")),
        ),
        Stat::new("Warmest", "The highest hourly temperature at your weather place.", weather(|s| Val::Num(s.3, "°C"))),
        Stat::new("Coldest", "The lowest hourly temperature at your weather place.", weather(|s| Val::Num(s.4, "°C"))),
    ])
}

/// The window a record type belongs to, for "busiest window".
fn window_of(record_type: &str) -> &'static str {
    match record_type {
        "Task" => "Tasks",
        "Event" => "Events",
        t if t.starts_with("Finance") || t == "Subscription" => "Money",
        t if t.starts_with("Job") => "Career",
        t if t.starts_with("Course") || t == "Assignment" => "School",
        "Recipe" => "Food",
        "Wiki" => "Wikis",
        t if t.starts_with("Checklist") => "Lists",
        "Asset" | "Document" | "LentItem" => "Items",
        t if t.starts_with("Film") || t == "TrackingList" || t == "WeatherLocation" => "Feeds",
        _ => "Me",
    }
}

/// Me: activity across the app, from the change log.
pub fn account(_cx: &Ctx<'_>) -> StoreResult<Vec<Stat>> {
    let counts = |cx: &Ctx<'_>, p: &Period| -> StoreResult<Vec<(String, String, i64)>> {
        let (a, b) = p.micros();
        cx.db.read(async |c| change_counts(c, a, b).await)
    };
    let by_action = move |action: Option<&'static str>| {
        move |cx: &Ctx<'_>, p: &Period| -> StoreResult<Val> {
            Ok(Val::Count(counts(cx, p)?.iter().filter(|(_, a, _)| action.is_none_or(|x| a == x)).map(|r| r.2).sum()))
        }
    };
    Ok(vec![
        Stat::new("Changes", "Every change saved in the period, in every window.", by_action(None)),
        Stat::new("Records created", "New records in the period.", by_action(Some("create"))),
        Stat::new("Records trashed", "Records moved to the trash in the period.", by_action(Some("trash"))),
        Stat::new("Sessions", "Times the app was unlocked in the period.", |cx, p| {
            let (a, b) = p.micros();
            Ok(Val::Count(cx.db.read(async |c| sessions_started(c, a, b).await)?))
        }),
        Stat::new("Busiest window", "The window with the most changes in the period.", move |cx, p| {
            let mut per: HashMap<&'static str, i64> = HashMap::new();
            for (t, _, n) in counts(cx, p)? {
                *per.entry(window_of(&t)).or_default() += n;
            }
            Ok(per
                .into_iter()
                .max_by_key(|(w, n)| (*n, std::cmp::Reverse(*w)))
                .map_or(Val::Text("—".into()), |(w, n)| Val::Text(format!("{w} ({n})"))))
        }),
    ])
}
