//! Tasks: Open · Today · Done · Cancelled · All.

use std::collections::HashMap;

use idazmahai_core::Id;
use idazmahai_core::tasks::{AnyTask, NewTask, OpenTaskState, Task, TaskData, TaskState, TaskStatus};
use idazmahai_core::time::{Clock, Time};
use idazmahai_core::types::NonEmptyString;
use idazmahai_store::StoreResult;

use super::common::*;
use crate::action::Action;
use crate::form::{Creates, END_OF_DAY, Field, Form, Kind, Opt, Out, Vals, save};
use crate::input::{fmt_span, parse_date, parse_datetime};
use crate::limits::{At, Limits};
use crate::save_steps;
use crate::screen::*;

/// Which tasks a sub-view shows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Which {
    Open,
    Today,
    Done,
    Cancelled,
    All,
}

/// One Tasks sub-view.
pub struct Tasks(Which);

/// The Tasks sub-views in order.
pub fn views() -> Vec<Box<dyn View>> {
    [Which::Open, Which::Today, Which::Done, Which::Cancelled, Which::All]
        .into_iter()
        .map(|w| Box::new(Tasks(w)) as Box<dyn View>)
        .chain([super::recurring::tasks()])
        .collect()
}

fn glyph(t: &TaskData, c: &dyn Clock) -> (&'static str, Tone) {
    match t.status {
        TaskStatus::Todo if t.is_overdue(c) => ("●", Tone::Error),
        TaskStatus::Todo if !t.is_available(c) => ("●", Tone::Dim),
        TaskStatus::Todo => ("●", Tone::Fg),
        TaskStatus::InProgress if t.is_overdue(c) => ("◐", Tone::Error),
        TaskStatus::InProgress => ("◐", Tone::Accent),
        TaskStatus::Waiting => ("◌", Tone::Warn),
        TaskStatus::Done => ("✓", Tone::Ok),
        TaskStatus::Cancelled => ("✗", Tone::Dim),
    }
}

fn status_name(t: &TaskData, c: &dyn Clock) -> String {
    if t.is_overdue(c) {
        "Overdue".into()
    } else if t.status == TaskStatus::Todo && !t.is_available(c) {
        "Not yet available".into()
    } else {
        crate::form::split_camel(t.status.as_str())
    }
}

fn item(t: &TaskData, c: &dyn Clock, n: &Names, all: &HashMap<Id, TaskData>) -> Item {
    let overdue = t.is_overdue(c);
    let mut d = vec![Detail::Heading(t.title.as_str().into()), Detail::Gap];
    if let Some(desc) = &t.description {
        d.push(Detail::Markdown(desc.as_str().into()));
        d.push(Detail::Gap);
    }
    d.push(Detail::Kv("Status".into(), status_name(t, c), glyph(t, c).1));
    d.push(Detail::Kv(
        "Due".into(),
        format!("{} ({})", dt(t.due_date), rel_days(c.today(), t.due_date.date())),
        if overdue { Tone::Error } else { Tone::Fg },
    ));
    if t.original_due_date != t.due_date {
        d.push(kv("Original due", dt(t.original_due_date)));
    }
    if let Some(a) = t.available_from {
        d.push(kv("Available from", dt(a)));
    }
    if let Some(r) = t.review_date {
        d.push(kv("Review", r.to_string()));
    }
    if let Some(e) = &t.estimate {
        d.push(kv("Estimate", fmt_span(&e.0)));
    }
    if let Some(w) = &t.waiting_on {
        d.push(Detail::Kv("Waiting on".into(), w.as_str().into(), Tone::Warn));
    }
    d.push(n.attached("Tags", &t.tags));
    d.push(n.attached("Locations", &t.locations));
    let task = |x: &TaskData| Linked { id: x.meta.id, title: x.title.as_str().into(), detail: status_name(x, c) };
    d.push(Detail::Attached("Depends on", t.depends_on.iter().filter_map(|r| all.get(&r.id)).map(task).collect()));
    d.push(n.attached("Links", &t.resources));
    let blocks: Vec<Linked> =
        all.values().filter(|x| x.depends_on.iter().any(|r| r.id == t.meta.id)).map(task).collect();
    if !blocks.is_empty() {
        d.push(Detail::Attached("Blocks", blocks));
    }
    if t.series.is_some() {
        d.push(kv("Series", "made by a recurring task"));
    }
    if let Some(r) = &t.reopened_from
        && let Some(x) = all.get(&r.id)
    {
        d.push(kv("Reopened from", x.title.as_str()));
    }
    d.push(kv("Time zone", t.tz.as_str()));
    Item {
        id: t.meta.id,
        record: "Task",
        glyph: glyph(t, c),
        cells: vec![
            Cell::text(t.title.as_str()),
            Cell::text(crate::form::split_camel(t.status.as_str())).tone(glyph(t, c).1),
            Cell::keyed(dt(t.due_date), dt_key(t.due_date)).tone(if overdue { Tone::Error } else { Tone::Fg }),
            Cell::text(n.list(&t.tags)).dim(),
            Cell::text(n.list(&t.locations)).dim(),
            Cell::keyed(
                t.estimate.as_ref().map(|e| fmt_span(&e.0)).unwrap_or_default(),
                t.estimate.as_ref().map_or(Key::None, |e| Key::Num(e.0.total(jiff::Unit::Minute).unwrap_or(0.0))),
            )
            .dim(),
            Cell::keyed(t.available_from.map(dt).unwrap_or_default(), t.available_from.map_or(Key::None, dt_key)).dim(),
            Cell::keyed(
                t.review_date.map(|d| d.to_string()).unwrap_or_default(),
                t.review_date.map_or(Key::None, date_key),
            )
            .dim(),
            Cell::text(t.waiting_on.as_ref().map(|w| w.as_str()).unwrap_or_default()).dim(),
            Cell::text(
                t.depends_on
                    .iter()
                    .filter_map(|r| all.get(&r.id))
                    .map(|x| x.title.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
            )
            .dim(),
            when(c, Some(t.meta.created_at)),
            when(c, t.completed_at),
        ],
        status: status_name(t, c),
        title: t.title.as_str().into(),
        details: d,
        archived: t.meta.archived_at.is_some(),
    }
}

fn load_task(cx: &Ctx<'_>, id: Id) -> StoreResult<AnyTask> {
    cx.db.peek(async |tx| tx.load_task(id).await)
}

impl View for Tasks {
    fn name(&self) -> &'static str {
        match self.0 {
            Which::Open => "Open",
            Which::Today => "Today",
            Which::Done => "Done",
            Which::Cancelled => "Cancelled",
            Which::All => "All",
        }
    }
    fn columns(&self) -> Vec<Col> {
        vec![
            always("Title", W::Flex(16)).about("What has to be done."),
            always("Status", W::Fixed(18))
                .badge()
                .about("Where it stands: todo, in progress, waiting, done or cancelled."),
            always("Due", W::Fixed(16)).about("When it has to be finished. Red once it is overdue."),
            on("Tags", W::Fixed(16)).about("Short labels for grouping tasks."),
            on("Locations", W::Fixed(14)).about("Where it can be done."),
            on("Estimate", W::Fixed(8)).number().about("How long it should take."),
            off("Available from", W::Fixed(16)).about("The earliest time it can be started."),
            off("Review date", W::Fixed(11)).about("When to look at it again."),
            off("Waiting on", W::Fixed(16)).about("Who or what is holding it up."),
            off("Depends on", W::Fixed(18)).about("Tasks that must be finished first."),
            off("Created", W::Fixed(16)).about("When it was added."),
            off("Completed", W::Fixed(16)).about("When it was finished."),
        ]
    }
    fn rows_name(&self) -> &'static str {
        "Tasks"
    }
    fn load(&self, cx: &Ctx<'_>, archived: bool) -> StoreResult<Vec<Item>> {
        let c = cx.clock;
        let today = c.today();
        let tasks: Vec<TaskData> = all(cx, archived)?;
        let by_id: HashMap<Id, TaskData> = tasks.iter().map(|t| (t.meta.id, t.clone())).collect();
        let n = Names::load(cx)?;
        let mut v: Vec<&TaskData> = tasks
            .iter()
            .filter(|t| match self.0 {
                Which::Open => t.status.is_open(),
                Which::Today => {
                    t.status.is_open()
                        && t.is_available(c)
                        && (t.due_date.date() <= today || t.review_date.is_some_and(|r| r <= today))
                }
                Which::Done => t.status == TaskStatus::Done,
                Which::Cancelled => t.status == TaskStatus::Cancelled,
                Which::All => true,
            })
            .collect();
        match self.0 {
            Which::Done => v.sort_by_key(|t| std::cmp::Reverse(t.completed_at)),
            Which::Cancelled => v.sort_by_key(|t| std::cmp::Reverse(t.cancelled_at)),
            _ => v.sort_by_key(|t| t.due_date),
        }
        Ok(v.into_iter().map(|t| item(t, c, &n, &by_id)).collect())
    }
    fn actions(&self) -> Vec<(Action, &'static str)> {
        vec![
            (Action::Start, "start"),
            (Action::Complete, "complete"),
            (Action::Wait, "wait"),
            (Action::Resume, "resume"),
            (Action::Cancel, "cancel"),
            (Action::MarkReviewed, "reviewed"),
            (Action::Reopen, "reopen"),
            (Action::Duplicate, "duplicate"),
        ]
    }
    fn actions_for(&self, it: Option<&Item>) -> Vec<(Action, &'static str)> {
        use Action::*;
        // The glyph tells the state apart even when the status shown is "Overdue".
        let ok: &[Action] = match it.map(|i| i.glyph.0) {
            None => &[],
            Some("●") => &[Start, Cancel, MarkReviewed, Duplicate],
            Some("◐") => &[Complete, Wait, Cancel, MarkReviewed, Duplicate],
            Some("◌") => &[Complete, Resume, Cancel, MarkReviewed, Duplicate],
            Some(_) => &[Reopen, Duplicate],
        };
        self.actions().into_iter().filter(|(a, _)| ok.contains(a)).collect()
    }
    fn empty(&self) -> &'static str {
        "no tasks here"
    }
    fn new_form(&self, cx: &Ctx<'_>) -> StoreResult<Option<Form>> {
        form(cx, None).map(Some)
    }
    fn edit_form(&self, cx: &Ctx<'_>, it: &Item) -> StoreResult<Option<Form>> {
        form(cx, Some(load_task(cx, it.id)?)).map(Some)
    }
    fn act(&self, cx: &Ctx<'_>, action: Action, it: Option<&Item>) -> Act {
        let Some(it) = it else { return Act::Unhandled };
        let id = it.id;
        let c = cx.clock;
        match action {
            Action::Start => Act::from(cx.db.write(async |tx| tx.start_task(id).await.map(|_| ())), "started"),
            Action::Complete => transition(cx, id, "complete", |t| match t {
                AnyTask::InProgress(t) => Ok(t.try_complete(c)?.into_data()),
                AnyTask::Waiting(t) => Ok(t.try_complete(c)?.into_data()),
                AnyTask::Todo(_) => Err(idazmahai_core::DomainError::rule("T1", "start the task before completing it")),
                other => Err(idazmahai_core::DomainError::wrong_state(other.status(), "complete")),
            }),
            Action::Resume => {
                transition(cx, id, "resume", |t| Ok(t.into_waiting("resume")?.try_resume(c)?.into_data()))
            }
            Action::Cancel => transition(cx, id, "cancel", |t| match t {
                AnyTask::Todo(t) => cancel(t, c),
                AnyTask::InProgress(t) => cancel(t, c),
                AnyTask::Waiting(t) => cancel(t, c),
                other => Err(idazmahai_core::DomainError::wrong_state(other.status(), "cancel")),
            }),
            Action::Wait => Act::Ask(Ask::new("waiting on", Kind::Text, "wait")),
            Action::MarkReviewed => Act::Ask(
                Ask::new("next review date (empty = none)", Kind::Date, "review").limits(review_limits(cx, id)),
            ),
            Action::Reopen => {
                Act::Ask(Ask::new("due date of the reopened task", Kind::DateTime, "reopen").limits(future()))
            }
            Action::Duplicate => {
                Act::Ask(Ask::new("due date of the copy", Kind::DateTime, "duplicate").limits(future()))
            }
            _ => Act::Unhandled,
        }
    }
    fn answer(&self, cx: &Ctx<'_>, tag: &'static str, it: Option<&Item>, text: &str) -> Act {
        let Some(it) = it else { return Act::Unhandled };
        let (id, c) = (it.id, cx.clock);
        let now = c.now_civil();
        match tag {
            "wait" => match NonEmptyString::parse(text) {
                Ok(reason) => {
                    transition(cx, id, "wait", |t| Ok(t.into_in_progress("wait")?.try_wait(c, reason)?.into_data()))
                }
                Err(_) => Act::Err("say what the task is waiting on".into()),
            },
            "review" => {
                let next = if text.trim().is_empty() {
                    None
                } else {
                    match parse_date(text, now) {
                        Ok(d) => Some(d),
                        Err(e) => return Act::Err(e.to_string()),
                    }
                };
                transition(cx, id, "mark_reviewed", |t| match t {
                    AnyTask::Todo(t) => Ok(t.try_mark_reviewed(c, next)?.into_data()),
                    AnyTask::InProgress(t) => Ok(t.try_mark_reviewed(c, next)?.into_data()),
                    AnyTask::Waiting(t) => Ok(t.try_mark_reviewed(c, next)?.into_data()),
                    other => Err(idazmahai_core::DomainError::wrong_state(other.status(), "mark reviewed")),
                })
            }
            "reopen" | "duplicate" => {
                let due = match parse_datetime(text, now, END_OF_DAY) {
                    Ok(d) => d,
                    Err(e) => return Act::Err(e.to_string()),
                };
                let r = cx.db.write(async |tx| {
                    let t = tx.load_task(id).await?;
                    let new = if tag == "duplicate" {
                        match &t {
                            AnyTask::Todo(x) => x.duplicate(c, due)?,
                            AnyTask::InProgress(x) => x.duplicate(c, due)?,
                            AnyTask::Waiting(x) => x.duplicate(c, due)?,
                            AnyTask::Done(x) => x.duplicate(c, due)?,
                            AnyTask::Cancelled(x) => x.duplicate(c, due)?,
                        }
                    } else {
                        match t {
                            AnyTask::Done(x) => x.reopen_as_new(c, due, None)?,
                            AnyTask::Cancelled(x) => x.reopen_as_new(c, due, None)?,
                            other => {
                                return Err(idazmahai_core::DomainError::rule(
                                    "T8",
                                    format!(
                                        "only done or cancelled tasks can be reopened (this one is {})",
                                        other.status().as_str()
                                    ),
                                )
                                .into());
                            }
                        }
                    };
                    tx.create_task(&new).await
                });
                Act::from(r, if tag == "duplicate" { "copied" } else { "reopened as a new task" })
            }
            _ => Act::Unhandled,
        }
    }
}

/// A new due date has to be ahead.
fn future() -> Limits {
    Limits::any().after(At::Now, "must be in the future")
}

/// The next review of a task: from today to its due date.
fn review_limits(cx: &Ctx<'_>, id: Id) -> Limits {
    let l = Limits::any().from(At::Today, "must be today or later");
    match get::<TaskData>(cx, id) {
        Ok(Some(t)) => l.until(At::Day(t.due_date.date()), "must be on or before the due date"),
        _ => l,
    }
}

fn cancel<S: OpenTaskState>(t: Task<S>, c: &dyn Clock) -> idazmahai_core::DomainResult<TaskData> {
    Ok(t.try_cancel(c)?.into_data())
}

/// Loads a task, applies `f` and saves it under `action`.
fn transition(
    cx: &Ctx<'_>,
    id: Id,
    action: &'static str,
    f: impl FnOnce(AnyTask) -> idazmahai_core::DomainResult<TaskData>,
) -> Act {
    let r = cx.db.write(async |tx| {
        let t = tx.load_task(id).await?;
        let before = t.data().clone();
        let after = f(t)?;
        tx.save_task(action, &before, &after).await
    });
    Act::from(r, action.replace('_', " "))
}

// ───────────────────────────── form ─────────────────────────────

const TITLE: usize = 0;
const DESC: usize = 1;
const DUE: usize = 2;
const AVAIL: usize = 3;
const REVIEW: usize = 4;
const EST: usize = 5;
const TAGS: usize = 6;
const LOCS: usize = 7;
const DEPS: usize = 8;
const RES: usize = 9;

fn form(cx: &Ctx<'_>, t: Option<AnyTask>) -> StoreResult<Form> {
    let c = cx.clock;
    let graph: HashMap<Id, Vec<Id>> = cx.db.peek(async |tx| tx.task_graph().await)?;
    let me = t.as_ref().map(|t| t.data().meta.id);
    let dep_opts: Vec<Opt> = all::<TaskData>(cx, false)?
        .into_iter()
        .filter(|x| Some(x.meta.id) != me)
        .map(|x| Opt::new(x.meta.id.to_string(), format!("{} [{}]", x.title.as_str(), x.status.as_str())))
        .collect();
    let d = t.as_ref().map(|t| t.data().clone());
    let g = |f: fn(&TaskData) -> Option<String>| d.as_ref().and_then(f);
    let mut fields = vec![
        Field::new("Title", Kind::Text).req().saved(g(|d| Some(d.title.as_str().into()))),
        Field::new("Description", Kind::Long).saved(g(|d| d.description.as_ref().map(|x| x.as_str().into()))),
        Field::new("Due date", Kind::DateTime).req().saved(g(|d| Some(dt(d.due_date)))),
        Field::new("Available from", Kind::DateTime).saved(g(|d| d.available_from.map(dt))),
        Field::new("Review date", Kind::Date).saved(g(|d| d.review_date.map(|x| x.to_string()))),
        Field::new("Estimate", Kind::Span).saved(g(|d| d.estimate.as_ref().map(|e| fmt_span(&e.0)))),
        Field::new("Tags", Kind::Multi).opts(tag_opts(cx)?).creates(Creates::Tag).saved(g(|d| keys(&d.tags))),
        Field::new("Locations", Kind::Multi)
            .opts(location_opts(cx)?)
            .creates(Creates::Location)
            .saved(g(|d| keys(&d.locations))),
        Field::new("Depends on", Kind::Multi).opts(dep_opts).saved(g(|d| keys(&d.depends_on))),
        Field::new("Links", Kind::Multi)
            .opts(resource_opts(cx)?)
            .creates(Creates::Resource)
            .saved(g(|d| keys(&d.resources))),
    ];
    if d.is_none() {
        let due = c.today().tomorrow().unwrap_or(c.today()).to_datetime(Time::constant(17, 0, 0, 0));
        fields[DUE] = fields[DUE].clone().prefill(dt(due));
    }
    let title = match &d {
        Some(d) => format!("Edit task — {}", d.title.as_str()),
        None => "New task".into(),
    };
    let mut f = Form::new(title, "task", t.is_none());
    for x in fields {
        f = f.field(x);
    }
    let f = f.rules(&[("T3", REVIEW), ("T4", REVIEW), ("T5", DUE), ("T11", AVAIL), ("T14", EST), ("T7", DEPS)]);
    let finished = d.as_ref().is_some_and(|d| matches!(d.status, TaskStatus::Done | TaskStatus::Cancelled));
    let started = d.as_ref().is_some_and(|d| d.status != TaskStatus::Todo);
    let is_new = d.is_none();
    const FINISHED: &str = "can't change a finished task (reopen it as a new one instead)";
    let f = f
        .limit(DUE, move |p| match is_new {
            _ if finished => Limits::fixed(FINISHED),
            true => future(),
            false => {
                let mut l = Limits::any();
                if let Some(a) = p.at(AVAIL) {
                    l = l.after(At::Moment(a), "must be after the available-from date");
                }
                if let Some(r) = p.date(REVIEW) {
                    l = l.from(At::Day(r), "must be on or after the review date");
                }
                l
            }
        })
        .limit(AVAIL, move |p| match p.at(DUE) {
            _ if finished => Limits::fixed(FINISHED),
            _ if started => Limits::fixed("can only change before the task is started"),
            Some(due) => Limits::any().before(At::Moment(due), "must be before the due date"),
            None => Limits::any(),
        })
        .limit(REVIEW, move |p| {
            if finished {
                return Limits::fixed(FINISHED);
            }
            let mut l = Limits::any();
            if p.fresh {
                l = l.from(At::Today, "must be today or later");
            }
            match p.date(DUE) {
                Some(due) => l.until(At::Day(due), "must be on or before the due date"),
                None => l,
            }
        });
    Ok(f.plan(c, move |v| plan(v, t.as_ref(), &graph)))
}

fn plan(v: &mut Vals<'_>, t: Option<&AnyTask>, graph: &HashMap<Id, Vec<Id>>) -> Option<Out> {
    let c = v.clock;
    let title = v.text(TITLE);
    let desc = v.text(DESC);
    let due = v.datetime(DUE, END_OF_DAY);
    let avail = v.datetime(AVAIL, Time::constant(9, 0, 0, 0));
    let review = v.date(REVIEW);
    let est = v.span(EST);
    let (tags, locs, deps, res) = (refs(v.ids(TAGS)), refs(v.ids(LOCS)), refs(v.ids(DEPS)), refs(v.ids(RES)));
    v.stop()?;
    let (title, due) = (title?, due?);
    if due < c.now_civil() {
        v.warnings.push("the due date is in the past: the task will be overdue".into());
    }
    let Some(any) = t else {
        let mut n = NewTask::new(title, due);
        n.description = desc;
        n.available_from = avail;
        n.review_date = review;
        n.estimate = est;
        n.tags = tags;
        n.locations = locs;
        n.depends_on = deps;
        n.resources = res;
        let t = v.ok(None, Task::try_new(c, n))?;
        let id = t.id();
        return Some(save(move |tx| {
            Box::pin(async move {
                tx.create_task(&t).await?;
                Ok(Some(id))
            })
        }));
    };
    let before = any.data().clone();
    if v.changed(DUE) && due != before.original_due_date {
        let days = (due.date() - before.original_due_date.date()).get_days();
        v.warnings.push(format!("due moved {days:+}d from the original ({})", dt(before.original_due_date)));
    }
    let tv = Tv { title, desc, due, avail, review, est, tags, locs, deps, res };
    let mut steps = vec![];
    match any.clone() {
        AnyTask::Todo(t) => {
            open(t, v, &tv, graph, &mut steps, |t, v, steps| {
                let t = v.at(AVAIL, t.try_set_available_from(c, tv.avail))?;
                steps.push(("set_available_from", t.data().clone()));
                Some(t)
            })?;
        }
        AnyTask::InProgress(t) => {
            open(t, v, &tv, graph, &mut steps, |_, v, _| {
                v.problem(Some(AVAIL), "can only change before the task is started");
                None
            })?;
        }
        AnyTask::Waiting(t) => {
            open(t, v, &tv, graph, &mut steps, |_, v, _| {
                v.problem(Some(AVAIL), "can only change before the task is started");
                None
            })?;
        }
        AnyTask::Done(t) => closed(t, v, &tv, &mut steps)?,
        AnyTask::Cancelled(t) => closed(t, v, &tv, &mut steps)?,
    }
    Some(save_steps!(before, steps, any.data().meta.id, save_task))
}

/// Parsed form values.
struct Tv {
    title: NonEmptyString,
    desc: Option<NonEmptyString>,
    due: idazmahai_core::time::DateTime,
    avail: Option<idazmahai_core::time::DateTime>,
    review: Option<idazmahai_core::time::Date>,
    est: Option<idazmahai_core::time::SpanVal>,
    tags: Vec<idazmahai_core::Ref<idazmahai_core::primitives::Tag>>,
    locs: Vec<idazmahai_core::Ref<idazmahai_core::primitives::Location>>,
    deps: Vec<idazmahai_core::Ref<TaskData>>,
    res: Vec<idazmahai_core::Ref<idazmahai_core::primitives::Resource>>,
}

type Steps = Vec<(&'static str, TaskData)>;

/// Edits of an open task, in an order that keeps T4/T11 valid at every step.
fn open<S: OpenTaskState>(
    mut t: Task<S>,
    v: &mut Vals<'_>,
    tv: &Tv,
    graph: &HashMap<Id, Vec<Id>>,
    steps: &mut Steps,
    avail: impl FnOnce(Task<S>, &mut Vals<'_>, &mut Steps) -> Option<Task<S>>,
) -> Option<()> {
    let c = v.clock;
    macro_rules! step {
        ($i:expr, $action:literal, $call:expr) => {
            if v.changed($i) {
                t = v.at($i, $call)?;
                steps.push(($action, t.data().clone()));
            }
        };
    }
    step!(TITLE, "update_title", t.try_update_title(c, tv.title.clone()));
    step!(DESC, "update_description", t.try_update_description(c, tv.desc.clone()));
    let later = tv.due > t.data().due_date;
    if later {
        step!(DUE, "update_due_date", t.try_update_due_date(c, tv.due));
    }
    if v.changed(AVAIL) {
        t = avail(t, v, steps)?;
    }
    step!(REVIEW, "update_review_date", t.try_update_review_date(c, tv.review));
    if !later {
        step!(DUE, "update_due_date", t.try_update_due_date(c, tv.due));
    }
    step!(EST, "set_estimate", t.try_set_estimate(c, tv.est));
    step!(DEPS, "set_dependencies", t.try_set_dependencies(c, tv.deps.clone(), graph));
    any_state(t, v, tv, steps).map(|_| ())
}

/// Done/Cancelled tasks: only tags, locations and resources change.
fn closed<S: TaskState>(t: Task<S>, v: &mut Vals<'_>, tv: &Tv, steps: &mut Steps) -> Option<()> {
    for i in [TITLE, DESC, DUE, AVAIL, REVIEW, EST, DEPS] {
        if v.changed(i) {
            v.problem(Some(i), "can't change a finished task (reopen it as a new one instead)");
        }
    }
    v.stop()?;
    any_state(t, v, tv, steps).map(|_| ())
}

fn any_state<S: TaskState>(mut t: Task<S>, v: &mut Vals<'_>, tv: &Tv, steps: &mut Steps) -> Option<Task<S>> {
    let c = v.clock;
    if v.changed(TAGS) {
        t = v.at(TAGS, t.set_tags(c, tv.tags.clone()))?;
        steps.push(("set_tags", t.data().clone()));
    }
    if v.changed(LOCS) {
        t = v.at(LOCS, t.set_locations(c, tv.locs.clone()))?;
        steps.push(("set_locations", t.data().clone()));
    }
    if v.changed(RES) {
        t = v.at(RES, t.set_resources(c, tv.res.clone()))?;
        steps.push(("set_resources", t.data().clone()));
    }
    Some(t)
}
