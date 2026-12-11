//! Checklists (core spec §7): templates and runs.
//!
//! A run keeps a snapshot of the template's steps, so editing a template never changes
//! existing runs. CL2 (unique titles) is enforced by the store. Recurring runs come with
//! the Recurrence module.

use std::marker::PhantomData;

use serde::{Deserialize, Serialize};

use crate::ids::Ref;
use crate::meta::{Meta, edit_record};
use crate::primitives::{Tag, check_no_duplicate_refs};
use crate::rules::{Checks, DomainError, DomainResult};
use crate::time::{Clock, SpanVal, Timestamp};
use crate::types::NonEmptyString;
use crate::{impl_record, setters, str_enum};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChecklistStep {
    pub title: NonEmptyString,
    pub duration_to_next_step: Option<SpanVal>,
}

/// **CL1**: non-empty; durations positive; the last step has no duration.
pub fn check_steps(steps: &[ChecklistStep]) -> DomainResult<()> {
    let mut c = Checks::new();
    c.require(!steps.is_empty(), "CL1", || "a checklist needs at least one step".into());
    for (i, s) in steps.iter().enumerate() {
        if let Some(d) = s.duration_to_next_step {
            c.require(d.0.is_positive(), "CL1", || format!("step {} duration must be positive", i + 1));
        }
    }
    if let Some(last) = steps.last() {
        c.require(last.duration_to_next_step.is_none(), "CL1", || "the last step has no next step".into());
    }
    c.finish()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Checklist {
    pub meta: Meta,
    pub title: NonEmptyString,
    pub steps: Vec<ChecklistStep>,
    pub tags: Vec<Ref<Tag>>,
}
impl_record!(Checklist, "Checklist");

impl Checklist {
    pub fn try_new(clock: &dyn Clock, title: NonEmptyString, steps: Vec<ChecklistStep>) -> DomainResult<Self> {
        let v = Self { meta: Meta::new(clock), title, steps, tags: vec![] };
        v.validate(clock)?;
        Ok(v)
    }
    pub fn validate(&self, clock: &dyn Clock) -> DomainResult<()> {
        let mut c = Checks::new();
        c.extend(self.meta.validate(clock.now()));
        c.extend(check_steps(&self.steps));
        c.extend(check_no_duplicate_refs("TG2", &self.tags));
        c.finish()
    }
    fn edit(self, clock: &dyn Clock, f: impl FnOnce(&mut Self) -> DomainResult<()>) -> DomainResult<Self> {
        edit_record(self, clock, Self::validate, f)
    }
    setters! {
        try_update_title => title: NonEmptyString,
        try_set_steps => steps: Vec<ChecklistStep>,
        set_tags => tags: Vec<Ref<Tag>>,
    }

    /// Starts a run with a snapshot of the steps. Guard: the template is Active.
    pub fn start_run(&self, clock: &dyn Clock) -> DomainResult<ChecklistRun<InProgress>> {
        self.meta.ensure_active()?;
        let d = ChecklistRunData {
            meta: Meta::new(clock),
            checklist_id: Ref::new(self.meta.id),
            status: ChecklistRunStatus::InProgress,
            steps: self.steps.clone(),
            checked_at: vec![None; self.steps.len()],
            started_at: clock.now(),
            completed_at: None,
            abandoned_at: None,
        };
        d.validate(clock.now())?;
        Ok(ChecklistRun::wrap(d))
    }
}

str_enum! { pub enum ChecklistRunStatus { InProgress, Completed, Abandoned } }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChecklistRunData {
    pub meta: Meta,
    pub checklist_id: Ref<Checklist>,
    pub status: ChecklistRunStatus,
    pub steps: Vec<ChecklistStep>,
    pub checked_at: Vec<Option<Timestamp>>,
    pub started_at: Timestamp,
    pub completed_at: Option<Timestamp>,
    pub abandoned_at: Option<Timestamp>,
}
impl_record!(ChecklistRunData, "ChecklistRun");

impl ChecklistRunData {
    /// **CR1**, **CR2**, **CR3**.
    pub fn validate(&self, now: Timestamp) -> DomainResult<()> {
        use ChecklistRunStatus as S;
        let mut c = Checks::new();
        c.extend(self.meta.validate(now));
        c.extend(check_steps(&self.steps));
        c.require(self.checked_at.len() == self.steps.len(), "CR1", || "one check slot per step".into());
        let mut prev_checked = true;
        let mut prev_time = self.started_at;
        for t in &self.checked_at {
            match t {
                Some(t) => {
                    c.require(prev_checked, "CR2", || "steps are checked in order".into());
                    c.require(*t >= prev_time && *t <= now, "CR2", || "check times never decrease".into());
                    prev_time = *t;
                }
                None => prev_checked = false,
            }
        }
        let all = self.checked_at.iter().all(Option::is_some);
        c.require((self.status == S::Completed) == (all && self.completed_at.is_some()), "CR3", || {
            "Completed exactly when every step is checked".into()
        });
        c.require(self.completed_at.is_some() == (self.status == S::Completed), "CR3", || {
            "completed_at matches status".into()
        });
        c.require(self.abandoned_at.is_some() == (self.status == S::Abandoned), "CR3", || {
            "abandoned_at matches status".into()
        });
        c.finish()
    }

    /// Index of the first unchecked step.
    pub fn next_step(&self) -> Option<usize> {
        self.checked_at.iter().position(Option::is_none)
    }

    /// Derived: when step `i` becomes due (previous step's check + its duration).
    pub fn due_at(&self, i: usize) -> Option<Timestamp> {
        let prev = i.checked_sub(1)?;
        let checked = self.checked_at.get(prev).copied().flatten()?;
        let d = self.steps.get(prev)?.duration_to_next_step?;
        checked.checked_add(d.0).ok()
    }
}

pub trait RunState {
    const STATUS: ChecklistRunStatus;
}
macro_rules! run_state {
    ($n:ident) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub struct $n;
        impl RunState for $n {
            const STATUS: ChecklistRunStatus = ChecklistRunStatus::$n;
        }
    };
}
run_state!(InProgress);
run_state!(Completed);
run_state!(Abandoned);

#[derive(Debug, Clone, PartialEq)]
pub struct ChecklistRun<S: RunState> {
    data: ChecklistRunData,
    _s: PhantomData<S>,
}

impl<S: RunState> ChecklistRun<S> {
    fn wrap(data: ChecklistRunData) -> Self {
        Self { data, _s: PhantomData }
    }
    pub fn data(&self) -> &ChecklistRunData {
        &self.data
    }
    pub fn into_data(self) -> ChecklistRunData {
        self.data
    }
    fn to<T: RunState>(
        self,
        clock: &dyn Clock,
        f: impl FnOnce(&mut ChecklistRunData) -> DomainResult<()>,
    ) -> DomainResult<ChecklistRun<T>> {
        self.data.meta.ensure_active()?;
        let mut d = self.data;
        f(&mut d)?;
        d.status = T::STATUS;
        d.meta.touch(clock);
        d.validate(clock.now())?;
        Ok(ChecklistRun::wrap(d))
    }
}

impl ChecklistRun<InProgress> {
    /// Checks the next step; becomes Completed when the last step is checked.
    pub fn try_check_next(self, clock: &dyn Clock) -> DomainResult<AnyChecklistRun> {
        let i = self.data.next_step().ok_or_else(|| DomainError::wrong_state("all steps checked", "check_next"))?;
        let now = clock.now();
        if i + 1 == self.data.steps.len() {
            Ok(AnyChecklistRun::Completed(self.to(clock, |d| {
                d.checked_at[i] = Some(now);
                d.completed_at = Some(now);
                Ok(())
            })?))
        } else {
            Ok(AnyChecklistRun::InProgress(self.to(clock, |d| {
                d.checked_at[i] = Some(now);
                Ok(())
            })?))
        }
    }
    pub fn try_uncheck_last(self, clock: &dyn Clock) -> DomainResult<Self> {
        let last = self.data.checked_at.iter().rposition(Option::is_some);
        let Some(i) = last else { return Err(DomainError::wrong_state("no step checked", "uncheck_last")) };
        self.to(clock, |d| {
            d.checked_at[i] = None;
            Ok(())
        })
    }
    pub fn try_abandon(self, clock: &dyn Clock) -> DomainResult<ChecklistRun<Abandoned>> {
        let now = clock.now();
        self.to(clock, |d| {
            d.abandoned_at = Some(now);
            Ok(())
        })
    }
}

impl ChecklistRun<Abandoned> {
    pub fn try_resume(self, clock: &dyn Clock) -> DomainResult<ChecklistRun<InProgress>> {
        self.to(clock, |d| {
            d.abandoned_at = None;
            Ok(())
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum AnyChecklistRun {
    InProgress(ChecklistRun<InProgress>),
    Completed(ChecklistRun<Completed>),
    Abandoned(ChecklistRun<Abandoned>),
}

impl AnyChecklistRun {
    pub fn from_data(d: ChecklistRunData) -> DomainResult<Self> {
        if d.checked_at.len() != d.steps.len() {
            return Err(DomainError::rule("CR1", "one check slot per step"));
        }
        Ok(match d.status {
            ChecklistRunStatus::InProgress => Self::InProgress(ChecklistRun::wrap(d)),
            ChecklistRunStatus::Completed => Self::Completed(ChecklistRun::wrap(d)),
            ChecklistRunStatus::Abandoned => Self::Abandoned(ChecklistRun::wrap(d)),
        })
    }
    pub fn data(&self) -> &ChecklistRunData {
        match self {
            Self::InProgress(r) => r.data(),
            Self::Completed(r) => r.data(),
            Self::Abandoned(r) => r.data(),
        }
    }
}
