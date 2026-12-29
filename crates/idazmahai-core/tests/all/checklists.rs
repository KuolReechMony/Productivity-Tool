//! Checklist rules CL1, CR1–CR3 and run transitions.

use idazmahai_core::checklists::*;
use idazmahai_core::time::{Clock, FakeClock, SpanVal};
use idazmahai_core::types::NonEmptyString;
use jiff::ToSpan;

fn c() -> FakeClock {
    FakeClock::at("2026-12-11T07:00:00", "America/Chicago")
}
fn s(x: &str) -> NonEmptyString {
    NonEmptyString::parse(x).unwrap()
}
fn step(t: &str, mins: Option<i64>) -> ChecklistStep {
    ChecklistStep { title: s(t), duration_to_next_step: mins.map(|m| SpanVal(m.minutes())) }
}
fn morning(c: &FakeClock) -> Checklist {
    Checklist::try_new(c, s("Morning"), vec![step("wake", Some(10)), step("stretch", Some(15)), step("coffee", None)])
        .unwrap()
}

#[test]
fn rule_cl1_steps_non_empty_positive_last_without_duration() {
    let c = c();
    assert!(Checklist::try_new(&c, s("x"), vec![]).unwrap_err().has_rule("CL1"));
    assert!(Checklist::try_new(&c, s("x"), vec![step("a", Some(0)), step("b", None)]).unwrap_err().has_rule("CL1"));
    assert!(Checklist::try_new(&c, s("x"), vec![step("a", Some(5))]).unwrap_err().has_rule("CL1"));
    assert!(Checklist::try_new(&c, s("x"), vec![step("a", None)]).is_ok());
}

#[test]
fn rule_cr1_one_check_slot_per_step() {
    let c = c();
    let mut d = morning(&c).start_run(&c).unwrap().into_data();
    d.checked_at.pop();
    assert!(d.validate(c.now()).unwrap_err().has_rule("CR1"));
    assert!(AnyChecklistRun::from_data(d).unwrap_err().has_rule("CR1"));
}

#[test]
fn rule_cr2_steps_checked_in_order() {
    let c = c();
    let mut d = morning(&c).start_run(&c).unwrap().into_data();
    d.checked_at[1] = Some(c.now());
    assert!(d.validate(c.now()).unwrap_err().has_rule("CR2"));
}

#[test]
fn rule_cr3_completed_iff_all_checked() {
    let c = c();
    let run = morning(&c).start_run(&c).unwrap();
    let mut d = run.clone().into_data();
    d.status = ChecklistRunStatus::Completed;
    d.completed_at = Some(c.now());
    assert!(d.validate(c.now()).unwrap_err().has_rule("CR3"));
    // walking all steps completes the run
    let mut any = AnyChecklistRun::InProgress(run);
    for _ in 0..3 {
        c.advance(5.minutes());
        any = match any {
            AnyChecklistRun::InProgress(r) => r.try_check_next(&c).unwrap(),
            other => panic!("unexpected {other:?}"),
        };
    }
    assert!(matches!(any, AnyChecklistRun::Completed(_)));
    assert!(any.data().validate(c.now()).is_ok());
}

#[test]
fn run_uncheck_abandon_resume_and_due_times() {
    let c = c();
    let run = morning(&c).start_run(&c).unwrap();
    let AnyChecklistRun::InProgress(run) = run.try_check_next(&c).unwrap() else { panic!() };
    assert_eq!(run.data().due_at(1), Some(c.now().checked_add(10.minutes()).unwrap()));
    let run = run.try_uncheck_last(&c).unwrap();
    assert_eq!(run.data().next_step(), Some(0));
    let ab = run.try_abandon(&c).unwrap();
    assert!(ab.data().abandoned_at.is_some());
    let back = ab.try_resume(&c).unwrap();
    assert!(back.data().abandoned_at.is_none());
}

#[test]
fn editing_template_does_not_change_runs() {
    let c = c();
    let t = morning(&c);
    let run = t.start_run(&c).unwrap();
    let t2 = t.try_set_steps(&c, vec![step("only", None)]).unwrap();
    assert_eq!(t2.steps.len(), 1);
    assert_eq!(run.data().steps.len(), 3);
}
