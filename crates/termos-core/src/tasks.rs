//! Tasks (core spec §1 Tasks): typestates, constraints T1–T12, transitions and methods.
//!
//! `TaskData` is the stored record (any status). `Task<S>` wraps it with a typestate so
//! only legal transitions compile (`Task<Done>` has no `try_start`). Values loaded from
//! the database become [`AnyTask`], which checks **T1** before wrapping.
//!
//! Illegal transitions don't compile:
//!
//! ```compile_fail
//! # use termos_core::tasks::*;
//! fn f(t: Task<Done>, c: &dyn termos_core::Clock, d: &dyn TaskLookup) { t.try_start(c, d); }
//! ```
//! ```compile_fail
//! # use termos_core::tasks::*;
//! fn f(t: Task<Todo>, c: &dyn termos_core::Clock) { t.try_complete(c); }
//! ```
//! ```compile_fail
//! # use termos_core::tasks::*;
//! fn f(t: Task<Cancelled>, c: &dyn termos_core::Clock) { t.try_cancel(c); }
//! ```
//! ```compile_fail
//! # use termos_core::tasks::*;
//! fn f(t: Task<Todo>, c: &dyn termos_core::Clock, d: termos_core::time::DateTime) { t.reopen_as_new(c, d, None); }
//! ```
//! ```
//! # use termos_core::tasks::*;
//! fn f(t: Task<Done>, c: &dyn termos_core::Clock, d: termos_core::time::DateTime) { let _ = t.reopen_as_new(c, d, None); }
//! ```
//!
//! Not yet implemented here (added with their modules): `course_id` / `assignment_id`
//! (College, **T10**) and `series` (Recurrence).

use std::collections::{HashMap, HashSet};
use std::marker::PhantomData;

use serde::{Deserialize, Serialize};

use crate::ids::{Id, Ref};
use crate::meta::{Meta, Record};
use crate::primitives::{Location, Resource, Tag, check_no_duplicate_refs};
use crate::rules::{Checks, DomainError, DomainResult};
use crate::time::{Clock, Date, DateTime, SpanVal, Timestamp, Tz, instant};
use crate::types::NonEmptyString;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TaskStatus {
    Todo,
    InProgress,
    Waiting,
    Done,
    Cancelled,
}

impl TaskStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Todo => "Todo",
            Self::InProgress => "InProgress",
            Self::Waiting => "Waiting",
            Self::Done => "Done",
            Self::Cancelled => "Cancelled",
        }
    }
    pub fn parse(s: &str) -> DomainResult<Self> {
        Ok(match s {
            "Todo" => Self::Todo,
            "InProgress" => Self::InProgress,
            "Waiting" => Self::Waiting,
            "Done" => Self::Done,
            "Cancelled" => Self::Cancelled,
            _ => return Err(DomainError::invalid("task status", s.to_string())),
        })
    }
    /// Todo, InProgress, Waiting (the "significant stages" for trashed-task metrics).
    pub fn is_open(self) -> bool {
        matches!(self, Self::Todo | Self::InProgress | Self::Waiting)
    }
    pub fn is_terminal(self) -> bool {
        !self.is_open()
    }
}

/// A time zone stored by IANA name (`America/Chicago`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct TzName(String);

impl TzName {
    pub fn parse(s: &str) -> DomainResult<Self> {
        Tz::get(s).map_err(|e| DomainError::invalid("time zone", e.to_string()))?;
        Ok(Self(s.to_string()))
    }
    pub fn from_tz(tz: &Tz) -> Self {
        Self(tz.iana_name().unwrap_or("UTC").to_string())
    }
    pub fn tz(&self) -> Tz {
        Tz::get(&self.0).expect("validated on construction")
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl TryFrom<String> for TzName {
    type Error = DomainError;
    fn try_from(s: String) -> DomainResult<Self> {
        Self::parse(&s)
    }
}
impl From<TzName> for String {
    fn from(t: TzName) -> String {
        t.0
    }
}

/// The stored task record (any status).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskData {
    pub meta: Meta,
    pub title: NonEmptyString,
    pub description: Option<NonEmptyString>,
    pub status: TaskStatus,
    pub review_date: Option<Date>,
    pub due_date: DateTime,
    pub original_due_date: DateTime,
    pub estimate: Option<SpanVal>,
    pub last_reviewed_at: Option<Timestamp>,
    pub tz: TzName,
    pub waiting_on: Option<NonEmptyString>,
    pub reopened_from: Option<Ref<TaskData>>,
    pub available_from: Option<DateTime>,
    pub depends_on: Vec<Ref<TaskData>>,
    pub tags: Vec<Ref<Tag>>,
    pub resources: Vec<Ref<Resource>>,
    pub locations: Vec<Ref<Location>>,
    /// Course work link (**T10**: an assignment implies its course).
    pub course_id: Option<Ref<crate::college::Course>>,
    pub assignment_id: Option<Ref<crate::college::AssignmentData>>,
    pub started_at: Option<Timestamp>,
    pub completed_at: Option<Timestamp>,
    pub cancelled_at: Option<Timestamp>,
}

impl Record for TaskData {
    const RECORD_TYPE: &'static str = "Task";
    fn meta(&self) -> &Meta {
        &self.meta
    }
    fn meta_mut(&mut self) -> &mut Meta {
        &mut self.meta
    }
}

/// Derived phase of a Todo task (**T12**).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TodoPhase {
    NotYetAvailable,
    Available,
}

impl TaskData {
    /// `due_at()`: the due date resolved in the task's time zone.
    pub fn due_at(&self) -> Timestamp {
        instant(self.due_date, &self.tz.tz())
    }
    pub fn original_due_at(&self) -> Timestamp {
        instant(self.original_due_date, &self.tz.tz())
    }
    /// `None` available_from ⇒ available immediately.
    pub fn is_available(&self, clock: &dyn Clock) -> bool {
        self.available_from.is_none_or(|a| instant(a, &self.tz.tz()) <= clock.now())
    }
    pub fn phase(&self, clock: &dyn Clock) -> Option<TodoPhase> {
        (self.status == TaskStatus::Todo)
            .then(|| if self.is_available(clock) { TodoPhase::Available } else { TodoPhase::NotYetAvailable })
    }
    /// Overdue: still open after its due instant.
    pub fn is_overdue(&self, clock: &dyn Clock) -> bool {
        self.status.is_open() && self.due_at() < clock.now()
    }

    /// All `[ALWAYS]` rules that need only this record: T1, T2, T4, T7 (no self/dupes), T11, TG2.
    pub fn validate(&self, now: Timestamp) -> DomainResult<()> {
        let mut c = Checks::new();
        c.extend(self.meta.validate(now));
        c.extend(check_t1(self));
        if let (Some(s), Some(d)) = (self.started_at, self.completed_at) {
            c.require(s <= d, "T2", || "started_at must be <= completed_at".into());
        }
        if let (Some(s), Some(x)) = (self.started_at, self.cancelled_at) {
            c.require(s <= x, "T2", || "started_at must be <= cancelled_at".into());
        }
        for t in [self.started_at, self.completed_at, self.cancelled_at, self.last_reviewed_at].into_iter().flatten() {
            c.require(t <= now, "T2", || "action timestamps must be <= now".into());
        }
        if let Some(r) = self.review_date {
            c.require(r <= self.due_date.date(), "T4", || format!("review date {r} must be <= due date"));
        }
        if let Some(a) = self.available_from {
            c.require(a < self.due_date, "T11", || "available from must be before the due date".into());
        }
        c.extend(check_no_duplicate_refs("T7", &self.depends_on));
        c.require(!self.depends_on.iter().any(|d| d.id == self.meta.id), "T7", || {
            "a task cannot depend on itself".into()
        });
        c.extend(check_no_duplicate_refs("TG2", &self.tags));
        c.extend(check_no_duplicate_refs("TG2", &self.resources));
        c.extend(check_no_duplicate_refs("TG2", &self.locations));
        if let Some(e) = self.estimate {
            c.require(e.0.is_positive(), "T14", || "estimate must be positive".into());
        }
        c.require(self.assignment_id.is_none() || self.course_id.is_some(), "T10", || {
            "a task linked to an assignment must also be linked to its course".into()
        });
        c.finish()
    }
}

/// **T1**: the status/field table.
fn check_t1(t: &TaskData) -> DomainResult<()> {
    use TaskStatus::*;
    let (s, c, x, w) =
        (t.started_at.is_some(), t.completed_at.is_some(), t.cancelled_at.is_some(), t.waiting_on.is_some());
    let ok = match t.status {
        Todo => !s && !c && !x && !w,
        InProgress => s && !c && !x && !w,
        Waiting => s && !c && !x && w,
        Done => s && c && !x && !w,
        Cancelled => !c && x && !w,
    };
    if ok { Ok(()) } else { Err(DomainError::rule("T1", format!("fields don't match status {:?}", t.status))) }
}

// ───────────────────────────── typestates ─────────────────────────────

pub trait TaskState {
    const STATUS: TaskStatus;
}
/// States from which a task can still be edited and cancelled.
pub trait OpenTaskState: TaskState {}
/// Done and Cancelled.
pub trait TerminalTaskState: TaskState {}

macro_rules! state {
    ($name:ident, $open:ident) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub struct $name;
        impl TaskState for $name {
            const STATUS: TaskStatus = TaskStatus::$name;
        }
        impl $open for $name {}
    };
}
state!(Todo, OpenTaskState);
state!(InProgress, OpenTaskState);
state!(Waiting, OpenTaskState);
state!(Done, TerminalTaskState);
state!(Cancelled, TerminalTaskState);

/// A task in state `S`.
#[derive(Debug, Clone, PartialEq)]
pub struct Task<S: TaskState> {
    data: TaskData,
    _s: PhantomData<S>,
}

impl<S: TaskState> Task<S> {
    fn wrap(data: TaskData) -> Self {
        debug_assert_eq!(data.status, S::STATUS);
        Self { data, _s: PhantomData }
    }
    pub fn data(&self) -> &TaskData {
        &self.data
    }
    pub fn into_data(self) -> TaskData {
        self.data
    }
    pub fn id(&self) -> Id {
        self.data.meta.id
    }

    /// Applies `f` to a copy, re-validates, bumps `updated_at` (**L3**, **L9**).
    fn edit<T: TaskState>(
        self,
        clock: &dyn Clock,
        f: impl FnOnce(&mut TaskData) -> DomainResult<()>,
    ) -> DomainResult<Task<T>> {
        self.data.meta.ensure_active()?;
        let mut d = self.data;
        f(&mut d)?;
        d.status = T::STATUS;
        d.meta.touch(clock);
        d.validate(clock.now())?;
        Ok(Task::wrap(d))
    }

    /// Set the tags (TG2; L4 is checked by the store).
    pub fn set_tags(self, clock: &dyn Clock, tags: Vec<Ref<Tag>>) -> DomainResult<Self> {
        self.edit(clock, |d| {
            d.tags = tags;
            Ok(())
        })
    }
    pub fn set_resources(self, clock: &dyn Clock, resources: Vec<Ref<Resource>>) -> DomainResult<Self> {
        self.edit(clock, |d| {
            d.resources = resources;
            Ok(())
        })
    }
    pub fn set_locations(self, clock: &dyn Clock, locations: Vec<Ref<Location>>) -> DomainResult<Self> {
        self.edit(clock, |d| {
            d.locations = locations;
            Ok(())
        })
    }

    /// Link to a course and optionally one of its assignments (**T10**; the store checks the
    /// assignment belongs to that course).
    pub fn try_set_course(
        self,
        clock: &dyn Clock,
        course: Option<Ref<crate::college::Course>>,
        assignment: Option<Ref<crate::college::AssignmentData>>,
    ) -> DomainResult<Self> {
        self.edit(clock, |d| {
            d.course_id = course;
            d.assignment_id = assignment;
            Ok(())
        })
    }

    /// A new Todo copy with no link back.
    pub fn duplicate(&self, clock: &dyn Clock, new_due_date: DateTime) -> DomainResult<Task<Todo>> {
        let d = &self.data;
        let draft = NewTask {
            title: d.title.clone(),
            description: d.description.clone(),
            review_date: None,
            due_date: new_due_date,
            estimate: d.estimate,
            available_from: None,
            depends_on: vec![],
            tags: d.tags.clone(),
            resources: d.resources.clone(),
            locations: d.locations.clone(),
        };
        Task::try_new(clock, draft)
    }
}

/// Input for [`Task::try_new`].
#[derive(Debug, Clone)]
pub struct NewTask {
    pub title: NonEmptyString,
    pub description: Option<NonEmptyString>,
    pub review_date: Option<Date>,
    pub due_date: DateTime,
    pub estimate: Option<SpanVal>,
    pub available_from: Option<DateTime>,
    pub depends_on: Vec<Ref<TaskData>>,
    pub tags: Vec<Ref<Tag>>,
    pub resources: Vec<Ref<Resource>>,
    pub locations: Vec<Ref<Location>>,
}

impl NewTask {
    pub fn new(title: NonEmptyString, due_date: DateTime) -> Self {
        Self {
            title,
            description: None,
            review_date: None,
            due_date,
            estimate: None,
            available_from: None,
            depends_on: vec![],
            tags: vec![],
            resources: vec![],
            locations: vec![],
        }
    }
}

impl Task<Todo> {
    /// Creates a Todo task. Checks **T3** (review ≥ today), **T5** (due in the future,
    /// original = due) plus all `[ALWAYS]` rules. The task's `tz` is the effective tz.
    pub fn try_new(clock: &dyn Clock, n: NewTask) -> DomainResult<Self> {
        let meta = Meta::new(clock);
        let tz = TzName::from_tz(&clock.tz());
        let d = TaskData {
            meta,
            title: n.title,
            description: n.description,
            status: TaskStatus::Todo,
            review_date: n.review_date,
            due_date: n.due_date,
            original_due_date: n.due_date,
            estimate: n.estimate,
            last_reviewed_at: None,
            tz,
            waiting_on: None,
            reopened_from: None,
            available_from: n.available_from,
            depends_on: n.depends_on,
            tags: n.tags,
            resources: n.resources,
            locations: n.locations,
            course_id: None,
            assignment_id: None,
            started_at: None,
            completed_at: None,
            cancelled_at: None,
        };
        let mut c = Checks::new();
        if let Some(r) = d.review_date {
            c.require(r >= clock.today(), "T3", || format!("review date {r} must be today or later"));
        }
        c.require(d.due_at() > d.meta.created_at, "T5", || "due date must be in the future".into());
        c.extend(d.validate(clock.now()));
        c.finish()?;
        Ok(Task::wrap(d))
    }

    /// `start()`: **T12** not before `available_from`; every dependency Done or Cancelled.
    pub fn try_start(self, clock: &dyn Clock, deps: &dyn TaskLookup) -> DomainResult<Task<InProgress>> {
        let mut c = Checks::new();
        if let Some(a) = self.data.available_from {
            c.require(instant(a, &self.data.tz.tz()) <= clock.now(), "T12", || format!("not available until {a}"));
        }
        for dep in &self.data.depends_on {
            let st = deps.status_of(dep.id);
            c.require(st.is_some_and(TaskStatus::is_terminal), "T13", || format!("dependency {} is {:?}", dep.id, st));
        }
        c.finish()?;
        let now = clock.now();
        self.edit(clock, |d| {
            d.started_at = Some(now);
            Ok(())
        })
    }

    /// Sets or clears `available_from` (**T11**). Only while Todo.
    pub fn try_set_available_from(self, clock: &dyn Clock, a: Option<DateTime>) -> DomainResult<Self> {
        self.edit(clock, |d| {
            d.available_from = a;
            Ok(())
        })
    }
}

impl Task<InProgress> {
    /// `wait(reason)`.
    pub fn try_wait(self, clock: &dyn Clock, reason: NonEmptyString) -> DomainResult<Task<Waiting>> {
        self.edit(clock, |d| {
            d.waiting_on = Some(reason);
            Ok(())
        })
    }
    /// `complete()`.
    pub fn try_complete(self, clock: &dyn Clock) -> DomainResult<Task<Done>> {
        complete(self, clock)
    }
}

impl Task<Waiting> {
    /// `resume()`.
    pub fn try_resume(self, clock: &dyn Clock) -> DomainResult<Task<InProgress>> {
        self.edit(clock, |d| {
            d.waiting_on = None;
            Ok(())
        })
    }
    pub fn try_update_waiting_on(self, clock: &dyn Clock, reason: NonEmptyString) -> DomainResult<Self> {
        self.edit(clock, |d| {
            d.waiting_on = Some(reason);
            Ok(())
        })
    }
    /// `complete()` from Waiting.
    pub fn try_complete(self, clock: &dyn Clock) -> DomainResult<Task<Done>> {
        complete(self, clock)
    }
}

fn complete<S: TaskState>(t: Task<S>, clock: &dyn Clock) -> DomainResult<Task<Done>> {
    let now = clock.now();
    t.edit(clock, |d| {
        d.completed_at = Some(now);
        d.waiting_on = None;
        Ok(())
    })
}

impl<S: OpenTaskState> Task<S> {
    pub fn try_update_title(self, clock: &dyn Clock, title: NonEmptyString) -> DomainResult<Self> {
        self.edit(clock, |d| {
            d.title = title;
            Ok(())
        })
    }
    pub fn try_update_description(self, clock: &dyn Clock, description: Option<NonEmptyString>) -> DomainResult<Self> {
        self.edit(clock, |d| {
            d.description = description;
            Ok(())
        })
    }
    /// **T4**, and a new review date must be today or later.
    pub fn try_update_review_date(self, clock: &dyn Clock, review: Option<Date>) -> DomainResult<Self> {
        if let Some(r) = review
            && r < clock.today()
        {
            return Err(DomainError::rule("T3", format!("review date {r} must be today or later")));
        }
        self.edit(clock, |d| {
            d.review_date = review;
            Ok(())
        })
    }
    /// Estimate must be positive.
    pub fn try_set_estimate(self, clock: &dyn Clock, estimate: Option<SpanVal>) -> DomainResult<Self> {
        self.edit(clock, |d| {
            d.estimate = estimate;
            Ok(())
        })
    }
    /// `None` available_from ⇒ available immediately.
    pub fn is_available(&self, clock: &dyn Clock) -> bool {
        self.data.is_available(clock)
    }
    /// Marks the task reviewed now and optionally sets the next review date.
    pub fn try_mark_reviewed(self, clock: &dyn Clock, next_review_date: Option<Date>) -> DomainResult<Self> {
        if let Some(r) = next_review_date
            && r < clock.today()
        {
            return Err(DomainError::rule("T3", format!("review date {r} must be today or later")));
        }
        let now = clock.now();
        self.edit(clock, |d| {
            d.last_reviewed_at = Some(now);
            d.review_date = next_review_date;
            Ok(())
        })
    }
    /// Moves the due date; `original_due_date` never changes (**T6**). **T4**, **T11** apply.
    pub fn try_update_due_date(self, clock: &dyn Clock, due: DateTime) -> DomainResult<Self> {
        self.edit(clock, |d| {
            d.due_date = due;
            Ok(())
        })
    }
    /// **T7**: no duplicates, not self, and no cycles in `graph` (all tasks' dependencies).
    pub fn try_set_dependencies(
        self,
        clock: &dyn Clock,
        deps: Vec<Ref<TaskData>>,
        graph: &dyn TaskGraph,
    ) -> DomainResult<Self> {
        let me = self.id();
        check_no_cycle(me, &deps, graph)?;
        self.edit(clock, |d| {
            d.depends_on = deps;
            Ok(())
        })
    }
    /// `cancel()`.
    pub fn try_cancel(self, clock: &dyn Clock) -> DomainResult<Task<Cancelled>> {
        let now = clock.now();
        self.edit(clock, |d| {
            d.cancelled_at = Some(now);
            d.waiting_on = None;
            Ok(())
        })
    }
}

impl<S: TerminalTaskState> Task<S> {
    /// "Reopen": a **new** Todo task linked by `reopened_from` (**T8**). The new due date
    /// must be in the future (**T9**); **T3** applies to the review date.
    pub fn reopen_as_new(
        &self,
        clock: &dyn Clock,
        due_date: DateTime,
        review_date: Option<Date>,
    ) -> DomainResult<Task<Todo>> {
        let d = &self.data;
        let draft = NewTask {
            title: d.title.clone(),
            description: d.description.clone(),
            review_date,
            due_date,
            estimate: d.estimate,
            available_from: None,
            depends_on: vec![],
            tags: d.tags.clone(),
            resources: d.resources.clone(),
            locations: d.locations.clone(),
        };
        let mut t = Task::try_new(clock, draft).map_err(|e| match e {
            DomainError::Violations(mut v) => {
                for x in &mut v {
                    if x.rule.0 == "T5" {
                        x.rule = crate::rules::RuleId("T9");
                    }
                }
                DomainError::Violations(v)
            }
            other => other,
        })?;
        t.data.reopened_from = Some(Ref::new(d.meta.id));
        Ok(t)
    }
}

// ───────────────────────────── lookups ─────────────────────────────

/// Status of other tasks (for the `start()` dependency guard).
pub trait TaskLookup {
    fn status_of(&self, id: Id) -> Option<TaskStatus>;
}
impl TaskLookup for HashMap<Id, TaskStatus> {
    fn status_of(&self, id: Id) -> Option<TaskStatus> {
        self.get(&id).copied()
    }
}

/// Dependency edges of all tasks (for **T7** cycle checks).
pub trait TaskGraph {
    fn dependencies_of(&self, id: Id) -> Vec<Id>;
}
impl TaskGraph for HashMap<Id, Vec<Id>> {
    fn dependencies_of(&self, id: Id) -> Vec<Id> {
        self.get(&id).cloned().unwrap_or_default()
    }
}

/// **T7**: setting `deps` on `me` must not create a cycle.
pub fn check_no_cycle(me: Id, deps: &[Ref<TaskData>], graph: &dyn TaskGraph) -> DomainResult<()> {
    let mut stack: Vec<Id> = deps.iter().map(|d| d.id).collect();
    let mut seen = HashSet::new();
    while let Some(n) = stack.pop() {
        if n == me {
            return Err(DomainError::rule("T7", "dependencies would form a cycle"));
        }
        if seen.insert(n) {
            stack.extend(graph.dependencies_of(n));
        }
    }
    Ok(())
}

// ───────────────────────────── AnyTask ─────────────────────────────

/// A task loaded from storage, with its typestate recovered from `status`.
#[derive(Debug, Clone, PartialEq)]
pub enum AnyTask {
    Todo(Task<Todo>),
    InProgress(Task<InProgress>),
    Waiting(Task<Waiting>),
    Done(Task<Done>),
    Cancelled(Task<Cancelled>),
}

impl AnyTask {
    /// Wraps stored data after checking **T1** (the status/field table).
    pub fn from_data(d: TaskData) -> DomainResult<Self> {
        check_t1(&d)?;
        Ok(match d.status {
            TaskStatus::Todo => Self::Todo(Task::wrap(d)),
            TaskStatus::InProgress => Self::InProgress(Task::wrap(d)),
            TaskStatus::Waiting => Self::Waiting(Task::wrap(d)),
            TaskStatus::Done => Self::Done(Task::wrap(d)),
            TaskStatus::Cancelled => Self::Cancelled(Task::wrap(d)),
        })
    }
    pub fn data(&self) -> &TaskData {
        match self {
            Self::Todo(t) => t.data(),
            Self::InProgress(t) => t.data(),
            Self::Waiting(t) => t.data(),
            Self::Done(t) => t.data(),
            Self::Cancelled(t) => t.data(),
        }
    }
    pub fn into_data(self) -> TaskData {
        match self {
            Self::Todo(t) => t.into_data(),
            Self::InProgress(t) => t.into_data(),
            Self::Waiting(t) => t.into_data(),
            Self::Done(t) => t.into_data(),
            Self::Cancelled(t) => t.into_data(),
        }
    }
    pub fn status(&self) -> TaskStatus {
        self.data().status
    }
    /// Expects a specific state, or returns `WrongState` naming the attempted action.
    pub fn into_todo(self, action: &'static str) -> DomainResult<Task<Todo>> {
        match self {
            Self::Todo(t) => Ok(t),
            other => Err(DomainError::wrong_state(other.status(), action)),
        }
    }
    pub fn into_in_progress(self, action: &'static str) -> DomainResult<Task<InProgress>> {
        match self {
            Self::InProgress(t) => Ok(t),
            other => Err(DomainError::wrong_state(other.status(), action)),
        }
    }
    pub fn into_waiting(self, action: &'static str) -> DomainResult<Task<Waiting>> {
        match self {
            Self::Waiting(t) => Ok(t),
            other => Err(DomainError::wrong_state(other.status(), action)),
        }
    }
}
