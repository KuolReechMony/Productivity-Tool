//! Lateness report (Q-002) and the Q1 window guard.

use std::collections::HashMap;

use idazmahai_core::Id;
use idazmahai_core::analytics::*;
use idazmahai_core::tasks::{NewTask, Task, TaskData, TaskStatus};
use idazmahai_core::time::{Clock, FakeClock, SignedDuration};
use idazmahai_core::types::{NonEmptyString, Range};
use jiff::ToSpan;

fn c() -> FakeClock {
    FakeClock::at("2026-12-01T09:00:00", "America/Chicago")
}
fn task(c: &FakeClock, due: &str) -> Task<idazmahai_core::tasks::Todo> {
    Task::try_new(c, NewTask::new(NonEmptyString::parse("t").unwrap(), due.parse().unwrap())).unwrap()
}
fn none() -> HashMap<Id, TaskStatus> {
    HashMap::new()
}

/// Four tasks due Dec 2 10:00 … : on time, 5 h late, 2 days late (started after due), 10 days late.
fn scenario(c: &FakeClock) -> Vec<TaskData> {
    let start = c.now();
    let ts: Vec<_> = ["2026-12-02T10:00", "2026-12-02T10:00", "2026-12-02T10:00", "2026-12-02T10:00"]
        .iter()
        .map(|d| task(c, d))
        .collect();
    let doing: Vec<_> = ts[..2].iter().cloned().map(|t| t.try_start(c, &none()).unwrap()).collect();
    let mut out = vec![];
    c.advance(24.hours()); // Dec 2 09:00
    out.push(doing[0].clone().try_complete(c).unwrap().into_data());
    c.advance(6.hours()); // 15:00 → 5 h late
    out.push(doing[1].clone().try_complete(c).unwrap().into_data());
    c.advance(1.day()); // Dec 3 15:00: start the third after its due date
    let third = ts[2].clone().try_start(c, &none()).unwrap();
    c.advance(1.day()); // Dec 4 15:00 → 2 d 5 h late
    out.push(third.try_complete(c).unwrap().into_data());
    let fourth = ts[3].clone().try_start(c, &none()).unwrap();
    c.advance(8.days()); // Dec 12 15:00 → 10 d 5 h late
    out.push(fourth.try_complete(c).unwrap().into_data());
    let _ = start;
    out
}

#[test]
fn rule_q1_window_inside_app_lifetime() {
    let c = c();
    let started = c.now();
    let w = Range::new(started - 1.hour(), started).unwrap();
    assert!(check_window(&w, started, c.now()).unwrap_err().has_rule("Q1"));
    let w = Range::new(started, started + 1.hour()).unwrap();
    assert!(check_window(&w, started, c.now()).unwrap_err().has_rule("Q1"));
    assert!(check_window(&Range::new(started, started).unwrap(), started, c.now()).is_ok());
}

#[test]
fn lateness_counts_late_completions_and_how_late() {
    let c = c();
    let app_started = c.now();
    let tasks = scenario(&c);
    let q = LatenessQuery { window: Range::new(app_started, c.now()).unwrap(), due: DueRef::Current };
    let r = lateness_report(&tasks, &q, app_started, c.now()).unwrap();
    assert_eq!((r.completed, r.completed_late, r.started_after_due), (4, 3, 2));
    assert_eq!(r.share_late.unwrap().value().to_string(), "75");
    assert_eq!(r.median_late, Some(SignedDuration::from_hours(53)));
    assert_eq!(r.max_late, Some(SignedDuration::from_hours(245)));
    assert_eq!(r.p90_late, r.max_late);
    assert_eq!(r.mean_late, Some(SignedDuration::from_hours(101))); // (5 + 53 + 245) / 3
    assert_eq!(
        r.buckets,
        LateBuckets { under_1_day: 1, days_1_to_3: 1, days_3_to_7: 0, weeks_1_to_4: 1, over_4_weeks: 0 }
    );
}

#[test]
fn lateness_empty_window_has_no_share() {
    let c = c();
    let app_started = c.now();
    let tasks = scenario(&c);
    let q = LatenessQuery { window: Range::new(app_started, app_started + 1.hour()).unwrap(), due: DueRef::Original };
    let r = lateness_report(&tasks, &q, app_started, c.now()).unwrap();
    assert_eq!((r.completed, r.share_late, r.mean_late), (0, None, None));
}
