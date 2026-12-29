//! Everything with a date in one calendar: tasks, events, course sessions, assignments, money,
//! deadlines, checklist steps, food, documents, lent items, matches and race weekends. [`between`]
//! lists it, for the Calendar of Notifications here and for the calendar on the phone, which
//! shows no more than what an [`Entry`] has: what it is, when, its type and where.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use idazmahai_core::Id;
use idazmahai_core::career::{JobApplicationData, JobApplicationStatus, JobProspectData, JobProspectStatus};
use idazmahai_core::checklists::{ChecklistRunData, ChecklistRunStatus};
use idazmahai_core::college::{AssignmentData, AssignmentStatus, Course, CourseSessionData, SessionStatus};
use idazmahai_core::events::{EventData, EventStatus};
use idazmahai_core::feeds::{F1WeekendStatus, MatchStatus};
use idazmahai_core::finance::{
    FinanceAccount, FinanceTransactionData, FinanceTransactionStatus, FinanceTransactionType, SubscriptionData,
    SubscriptionStatus,
};
use idazmahai_core::inventory::{Document, LentItemData};
use idazmahai_core::nutrition::Grocery;
use idazmahai_core::settings::Module;
use idazmahai_core::tasks::{TaskData, TaskStatus, TzName};
use idazmahai_core::time::{Date, DateTime, Span, Time, Timestamp, instant};
use idazmahai_store::StoreResult;

use super::common::*;
use super::events::Week;
use super::match_view::is_over;
use crate::action::Action;
use crate::form::split_camel;
use crate::screen::*;

/// How many weeks the calendar shows.
pub const WEEKS: i64 = 2;

/// One thing in the calendar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The module it belongs to.
    pub module: Module,
    /// The module's sub-view that lists it.
    pub view: &'static str,
    /// The record.
    pub id: Id,
    /// What it is: `Task`, `Lecture`, `Bill`.
    pub kind: String,
    /// Its name.
    pub title: String,
    /// Where it is, empty if nothing says so.
    pub place: String,
    /// When it is due or starts.
    pub start: Timestamp,
    /// When it ends, if it takes time.
    pub end: Option<Timestamp>,
    /// On a day rather than at a time.
    pub all_day: bool,
    /// Finished, paid, handed in or over: nothing left to do.
    pub done: bool,
}

/// The short name of a module's things, for filters and colours.
pub fn group(m: Module) -> &'static str {
    super::NAMES.iter().find(|(x, _)| *x == m).map_or("", |(_, n)| n)
}

/// What is on between `from` and `to`, in order.
pub fn between(cx: &Ctx<'_>, from: Timestamp, to: Timestamp) -> StoreResult<Vec<Entry>> {
    let c = cx.clock;
    let now = c.now();
    let names = Names::load(cx)?;
    let mut out: Vec<Entry> = vec![];
    let day = |d: Date| instant(d.to_datetime(Time::midnight()), &c.tz());
    let at = |dt: DateTime, tz: &TzName| instant(dt, &tz.tz());
    let mut push = |e: Entry| {
        if e.start < to && e.end.unwrap_or(e.start) >= from {
            out.push(e);
        }
    };
    let entry = |module, view, id, kind: &str, title: &str, start| Entry {
        module,
        view,
        id,
        kind: kind.into(),
        title: title.into(),
        place: String::new(),
        start,
        end: None,
        all_day: false,
        done: false,
    };

    for t in all::<TaskData>(cx, false)? {
        if t.status == TaskStatus::Cancelled {
            continue;
        }
        let done = t.status == TaskStatus::Done;
        let view = if done { "Done" } else { "Open" };
        let e = entry(Module::Tasks, view, t.meta.id, "Task", t.title.as_str(), t.due_at());
        push(Entry { place: names.list(&t.locations), done, ..e.clone() });
        if let (Some(r), false) = (t.review_date, done) {
            push(Entry { kind: "Task review".into(), start: day(r), all_day: true, ..e });
        }
    }
    for e in all::<EventData>(cx, false)? {
        if e.status == EventStatus::Planned {
            let over = e.end_at() <= now;
            let view = if over { "Past" } else { "Upcoming" };
            push(Entry {
                place: names.opt(&e.location),
                end: Some(e.end_at()),
                done: over,
                ..entry(Module::Events, view, e.meta.id, "Event", e.title.as_str(), e.start_at())
            });
        }
    }
    let courses: HashMap<Id, Course> = all::<Course>(cx, true)?.into_iter().map(|x| (x.meta.id, x)).collect();
    for s in all::<CourseSessionData>(cx, false)? {
        if s.status != SessionStatus::Scheduled {
            continue;
        }
        let course = courses.get(&s.course_id.id);
        let code = course.map_or("", |x| x.code.as_str());
        let title = match (&s.title, course) {
            (Some(t), _) => format!("{code} · {}", t.as_str()),
            (None, Some(x)) => format!("{code} · {}", x.title.as_str()),
            (None, None) => "Course".into(),
        };
        let place = s.location.or(course.and_then(|x| x.location));
        push(Entry {
            place: names.opt(&place),
            end: Some(s.end_at()),
            done: s.end_at() <= now,
            ..entry(Module::College, "Sessions", s.meta.id, &split_camel(s.kind.as_str()), &title, at(s.start, &s.tz))
        });
    }
    for a in all::<AssignmentData>(cx, false)? {
        if a.status != AssignmentStatus::Excused {
            let code = courses.get(&a.course_id.id).map_or("", |x| x.code.as_str());
            let title = format!("{code} · {}", a.title.as_str());
            push(Entry {
                done: a.status == AssignmentStatus::Submitted,
                ..entry(Module::College, "Assignments", a.meta.id, "Assignment", &title, a.due_at())
            });
        }
    }
    money(cx, &mut push, &entry)?;
    for p in all::<JobProspectData>(cx, false)? {
        if let (JobProspectStatus::Researching | JobProspectStatus::ReadyToApply, Some(by)) = (p.status, p.apply_by) {
            let title = format!("{} · {}", p.role_title.as_str(), p.company_name.as_str());
            push(Entry {
                place: names.opt(&p.location),
                ..entry(Module::Career, "Prospects", p.meta.id, "Apply by", &title, at(by, &p.tz))
            });
        }
    }
    let prospects: HashMap<Id, String> = all::<JobProspectData>(cx, true)?
        .into_iter()
        .map(|p| (p.meta.id, format!("{} · {}", p.role_title.as_str(), p.company_name.as_str())))
        .collect();
    for a in all::<JobApplicationData>(cx, false)? {
        if let (JobApplicationStatus::Offer, Some(by)) = (a.application_status, a.response_required_by) {
            let title = prospects.get(&a.job_prospect_id.id).map_or("Offer", String::as_str);
            push(entry(Module::Career, "Applications", a.meta.id, "Offer to answer", title, at(by, &a.tz)));
        }
    }
    for r in all::<ChecklistRunData>(cx, false)? {
        if r.status == ChecklistRunStatus::InProgress
            && let Some((step, when)) = r.next_step().and_then(|i| Some((r.steps.get(i)?, r.due_at(i)?)))
        {
            push(entry(Module::Checklists, "Runs", r.meta.id, "Checklist step", step.title.as_str(), when));
        }
    }
    for d in all::<Document>(cx, false)? {
        if let Some(on) = d.expires {
            let e = entry(Module::Inventory, "Documents", d.meta.id, "Document expires", d.title.as_str(), day(on));
            push(Entry { all_day: true, ..e });
        }
    }
    for g in all::<Grocery>(cx, false)? {
        for on in g.at_home().filter_map(|p| p.expires_on) {
            let e = entry(Module::Nutrition, "Groceries", g.meta.id, "Food expires", g.title.as_str(), day(on));
            push(Entry { all_day: true, ..e });
        }
    }
    for l in all::<LentItemData>(cx, false)? {
        if let (None, Some(due)) = (l.returned_at, l.due_date) {
            push(entry(Module::Inventory, "Lent", l.meta.id, "Due back", l.title.as_str(), at(due, &l.tz)));
        }
    }
    sports(cx, from, &mut push, &entry)?;
    out.sort_by(|a, b| {
        (a.start, !a.all_day, a.module as u8, &a.title).cmp(&(b.start, !b.all_day, b.module as u8, &b.title))
    });
    Ok(out)
}

/// Makes an entry with only what every one has.
type Make = dyn Fn(Module, &'static str, Id, &str, &str, Timestamp) -> Entry;

fn money(cx: &Ctx<'_>, push: &mut dyn FnMut(Entry), entry: &Make) -> StoreResult<()> {
    let c = cx.clock;
    let day = |d: Date| instant(d.to_datetime(Time::midnight()), &c.tz());
    for t in all::<FinanceTransactionData>(cx, false)? {
        let (when, done) = match (t.status, t.completed_at) {
            (FinanceTransactionStatus::Planned, _) => (t.planned_for, false),
            (FinanceTransactionStatus::Completed, Some(at)) => (at, true),
            _ => continue,
        };
        let kind = match t.transaction_type {
            FinanceTransactionType::Income => "Income",
            FinanceTransactionType::Expense => "Payment",
            FinanceTransactionType::Transfer => "Transfer",
        };
        let start = instant(when, &t.tz.tz());
        let e = entry(Module::Finance, "Transactions", t.meta.id, kind, t.description.as_str(), start);
        push(Entry { done, ..e });
    }
    for s in all::<SubscriptionData>(cx, false)? {
        if !matches!(s.status, SubscriptionStatus::Trial | SubscriptionStatus::Active) {
            continue;
        }
        let bill = day(s.next_billing_date);
        let e = entry(Module::Finance, "Subscriptions", s.meta.id, "Bill", s.title.as_str(), bill);
        push(Entry { all_day: true, ..e.clone() });
        if let (SubscriptionStatus::Trial, Some(end)) = (s.status, s.trial_end_date) {
            push(Entry { kind: "Trial ends".into(), start: day(end), all_day: true, ..e });
        }
    }
    for a in all::<FinanceAccount>(cx, false)? {
        let on = day(a.review_date);
        let e = entry(Module::Finance, "Accounts", a.meta.id, "Account review", a.title.as_str(), on);
        push(Entry { all_day: true, ..e });
    }
    Ok(())
}

fn sports(cx: &Ctx<'_>, from: Timestamp, push: &mut dyn FnMut(Entry), entry: &Make) -> StoreResult<()> {
    let now = cx.clock.now();
    let (matches, teams, _, _) = super::feeds::season(cx, from.as_microsecond())?;
    for m in matches.iter().filter(|m| m.shown_under().is_some()) {
        if matches!(m.status, MatchStatus::Cancelled | MatchStatus::Postponed) {
            continue;
        }
        let name = |id| teams.get(&id).map_or("?", |t| t.name.as_str());
        let (h, a) = (name(m.home_team_id), name(m.away_team_id));
        push(Entry {
            place: m.venue.as_ref().map(|v| v.as_str().to_string()).unwrap_or_default(),
            done: is_over(m.status),
            ..entry(Module::Feeds, "Soccer", m.id, "Soccer", &format!("{h} – {a}"), m.kickoff)
        });
    }
    for (w, _) in super::feeds::weekends(cx)? {
        if w.status == F1WeekendStatus::Cancelled {
            continue;
        }
        for s in &w.sessions {
            let title = format!("{} · {}", w.name.as_str(), split_camel(&format!("{:?}", s.kind)));
            push(Entry {
                place: super::feeds::place(&w),
                done: s.end.unwrap_or(s.start) < now,
                end: s.end,
                ..entry(Module::Feeds, "F1", w.id, "F1", &title, s.start)
            });
        }
    }
    Ok(())
}

/// The Calendar of Notifications: two weeks of everything.
pub struct Agenda {
    weeks: Week,
    /// Row id → where it is from, for the last load.
    from: RefCell<HashMap<Id, Entry>>,
}

impl Default for Agenda {
    fn default() -> Self {
        Self { weeks: Week::of(WEEKS), from: RefCell::default() }
    }
}

impl Agenda {
    /// What the row `id` of the last load is.
    pub fn entry(&self, id: Id) -> Option<Entry> {
        self.from.borrow().get(&id).cloned()
    }
}

impl View for Agenda {
    fn name(&self) -> &'static str {
        "Calendar"
    }
    fn columns(&self) -> Vec<Col> {
        vec![
            always("When", W::Fixed(22)).about("The day and the time, in your time zone."),
            always("Type", W::Fixed(16)).badge().about("What it is: a task, a lecture, a bill."),
            always("Title", W::Flex(20)).about("What it is called in its module."),
            on("Location", W::Flex(12)).about("Where it is, when that is known."),
        ]
    }
    fn load(&self, cx: &Ctx<'_>, _archived: bool) -> StoreResult<Vec<Item>> {
        let c = cx.clock;
        self.weeks.start(cx);
        let day = |d: Date| instant(d.to_datetime(Time::midnight()), &c.tz());
        let (first, last) = (self.weeks.first(), self.weeks.last());
        let entries = between(cx, day(first), day(last.saturating_add(Span::new().days(1))))?;
        let here = |t: Timestamp| t.to_zoned(c.tz()).datetime();
        let (mut from, mut times, mut seen) = (HashMap::new(), HashMap::new(), HashSet::new());
        let mut rows = vec![];
        for e in entries {
            // A record can be in it more than once: a task's due date and its review.
            let mut id = e.id;
            let mut n = 0;
            while !seen.insert(id) {
                n += 1;
                id = Id(uuid::Uuid::from_u128(e.id.0.as_u128() ^ n));
            }
            let (a, b) = (here(e.start), e.end.map(here));
            let when = match (e.all_day, b) {
                (true, _) => a.date().to_string(),
                (_, Some(b)) if b.date() == a.date() => format!("{}–{}", dt(a), b.strftime("%H:%M")),
                _ => dt(a),
            };
            let tone = match e.done {
                true => Tone::Dim,
                false
                    if e.start < c.now()
                        && e.end.is_none_or(|x| x < c.now())
                        && !(e.all_day && a.date() == c.today()) =>
                {
                    Tone::Error
                }
                false => Tone::Fg,
            };
            let mut details = vec![
                Detail::Heading(e.title.clone()),
                Detail::Gap,
                Detail::Kv("When".into(), when.clone(), tone),
                kv("Type", e.kind.clone()),
                kv("Module", group(e.module)),
            ];
            if !e.place.is_empty() {
                details.push(kv("Location", e.place.clone()));
            }
            rows.push(Item {
                id,
                record: "",
                glyph: (if e.done { "✓" } else { "○" }, tone),
                cells: vec![
                    Cell::keyed(when, Key::Num(e.start.as_second() as f64)).tone(tone),
                    Cell::text(e.kind.clone()).tone(if e.done { Tone::Dim } else { Tone::Accent }),
                    Cell::text(e.title.clone()).tone(if e.done { Tone::Dim } else { Tone::Fg }),
                    Cell::text(e.place.clone()).dim(),
                ],
                status: group(e.module).into(),
                title: e.title.clone(),
                details,
                archived: false,
            });
            times.insert(id, (a, b.unwrap_or(a)));
            from.insert(id, e);
        }
        self.weeks.fill(times);
        *self.from.borrow_mut() = from;
        Ok(rows)
    }
    fn lifecycle(&self) -> bool {
        false
    }
    fn week(&self) -> Option<&Week> {
        Some(&self.weeks)
    }
    fn agenda(&self) -> Option<&Agenda> {
        Some(self)
    }
    fn actions(&self) -> Vec<(Action, &'static str)> {
        vec![(Action::OpenInModule, "open in module"), (Action::Filter, "one module only")]
    }
    fn actions_for(&self, it: Option<&Item>) -> Vec<(Action, &'static str)> {
        let mut v = self.actions();
        v.retain(|(a, _)| *a != Action::OpenInModule || it.is_some());
        v
    }
    fn empty(&self) -> &'static str {
        "nothing in these two weeks"
    }
    fn act(&self, _: &Ctx<'_>, action: Action, it: Option<&Item>) -> Act {
        match (action, it.and_then(|i| self.entry(i.id))) {
            (Action::OpenInModule, Some(e)) => Act::Open { module: e.module, view: e.view, id: e.id },
            _ => Act::Unhandled,
        }
    }
}
