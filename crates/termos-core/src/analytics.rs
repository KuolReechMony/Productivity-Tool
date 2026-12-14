//! Pure versions of the task productivity reports (core spec Tasks → Productivity queries).
//! The DuckDB macros in design/02-db-schema.md §6 compute the same numbers over the database;
//! these are used by tests and small in-app views.

use rust_decimal::Decimal;

use crate::rules::{DomainError, DomainResult};
use crate::tasks::{TaskData, TaskStatus};
use crate::time::{SignedDuration, Timestamp};
use crate::types::{Percent, Range};

/// Which due date a report measures against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DueRef {
    /// Measure against the original due date (ignores extensions).
    Original,
    /// Measure against the current due date.
    Current,
}

/// Late completions: Done tasks finished after their due date, and how late.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LatenessQuery {
    /// Tasks whose due date falls in this window (same population rule as `completion_rate`).
    pub window: Range<Timestamp>,
    /// Which due date counts.
    pub due: DueRef,
}

/// How late the late ones were.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LateBuckets {
    /// Late by less than a day.
    pub under_1_day: u32,
    /// Late by 1–3 days.
    pub days_1_to_3: u32,
    /// Late by 3–7 days.
    pub days_3_to_7: u32,
    /// Late by 1–4 weeks.
    pub weeks_1_to_4: u32,
    /// Late by more than 4 weeks.
    pub over_4_weeks: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
/// Result of [`lateness_report`].
pub struct LatenessReport {
    /// Done tasks in the window.
    pub completed: u32,
    /// Of those, finished after the due date.
    pub completed_late: u32,
    /// `completed_late / completed`; None when nothing was completed.
    pub share_late: Option<Percent>,
    /// Late tasks that were only started after the due date (these are always misses in
    /// `completion_rate`, Q-002).
    pub started_after_due: u32,
    /// Average lateness of the late ones.
    pub mean_late: Option<SignedDuration>,
    /// Median lateness of the late ones.
    pub median_late: Option<SignedDuration>,
    /// 90th-percentile lateness of the late ones.
    pub p90_late: Option<SignedDuration>,
    /// Worst lateness.
    pub max_late: Option<SignedDuration>,
    /// How the late ones are spread over lateness ranges.
    pub buckets: LateBuckets,
}

/// **Q1**: the window lies inside the app's lifetime.
pub fn check_window(window: &Range<Timestamp>, app_started_at: Timestamp, now: Timestamp) -> DomainResult<()> {
    if *window.min() < app_started_at || *window.max() > now {
        return Err(DomainError::rule("Q1", "the window must lie between the app's first start and now"));
    }
    Ok(())
}

/// Late completions report. Tasks trashed after reaching Done are included (their outcome was
/// final, so they count like Live ones); open work is not part of this report.
pub fn lateness_report(
    tasks: &[TaskData],
    q: &LatenessQuery,
    app_started_at: Timestamp,
    now: Timestamp,
) -> DomainResult<LatenessReport> {
    check_window(&q.window, app_started_at, now)?;
    let due_of = |t: &TaskData| match q.due {
        DueRef::Original => t.original_due_at(),
        DueRef::Current => t.due_at(),
    };
    let done: Vec<&TaskData> = tasks
        .iter()
        .filter(|t| t.status == TaskStatus::Done && t.completed_at.is_some())
        .filter(|t| (q.window.min()..=q.window.max()).contains(&&due_of(t)))
        .collect();
    let mut late: Vec<SignedDuration> = vec![];
    let mut started_after_due = 0;
    let mut buckets = LateBuckets::default();
    for t in &done {
        let due = due_of(t);
        let completed = t.completed_at.expect("filtered");
        if completed <= due {
            continue;
        }
        let by = completed.duration_since(due);
        let hours = by.as_hours();
        match hours {
            h if h < 24 => buckets.under_1_day += 1,
            h if h < 72 => buckets.days_1_to_3 += 1,
            h if h < 168 => buckets.days_3_to_7 += 1,
            h if h < 672 => buckets.weeks_1_to_4 += 1,
            _ => buckets.over_4_weeks += 1,
        }
        if t.started_at.is_some_and(|s| s > due) {
            started_after_due += 1;
        }
        late.push(by);
    }
    late.sort();
    let n = late.len();
    let pick = |pct: usize| (n > 0).then(|| late[((n * pct).div_ceil(100)).saturating_sub(1).min(n - 1)]);
    let mean = (n > 0).then(|| {
        let total: i128 = late.iter().map(|d| d.as_nanos()).sum();
        SignedDuration::from_nanos((total / n as i128) as i64)
    });
    let share = (!done.is_empty())
        .then(|| Percent::new((Decimal::from(n as u32 * 100) / Decimal::from(done.len() as u32)).round_dp(2)))
        .transpose()?;
    Ok(LatenessReport {
        completed: done.len() as u32,
        completed_late: n as u32,
        share_late: share,
        started_after_due,
        mean_late: mean,
        median_late: pick(50),
        p90_late: pick(90),
        max_late: late.last().copied(),
        buckets,
    })
}
