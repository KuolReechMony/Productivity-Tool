//! Inventory rules DO1, LI1, derived validity/overdue and lend transitions.

use idazmahai_core::Ref;
use idazmahai_core::inventory::*;
use idazmahai_core::time::{Clock, FakeClock};
use idazmahai_core::types::NonEmptyString;
use jiff::{ToSpan, civil::date};

fn c() -> FakeClock {
    FakeClock::at("2026-12-11T14:00:00", "America/Chicago")
}
fn s(x: &str) -> NonEmptyString {
    NonEmptyString::parse(x).unwrap()
}
fn dt(x: &str) -> jiff::civil::DateTime {
    x.parse().unwrap()
}
fn lend(c: &FakeClock, due: Option<&str>) -> LentItem<Out> {
    LentItem::try_new(
        c,
        NewLentItem {
            title: s("Drill"),
            description: s("cordless"),
            direction: LendDirection::LentOut,
            contact: Ref::new(c.new_id()),
            asset_id: None,
            checked_out_at: dt("2026-12-10T10:00"),
            due_date: due.map(dt),
        },
    )
    .unwrap()
}

#[test]
fn rule_do1_received_not_future_and_expiry_after_received() {
    let c = c();
    assert!(Document::try_new(&c, s("Passport"), date(2026, 12, 12), None).unwrap_err().has_rule("DO1"));
    assert!(
        Document::try_new(&c, s("Passport"), date(2026, 1, 1), Some(date(2026, 1, 1))).unwrap_err().has_rule("DO1")
    );
    assert!(Document::try_new(&c, s("Passport"), date(2026, 1, 1), Some(date(2036, 1, 1))).is_ok());
}

#[test]
fn rule_do2_validity_derived_from_expiry() {
    let c = c();
    let d = Document::try_new(&c, s("Warranty"), date(2025, 12, 1), Some(date(2026, 12, 20))).unwrap();
    assert_eq!(d.validity(&c), DocumentValidity::Valid);
    c.advance(10.days());
    assert_eq!(d.validity(&c), DocumentValidity::Expired);
}

#[test]
fn rule_li1_dates_ordered_and_not_future() {
    let c = c();
    let mut n = NewLentItem {
        title: s("x"),
        description: s("x"),
        direction: LendDirection::Borrowed,
        contact: Ref::new(c.new_id()),
        asset_id: None,
        checked_out_at: dt("2026-12-10T10:00"),
        due_date: Some(dt("2026-12-09T10:00")),
    };
    assert!(LentItem::try_new(&c, n.clone()).unwrap_err().has_rule("LI1"));
    n.due_date = None;
    n.checked_out_at = dt("2026-12-12T10:00");
    assert!(LentItem::try_new(&c, n).unwrap_err().has_rule("LI1"));
    let item = lend(&c, None);
    assert!(item.clone().try_mark_returned(&c, dt("2026-12-09T10:00")).unwrap_err().has_rule("LI1"));
    assert!(item.try_mark_returned(&c, dt("2026-12-11T09:00")).is_ok());
}

#[test]
fn rule_li3_overdue_when_out_past_due() {
    let c = c();
    let item = lend(&c, Some("2026-12-12T10:00"));
    assert!(!item.data().overdue(&c));
    c.advance(1.day());
    assert!(item.data().overdue(&c));
    let back = item.try_mark_returned(&c, dt("2026-12-12T12:00")).unwrap();
    assert!(!back.data().overdue(&c));
    let again = back.try_undo_return(&c).unwrap();
    assert!(again.data().returned_at.is_none());
}
