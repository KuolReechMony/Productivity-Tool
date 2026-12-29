//! Recurrence: a `Series` materialises ordinary records, one per
//! occurrence. This module holds the pattern maths and the series bookkeeping (SE1, SE2, SE4, SE8,
//! G1, G3); the store creates the instances (SE3, SE5, G2, G4).

use serde::{Deserialize, Serialize};

use crate::college::{
    Assignment, Course, CourseSession, NewAssignment, NewCourseSession, Pending, Scheduled as CollegeScheduled,
    SessionKind,
};
use crate::events::{Event, NewEvent, Planned};
use crate::finance::{
    FinanceAccount, FinanceBudget, FinanceTransaction, FinanceTransactionType, NewTransaction,
    Planned as FinancePlanned, SubscriptionData,
};
use crate::ids::{Id, Ref};
use crate::meta::{Meta, edit_record};
use crate::primitives::{Location, Resource, Tag};
use crate::rules::{Checks, DomainError, DomainResult};
use crate::tasks::TzName;
use crate::tasks::{NewTask, Task, Todo};
use crate::time::{Clock, Date, DateTime, SpanVal};
use crate::types::NonEmptyString;
use crate::types::{Markdown, Money, Percent};
use crate::{impl_record, str_enum};

str_enum! {
    /// Day of the week (Monday first, matching `ALL` order used by `Day::of`).
    pub enum Day {
        /// Monday.
        Mon,
        /// Tuesday.
        Tue,
        /// Wednesday.
        Wed,
        /// Thursday.
        Thu,
        /// Friday.
        Fri,
        /// Saturday.
        Sat,
        /// Sunday.
        Sun,
    }
}
str_enum! {
    /// Which weekday of the month, for [`Repeat::MonthlyOnWeekday`]. The order matters:
    /// `First`..`Fourth` are matched by their position in `ALL`.
    pub enum Nth {
        /// Days 1–7.
        First,
        /// Days 8–14.
        Second,
        /// Days 15–21.
        Third,
        /// Days 22–28.
        Fourth,
        /// The last seven days of the month.
        Last,
    }
}
str_enum! {
    /// The record type a series generates.
    pub enum SeriesTarget {
        /// Generates [`Task`]s.
        Task,
        /// Generates [`Event`]s.
        Event,
        /// Generates a course's sessions.
        CourseSession,
        /// Generates a course's assignments.
        Assignment,
        /// Finance transactions, e.g. subscription billing.
        Transaction,
        /// Budget periods.
        Budget,
        /// Checklist runs.
        ChecklistRun,
    }
}
str_enum! {
    /// What the next occurrence is counted from.
    pub enum RepeatFrom {
        /// The fixed pattern from the anchor; instances are generated ahead up to the horizon.
        Schedule,
        /// The previous instance's completion date; the next instance is generated when the
        /// current one finishes (**G3**). Task series only (**SE2**).
        Completion,
    }
}

impl Day {
    /// The weekday of `d` (relies on `ALL` being in Monday-first order).
    pub fn of(d: Date) -> Self {
        Self::ALL[d.weekday().to_monday_zero_offset() as usize]
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind")]
/// When a series repeats. Stored as JSON tagged by `kind`.
pub enum Repeat {
    /// Every `n` days from the anchor.
    EveryNDays {
        /// Interval in days (≥ 1).
        n: u16,
    },
    /// On the listed weekdays, every `every_n_weeks` weeks (weeks counted Monday to Monday
    /// from the anchor's week).
    Weekly {
        /// Interval in weeks (≥ 1).
        every_n_weeks: u16,
        /// Weekdays; at least one, no repeats.
        days: Vec<Day>,
    },
    /// On day `day` of every `every_n_months` months; clamped to the month's last day
    /// (31 → 30/28/29).
    MonthlyOnDay {
        /// Interval in months (≥ 1).
        every_n_months: u16,
        /// Day of the month, 1–31.
        day: u8,
    },
    /// On the `nth` `day` of every `every_n_months` months (e.g. the last Friday).
    MonthlyOnWeekday {
        /// Interval in months (≥ 1).
        every_n_months: u16,
        /// Which one in the month.
        nth: Nth,
        /// The weekday.
        day: Day,
    },
    /// Once a year on `month`/`day`; Feb 29 falls on Feb 28 in non-leap years.
    Yearly {
        /// Month, 1–12.
        month: u8,
        /// Day of the month (must exist in a leap year).
        day: u8,
    },
    /// Monday to Friday.
    Weekdays,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value")]
/// When a series stops producing occurrences.
pub enum SeriesEnd {
    /// Runs until stopped.
    Never,
    /// Last allowed occurrence date (inclusive).
    Until(Date),
    /// Total number of occurrences, counting skipped ones (**SE8**).
    Count(u32),
}

/// Relative fields of an instance, from the occurrence date-time.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offsets {
    /// Event length (default 1 hour).
    pub duration: Option<SpanVal>,
    /// Task due date = occurrence + this (default: the occurrence itself).
    pub due: Option<SpanVal>,
    /// Task `available_from` = occurrence + this.
    pub available_from: Option<SpanVal>,
    /// Task review date = (occurrence + this).date().
    pub review: Option<SpanVal>,
}

/// Embedded on every instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeriesLink {
    /// The series that generated the instance.
    pub series_id: Ref<Series>,
    /// Which occurrence this is; unique per series and table (**SE3**).
    pub occurrence: Date,
    /// True once the instance was edited on its own: bulk edits leave it alone.
    pub detached: bool,
}

/// Whole calendar months from `a`'s month to `b`'s month (days ignored).
fn months_between(a: Date, b: Date) -> i32 {
    (i32::from(b.year()) - i32::from(a.year())) * 12 + i32::from(b.month()) - i32::from(a.month())
}

/// The Monday of `d`'s week.
fn monday_of(d: Date) -> Date {
    d.checked_sub(jiff::Span::new().days(i64::from(d.weekday().to_monday_zero_offset()))).expect("in range")
}

impl Repeat {
    /// **SE1** (pattern part): positive intervals, valid days.
    fn check(&self, c: &mut Checks) {
        let positive = |n: u16| n >= 1;
        match self {
            Repeat::EveryNDays { n } => {
                c.require(positive(*n), "SE1", || "every N days needs N ≥ 1".into());
            }
            Repeat::Weekly { every_n_weeks, days } => {
                c.require(positive(*every_n_weeks), "SE1", || "every N weeks needs N ≥ 1".into());
                let mut d = days.clone();
                d.sort_by_key(|x| x.as_str());
                d.dedup();
                c.require(!days.is_empty() && d.len() == days.len(), "SE1", || {
                    "pick at least one weekday, no repeats".into()
                });
            }
            Repeat::MonthlyOnDay { every_n_months, day } => {
                c.require(positive(*every_n_months), "SE1", || "every N months needs N ≥ 1".into());
                c.require((1..=31).contains(day), "SE1", || "day of month is 1–31".into());
            }
            Repeat::MonthlyOnWeekday { every_n_months, .. } => {
                c.require(positive(*every_n_months), "SE1", || "every N months needs N ≥ 1".into());
            }
            Repeat::Yearly { month, day } => {
                let ok = (1..=12).contains(month) && *day >= 1 && Date::new(2024, *month as i8, *day as i8).is_ok();
                c.require(ok, "SE1", || "not a calendar date".into());
            }
            Repeat::Weekdays => {}
        }
    }

    /// Whether `d` is an occurrence of a series anchored on `anchor` (`d >= anchor`).
    pub fn matches(&self, d: Date, anchor: Date) -> bool {
        if d < anchor {
            return false;
        }
        match self {
            Repeat::EveryNDays { n } => (d - anchor).get_days() % i32::from((*n).max(1)) == 0,
            Repeat::Weekly { every_n_weeks, days } => {
                let weeks = (monday_of(d) - monday_of(anchor)).get_days() / 7;
                days.contains(&Day::of(d)) && weeks % i32::from((*every_n_weeks).max(1)) == 0
            }
            Repeat::MonthlyOnDay { every_n_months, day } => {
                let target = i8::try_from(*day).unwrap_or(31).min(d.days_in_month());
                months_between(anchor, d) % i32::from((*every_n_months).max(1)) == 0 && d.day() == target
            }
            Repeat::MonthlyOnWeekday { every_n_months, nth, day } => {
                if months_between(anchor, d) % i32::from((*every_n_months).max(1)) != 0 || Day::of(d) != *day {
                    return false;
                }
                match nth {
                    Nth::Last => d.day() + 7 > d.days_in_month(),
                    n => (d.day() - 1) / 7 == Nth::ALL.iter().position(|x| x == n).unwrap_or(0) as i8,
                }
            }
            Repeat::Yearly { month, day } => {
                let m = *month as i8;
                let target = (*day as i8).min(Date::new(d.year(), m, 1).map(|x| x.days_in_month()).unwrap_or(28));
                d.month() == m && d.day() == target
            }
            Repeat::Weekdays => !matches!(Day::of(d), Day::Sat | Day::Sun),
        }
    }

    /// First occurrence strictly after `d` (looks ahead at most ~5 years).
    pub fn next_after(&self, d: Date, anchor: Date) -> Option<Date> {
        let mut x = d.max(anchor.yesterday().ok()?);
        for _ in 0..(366 * 5) {
            x = x.tomorrow().ok()?;
            if self.matches(x, anchor) {
                return Some(x);
            }
        }
        None
    }
}

/// A recurring series (stored record).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Series {
    /// Record header.
    pub meta: Meta,
    /// What kind of record each occurrence becomes.
    pub target: SeriesTarget,
    /// Course for sessions/assignments, Subscription for billing, Checklist for runs.
    pub parent_id: Option<Id>,
    /// Field values copied into each instance (checked by building one: **SE5**).
    pub template: serde_json::Value,
    /// Relative fields of each instance (due, duration, …).
    pub offsets: Offsets,
    /// The repeat rule (**SE1**).
    pub pattern: Repeat,
    /// The first occurrence; its time of day is used for every occurrence.
    pub anchor: DateTime,
    /// Effective time zone when the series was created; occurrences are wall-clock times in it.
    pub tz: TzName,
    /// When the series ends.
    pub end: SeriesEnd,
    /// Repeat on a fixed schedule, or from each completion (Task series only, **SE2**).
    pub mode: RepeatFrom,
    /// How far ahead instances are generated (default 3 months, **G1**).
    pub horizon: SpanVal,
    /// **G1** high-water mark: nothing on or before it is generated again.
    pub generated_until: Date,
    /// Occurrence dates that must not be generated (**SE4**, **G1**), sorted.
    pub skipped: Vec<Date>,
    /// Set by `stop(from)`: no occurrence on or after this date.
    pub stopped_at: Option<Date>,
}
impl_record!(Series, "Series");

/// Input for [`Series::try_new`].
#[derive(Debug, Clone)]
pub struct NewSeries {
    /// Target record type.
    pub target: SeriesTarget,
    /// Parent record, for targets that have one (see [`Series::parent_id`]).
    pub parent_id: Option<Id>,
    /// Instance field values ([`TaskTemplate`] / [`EventTemplate`] as JSON).
    pub template: serde_json::Value,
    /// Relative instance fields.
    pub offsets: Offsets,
    /// The repeat rule.
    pub pattern: Repeat,
    /// First occurrence; must match the pattern (**SE1**).
    pub anchor: DateTime,
    /// When the series ends.
    pub end: SeriesEnd,
    /// Schedule or completion mode.
    pub mode: RepeatFrom,
    /// Default 3 months.
    pub horizon: Option<SpanVal>,
}

impl Series {
    /// A new series. Checks **SE1**, **SE2**, **SE4**; the store also runs [`Series::check_template`] (**SE5**). Nothing is generated yet (`generated_until` = the day before the anchor).
    pub fn try_new(clock: &dyn Clock, n: NewSeries) -> DomainResult<Self> {
        let v = Self {
            meta: Meta::new(clock),
            target: n.target,
            parent_id: n.parent_id,
            template: n.template,
            offsets: n.offsets,
            pattern: n.pattern,
            anchor: n.anchor,
            tz: TzName::from_tz(&clock.tz()),
            end: n.end,
            mode: n.mode,
            horizon: n.horizon.unwrap_or(SpanVal(jiff::Span::new().months(3))),
            generated_until: n.anchor.date().yesterday().map_err(|e| DomainError::invalid("anchor", e.to_string()))?,
            skipped: vec![],
            stopped_at: None,
        };
        v.validate(clock)?;
        Ok(v)
    }

    /// The date of the first occurrence.
    pub fn anchor_date(&self) -> Date {
        self.anchor.date()
    }

    /// SE1, SE2, SE4. (SE3, SE5–SE7 need other records: the store checks them.)
    pub fn validate(&self, clock: &dyn Clock) -> DomainResult<()> {
        let mut c = Checks::new();
        c.extend(self.meta.validate(clock.now()));
        self.pattern.check(&mut c);
        c.require(self.pattern.matches(self.anchor_date(), self.anchor_date()), "SE1", || {
            "the first occurrence must match the pattern".into()
        });
        match self.end {
            SeriesEnd::Until(d) => {
                c.require(d >= self.anchor_date(), "SE1", || "the end date is before the first occurrence".into())
            }
            SeriesEnd::Count(n) => c.require(n >= 1, "SE1", || "a count must be at least 1".into()),
            SeriesEnd::Never => &mut c,
        };
        c.require(self.mode == RepeatFrom::Schedule || self.target == SeriesTarget::Task, "SE2", || {
            "only task series can repeat from completion".into()
        });
        c.require(self.horizon.0.is_positive(), "SE1", || "the horizon must be positive".into());
        // SE4: any matching date, past or future; no duplicates.
        let mut s = self.skipped.clone();
        s.sort();
        s.dedup();
        c.require(s.len() == self.skipped.len(), "SE4", || "a date is skipped twice".into());
        c.require(self.skipped.iter().all(|d| self.pattern.matches(*d, self.anchor_date())), "SE4", || {
            "only occurrence dates can be skipped".into()
        });
        c.finish()
    }

    /// The last date this series may produce (end, stop).
    fn last_date(&self) -> Option<Date> {
        let until = match self.end {
            SeriesEnd::Until(d) => Some(d),
            _ => None,
        };
        match (until, self.stopped_at.and_then(|s| s.yesterday().ok())) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// **SE8**: the 0-based index of `d` among all occurrences since the anchor (generated and skipped).
    pub fn index_of(&self, d: Date) -> u32 {
        let mut n = 0;
        let mut x = self.anchor_date();
        while x < d {
            if self.pattern.matches(x, self.anchor_date()) {
                n += 1;
            }
            match x.tomorrow() {
                Ok(t) => x = t,
                Err(_) => break,
            }
        }
        n
    }

    /// Schedule mode: `d` is on or before the last allowed date and within `Count(n)` (**SE8**).
    fn allowed(&self, d: Date) -> bool {
        self.last_date().is_none_or(|l| d <= l) && !matches!(self.end, SeriesEnd::Count(n) if self.index_of(d) >= n)
    }

    /// **G1**: the dates to generate in `(generated_until, until]`, minus skipped ones and past
    /// the end. Schedule mode only (Completion mode uses [`Series::next_after_completion`]).
    pub fn due_dates(&self, until: Date) -> Vec<Date> {
        if self.mode == RepeatFrom::Completion {
            return vec![];
        }
        let mut out = vec![];
        let mut x = self.generated_until;
        while let Some(d) = self.pattern.next_after(x, self.anchor_date()) {
            if d > until || !self.allowed(d) {
                break;
            }
            if !self.skipped.contains(&d) {
                out.push(d);
            }
            x = d;
        }
        out
    }

    /// Whether there is an occurrence on or after `today`. Schedule mode only.
    pub fn goes_on(&self, today: Date) -> bool {
        self.mode == RepeatFrom::Schedule && !self.next_dates(today, 1).is_empty()
    }

    /// The first `n` occurrences on or after `from`, without skipped ones. Schedule mode only.
    pub fn next_dates(&self, from: Date, n: usize) -> Vec<Date> {
        let mut out = vec![];
        let mut x = from.yesterday().unwrap_or(from);
        while out.len() < n
            && let Some(d) = self.pattern.next_after(x, self.anchor_date())
            && self.allowed(d)
        {
            if !self.skipped.contains(&d) {
                out.push(d);
            }
            x = d;
        }
        out
    }

    /// The generation window end: today + horizon (**G1**).
    pub fn window_end(&self, clock: &dyn Clock) -> Date {
        clock.today().checked_add(self.horizon.0).unwrap_or(clock.today())
    }

    /// The occurrence date-time for `d` (the anchor's time of day).
    pub fn occurrence_at(&self, d: Date) -> DateTime {
        d.to_datetime(self.anchor.time())
    }

    /// Move the high-water mark (**G1**); never backwards.
    pub fn mark_generated(&mut self, clock: &dyn Clock, until: Date) {
        if until > self.generated_until {
            self.generated_until = until;
            self.meta.touch(clock);
        }
    }

    /// **G3**: the first occurrence after `completed_on`, counted from the completion date.
    pub fn next_after_completion(&self, completed_on: Date) -> Option<Date> {
        if self.mode != RepeatFrom::Completion {
            return None;
        }
        let d = match self.pattern {
            Repeat::EveryNDays { n } => completed_on.checked_add(jiff::Span::new().days(i64::from(n))).ok()?,
            _ => self.pattern.next_after(completed_on, completed_on)?,
        };
        self.allowed_completion(d).then_some(d)
    }

    /// Completion mode: `d` is on or before the last allowed date and not skipped.
    fn allowed_completion(&self, d: Date) -> bool {
        self.last_date().is_none_or(|l| d <= l) && !self.skipped.contains(&d)
    }

    /// Applies `f`, then bumps `updated_at` and re-validates; only on an Active record (**L3**, **L9**).
    fn edit(self, clock: &dyn Clock, f: impl FnOnce(&mut Self) -> DomainResult<()>) -> DomainResult<Self> {
        edit_record(self, clock, Self::validate, f)
    }

    /// `skip_occurrence(date)` for a date not generated yet (**SE4**).
    pub fn try_skip(self, clock: &dyn Clock, d: Date) -> DomainResult<Self> {
        if d <= self.generated_until {
            return Err(DomainError::rule(
                "SE4",
                "that occurrence exists already: trash or purge the instance instead",
            ));
        }
        self.edit(clock, |s| {
            s.skipped.push(d);
            s.skipped.sort();
            Ok(())
        })
    }

    /// Records a purged instance's date (same transaction as the purge).
    pub fn try_record_purged(self, clock: &dyn Clock, d: Date) -> DomainResult<Self> {
        if self.skipped.contains(&d) {
            return Ok(self);
        }
        self.edit(clock, |s| {
            s.skipped.push(d);
            s.skipped.sort();
            Ok(())
        })
    }

    /// `unskip_occurrence(date)`: if `date <= generated_until`, the store creates it now.
    pub fn try_unskip(self, clock: &dyn Clock, d: Date) -> DomainResult<Self> {
        if !self.skipped.contains(&d) {
            return Err(DomainError::invalid("occurrence", format!("{d} is not skipped")));
        }
        self.edit(clock, |s| {
            s.skipped.retain(|x| *x != d);
            Ok(())
        })
    }

    /// `stop(from)`: `stopped_at = from`, `end = Until(from − 1 day)`, or its own end if that is sooner.
    pub fn try_stop(self, clock: &dyn Clock, from: Date) -> DomainResult<Self> {
        let mut until = from.yesterday().map_err(|e| DomainError::invalid("date", e.to_string()))?;
        if let SeriesEnd::Until(d) = self.end {
            until = until.min(d);
        }
        if until < self.anchor_date() {
            return Err(DomainError::rule("SE1", "stop after the first occurrence, or trash the series"));
        }
        self.edit(clock, |s| {
            s.stopped_at = Some(from);
            s.end = SeriesEnd::Until(until);
            Ok(())
        })
    }

    /// `edit_future(from)`: ends this series the day before `from` and returns the new one,
    /// which starts at the first matching date `>= from` and inherits the skipped dates `>= from`.
    pub fn try_split(
        self,
        clock: &dyn Clock,
        from: Date,
        template: serde_json::Value,
        offsets: Offsets,
        pattern: Repeat,
    ) -> DomainResult<(Self, Self)> {
        let first = pattern
            .next_after(from.yesterday().map_err(|e| DomainError::invalid("date", e.to_string()))?, from)
            .ok_or_else(|| DomainError::rule("SE1", "the new pattern has no occurrence"))?;
        let mut new = Series::try_new(
            clock,
            NewSeries {
                target: self.target,
                parent_id: self.parent_id,
                template,
                offsets,
                pattern,
                anchor: first.to_datetime(self.anchor.time()),
                end: match self.end {
                    // the remaining count carries over
                    SeriesEnd::Count(n) => SeriesEnd::Count(n.saturating_sub(self.index_of(from)).max(1)),
                    e => e,
                },
                mode: self.mode,
                horizon: Some(self.horizon),
            },
        )?;
        new.skipped = self.skipped.iter().copied().filter(|d| *d >= from && new.pattern.matches(*d, first)).collect();
        new.tz = self.tz.clone();
        new.validate(clock)?;
        let old = self.edit(clock, |s| {
            s.end = SeriesEnd::Until(from.yesterday().map_err(|e| DomainError::invalid("date", e.to_string()))?);
            s.skipped.retain(|d| *d < from);
            Ok(())
        })?;
        Ok((old, new))
    }
}

// ───────────── instance templates (Task, Event) ─────────────

/// `template` of a Task series.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskTemplate {
    /// Instance title.
    pub title: NonEmptyString,
    #[serde(default)]
    /// Instance description.
    pub description: Option<NonEmptyString>,
    #[serde(default)]
    /// Instance estimate.
    pub estimate: Option<SpanVal>,
    #[serde(default)]
    /// Instance tags.
    pub tags: Vec<Ref<Tag>>,
    #[serde(default)]
    /// Instance resources.
    pub resources: Vec<Ref<Resource>>,
    #[serde(default)]
    /// Instance locations.
    pub locations: Vec<Ref<Location>>,
}

/// `template` of an Event series.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventTemplate {
    /// Instance title.
    pub title: NonEmptyString,
    #[serde(default)]
    /// Instance description.
    pub description: Option<NonEmptyString>,
    #[serde(default)]
    /// Instance location.
    pub location: Option<Ref<Location>>,
    #[serde(default)]
    /// Instance tags.
    pub tags: Vec<Ref<Tag>>,
    #[serde(default)]
    /// Instance resources.
    pub resources: Vec<Ref<Resource>>,
}

/// `dt + s`, or `dt` when there is no offset.
fn shift(dt: DateTime, s: Option<SpanVal>) -> DomainResult<DateTime> {
    match s {
        Some(s) => dt.checked_add(s.0).map_err(|e| DomainError::invalid("offset", e.to_string())),
        None => Ok(dt),
    }
}

/// Decodes the series `template` JSON; a template that doesn't fit the target is an **SE5** violation.
fn template<T: serde::de::DeserializeOwned>(v: &serde_json::Value) -> DomainResult<T> {
    serde_json::from_value(v.clone()).map_err(|e| DomainError::rule("SE5", format!("template: {e}")))
}

impl Series {
    /// The link stored on the instance for occurrence `d`.
    fn link(&self, d: Date) -> SeriesLink {
        SeriesLink { series_id: Ref::new(self.meta.id), occurrence: d, detached: false }
    }

    /// The task fields for occurrence `d` (offsets: due, available_from, review).
    pub fn task_fields(&self, d: Date) -> DomainResult<NewTask> {
        let t: TaskTemplate = template(&self.template)?;
        let at = self.occurrence_at(d);
        let mut n = NewTask::new(t.title, shift(at, self.offsets.due)?);
        n.description = t.description;
        n.estimate = t.estimate;
        n.tags = t.tags;
        n.resources = t.resources;
        n.locations = t.locations;
        n.available_from = self.offsets.available_from.map(|s| shift(at, Some(s))).transpose()?;
        n.review_date = self.offsets.review.map(|s| shift(at, Some(s)).map(|x| x.date())).transpose()?;
        Ok(n)
    }

    /// The event fields for occurrence `d` (offset: duration, default 1 hour).
    pub fn event_fields(&self, d: Date) -> DomainResult<NewEvent> {
        let t: EventTemplate = template(&self.template)?;
        let start = self.occurrence_at(d);
        let end = shift(start, Some(self.offsets.duration.unwrap_or(SpanVal(jiff::Span::new().hours(1)))))?;
        let mut n = NewEvent::new(t.title, start, end);
        n.description = t.description;
        n.location = t.location;
        n.tags = t.tags;
        n.resources = t.resources;
        Ok(n)
    }

    /// Builds the Todo task for occurrence `d` (skips the `[ON_CREATE]` checks, see [`Task::try_new_generated`]). `Invalid` if this isn't a Task series.
    pub fn build_task(&self, clock: &dyn Clock, d: Date) -> DomainResult<Task<Todo>> {
        if self.target != SeriesTarget::Task {
            return Err(DomainError::invalid("series", "not a task series"));
        }
        Task::try_new_generated(clock, self.task_fields(d)?, self.link(d))
    }

    /// Builds the Planned event for occurrence `d`. `Invalid` if this isn't an Event series.
    pub fn build_event(&self, clock: &dyn Clock, d: Date) -> DomainResult<Event<Planned>> {
        if self.target != SeriesTarget::Event {
            return Err(DomainError::invalid("series", "not an event series"));
        }
        Event::try_new_generated(clock, self.event_fields(d)?, self.link(d))
    }

    /// **SE5**: the template must produce a valid first instance, with every `[ON_CREATE]` rule
    /// of the target (so a task series can't start in the past). Course targets need the course.
    pub fn check_template(&self, clock: &dyn Clock, course: Option<&Course>) -> DomainResult<()> {
        let d = self.anchor_date();
        let need_course = || course.ok_or_else(|| DomainError::rule("SE6", "this series needs its course"));
        match self.target {
            SeriesTarget::Task | SeriesTarget::ChecklistRun => Task::try_new(clock, self.task_fields(d)?).map(|_| ()),
            SeriesTarget::Event => Event::try_new(clock, self.event_fields(d)?).map(|_| ()),
            SeriesTarget::CourseSession => {
                let c = need_course()?;
                self.check_course_bounds(c)?;
                self.build_session(clock, c, d).map(|_| ())
            }
            SeriesTarget::Assignment => {
                let c = need_course()?;
                self.check_course_bounds(c)?;
                self.build_assignment(clock, c, d).map(|_| ())
            }
            SeriesTarget::Transaction => self.build_transaction(clock, d).map(|_| ()),
            SeriesTarget::Budget => self.build_budget(clock, d).map(|_| ()),
        }
    }
}

// ───────────── more targets: CourseSession, Assignment, Transaction, Budget, ChecklistRun ─────────────

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// `template` of a CourseSession series.
pub struct SessionTemplate {
    /// Lecture, lab, …
    pub kind: SessionKind,
    #[serde(default)]
    /// Title, if any.
    pub title: Option<NonEmptyString>,
    #[serde(default)]
    /// Location; None = the course's.
    pub location: Option<Ref<Location>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// `template` of an Assignment series.
pub struct AssignmentTemplate {
    /// Title.
    pub title: NonEmptyString,
    #[serde(default)]
    /// Instructions.
    pub instructions: Option<Markdown>,
    #[serde(default)]
    /// Weight of each instance (**AG5** is checked for the whole series).
    pub weight: Option<Percent>,
    #[serde(default)]
    /// Puts a number after each title, counting from this one (`Problem set 3`).
    pub first_number: Option<u32>,
    #[serde(default)]
    /// Tags of each instance.
    pub tags: Vec<Ref<Tag>>,
    #[serde(default)]
    /// Resources of each instance.
    pub resources: Vec<Ref<Resource>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// `template` of a Transaction series (currency, accounts and type are fixed, **SE7**).
pub struct TransactionTemplate {
    /// Income, Expense or Transfer.
    pub transaction_type: FinanceTransactionType,
    /// Amount.
    pub money: Money,
    #[serde(default)]
    /// Amount received, for a cross-currency transfer.
    pub money_to: Option<Money>,
    /// Description.
    pub description: NonEmptyString,
    #[serde(default)]
    /// Source account.
    pub account_from: Option<Ref<FinanceAccount>>,
    #[serde(default)]
    /// Destination account.
    pub account_to: Option<Ref<FinanceAccount>>,
    #[serde(default)]
    /// Subscription it pays, if any.
    pub subscription_id: Option<Ref<SubscriptionData>>,
    #[serde(default)]
    /// Tags.
    pub tags: Vec<Ref<Tag>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// `template` of a Budget series (currency is fixed, **SE7**).
pub struct BudgetTemplate {
    /// Title.
    pub title: NonEmptyString,
    /// Description.
    pub description: NonEmptyString,
    /// Amount per period.
    pub money: Money,
    #[serde(default)]
    /// Roll the unspent amount into the next period.
    pub rollover_unused: bool,
    #[serde(default)]
    /// Tags.
    pub tags: Vec<Ref<Tag>>,
}

impl Series {
    /// **SE6**: course series start on/after `course.start` and end on/before `course.end`.
    pub fn check_course_bounds(&self, course: &Course) -> DomainResult<()> {
        let mut c = Checks::new();
        c.require(self.anchor_date() >= course.start, "SE6", || format!("the course starts on {}", course.start));
        let ok_end = match self.end {
            SeriesEnd::Until(d) => d <= course.end,
            SeriesEnd::Count(n) => {
                let mut probe = self.clone();
                probe.end = SeriesEnd::Never;
                probe.due_dates(course.end).len() + probe.skipped.iter().filter(|d| **d <= course.end).count()
                    >= n as usize
            }
            SeriesEnd::Never => false,
        };
        c.require(ok_end, "SE6", || format!("the series must end by the course end ({})", course.end));
        c.finish()
    }

    /// **SE7**: for Transaction and Budget series, a new template keeps the currency, accounts
    /// and type of the current one.
    pub fn check_fixed_fields(&self, new_template: &serde_json::Value) -> DomainResult<()> {
        let same = match self.target {
            SeriesTarget::Transaction => {
                let (a, b): (TransactionTemplate, TransactionTemplate) =
                    (template(&self.template)?, template(new_template)?);
                a.transaction_type == b.transaction_type
                    && a.money.currency() == b.money.currency()
                    && a.money_to.map(|m| m.currency()) == b.money_to.map(|m| m.currency())
                    && a.account_from == b.account_from
                    && a.account_to == b.account_to
            }
            SeriesTarget::Budget => {
                let (a, b): (BudgetTemplate, BudgetTemplate) = (template(&self.template)?, template(new_template)?);
                a.money.currency() == b.money.currency()
            }
            _ => true,
        };
        if !same {
            return Err(DomainError::rule(
                "SE7",
                "currency, accounts and type of a finance series can't change; start a new series",
            ));
        }
        Ok(())
    }

    fn ensure(&self, t: SeriesTarget) -> DomainResult<()> {
        if self.target != t {
            return Err(DomainError::invalid("series", format!("not a {} series", t.as_str())));
        }
        Ok(())
    }

    /// A Scheduled session for occurrence `d` (duration offset, default 1 hour).
    pub fn build_session(
        &self,
        clock: &dyn Clock,
        course: &Course,
        d: Date,
    ) -> DomainResult<CourseSession<CollegeScheduled>> {
        self.ensure(SeriesTarget::CourseSession)?;
        let t: SessionTemplate = template(&self.template)?;
        let start = self.occurrence_at(d);
        let end = shift(start, Some(self.offsets.duration.unwrap_or(SpanVal(jiff::Span::new().hours(1)))))?;
        let s = CourseSession::try_new(
            clock,
            course,
            NewCourseSession { kind: t.kind, title: t.title, start, end, location: t.location },
        )?;
        Ok(s.with_series(self.link(d)))
    }

    /// Opens at the occurrence; due at occurrence + `offsets.due` (default 7 days).
    pub fn build_assignment(&self, clock: &dyn Clock, course: &Course, d: Date) -> DomainResult<Assignment<Pending>> {
        self.ensure(SeriesTarget::Assignment)?;
        let t: AssignmentTemplate = template(&self.template)?;
        let title = match t.first_number {
            Some(n) => NonEmptyString::parse(format!("{} {}", t.title.as_str(), n.saturating_add(self.index_of(d))))?,
            None => t.title,
        };
        let opens_at = self.occurrence_at(d);
        let due = shift(opens_at, Some(self.offsets.due.unwrap_or(SpanVal(jiff::Span::new().days(7)))))?;
        let a = Assignment::try_new(
            clock,
            course,
            NewAssignment { title, instructions: t.instructions, opens_at, due, weight: t.weight },
        )?
        .set_tags(clock, t.tags)?
        .set_resources(clock, t.resources)?;
        Ok(a.with_series(self.link(d)))
    }

    /// A Planned transaction for occurrence `d`.
    pub fn build_transaction(&self, clock: &dyn Clock, d: Date) -> DomainResult<FinanceTransaction<FinancePlanned>> {
        self.ensure(SeriesTarget::Transaction)?;
        let t: TransactionTemplate = template(&self.template)?;
        let n = NewTransaction {
            transaction_type: t.transaction_type,
            money: t.money,
            money_to: t.money_to,
            description: t.description,
            account_from: t.account_from,
            account_to: t.account_to,
            budget_id: None,
            subscription_id: t.subscription_id,
            planned_for: self.occurrence_at(d),
            tags: t.tags,
        };
        Ok(FinanceTransaction::try_new(clock, n)?.with_series(self.link(d)))
    }

    /// A budget for the period starting at `d` and ending the day before the next occurrence
    /// (or `start + offsets.duration − 1 day` when the series has no next occurrence).
    pub fn build_budget(&self, clock: &dyn Clock, d: Date) -> DomainResult<FinanceBudget> {
        self.ensure(SeriesTarget::Budget)?;
        let t: BudgetTemplate = template(&self.template)?;
        let end = match self.pattern.next_after(d, self.anchor_date()) {
            Some(next) => next.yesterday().map_err(|e| DomainError::invalid("date", e.to_string()))?,
            None => {
                let span = self.offsets.duration.map(|s| s.0).unwrap_or(jiff::Span::new().months(1));
                d.checked_add(span)
                    .and_then(|x| x.yesterday())
                    .map_err(|e| DomainError::invalid("date", e.to_string()))?
            }
        };
        let mut b = FinanceBudget::try_new(clock, t.title, t.description, t.money, d, end, t.rollover_unused)?;
        b.tags = t.tags;
        b.series = Some(self.link(d));
        b.validate(clock.now())?;
        Ok(b)
    }

    /// A Todo task "Run `<checklist>`" (title from the template), linked through the series'
    /// `parent_id` to the checklist.
    pub fn build_checklist_task(&self, clock: &dyn Clock, d: Date) -> DomainResult<Task<Todo>> {
        self.ensure(SeriesTarget::ChecklistRun)?;
        Task::try_new_generated(clock, self.task_fields(d)?, self.link(d))
    }
}
