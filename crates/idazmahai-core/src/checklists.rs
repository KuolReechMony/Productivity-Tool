//! Checklists: templates and runs.
//!
//! A run keeps a snapshot of the template's steps, so editing a template never changes
//! existing runs. CL2 (unique titles) is enforced by the store. Recurring runs are not
//! implemented yet (the Recurrence module currently generates Tasks and Events only).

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
/// One step of a checklist.
pub struct ChecklistStep {
    /// What to do.
    pub title: NonEmptyString,
    /// How long after checking this step the next one is due (positive; `None` on the last step, **CL1**).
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
/// A reusable checklist template. Title unique (**CL2**, store).
pub struct Checklist {
    /// Record header.
    pub meta: Meta,
    /// Title; unique case-insensitively (**CL2**).
    pub title: NonEmptyString,
    /// The steps, in order (**CL1**).
    pub steps: Vec<ChecklistStep>,
    /// Tags.
    pub tags: Vec<Ref<Tag>>,
}
impl_record!(Checklist, "Checklist");

impl Checklist {
    /// A new template; checks **CL1** and **TG2**.
    pub fn try_new(clock: &dyn Clock, title: NonEmptyString, steps: Vec<ChecklistStep>) -> DomainResult<Self> {
        let v = Self { meta: Meta::new(clock), title, steps, tags: vec![] };
        v.validate(clock)?;
        Ok(v)
    }
    /// Single-record rules: **L1**/**L2**, **CL1**, **TG2**.
    pub fn validate(&self, clock: &dyn Clock) -> DomainResult<()> {
        let mut c = Checks::new();
        c.extend(self.meta.validate(clock.now()));
        c.extend(check_steps(&self.steps));
        c.extend(check_no_duplicate_refs("TG2", &self.tags));
        c.finish()
    }
    /// Applies `f`, then bumps `updated_at` and re-validates; only on an Active record (**L3**, **L9**).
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

str_enum! {
    /// Stored status of a checklist run.
    pub enum ChecklistRunStatus {
        /// Some steps still unchecked.
        InProgress,
        /// Every step checked.
        Completed,
        /// Given up; can be resumed.
        Abandoned,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// One run through a checklist: a snapshot of the template's steps plus a check time per step.
pub struct ChecklistRunData {
    /// Record header.
    pub meta: Meta,
    /// The template this run was started from.
    pub checklist_id: Ref<Checklist>,
    /// Current status (**CR3**).
    pub status: ChecklistRunStatus,
    /// The template's steps when the run started (later template edits don't change it).
    pub steps: Vec<ChecklistStep>,
    /// Check time per step, same length as `steps` (**CR1**); a prefix is `Some`, in non-decreasing order (**CR2**).
    pub checked_at: Vec<Option<Timestamp>>,
    /// When the run started.
    pub started_at: Timestamp,
    /// Set exactly when Completed.
    pub completed_at: Option<Timestamp>,
    /// Set exactly when Abandoned.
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
        // A moment has no calendar, so a day in the step's time is 24 hours.
        checked.checked_add(d.0.to_duration(jiff::SpanRelativeTo::days_are_24_hours()).ok()?).ok()
    }
}

/// Typestate marker for [`ChecklistRun`].
pub trait RunState {
    /// The stored status this marker stands for.
    const STATUS: ChecklistRunStatus;
}
macro_rules! run_state {
    ($n:ident) => {
        #[doc = concat!("Typestate marker: a checklist run whose status is `", stringify!($n), "`.")]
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
/// A checklist run in state `S`.
pub struct ChecklistRun<S: RunState> {
    data: ChecklistRunData,
    _s: PhantomData<S>,
}

impl<S: RunState> ChecklistRun<S> {
    /// Wraps a record whose status already matches `S` (no checks; callers guarantee it).
    fn wrap(data: ChecklistRunData) -> Self {
        Self { data, _s: PhantomData }
    }
    /// The underlying record.
    pub fn data(&self) -> &ChecklistRunData {
        &self.data
    }
    /// Unwraps the record (for saving).
    pub fn into_data(self) -> ChecklistRunData {
        self.data
    }
    /// Applies `f`, sets the status to `T`, bumps `updated_at` and re-validates (**L3**, **L9**).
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
    /// Unchecks the most recently checked step. `WrongState` if nothing is checked.
    pub fn try_uncheck_last(self, clock: &dyn Clock) -> DomainResult<Self> {
        let last = self.data.checked_at.iter().rposition(Option::is_some);
        let Some(i) = last else { return Err(DomainError::wrong_state("no step checked", "uncheck_last")) };
        self.to(clock, |d| {
            d.checked_at[i] = None;
            Ok(())
        })
    }
    /// Gives up on the run (it can be resumed later).
    pub fn try_abandon(self, clock: &dyn Clock) -> DomainResult<ChecklistRun<Abandoned>> {
        let now = clock.now();
        self.to(clock, |d| {
            d.abandoned_at = Some(now);
            Ok(())
        })
    }
}

impl ChecklistRun<Abandoned> {
    /// Continues an abandoned run where it stopped.
    pub fn try_resume(self, clock: &dyn Clock) -> DomainResult<ChecklistRun<InProgress>> {
        self.to(clock, |d| {
            d.abandoned_at = None;
            Ok(())
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
/// A run loaded from storage, with its typestate recovered from `status`.
pub enum AnyChecklistRun {
    /// Status InProgress.
    InProgress(ChecklistRun<InProgress>),
    /// Status Completed.
    Completed(ChecklistRun<Completed>),
    /// Status Abandoned.
    Abandoned(ChecklistRun<Abandoned>),
}

impl AnyChecklistRun {
    /// Wraps stored data after re-checking **CR1**–**CR3**.
    pub fn from_data(d: ChecklistRunData) -> DomainResult<Self> {
        if d.checked_at.len() != d.steps.len() {
            return Err(DomainError::rule("CR1", "one check slot per step"));
        }
        d.validate(Timestamp::MAX)?;
        Ok(match d.status {
            ChecklistRunStatus::InProgress => Self::InProgress(ChecklistRun::wrap(d)),
            ChecklistRunStatus::Completed => Self::Completed(ChecklistRun::wrap(d)),
            ChecklistRunStatus::Abandoned => Self::Abandoned(ChecklistRun::wrap(d)),
        })
    }
    /// The underlying record, whatever the state.
    pub fn data(&self) -> &ChecklistRunData {
        match self {
            Self::InProgress(r) => r.data(),
            Self::Completed(r) => r.data(),
            Self::Abandoned(r) => r.data(),
        }
    }
}
