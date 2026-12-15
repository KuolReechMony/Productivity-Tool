//! College rules: CO1, CS1–CS3, AG1–AG4, CRQ1, T10 (core part).

use idazmahai_core::Ref;
use idazmahai_core::college::*;
use idazmahai_core::time::{Clock, FakeClock};
use idazmahai_core::types::{NonEmptyString, Percent};
use jiff::ToSpan;
use jiff::civil::{DateTime, date};
use rust_decimal::Decimal;

fn c() -> FakeClock {
    FakeClock::at("2026-12-11T14:00:00", "America/Chicago")
}
fn s(x: &str) -> NonEmptyString {
    NonEmptyString::parse(x).unwrap()
}
fn dt(x: &str) -> DateTime {
    x.parse().unwrap()
}
fn pct(n: i64) -> Percent {
    Percent::new(Decimal::from(n)).unwrap()
}
fn course(c: &FakeClock) -> Course {
    Course::try_new(c, s("CS 341"), s("Algorithms"), s("Fall 2026"), date(2026, 9, 1), date(2026, 12, 20)).unwrap()
}
fn session(
    c: &FakeClock,
    co: &Course,
    start: &str,
    end: &str,
) -> idazmahai_core::rules::DomainResult<CourseSession<Scheduled>> {
    CourseSession::try_new(
        c,
        co,
        NewCourseSession { kind: SessionKind::Lecture, title: None, start: dt(start), end: dt(end), location: None },
    )
}
fn assignment(c: &FakeClock, co: &Course, opens: &str, due: &str) -> Assignment<Pending> {
    Assignment::try_new(
        c,
        co,
        NewAssignment { title: s("PS1"), instructions: None, opens_at: dt(opens), due: dt(due), weight: Some(pct(10)) },
    )
    .unwrap()
}

#[test]
fn rule_co1_course_start_not_after_end() {
    let c = c();
    assert!(
        Course::try_new(&c, s("X"), s("X"), s("T"), date(2026, 9, 2), date(2026, 9, 1)).unwrap_err().has_rule("CO1")
    );
    assert_eq!(course(&c).phase(&c), CoursePhase::Running);
}

#[test]
fn rule_cs1_session_inside_course_and_ordered() {
    let c = c();
    let co = course(&c);
    assert!(session(&c, &co, "2026-12-14T10:00", "2026-12-14T09:00").unwrap_err().has_rule("CS1"));
    assert!(session(&c, &co, "2026-12-21T10:00", "2026-12-21T11:00").unwrap_err().has_rule("CS1"));
    let ok = session(&c, &co, "2026-12-14T10:00", "2026-12-14T11:00").unwrap();
    assert!(
        ok.clone().try_reschedule(&c, &co, dt("2027-01-05T10:00"), dt("2027-01-05T11:00")).unwrap_err().has_rule("CS1")
    );
    assert!(ok.try_reschedule(&c, &co, dt("2026-12-15T10:00"), dt("2026-12-15T11:00")).is_ok());
}

#[test]
fn rule_cs2_attend_only_after_it_ended() {
    let c = c();
    let co = course(&c);
    let future = session(&c, &co, "2026-12-14T10:00", "2026-12-14T11:00").unwrap();
    assert!(future.clone().try_mark_attended(&c).unwrap_err().has_rule("CS2"));
    let past = session(&c, &co, "2026-12-10T10:00", "2026-12-10T11:00").unwrap();
    assert!(past.data().missed(&c));
    let att = past.try_mark_attended(&c).unwrap();
    assert!(!att.data().missed(&c));
    assert!(
        att.clone()
            .try_reschedule(&c, &co, dt("2026-12-09T10:00"), dt("2026-12-09T11:00"))
            .unwrap_err()
            .has_rule("CS2")
    );
    assert!(att.try_unmark_attended(&c).is_ok());
}

#[test]
fn rule_cs3_cancel_sets_cancelled_at_and_needs_unattended() {
    let c = c();
    let co = course(&c);
    let s1 = session(&c, &co, "2026-12-14T10:00", "2026-12-14T11:00").unwrap();
    let canc = s1.try_cancel(&c).unwrap();
    assert!(canc.data().cancelled_at.is_some());
    let back = canc.try_reinstate(&c).unwrap();
    assert!(back.data().cancelled_at.is_none());
    let past = session(&c, &co, "2026-12-10T10:00", "2026-12-10T11:00").unwrap();
    assert!(past.try_cancel(&c).unwrap_err().has_rule("CS3"));
}

#[test]
fn rule_ag1_opens_before_due_and_extensions_keep_original() {
    let c = c();
    let co = course(&c);
    let bad = Assignment::try_new(
        &c,
        &co,
        NewAssignment {
            title: s("x"),
            instructions: None,
            opens_at: dt("2026-12-14T00:00"),
            due: dt("2026-12-13T00:00"),
            weight: None,
        },
    );
    assert!(bad.unwrap_err().has_rule("AG1"));
    let a = assignment(&c, &co, "2026-12-01T00:00", "2026-12-15T23:59");
    assert!(a.clone().try_extend(&c, dt("2026-12-14T00:00")).unwrap_err().has_rule("AG1"));
    let ext = a.try_extend(&c, dt("2026-12-18T23:59")).unwrap();
    assert_eq!(ext.data().original_due, dt("2026-12-15T23:59"));
    assert_eq!(ext.data().due, dt("2026-12-18T23:59"));
}

#[test]
fn rule_ag2_submitted_and_excused_timestamps_match_status() {
    let c = c();
    let co = course(&c);
    let a = assignment(&c, &co, "2026-12-01T00:00", "2026-12-15T23:59");
    let sub = a.clone().try_submit(&c).unwrap();
    assert_eq!(sub.data().submitted_at, Some(c.now()));
    let back = sub.try_unsubmit(&c).unwrap();
    assert!(back.data().submitted_at.is_none());
    let exc = back.try_excuse(&c).unwrap();
    assert!(exc.data().excused_at.is_some());
    let mut raw = exc.try_unexcuse(&c).unwrap().into_data();
    raw.excused_at = Some(c.now());
    assert!(raw.validate(c.now()).unwrap_err().has_rule("AG2"));
}

#[test]
fn rule_ag3_cannot_submit_before_opening() {
    let c = c();
    let co = course(&c);
    let a = assignment(&c, &co, "2026-12-12T00:00", "2026-12-15T23:59");
    assert!(a.data().phase(&c) == Some(AssignmentPhase::NotOpen));
    assert!(a.try_submit(&c).unwrap_err().has_rule("AG3"));
}

#[test]
fn rule_ag4_grade_only_when_submitted_extra_credit_ok() {
    let c = c();
    let co = course(&c);
    let a = assignment(&c, &co, "2026-12-01T00:00", "2026-12-10T23:59");
    assert_eq!(a.data().phase(&c), Some(AssignmentPhase::Overdue));
    let sub = a.try_submit(&c).unwrap();
    assert!(sub.data().late());
    let graded = sub.try_record_grade(&c, pct(105)).unwrap();
    assert!(graded.clone().try_unsubmit(&c).unwrap_err().has_rule("AG4"));
    let cleared = graded.clear_grade(&c).unwrap();
    assert!(cleared.try_unsubmit(&c).is_ok());
    let heavy = Assignment::try_new(
        &c,
        &co,
        NewAssignment {
            title: s("x"),
            instructions: None,
            opens_at: dt("2026-12-01T00:00"),
            due: dt("2026-12-20T00:00"),
            weight: Some(pct(101)),
        },
    );
    assert!(heavy.unwrap_err().has_rule("AG4"));
}

#[test]
fn rule_crq1_acquired_timestamp_and_asset() {
    let c = c();
    let co = course(&c);
    let r = CourseRequirement::try_new(&c, &co, RequirementKind::Book, s("CLRS"), Some(s("4th ed.")), true).unwrap();
    let got = r.try_acquire(&c, Some(Ref::new(c.new_id()))).unwrap();
    assert!(got.data().acquired_at.is_some() && got.data().asset_id.is_some());
    let back = got.try_back_to_needed(&c).unwrap();
    assert!(back.data().acquired_at.is_none() && back.data().asset_id.is_none());
    let mut raw = back.try_mark_not_needed(&c).unwrap().into_data();
    raw.asset_id = Some(Ref::new(c.new_id()));
    assert!(raw.validate(c.now()).unwrap_err().has_rule("CRQ1"));
}

#[test]
fn rule_t10_assignment_task_links_course() {
    let c = c();
    let co = course(&c);
    let a = assignment(&c, &co, "2026-12-01T00:00", "2026-12-15T23:59");
    let t = a.create_task(&c, s("Do PS1"), dt("2026-12-14T20:00")).unwrap();
    assert_eq!(t.data().course_id.map(|r| r.id), Some(co.meta.id));
    assert_eq!(t.data().assignment_id.map(|r| r.id), Some(a.data().meta.id));
    assert!(t.try_set_course(&c, None, Some(Ref::new(a.data().meta.id))).unwrap_err().has_rule("T10"));
    c.advance(1.day());
}

#[test]
fn from_data_rejects_status_timestamp_mismatch() {
    // P-04: a corrupt stored row is refused instead of being wrapped in the wrong typestate.
    let c = c();
    let co = course(&c);
    let mut d = assignment(&c, &co, "2026-12-01T00:00", "2026-12-15T23:59").into_data();
    d.status = AssignmentStatus::Submitted; // but no submitted_at
    assert!(AnyAssignment::from_data(d).unwrap_err().has_rule("AG2"));
    let ok = assignment(&c, &co, "2026-12-01T00:00", "2026-12-15T23:59").into_data();
    assert!(matches!(AnyAssignment::from_data(ok).unwrap(), AnyAssignment::Pending(_)));
}
