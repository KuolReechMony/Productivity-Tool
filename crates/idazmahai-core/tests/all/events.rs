//! Event rules E1–E6 and transitions.

use idazmahai_core::Clock;
use idazmahai_core::events::*;
use idazmahai_core::rules::DomainError;
use idazmahai_core::time::FakeClock;
use idazmahai_core::types::NonEmptyString;
use jiff::ToSpan;

fn clock() -> FakeClock {
    FakeClock::at("2026-12-11T14:00:00", "America/Chicago")
}
fn s(x: &str) -> NonEmptyString {
    NonEmptyString::parse(x).unwrap()
}
fn dt(x: &str) -> jiff::civil::DateTime {
    x.parse().unwrap()
}
fn ev(c: &FakeClock) -> Event<Planned> {
    Event::try_new(c, NewEvent::new(s("1:1"), dt("2026-12-11T16:00"), dt("2026-12-11T17:00"))).unwrap()
}

#[test]
fn rule_e1_start_before_end() {
    let c = clock();
    let n = NewEvent::new(s("x"), dt("2026-12-11T17:00"), dt("2026-12-11T17:00"));
    assert!(Event::try_new(&c, n).unwrap_err().has_rule("E1"));
    assert!(ev(&c).try_reschedule(&c, dt("2026-12-12T10:00"), dt("2026-12-12T09:00")).unwrap_err().has_rule("E1"));
}

#[test]
fn rule_e2_attended_only_after_end() {
    let c = clock();
    let e = ev(&c);
    assert!(e.clone().try_mark_attended(&c).unwrap_err().has_rule("E2"));
    c.advance(3.hours());
    let e = e.try_mark_attended(&c).unwrap();
    assert!(e.data().attended);
    assert!(!e.data().missed(&c));
    let e = e.try_unmark_attended(&c).unwrap();
    assert!(e.data().missed(&c));
}

#[test]
fn rule_e3_cancelled_at_matches_status() {
    let c = clock();
    let mut d = ev(&c).into_data();
    d.cancelled_at = Some(jiff::Timestamp::UNIX_EPOCH);
    assert!(AnyEvent::from_data(d.clone()).unwrap_err().has_rule("E3"));
    assert!(d.validate(c.now()).unwrap_err().has_rule("E3"));
}

#[test]
fn rule_e4_new_events_are_planned_and_not_attended() {
    let c = clock();
    let e = ev(&c);
    assert_eq!(e.data().status, EventStatus::Planned);
    assert!(!e.data().attended);
}

#[test]
fn rule_e5_cancel_and_reinstate_only_before_end() {
    let c = clock();
    let x = ev(&c).try_cancel(&c).unwrap();
    assert!(x.data().cancelled_at.is_some());
    let back = x.clone().try_reinstate(&c).unwrap();
    assert_eq!(back.data().status, EventStatus::Planned);
    c.advance(4.hours());
    assert!(x.try_reinstate(&c).unwrap_err().has_rule("E5"));
    assert!(back.try_cancel(&c).unwrap_err().has_rule("E5"));
}

#[test]
fn rule_e6_attended_events_cannot_be_cancelled_or_rescheduled() {
    let c = clock();
    let e = Event::try_new(&c, NewEvent::new(s("x"), dt("2026-12-11T10:00"), dt("2026-12-11T11:00"))).unwrap();
    let e = e.try_mark_attended(&c).unwrap();
    assert!(e.clone().try_reschedule(&c, dt("2026-12-20T10:00"), dt("2026-12-20T11:00")).unwrap_err().has_rule("E6"));
    assert!(e.try_cancel(&c).unwrap_err().has_rule("E6"));
}

#[test]
fn phases_follow_the_clock() {
    let c = clock();
    let e = ev(&c);
    assert_eq!(e.data().phase(&c), Some(EventPhase::Upcoming));
    c.advance(150.minutes());
    assert_eq!(e.data().phase(&c), Some(EventPhase::Ongoing));
    c.advance(1.hour());
    assert_eq!(e.data().phase(&c), Some(EventPhase::Past));
    assert!(e.data().missed(&c));
}

#[test]
fn transition_event_wrong_state() {
    let c = clock();
    let x = AnyEvent::from_data(ev(&c).try_cancel(&c).unwrap().into_data()).unwrap();
    assert!(matches!(x.into_planned("mark_attended"), Err(DomainError::WrongState { .. })));
}
