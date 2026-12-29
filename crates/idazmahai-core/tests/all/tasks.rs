//! Task rules T1–T14 (T10 is tested with the College module) and transitions.

use std::collections::HashMap;

use idazmahai_core::Ref;
use idazmahai_core::rules::DomainError;
use idazmahai_core::tasks::*;
use idazmahai_core::time::{Clock, FakeClock, SpanVal};
use idazmahai_core::types::NonEmptyString;
use jiff::{ToSpan, civil::date};

fn clock() -> FakeClock {
    FakeClock::at("2026-12-11T14:00:00", "America/Chicago")
}
fn s(x: &str) -> NonEmptyString {
    NonEmptyString::parse(x).unwrap()
}
fn dt(x: &str) -> jiff::civil::DateTime {
    x.parse().unwrap()
}
fn new(c: &FakeClock) -> Task<Todo> {
    Task::try_new(c, NewTask::new(s("Renew passport"), dt("2026-12-19T17:00"))).unwrap()
}
fn no_deps() -> HashMap<idazmahai_core::Id, TaskStatus> {
    HashMap::new()
}

#[test]
fn create_sets_defaults() {
    let c = clock();
    let t = new(&c);
    let d = t.data();
    assert_eq!(d.status, TaskStatus::Todo);
    assert_eq!(d.original_due_date, d.due_date);
    assert_eq!(d.tz.as_str(), "America/Chicago");
    assert!(d.validate(c.now()).is_ok());
}

#[test]
fn rule_t1_status_field_table() {
    let c = clock();
    let mut d = new(&c).into_data();
    d.started_at = Some(c.now());
    assert!(AnyTask::from_data(d.clone()).unwrap_err().has_rule("T1"), "Todo with started_at");
    d.status = TaskStatus::InProgress;
    assert!(AnyTask::from_data(d.clone()).is_ok());
    d.waiting_on = Some(s("legal"));
    assert!(AnyTask::from_data(d.clone()).unwrap_err().has_rule("T1"), "InProgress with waiting_on");
    d.status = TaskStatus::Waiting;
    assert!(AnyTask::from_data(d.clone()).is_ok());
    d.status = TaskStatus::Done;
    assert!(AnyTask::from_data(d.clone()).unwrap_err().has_rule("T1"), "Done needs completed_at, no waiting_on");
    d.waiting_on = None;
    d.completed_at = Some(c.now());
    assert!(AnyTask::from_data(d.clone()).is_ok());
    d.status = TaskStatus::Cancelled;
    assert!(AnyTask::from_data(d.clone()).unwrap_err().has_rule("T1"), "Cancelled can't have completed_at");
    d.completed_at = None;
    d.cancelled_at = Some(c.now());
    assert!(AnyTask::from_data(d.clone()).is_ok(), "Cancelled may have started_at");
    d.started_at = None;
    assert!(AnyTask::from_data(d).is_ok(), "…or not");
}

#[test]
fn rule_t2_action_times_ordered_and_not_in_future() {
    let c = clock();
    let mut d = new(&c).into_data();
    d.status = TaskStatus::Done;
    d.started_at = Some(c.now());
    d.completed_at = Some(c.now().checked_sub(1.hour()).unwrap());
    assert!(d.validate(c.now()).unwrap_err().has_rule("T2"));
    d.completed_at = Some(c.now().checked_add(1.hour()).unwrap());
    d.started_at = Some(c.now());
    assert!(d.validate(c.now()).unwrap_err().has_rule("T2"), "completed in the future");
}

#[test]
fn rule_t3_review_today_or_later_on_create() {
    let c = clock();
    let mut n = NewTask::new(s("x"), dt("2026-12-19T17:00"));
    n.review_date = Some(date(2026, 12, 10));
    assert!(Task::try_new(&c, n.clone()).unwrap_err().has_rule("T3"));
    n.review_date = Some(date(2026, 12, 11));
    assert!(Task::try_new(&c, n).is_ok());
}

#[test]
fn rule_t4_review_not_after_due() {
    let c = clock();
    let mut n = NewTask::new(s("x"), dt("2026-12-19T17:00"));
    n.review_date = Some(date(2026, 12, 20));
    assert!(Task::try_new(&c, n).unwrap_err().has_rule("T4"));
    let t = new(&c).try_update_review_date(&c, Some(date(2026, 12, 19))).unwrap();
    assert!(t.try_update_due_date(&c, dt("2026-12-18T09:00")).unwrap_err().has_rule("T4"), "moving due before review");
}

#[test]
fn rule_t5_due_in_future_on_create() {
    let c = clock();
    assert!(Task::try_new(&c, NewTask::new(s("x"), dt("2026-12-11T13:59"))).unwrap_err().has_rule("T5"));
    assert!(Task::try_new(&c, NewTask::new(s("x"), dt("2026-12-11T14:01"))).is_ok());
}

#[test]
fn rule_t6_original_due_date_never_changes() {
    let c = clock();
    let t = new(&c);
    let orig = t.data().original_due_date;
    let t = t.try_update_due_date(&c, dt("2026-12-22T17:00")).unwrap();
    assert_eq!(t.data().original_due_date, orig);
    assert_eq!(t.data().due_date, dt("2026-12-22T17:00"));
}

#[test]
fn rule_t7_dependencies_no_self_no_dupes_no_cycles() {
    let c = clock();
    let a = new(&c);
    let b = new(&c);
    let (ida, idb) = (a.id(), b.id());
    // b depends on a
    let mut graph: HashMap<idazmahai_core::Id, Vec<idazmahai_core::Id>> = HashMap::new();
    graph.insert(idb, vec![ida]);
    // a → b would close the cycle
    let e = a.clone().try_set_dependencies(&c, vec![Ref::new(idb)], &graph).unwrap_err();
    assert!(e.has_rule("T7"));
    // self dependency
    assert!(a.clone().try_set_dependencies(&c, vec![Ref::new(ida)], &graph).unwrap_err().has_rule("T7"));
    // duplicates
    let x = new(&c).id();
    assert!(a.clone().try_set_dependencies(&c, vec![Ref::new(x), Ref::new(x)], &graph).unwrap_err().has_rule("T7"));
    assert!(a.try_set_dependencies(&c, vec![Ref::new(x)], &graph).is_ok());
}

#[test]
fn rule_t8_reopen_links_to_a_terminal_task() {
    let c = clock();
    let done = new(&c).try_start(&c, &no_deps()).unwrap().try_complete(&c).unwrap();
    let re = done.reopen_as_new(&c, dt("2026-12-30T17:00"), None).unwrap();
    assert_eq!(re.data().reopened_from, Some(Ref::new(done.id())));
    assert_eq!(re.data().status, TaskStatus::Todo);
    assert_ne!(re.id(), done.id());
    // reopening is only available on terminal states (typestate): this would not compile:
    // new(&c).reopen_as_new(..)
}

#[test]
fn rule_t9_reopen_needs_future_due_and_valid_review() {
    let c = clock();
    let cancelled = new(&c).try_cancel(&c).unwrap();
    assert!(cancelled.reopen_as_new(&c, dt("2026-12-01T09:00"), None).unwrap_err().has_rule("T9"));
    assert!(cancelled.reopen_as_new(&c, dt("2026-12-30T09:00"), Some(date(2026, 12, 1))).unwrap_err().has_rule("T3"));
}

#[test]
fn rule_t11_available_before_due() {
    let c = clock();
    let mut n = NewTask::new(s("x"), dt("2026-12-19T17:00"));
    n.available_from = Some(dt("2026-12-19T17:00"));
    assert!(Task::try_new(&c, n.clone()).unwrap_err().has_rule("T11"));
    n.available_from = Some(dt("2026-12-15T09:00"));
    assert!(Task::try_new(&c, n).is_ok());
}

#[test]
fn rule_t12_cannot_start_before_available() {
    let c = clock();
    let t = new(&c).try_set_available_from(&c, Some(dt("2026-12-12T09:00"))).unwrap();
    assert_eq!(t.data().phase(&c), Some(TodoPhase::NotYetAvailable));
    let e = t.clone().try_start(&c, &no_deps()).unwrap_err();
    assert!(e.has_rule("T12"));
    c.advance(19.hours());
    assert_eq!(t.data().phase(&c), Some(TodoPhase::Available));
    assert!(t.try_start(&c, &no_deps()).is_ok());
}

#[test]
fn rule_t13_dependencies_must_be_finished_before_start() {
    let c = clock();
    let dep = new(&c);
    let graph: HashMap<idazmahai_core::Id, Vec<idazmahai_core::Id>> = HashMap::new();
    let t = new(&c).try_set_dependencies(&c, vec![Ref::new(dep.id())], &graph).unwrap();
    let mut st = HashMap::new();
    st.insert(dep.id(), TaskStatus::InProgress);
    assert!(t.clone().try_start(&c, &st).unwrap_err().has_rule("T13"));
    st.insert(dep.id(), TaskStatus::Cancelled);
    assert!(t.clone().try_start(&c, &st).is_ok());
    st.insert(dep.id(), TaskStatus::Done);
    assert!(t.try_start(&c, &st).is_ok());
}

#[test]
fn rule_t14_estimate_positive() {
    let c = clock();
    let t = new(&c);
    assert!(t.clone().try_set_estimate(&c, Some(SpanVal(1.hour()))).is_ok());
    assert!(t.clone().try_set_estimate(&c, Some(SpanVal((-1).hour()))).unwrap_err().has_rule("T14"));
    assert!(t.try_set_estimate(&c, Some(SpanVal(0.hours()))).unwrap_err().has_rule("T14"));
}

// ── transitions ──────────────────────────────────────────────────

#[test]
fn transition_task_full_happy_path() {
    let c = clock();
    let t = new(&c);
    c.advance(1.hour());
    let t = t.try_start(&c, &no_deps()).unwrap();
    assert_eq!(t.data().started_at, Some(c.now()));
    let t = t.try_wait(&c, s("legal sign-off")).unwrap();
    assert_eq!(t.data().status, TaskStatus::Waiting);
    let t = t.try_resume(&c).unwrap();
    assert!(t.data().waiting_on.is_none());
    c.advance(1.hour());
    let t = t.try_complete(&c).unwrap();
    assert_eq!(t.data().completed_at, Some(c.now()));
    assert!(t.data().validate(c.now()).is_ok());
}

#[test]
fn transition_task_complete_from_waiting_clears_reason() {
    let c = clock();
    let t = new(&c).try_start(&c, &no_deps()).unwrap().try_wait(&c, s("x")).unwrap().try_complete(&c).unwrap();
    assert!(t.data().waiting_on.is_none());
}

#[test]
fn transition_task_cancel_from_every_open_state() {
    let c = clock();
    assert!(new(&c).try_cancel(&c).is_ok());
    assert!(new(&c).try_start(&c, &no_deps()).unwrap().try_cancel(&c).is_ok());
    let w = new(&c).try_start(&c, &no_deps()).unwrap().try_wait(&c, s("x")).unwrap();
    let x = w.try_cancel(&c).unwrap();
    assert!(x.data().waiting_on.is_none());
    assert!(x.data().started_at.is_some());
}

#[test]
fn transition_task_wrong_state_from_storage() {
    let c = clock();
    let done = new(&c).try_start(&c, &no_deps()).unwrap().try_complete(&c).unwrap();
    let any = AnyTask::from_data(done.into_data()).unwrap();
    assert!(matches!(any.into_todo("start"), Err(DomainError::WrongState { .. })));
}

#[test]
fn edits_require_active_record() {
    let c = clock();
    let mut d = new(&c).into_data();
    d.meta.archive(&c).unwrap();
    let t = AnyTask::from_data(d).unwrap().into_todo("edit").unwrap();
    assert!(t.try_update_title(&c, s("y")).unwrap_err().has_rule("L3"));
}

#[test]
fn mark_reviewed_sets_time_and_next_date() {
    let c = clock();
    let t = new(&c).try_mark_reviewed(&c, Some(date(2026, 12, 15))).unwrap();
    assert_eq!(t.data().last_reviewed_at, Some(c.now()));
    assert_eq!(t.data().review_date, Some(date(2026, 12, 15)));
}

#[test]
fn duplicate_copies_content_without_link() {
    let c = clock();
    let t = new(&c);
    let d = t.duplicate(&c, dt("2027-01-05T10:00")).unwrap();
    assert_eq!(d.data().title, t.data().title);
    assert!(d.data().reopened_from.is_none());
}

#[test]
fn overdue_and_due_at_use_task_tz() {
    let c = clock();
    let t = new(&c);
    assert!(!t.data().is_overdue(&c));
    c.advance(9.days());
    assert!(t.data().is_overdue(&c));
}
