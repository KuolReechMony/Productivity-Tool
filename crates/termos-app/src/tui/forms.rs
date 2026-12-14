//! Edit sessions (`design/01-ui.md` §6): a draft of staged field values that is validated by
//! running the real core methods in memory (dry run) on every change, and saved as the same
//! method calls — one change-log entry each — in one transaction.

use termos_core::events::{AnyEvent, Event, EventData, EventState, NewEvent};
use termos_core::tasks::{AnyTask, NewTask, OpenTaskState, Task, TaskData, Todo};
use termos_core::time::{Clock, Date, DateTime, SpanVal, Time};
use termos_core::types::{Markdown, NonEmptyString};
use termos_core::wikis::Wiki;
use termos_core::{DomainError, DomainResult};

use crate::input::{fmt_dt, fmt_span, parse_date, parse_datetime, parse_span};

/// How a field's value is typed and parsed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ty {
    /// Required single-line text.
    Text,
    /// Optional text; may be long (`E` opens `$EDITOR`).
    OptLongText,
    /// Required Markdown (`E` opens `$EDITOR`).
    Markdown,
    /// Required date and time.
    DateTime,
    /// Optional date and time.
    OptDateTime,
    /// Optional date.
    OptDate,
    /// Optional duration.
    OptSpan,
}

impl Ty {
    /// True for fields edited in `$EDITOR`.
    pub fn multiline(self) -> bool {
        matches!(self, Ty::OptLongText | Ty::Markdown)
    }
    /// True if the field may be cleared with `x`.
    pub fn optional(self) -> bool {
        matches!(self, Ty::OptLongText | Ty::OptDateTime | Ty::OptDate | Ty::OptSpan)
    }
    /// Syntax hint shown on the status line while editing.
    pub fn hint(self) -> &'static str {
        match self {
            Ty::Text => "text",
            Ty::OptLongText | Ty::Markdown => "text · E opens $EDITOR",
            Ty::DateTime | Ty::OptDateTime => "2026-12-22 17:00 · fri 17:00 · tomorrow 9 · +2h",
            Ty::OptDate => "2026-12-22 · 12-22 · +3d · mon · today",
            Ty::OptSpan => "30m · 1h30m · 2d",
        }
    }
}

/// One row of the edit form.
#[derive(Debug, Clone)]
pub struct Field {
    /// Label shown in the form.
    pub label: &'static str,
    /// Value type.
    pub ty: Ty,
    /// The saved value as text (`None` = empty).
    pub saved: Option<String>,
    /// A staged value (`Some(None)` = staged clear), or nothing staged.
    pub pending: Option<Option<String>>,
}

impl Field {
    fn new(label: &'static str, ty: Ty, saved: Option<String>) -> Self {
        Self { label, ty, saved, pending: None }
    }
    /// The value the draft would save.
    pub fn value(&self) -> Option<&str> {
        match &self.pending {
            Some(p) => p.as_deref(),
            None => self.saved.as_deref(),
        }
    }
    /// True if a staged value differs from the saved one.
    pub fn changed(&self) -> bool {
        self.pending.as_ref().is_some_and(|p| *p != self.saved)
    }
}

/// A line of the Checks list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Check {
    /// Would fail; blocks saving.
    Fail(String),
    /// Allowed but notable.
    Warn(String),
    /// Passes.
    Pass(String),
}

/// What the session edits; `None` inside = a new record.
#[derive(Debug, Clone)]
pub enum Target {
    /// A task.
    Task(Option<Box<AnyTask>>),
    /// An event.
    Event(Option<AnyEvent>),
    /// A wiki page.
    Wiki(Option<Wiki>),
}

/// The result of a successful dry run: exactly what `w` will write.
#[derive(Debug, Clone)]
pub enum Plan {
    /// Create this task.
    NewTask(Task<Todo>),
    /// Create this event.
    NewEvent(EventData),
    /// Create this wiki page.
    NewWiki(Wiki),
    /// Apply these steps to a task (each is `(action, record after the step)`).
    Task(TaskData, Vec<(&'static str, TaskData)>),
    /// Apply these steps to an event.
    Event(EventData, Vec<(&'static str, EventData)>),
    /// Apply these steps to a wiki page.
    Wiki(Wiki, Vec<(&'static str, Wiki)>),
}

impl Plan {
    /// True if saving would change nothing.
    pub fn is_empty(&self) -> bool {
        match self {
            Plan::Task(_, s) => s.is_empty(),
            Plan::Event(_, s) => s.is_empty(),
            Plan::Wiki(_, s) => s.is_empty(),
            _ => false,
        }
    }
}

/// An open edit session.
#[derive(Debug, Clone)]
pub struct EditSession {
    /// The record being edited (as loaded when the session opened).
    pub target: Target,
    /// Form rows.
    pub fields: Vec<Field>,
    /// Selected row.
    pub sel: usize,
    /// Result of the last dry run.
    pub checks: Vec<Check>,
}

fn dt_s(d: DateTime) -> Option<String> {
    Some(fmt_dt(d))
}

impl EditSession {
    /// A session on an existing task, or a new task due tomorrow 17:00.
    pub fn task(t: Option<AnyTask>, clock: &dyn Clock) -> Self {
        let fields = match &t {
            Some(t) => {
                let d = t.data();
                vec![
                    Field::new("Title", Ty::Text, Some(d.title.as_str().to_string())),
                    Field::new("Description", Ty::OptLongText, d.description.as_ref().map(|s| s.as_str().to_string())),
                    Field::new("Due date", Ty::DateTime, dt_s(d.due_date)),
                    Field::new("Available from", Ty::OptDateTime, d.available_from.map(fmt_dt)),
                    Field::new("Review date", Ty::OptDate, d.review_date.map(|d| d.to_string())),
                    Field::new("Estimate", Ty::OptSpan, d.estimate.as_ref().map(|s| fmt_span(&s.0))),
                ]
            }
            None => {
                let due = clock.today().tomorrow().unwrap_or(clock.today()).to_datetime(Time::constant(17, 0, 0, 0));
                let mut f = vec![
                    Field::new("Title", Ty::Text, None),
                    Field::new("Description", Ty::OptLongText, None),
                    Field::new("Due date", Ty::DateTime, None),
                    Field::new("Available from", Ty::OptDateTime, None),
                    Field::new("Review date", Ty::OptDate, None),
                    Field::new("Estimate", Ty::OptSpan, None),
                ];
                f[2].pending = Some(dt_s(due));
                f
            }
        };
        Self::open(Target::Task(t.map(Box::new)), fields, clock)
    }

    /// A session on an existing event, or a new one at the next full hour.
    pub fn event(e: Option<AnyEvent>, clock: &dyn Clock) -> Self {
        let fields = match &e {
            Some(e) => {
                let d = e.data();
                vec![
                    Field::new("Title", Ty::Text, Some(d.title.as_str().to_string())),
                    Field::new("Description", Ty::OptLongText, d.description.as_ref().map(|s| s.as_str().to_string())),
                    Field::new("Start", Ty::DateTime, dt_s(d.start)),
                    Field::new("End", Ty::DateTime, dt_s(d.end)),
                ]
            }
            None => {
                let now = clock.now_civil();
                let start = now
                    .date()
                    .to_datetime(Time::constant(now.hour(), 0, 0, 0))
                    .checked_add(jiff::Span::new().hours(1))
                    .unwrap_or(now);
                let end = start.checked_add(jiff::Span::new().hours(1)).unwrap_or(start);
                let mut f = vec![
                    Field::new("Title", Ty::Text, None),
                    Field::new("Description", Ty::OptLongText, None),
                    Field::new("Start", Ty::DateTime, None),
                    Field::new("End", Ty::DateTime, None),
                ];
                f[2].pending = Some(dt_s(start));
                f[3].pending = Some(dt_s(end));
                f
            }
        };
        Self::open(Target::Event(e), fields, clock)
    }

    /// A session on an existing wiki page, or a new one.
    pub fn wiki(w: Option<Wiki>, clock: &dyn Clock) -> Self {
        let fields = match &w {
            Some(w) => vec![
                Field::new("Title", Ty::Text, Some(w.title.as_str().to_string())),
                Field::new("Notes", Ty::Markdown, Some(w.notes.as_str().to_string())),
            ],
            None => vec![Field::new("Title", Ty::Text, None), Field::new("Notes", Ty::Markdown, None)],
        };
        Self::open(Target::Wiki(w), fields, clock)
    }

    fn open(target: Target, fields: Vec<Field>, clock: &dyn Clock) -> Self {
        let mut s = Self { target, fields, sel: 0, checks: vec![] };
        s.revalidate(clock);
        s
    }

    /// Header text: `Edit Task — Renew passport` or `New Task`.
    pub fn title(&self) -> String {
        let (kind, name) = match &self.target {
            Target::Task(t) => ("Task", t.as_ref().map(|t| t.data().title.as_str().to_string())),
            Target::Event(e) => ("Event", e.as_ref().map(|e| e.data().title.as_str().to_string())),
            Target::Wiki(w) => ("Wiki", w.as_ref().map(|w| w.title.as_str().to_string())),
        };
        match name {
            Some(n) => format!("Edit {kind} — {n}"),
            None => format!("New {kind}"),
        }
    }

    /// True for a draft of a record that doesn't exist yet.
    pub fn is_new(&self) -> bool {
        matches!(&self.target, Target::Task(None) | Target::Event(None) | Target::Wiki(None))
    }

    /// Number of fields with a staged change.
    pub fn changes(&self) -> usize {
        self.fields.iter().filter(|f| f.changed()).count()
    }

    /// True if anything would be lost by discarding.
    pub fn dirty(&self) -> bool {
        self.changes() > 0
    }

    /// True if the checks allow saving.
    pub fn can_save(&self) -> bool {
        !self.checks.iter().any(|c| matches!(c, Check::Fail(_)))
    }

    /// Stages `value` for the selected field (blank = clear) and re-runs the checks.
    pub fn stage(&mut self, value: &str, clock: &dyn Clock) {
        let v = value.trim_end_matches(['\n', '\r']);
        let v = if v.trim().is_empty() { None } else { Some(v.to_string()) };
        self.fields[self.sel].pending = Some(v);
        self.revalidate(clock);
    }

    /// Drops the selected field's staged value (`u`).
    pub fn undo_field(&mut self, clock: &dyn Clock) {
        self.fields[self.sel].pending = None;
        self.revalidate(clock);
    }

    /// Drops all staged values (`U`).
    pub fn undo_all(&mut self, clock: &dyn Clock) {
        for f in &mut self.fields {
            f.pending = None;
        }
        self.revalidate(clock);
    }

    /// Re-runs the dry run and refreshes [`EditSession::checks`].
    pub fn revalidate(&mut self, clock: &dyn Clock) {
        self.checks = match self.plan(clock) {
            Ok((plan, warnings)) => {
                let mut c: Vec<Check> = warnings.into_iter().map(Check::Warn).collect();
                if plan.is_empty() {
                    c.push(Check::Pass("no changes".into()));
                } else {
                    c.push(Check::Pass("all core rules pass".into()));
                }
                c
            }
            Err(fails) => fails.into_iter().map(Check::Fail).collect(),
        };
    }

    /// The dry run: parses every field and applies the matching core methods in memory.
    /// `Ok` carries the plan and any warnings; `Err` carries the failure lines (with rule IDs).
    pub fn plan(&self, clock: &dyn Clock) -> Result<(Plan, Vec<String>), Vec<String>> {
        let mut p = Parsed { clock, errors: vec![] };
        let out = match &self.target {
            Target::Task(t) => self.plan_task(t.as_deref(), &mut p),
            Target::Event(e) => self.plan_event(e.as_ref(), &mut p),
            Target::Wiki(w) => self.plan_wiki(w.as_ref(), &mut p),
        };
        match out {
            _ if !p.errors.is_empty() => Err(p.errors),
            Ok(x) => Ok(x),
            Err(e) => Err(domain_lines(&e)),
        }
    }

    /// The staged value of field `i` if it changed, else `None`.
    fn delta(&self, i: usize) -> Option<Option<&str>> {
        let f = &self.fields[i];
        f.changed().then(|| f.value())
    }

    fn plan_task(&self, t: Option<&AnyTask>, p: &mut Parsed<'_>) -> DomainResult<(Plan, Vec<String>)> {
        let title = p.req_text(&self.fields[0]);
        let desc = p.opt_text(&self.fields[1]);
        let due = p.req_dt(&self.fields[2], Time::constant(17, 0, 0, 0));
        let avail = p.opt_dt(&self.fields[3], Time::constant(9, 0, 0, 0));
        let review = p.opt_date(&self.fields[4]);
        let est = p.opt_span(&self.fields[5]);
        if !p.errors.is_empty() {
            return Err(DomainError::invalid("draft", "see the field errors"));
        }
        let (title, due) = (title.expect("checked"), due.expect("checked"));
        let mut warn = vec![];
        let now = p.clock.now_civil();
        if due < now {
            warn.push("due date is in the past: the task will be overdue".to_string());
        }
        let Some(any) = t else {
            let mut n = NewTask::new(title, due);
            n.description = desc;
            n.available_from = avail;
            n.review_date = review;
            n.estimate = est;
            return Ok((Plan::NewTask(Task::try_new(p.clock, n)?), warn));
        };
        let before = any.data().clone();
        let mut ops = vec![];
        if self.delta(0).is_some() {
            ops.push(Op::Title(title));
        }
        if self.delta(1).is_some() {
            ops.push(Op::Desc(desc));
        }
        // Order so the intermediate states stay valid (T4 review ≤ due, T11 due ≥ available).
        let later = due > before.due_date;
        let due_op = self.delta(2).is_some().then_some(Op::Due(due));
        if later && let Some(op) = due_op.clone() {
            ops.push(op);
        }
        if self.delta(3).is_some() {
            ops.push(Op::Available(avail));
        }
        if self.delta(4).is_some() {
            ops.push(Op::Review(review));
        }
        if self.delta(5).is_some() {
            ops.push(Op::Estimate(est));
        }
        if !later && let Some(op) = due_op {
            ops.push(op);
        }
        if self.delta(2).is_some() && due != before.original_due_date {
            let days = (due.date() - before.original_due_date.date()).get_days();
            warn.push(format!("due moved {days:+}d from the original ({})", fmt_dt(before.original_due_date)));
        }
        let mut steps = vec![];
        match any.clone() {
            AnyTask::Todo(mut t) => {
                for op in &ops {
                    t = match op {
                        Op::Available(a) => t.try_set_available_from(p.clock, *a)?,
                        op => apply_open(t, p.clock, op)?,
                    };
                    steps.push((op.action(), t.data().clone()));
                }
            }
            AnyTask::InProgress(t) => steps = run_open(t, p.clock, &ops)?,
            AnyTask::Waiting(t) => steps = run_open(t, p.clock, &ops)?,
            other if !ops.is_empty() => {
                return Err(DomainError::wrong_state(other.status(), "edit"));
            }
            _ => {}
        }
        Ok((Plan::Task(before, steps), warn))
    }

    fn plan_event(&self, e: Option<&AnyEvent>, p: &mut Parsed<'_>) -> DomainResult<(Plan, Vec<String>)> {
        let title = p.req_text(&self.fields[0]);
        let desc = p.opt_text(&self.fields[1]);
        let start = p.req_dt(&self.fields[2], Time::constant(9, 0, 0, 0));
        let end = p.req_dt(&self.fields[3], Time::constant(10, 0, 0, 0));
        if !p.errors.is_empty() {
            return Err(DomainError::invalid("draft", "see the field errors"));
        }
        let (title, start, end) = (title.expect("checked"), start.expect("checked"), end.expect("checked"));
        let Some(any) = e else {
            let mut n = NewEvent::new(title, start, end);
            n.description = desc;
            return Ok((Plan::NewEvent(Event::try_new(p.clock, n)?.into_data()), vec![]));
        };
        let before = any.data().clone();
        let mut steps = vec![];
        let resched = self.delta(2).is_some() || self.delta(3).is_some();
        match any.clone() {
            AnyEvent::Planned(mut ev) => {
                ev = event_text(ev, p.clock, self, title, desc, &mut steps)?;
                if resched {
                    ev = ev.try_reschedule(p.clock, start, end)?;
                    steps.push(("reschedule", ev.data().clone()));
                }
            }
            AnyEvent::Cancelled(ev) => {
                if resched {
                    return Err(DomainError::wrong_state(before.status, "reschedule"));
                }
                event_text(ev, p.clock, self, title, desc, &mut steps)?;
            }
        }
        Ok((Plan::Event(before, steps), vec![]))
    }

    fn plan_wiki(&self, w: Option<&Wiki>, p: &mut Parsed<'_>) -> DomainResult<(Plan, Vec<String>)> {
        let title = p.req_text(&self.fields[0]);
        let notes = p.markdown(&self.fields[1]);
        if !p.errors.is_empty() {
            return Err(DomainError::invalid("draft", "see the field errors"));
        }
        let (title, notes) = (title.expect("checked"), notes.expect("checked"));
        let Some(w) = w else {
            return Ok((Plan::NewWiki(Wiki::try_new(p.clock, title, notes)?), vec![]));
        };
        let mut steps = vec![];
        let mut cur = w.clone();
        if self.delta(0).is_some() {
            cur = cur.try_update_title(p.clock, title)?;
            steps.push(("update_title", cur.clone()));
        }
        if self.delta(1).is_some() {
            cur = cur.try_update_notes(p.clock, notes)?;
            steps.push(("update_notes", cur.clone()));
        }
        Ok((Plan::Wiki(w.clone(), steps), vec![]))
    }
}

fn event_text<S: EventState>(
    mut ev: Event<S>,
    clock: &dyn Clock,
    s: &EditSession,
    title: NonEmptyString,
    desc: Option<NonEmptyString>,
    steps: &mut Vec<(&'static str, EventData)>,
) -> DomainResult<Event<S>> {
    if s.delta(0).is_some() {
        ev = ev.try_update_title(clock, title)?;
        steps.push(("update_title", ev.data().clone()));
    }
    if s.delta(1).is_some() {
        ev = ev.try_update_description(clock, desc)?;
        steps.push(("update_description", ev.data().clone()));
    }
    Ok(ev)
}

/// One task edit, in the order it will be applied.
#[derive(Debug, Clone)]
enum Op {
    Title(NonEmptyString),
    Desc(Option<NonEmptyString>),
    Due(DateTime),
    Available(Option<DateTime>),
    Review(Option<Date>),
    Estimate(Option<SpanVal>),
}

impl Op {
    fn action(&self) -> &'static str {
        match self {
            Op::Title(_) => "update_title",
            Op::Desc(_) => "update_description",
            Op::Due(_) => "update_due_date",
            Op::Available(_) => "set_available_from",
            Op::Review(_) => "update_review_date",
            Op::Estimate(_) => "set_estimate",
        }
    }
}

fn apply_open<S: OpenTaskState>(t: Task<S>, clock: &dyn Clock, op: &Op) -> DomainResult<Task<S>> {
    match op {
        Op::Title(v) => t.try_update_title(clock, v.clone()),
        Op::Desc(v) => t.try_update_description(clock, v.clone()),
        Op::Due(v) => t.try_update_due_date(clock, *v),
        Op::Review(v) => t.try_update_review_date(clock, *v),
        Op::Estimate(v) => t.try_set_estimate(clock, *v),
        Op::Available(_) => Err(DomainError::rule("T12", "available-from can only change while the task is Todo")),
    }
}

fn run_open<S: OpenTaskState>(
    mut t: Task<S>,
    clock: &dyn Clock,
    ops: &[Op],
) -> DomainResult<Vec<(&'static str, TaskData)>> {
    let mut steps = vec![];
    for op in ops {
        t = apply_open(t, clock, op)?;
        steps.push((op.action(), t.data().clone()));
    }
    Ok(steps)
}

/// Field parsing with error collection.
struct Parsed<'c> {
    clock: &'c dyn Clock,
    errors: Vec<String>,
}

impl Parsed<'_> {
    fn err(&mut self, f: &Field, e: impl std::fmt::Display) {
        self.errors.push(format!("{}: {e}", f.label.to_lowercase()));
    }
    fn req_text(&mut self, f: &Field) -> Option<NonEmptyString> {
        match f.value().map(NonEmptyString::parse) {
            Some(Ok(v)) => Some(v),
            _ => {
                self.err(f, "required");
                None
            }
        }
    }
    fn opt_text(&mut self, f: &Field) -> Option<NonEmptyString> {
        f.value().and_then(|v| NonEmptyString::parse(v).ok())
    }
    fn markdown(&mut self, f: &Field) -> Option<Markdown> {
        match f.value().map(Markdown::parse) {
            Some(Ok(v)) => Some(v),
            _ => {
                self.err(f, "required (E opens $EDITOR)");
                None
            }
        }
    }
    fn req_dt(&mut self, f: &Field, default: Time) -> Option<DateTime> {
        let Some(v) = f.value() else {
            self.err(f, "required");
            return None;
        };
        match parse_datetime(v, self.clock.now_civil(), default) {
            Ok(d) => Some(d),
            Err(e) => {
                self.err(f, e);
                None
            }
        }
    }
    fn opt_dt(&mut self, f: &Field, default: Time) -> Option<DateTime> {
        let v = f.value()?;
        parse_datetime(v, self.clock.now_civil(), default).map_err(|e| self.err(f, e)).ok()
    }
    fn opt_date(&mut self, f: &Field) -> Option<Date> {
        let v = f.value()?;
        parse_date(v, self.clock.now_civil()).map_err(|e| self.err(f, e)).ok()
    }
    fn opt_span(&mut self, f: &Field) -> Option<SpanVal> {
        let v = f.value()?;
        parse_span(v).map(SpanVal).map_err(|e| self.err(f, e)).ok()
    }
}

/// A domain error as Checks lines (`T4: review date must be on or before the due date`).
pub fn domain_lines(e: &DomainError) -> Vec<String> {
    match e {
        DomainError::Violations(v) => v.iter().map(ToString::to_string).collect(),
        other => vec![other.to_string()],
    }
}
