//! Notifications (the first window): everything that needs handling, across the modules, in one
//! list. An item is anything overdue (however old) or coming up within [`look_ahead`]
//! days:
//!
//! | Module | Item | When |
//! |---|---|---|
//! | Tasks | open task | its due date; its review date |
//! | Events | planned event | its start; not marked attended within 7 days of its end |
//! | Money | planned transaction | the date it is planned for |
//! | Money | subscription (trial or active) | next billing; end of the trial |
//! | Money | account | its review date |
//! | Career | prospect being researched or ready | apply-by date |
//! | Career | application with an offer | the date a reply is required by |
//! | School | pending assignment | its due date |
//! | School | scheduled exam | its start |
//! | Lists | checklist run in progress | when its next step is due |
//! | Items | document | its expiry date |
//! | Items | lent or borrowed item not returned | its due date |
//!
//! Nothing is stored: the list is worked out from the records each time, so handling an item
//! (completing the task, paying the bill, …) takes it off the list, and a change that makes it
//! due again brings it back. Each row is the module's own row, so the module's actions work
//! on it here, it can be edited, and it can be opened in its module. Sub-views filter by module; the
//! title shows how many items are left in all.

use std::cell::{Cell as Slot, RefCell};
use std::collections::HashMap;

use idazmahai_core::Id;
use idazmahai_core::career::{JobApplicationData, JobApplicationStatus, JobProspectData, JobProspectStatus};
use idazmahai_core::checklists::{ChecklistRunData, ChecklistRunStatus};
use idazmahai_core::college::{AssignmentData, AssignmentStatus, CourseSessionData, SessionKind, SessionStatus};
use idazmahai_core::events::{EventData, EventStatus};
use idazmahai_core::finance::{
    FinanceAccount, FinanceTransactionData, FinanceTransactionStatus, SubscriptionData, SubscriptionStatus,
};
use idazmahai_core::inventory::{Document, LentItemData};
use idazmahai_core::nutrition::Grocery;
use idazmahai_core::settings::Module;
use idazmahai_core::tasks::{TaskData, TaskStatus};
use idazmahai_core::time::{Clock, Date, DateTime, Timestamp, instant};
use idazmahai_store::StoreResult;

use super::common::all;
use crate::action::Action;
use crate::options::{Allowed, Choice, Options};
use crate::screen::*;

/// How far ahead items are shown, in days, until the user chooses something else.
pub const HORIZON_DAYS: i64 = 30;
/// Key of the option for [`HORIZON_DAYS`].
const AHEAD: &str = "look_ahead";
/// How long after its end a planned event asks whether you attended, in days.
const ATTENDED_DAYS: i64 = 7;

/// One thing that needs handling.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    /// The module it belongs to.
    pub module: Module,
    /// The module's sub-view that lists it.
    pub view: &'static str,
    /// The record.
    pub id: Id,
    /// When it is due (or starts, bills, expires, …).
    pub when: Timestamp,
    /// What is due, in a few words.
    pub what: &'static str,
    /// Due on a day rather than at a time (review dates, billing, expiry): it is "today" for
    /// the whole day and overdue only from the next day.
    pub all_day: bool,
}

/// The modules that can have items, in sub-view order, with their window names.
pub const MODULES: [(Module, &str); 8] = [
    (Module::Tasks, "Tasks"),
    (Module::Events, "Events"),
    (Module::Finance, "Money"),
    (Module::Career, "Career"),
    (Module::College, "School"),
    (Module::Nutrition, "Food"),
    (Module::Checklists, "Lists"),
    (Module::Inventory, "Items"),
];

/// The options of Notifications: which modules it lists, and how far ahead.
pub fn options() -> Vec<Choice> {
    let module = |(m, name): (Module, &'static str)| {
        Choice::new(
            crate::options::name(m),
            name,
            "Whether what is due in this module is listed here and counted on the bell.",
            Allowed::Switch(true),
        )
        .under("Modules in Notifications")
    };
    let ahead = Allowed::Number { default: HORIZON_DAYS, min: 1, max: 365, unit: "days" };
    let about = "How many days ahead something is listed before it is due. What is overdue is always listed.";
    MODULES.into_iter().map(module).chain([Choice::new(AHEAD, "Look ahead", about, ahead)]).collect()
}

/// How many days ahead items are listed.
pub fn look_ahead(options: &Options) -> i64 {
    let n = options.get(Module::Notifications, AHEAD).and_then(|v| v.parse().ok());
    n.filter(|n| (1..=365).contains(n)).unwrap_or(HORIZON_DAYS)
}

/// Whether items of `m` are listed.
pub fn listed(options: &Options, m: Module) -> bool {
    options.on(Module::Notifications, crate::options::name(m), true)
}

/// The headings of the list, in order. An item's [`Item::status`] is the one it goes under.
pub const GROUPS: [&str; 4] = ["Overdue", "Today", "This week", "Later"];

/// The heading for something due at `when`, and its colour.
fn group(cx: &Ctx<'_>, when: Timestamp, all_day: bool) -> (&'static str, Tone) {
    let c = cx.clock;
    let (day, today) = (when.to_zoned(c.tz()).date(), c.today());
    if day < today || (!all_day && when < c.now()) {
        return (GROUPS[0], Tone::Error);
    }
    let week = |d| super::events::week_of(d, cx.options);
    match day {
        d if d == today => (GROUPS[1], Tone::Warn),
        d if week(d) == week(today) => (GROUPS[2], Tone::Dim),
        _ => (GROUPS[3], Tone::Dim),
    }
}

fn day_start(c: &dyn Clock, d: Date) -> Timestamp {
    instant(d.to_datetime(jiff::civil::Time::midnight()), &c.tz())
}

/// Everything that needs handling now: overdue, or due before the end of the day
/// [`look_ahead`] from today, in the modules that are [`listed`]. Sorted by when it is due, oldest first.
pub fn pending(cx: &Ctx<'_>) -> StoreResult<Vec<Pending>> {
    let c = cx.clock;
    let now = c.now();
    let horizon = day_start(c, c.today().saturating_add(jiff::Span::new().days(look_ahead(cx.options) + 1)));
    let mut out = vec![];
    let mut push = |module, view, id, when: Timestamp, what, all_day| {
        if when < horizon && listed(cx.options, module) {
            out.push(Pending { module, view, id, when, what, all_day });
        }
    };
    let at = |dt: DateTime, tz: &idazmahai_core::tasks::TzName| instant(dt, &tz.tz());

    for t in all::<TaskData>(cx, false)? {
        if matches!(t.status, TaskStatus::Todo | TaskStatus::InProgress | TaskStatus::Waiting) {
            push(Module::Tasks, "Open", t.meta.id, t.due_at(), "Task due", false);
            if let Some(r) = t.review_date {
                push(Module::Tasks, "Open", t.meta.id, day_start(c, r), "Task review", true);
            }
        }
    }
    for e in all::<EventData>(cx, false)? {
        if e.status != EventStatus::Planned {
            continue;
        }
        if e.end_at() > now {
            push(Module::Events, "Upcoming", e.meta.id, e.start_at(), "Event", false);
        } else if !e.attended && now.as_second() - e.end_at().as_second() < ATTENDED_DAYS * 86_400 {
            push(Module::Events, "Past", e.meta.id, e.end_at(), "Attendance to mark", false);
        }
    }
    for t in all::<FinanceTransactionData>(cx, false)? {
        if t.status == FinanceTransactionStatus::Planned {
            push(Module::Finance, "Transactions", t.meta.id, at(t.planned_for, &t.tz), "Planned payment", false);
        }
    }
    for s in all::<SubscriptionData>(cx, false)? {
        if matches!(s.status, SubscriptionStatus::Trial | SubscriptionStatus::Active) {
            push(Module::Finance, "Subscriptions", s.meta.id, day_start(c, s.next_billing_date), "Bill due", true);
            if let (SubscriptionStatus::Trial, Some(end)) = (s.status, s.trial_end_date) {
                push(Module::Finance, "Subscriptions", s.meta.id, day_start(c, end), "Trial ends", true);
            }
        }
    }
    for a in all::<FinanceAccount>(cx, false)? {
        push(Module::Finance, "Accounts", a.meta.id, day_start(c, a.review_date), "Account review", true);
    }
    for p in all::<JobProspectData>(cx, false)? {
        if let (JobProspectStatus::Researching | JobProspectStatus::ReadyToApply, Some(by)) = (p.status, p.apply_by) {
            push(Module::Career, "Prospects", p.meta.id, at(by, &p.tz), "Apply-by date", false);
        }
    }
    for a in all::<JobApplicationData>(cx, false)? {
        if let (JobApplicationStatus::Offer, Some(by)) = (a.application_status, a.response_required_by) {
            push(Module::Career, "Applications", a.meta.id, at(by, &a.tz), "Offer to answer", false);
        }
    }
    for a in all::<AssignmentData>(cx, false)? {
        if a.status == AssignmentStatus::Pending {
            push(Module::College, "Assignments", a.meta.id, a.due_at(), "Assignment due", false);
        }
    }
    for s in all::<CourseSessionData>(cx, false)? {
        if s.status == SessionStatus::Scheduled && s.kind == SessionKind::Exam && s.end_at() > now {
            push(Module::College, "Sessions", s.meta.id, at(s.start, &s.tz), "Exam", false);
        }
    }
    for r in all::<ChecklistRunData>(cx, false)? {
        if r.status == ChecklistRunStatus::InProgress
            && let Some(when) = r.next_step().and_then(|i| r.due_at(i))
        {
            push(Module::Checklists, "Runs", r.meta.id, when, "Checklist step", false);
        }
    }
    for g in all::<Grocery>(cx, false)? {
        if let Some(exp) = g.expires_next() {
            push(Module::Nutrition, "Groceries", g.meta.id, day_start(c, exp), "Food expiring", true);
        }
    }
    for d in all::<Document>(cx, false)? {
        if let Some(exp) = d.expires {
            push(Module::Inventory, "Documents", d.meta.id, day_start(c, exp), "Document expiring", true);
        }
    }
    for l in all::<LentItemData>(cx, false)? {
        if let (None, Some(due)) = (l.returned_at, l.due_date) {
            push(Module::Inventory, "Lent", l.meta.id, at(due, &l.tz), "Due back", false);
        }
    }
    out.sort_by_key(|p| (p.when, p.module as u8));
    Ok(out)
}

/// "2026-12-26", "Today 17:00", "2026-12-30 09:00" (without the time for a whole-day item).
fn when_text(c: &dyn Clock, when: Timestamp, all_day: bool) -> String {
    let z = when.to_zoned(c.tz());
    let day = if z.date() == c.today() { "Today".to_string() } else { z.date().to_string() };
    if all_day { day } else { format!("{day} {}", z.strftime("%H:%M")) }
}

/// One module's views, built once, that the rows are borrowed from and actions go to.
struct Source {
    module: Module,
    views: Vec<Box<dyn View>>,
}

/// A Notifications sub-view: all modules (`None`) or one.
pub struct Notifications {
    only: Option<(Module, &'static str)>,
    sources: Vec<Source>,
    /// Row id → (source index, the module view's name) for the last load.
    owner: RefCell<HashMap<Id, (usize, &'static str)>>,
    /// The module's own rows, by id, for the last load (what actions receive).
    originals: RefCell<HashMap<Id, Item>>,
    /// Items left in all modules at the last load.
    left: Slot<usize>,
}

/// The sub-views: All, the calendar of everything, then one per module.
pub fn views() -> Vec<Box<dyn View>> {
    let list = |only| Box::new(Notifications::new(only)) as Box<dyn View>;
    [list(None), Box::new(super::agenda::Agenda::default())]
        .into_iter()
        .chain(MODULES.iter().map(|m| list(Some(*m))))
        .collect()
}

impl Notifications {
    fn new(only: Option<(Module, &'static str)>) -> Self {
        use super::*;
        let sources = vec![
            Source { module: Module::Tasks, views: tasks::views() },
            Source { module: Module::Events, views: events::views() },
            Source { module: Module::Finance, views: finance::views() },
            Source { module: Module::Career, views: career::views() },
            Source { module: Module::College, views: college::views() },
            Source { module: Module::Nutrition, views: nutrition::views() },
            Source { module: Module::Checklists, views: checklists::views() },
            Source { module: Module::Inventory, views: inventory::views() },
        ];
        Self { only, sources, owner: RefCell::default(), originals: RefCell::default(), left: Slot::new(0) }
    }

    /// The module view a row belongs to, and the module's own row.
    fn source(&self, it: Option<&Item>) -> Option<(&dyn View, Item)> {
        let it = it?;
        let (s, view) = *self.owner.borrow().get(&it.id)?;
        let v = self.sources[s].views.iter().find(|v| v.name() == view)?;
        Some((v.as_ref(), self.originals.borrow().get(&it.id)?.clone()))
    }
}

impl View for Notifications {
    fn name(&self) -> &'static str {
        self.only.map_or("All", |(_, n)| n)
    }
    fn columns(&self) -> Vec<Col> {
        vec![
            always("When", W::Fixed(16)).about("When it is due, starts or expires. Red once it is overdue."),
            on("Module", W::Fixed(8)).about("The module it comes from."),
            always("What", W::Fixed(18)).about("What there is to do, such as a bill due or a document expiring."),
            always("Title", W::Flex(20)).about("The name of the record in its module."),
        ]
    }
    fn rows_name(&self) -> &'static str {
        "Notifications"
    }
    fn load(&self, cx: &Ctx<'_>, _archived: bool) -> StoreResult<Vec<Item>> {
        let all = pending(cx)?;
        self.left.set(all.len());
        let mine: Vec<&Pending> = all.iter().filter(|p| self.only.is_none_or(|(m, _)| p.module == m)).collect();
        // The module rows, loaded once per (module, view) that has items.
        let mut rows: HashMap<(usize, &'static str), HashMap<Id, Item>> = HashMap::new();
        let mut owner = HashMap::new();
        let mut originals = HashMap::new();
        let mut out = vec![];
        for p in mine {
            let Some(s) = self.sources.iter().position(|s| s.module == p.module) else { continue };
            if let std::collections::hash_map::Entry::Vacant(e) = rows.entry((s, p.view)) {
                let loaded = match self.sources[s].views.iter().find(|v| v.name() == p.view) {
                    Some(v) => v.load(cx, false)?,
                    None => vec![],
                };
                e.insert(loaded.into_iter().map(|i| (i.id, i)).collect());
            }
            let Some(orig) = rows[&(s, p.view)].get(&p.id) else { continue };
            let label = MODULES.iter().find(|(m, _)| *m == p.module).map_or("", |(_, n)| n);
            let when = when_text(cx.clock, p.when, p.all_day);
            let (group, urgency) = group(cx, p.when, p.all_day);
            let tone = if urgency == Tone::Dim { Tone::Fg } else { urgency };
            // After the record's own title: where it is from and why it is here.
            let mut details = vec![
                kv("Module", label),
                Detail::Kv("Needs".into(), format!("{} · {when}", p.what), tone),
                Detail::Gap,
            ];
            let mut rest = orig.details.iter().cloned().peekable();
            if let Some(title) = rest.next_if(|d| matches!(d, Detail::Heading(_))) {
                details.insert(0, title);
            }
            // The badge says how urgent it is here, so the record's own state gets a line.
            details.extend(rest.map(|d| match d {
                Detail::Kv(k, v, t) if k == "Status" => Detail::Kv("State".into(), v, t),
                d => d,
            }));
            out.push(Item {
                id: p.id,
                record: orig.record,
                glyph: (orig.glyph.0, urgency),
                cells: vec![
                    Cell::keyed(when, Key::Num(p.when.as_second() as f64)).tone(tone),
                    Cell::text(label).dim(),
                    Cell::text(p.what),
                    Cell::text(orig.title.clone()),
                ],
                status: group.to_string(),
                title: orig.title.clone(),
                details,
                archived: false,
            });
            owner.insert(p.id, (s, p.view));
            originals.insert(p.id, orig.clone());
        }
        *self.owner.borrow_mut() = owner;
        *self.originals.borrow_mut() = originals;
        Ok(out)
    }
    fn actions(&self) -> Vec<(Action, &'static str)> {
        vec![(Action::OpenInModule, "open in module")]
    }
    fn actions_for(&self, it: Option<&Item>) -> Vec<(Action, &'static str)> {
        let Some((v, orig)) = self.source(it) else { return vec![] };
        let mut k = v.actions_for(Some(&orig));
        // Among the first ones, so that it always gets a button.
        let at = k.len().min(3);
        k.splice(at..at, self.actions());
        k
    }
    fn title_extra(&self) -> Option<String> {
        Some(format!("{} left", self.left.get()))
    }
    fn empty(&self) -> &'static str {
        "nothing needs handling"
    }
    fn edit_form(&self, cx: &Ctx<'_>, it: &Item) -> StoreResult<Option<crate::form::Form>> {
        match self.source(Some(it)) {
            Some((v, orig)) => v.edit_form(cx, &orig),
            None => Ok(None),
        }
    }
    fn act(&self, cx: &Ctx<'_>, action: Action, it: Option<&Item>) -> Act {
        if action == Action::OpenInModule {
            return match (it, it.and_then(|i| self.owner.borrow().get(&i.id).copied())) {
                (Some(i), Some((s, view))) => Act::Open { module: self.sources[s].module, view, id: i.id },
                _ => Act::Unhandled,
            };
        }
        match self.source(it) {
            Some((v, orig)) => v.act(cx, action, Some(&orig)),
            None => Act::Unhandled,
        }
    }
    fn answer(&self, cx: &Ctx<'_>, tag: &'static str, it: Option<&Item>, text: &str) -> Act {
        match self.source(it) {
            Some((v, orig)) => v.answer(cx, tag, Some(&orig), text),
            None => Act::Unhandled,
        }
    }
}
