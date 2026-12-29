//! Rule tests for verified types, Money, Range, Meta/lifecycle and primitives.
//! Naming: `rule_<id>_…`.

use idazmahai_core::meta::LifecycleState;
use idazmahai_core::primitives::*;
use idazmahai_core::time::{Clock, FakeClock};
use idazmahai_core::types::*;
use idazmahai_core::{DomainError, Meta, Ref};
use jiff::{ToSpan, civil::date};
use rust_decimal::Decimal;
use std::str::FromStr;

fn clock() -> FakeClock {
    FakeClock::at("2026-12-11T14:00:00", "America/Chicago")
}
fn s(x: &str) -> NonEmptyString {
    NonEmptyString::parse(x).unwrap()
}
fn dec(x: &str) -> Decimal {
    Decimal::from_str(x).unwrap()
}
fn usd() -> CurrencyCode {
    parse_currency("USD").unwrap()
}

// ── Verified types ───────────────────────────────────────────────

#[test]
fn non_empty_string_is_trimmed_and_rejects_blank() {
    assert_eq!(s("  hi  ").as_str(), "hi");
    assert!(NonEmptyString::parse("   ").is_err());
    assert!(serde_json::from_str::<NonEmptyString>("\" \"").is_err());
}

#[test]
fn markdown_keeps_content_but_rejects_blank() {
    assert_eq!(Markdown::parse("# t\n").unwrap().as_str(), "# t\n");
    assert!(Markdown::parse("\n \n").is_err());
}

#[test]
fn email_phone_last4_routing_validation() {
    assert!(Email::parse("a@b.co").is_ok());
    assert!(Email::parse("not-an-email").is_err());
    assert_eq!(PhoneNumber::parse("+1 (312) 555-0100").unwrap().as_str(), "+13125550100");
    assert!(PhoneNumber::parse("3125550100").is_err());
    assert!(PhoneNumber::parse("+0123456789").is_err());
    assert!(Last4::parse("0123").is_ok());
    assert!(Last4::parse("123").is_err());
    assert!(Last4::parse("12a4").is_err());
    assert!(RoutingNumber::parse("011000015").is_ok()); // valid ABA
    assert!(RoutingNumber::parse("011000016").is_err()); // bad checksum
    assert!(RoutingNumber::parse("DEUTDEFF").is_ok()); // non-US code
}

#[test]
fn percent_is_non_negative_and_allows_over_100() {
    assert!(Percent::parse("12.5").is_ok());
    assert!(Percent::parse("120").is_ok());
    assert!(Percent::parse("-1").is_err());
}

#[test]
fn availability_parses_opening_hours() {
    assert!(Availability::parse("Mo-Fr 09:00-17:00").is_ok());
    assert!(Availability::parse("not hours at all ###").is_err());
}

// ── MO1 / R1 ────────────────────────────────────────────────────

#[test]
fn rule_mo1_scale_must_fit_currency_minor_units() {
    assert!(Money::new(dec("42.50"), usd()).is_ok());
    let e = Money::new(dec("42.505"), usd()).unwrap_err();
    assert!(e.has_rule("MO1"));
    let jpy = parse_currency("JPY").unwrap();
    assert!(Money::new(dec("100"), jpy).is_ok());
    assert!(Money::new(dec("100.5"), jpy).unwrap_err().has_rule("MO1"));
    // trailing zeros are normalised away: 1.500 USD is fine
    assert!(Money::new(dec("1.500"), usd()).is_ok());
    // deserialisation goes through the same check
    assert!(serde_json::from_str::<Money>(r#"{"amount":"1.234","currency":"USD"}"#).is_err());
}

#[test]
fn money_parse_and_arithmetic() {
    let m = Money::parse("42.50 eur", None).unwrap();
    assert_eq!(m.currency().code(), "EUR");
    assert_eq!(Money::parse("10", Some(usd())).unwrap().to_string(), "10.00 USD");
    let a = Money::parse("1", Some(usd())).unwrap();
    let b = Money::parse("2", Some(parse_currency("EUR").unwrap())).unwrap();
    assert!(a.checked_add(&b).is_none());
}

#[test]
fn rule_r1_min_must_not_exceed_max() {
    assert!(Range::new(1, 2).is_ok());
    assert!(Range::new(2, 2).is_ok(), "equal bounds are allowed");
    assert!(Range::new(3, 2).unwrap_err().has_rule("R1"));
    assert!(serde_json::from_str::<Range<i32>>(r#"{"min":3,"max":2}"#).is_err());
}

// ── Meta / lifecycle ────────────────────────────────────────────

#[test]
fn rule_l1_updated_between_created_and_now() {
    let c = clock();
    let mut m = Meta::new(&c);
    assert!(m.validate(c.now()).is_ok());
    m.updated_at = m.created_at.checked_sub(1.second()).unwrap();
    assert!(m.validate(c.now()).unwrap_err().has_rule("L1"));
    let mut m = Meta::new(&c);
    m.updated_at = c.now().checked_add(1.hour()).unwrap();
    assert!(m.validate(c.now()).unwrap_err().has_rule("L1"));
}

#[test]
fn rule_l2_archive_and_trash_times_within_created_and_now() {
    let c = clock();
    let mut m = Meta::new(&c);
    m.trashed_at = Some(m.created_at.checked_sub(1.second()).unwrap());
    assert!(m.validate(c.now()).unwrap_err().has_rule("L2"));
    let mut m = Meta::new(&c);
    m.archived_at = Some(c.now().checked_add(1.minute()).unwrap());
    assert!(m.validate(c.now()).unwrap_err().has_rule("L2"));
    let mut m = Meta::new(&c);
    c.advance(1.minute());
    m.archive(&c).unwrap();
    assert!(m.validate(c.now()).is_ok());
}

#[test]
fn rule_l3_only_active_records_change() {
    let c = clock();
    let t = Tag::try_new(&c, s("a")).unwrap();
    let mut archived = t.clone();
    archived.meta.archive(&c).unwrap();
    assert!(archived.clone().rename(&c, s("b")).unwrap_err().has_rule("L3"));
    let mut trashed = t.clone();
    trashed.meta.trash(&c).unwrap();
    assert!(trashed.rename(&c, s("b")).unwrap_err().has_rule("L3"));
    assert!(t.rename(&c, s("b")).is_ok());
}

#[test]
fn rule_l9_changes_bump_updated_at() {
    let c = clock();
    let t = Tag::try_new(&c, s("a")).unwrap();
    let before = t.meta.updated_at;
    c.advance(5.minutes());
    let t = t.rename(&c, s("b")).unwrap();
    assert_eq!(t.meta.updated_at, c.now());
    assert!(t.meta.updated_at > before);
}

#[test]
fn lifecycle_transitions_follow_the_state_diagram() {
    let c = clock();
    let mut m = Meta::new(&c);
    assert_eq!(m.state(), LifecycleState::Active);
    assert!(matches!(m.unarchive(&c), Err(DomainError::WrongState { .. })));
    assert!(matches!(m.restore(&c), Err(DomainError::WrongState { .. })));
    m.archive(&c).unwrap();
    assert_eq!(m.state(), LifecycleState::Archived);
    assert!(matches!(m.archive(&c), Err(DomainError::WrongState { .. })));
    m.trash(&c).unwrap();
    assert_eq!(m.state(), LifecycleState::Trashed { archived: true });
    assert!(matches!(m.unarchive(&c), Err(DomainError::WrongState { .. })), "unarchive needs Live");
    assert!(matches!(m.trash(&c), Err(DomainError::WrongState { .. })));
    m.restore(&c).unwrap();
    assert_eq!(m.state(), LifecycleState::Archived, "restore returns to Archived");
    m.unarchive(&c).unwrap();
    m.trash(&c).unwrap();
    m.restore(&c).unwrap();
    assert_eq!(m.state(), LifecycleState::Active);
}

// ── Primitives ──────────────────────────────────────────────────

#[test]
fn rule_tg2_no_duplicate_refs() {
    let c = clock();
    let a: Ref<Tag> = Ref::new(c.new_id());
    let b: Ref<Tag> = Ref::new(c.new_id());
    assert!(check_no_duplicate_refs("TG2", &[a, b]).is_ok());
    assert!(check_no_duplicate_refs("TG2", &[a, b, a]).unwrap_err().has_rule("TG2"));
}

#[test]
fn rule_c1_hours_need_a_phone_number() {
    let c = clock();
    let (phone, hours) =
        (PhoneNumber::parse("+13125550100").unwrap(), Availability::parse("Mo-Fr 09:00-17:00").unwrap());
    let ct = Contact::try_new(&c, s("Ana"), None, Some((phone.clone(), Some(hours.clone())))).unwrap();
    assert!(ct.phone_no().is_some() && ct.phone_availability().is_some());
    let ct = ct.set_phone(&c, Some((phone.clone(), None))).unwrap();
    assert!(ct.phone_no().is_some() && ct.phone_availability().is_none());
    assert!(Contact::from_parts(ct.meta.clone(), s("Ana"), None, Some(phone), None).is_ok());
    let ct = ct.set_phone(&c, None).unwrap();
    assert!(ct.phone_no().is_none() && ct.phone_availability().is_none());
    let bad = Contact::from_parts(ct.meta.clone(), s("Ana"), None, None, Some(hours));
    assert!(bad.unwrap_err().has_rule("C1"));
}

#[test]
fn rule_rs2_expiry_after_today_on_create() {
    let c = clock();
    let url = url::Url::parse("https://example.com/a").unwrap();
    assert!(Resource::try_new(&c, s("x"), url.clone(), Some(date(2026, 12, 12))).is_ok());
    assert!(Resource::try_new(&c, s("x"), url.clone(), Some(date(2026, 12, 11))).unwrap_err().has_rule("RS2"));
    assert!(Resource::try_new(&c, s("x"), url, None).is_ok());
}

#[test]
fn rule_rs3_new_expiry_after_today_on_edit() {
    let c = clock();
    let r = Resource::try_new(&c, s("x"), url::Url::parse("https://example.com").unwrap(), None).unwrap();
    assert!(r.clone().set_expiry(&c, Some(date(2026, 12, 10))).unwrap_err().has_rule("RS3"));
    let r = r.set_expiry(&c, Some(date(2027, 1, 1))).unwrap();
    assert!(!r.is_expired(&c));
    c.advance(30.days());
    assert!(r.is_expired(&c));
}

#[test]
fn normalisation_used_by_uniqueness_indexes() {
    assert_eq!(normalize_text("  12  Main St. "), "12 main st");
    let u = url::Url::parse("https://EXAMPLE.com/path/#frag").unwrap();
    assert_eq!(normalize_link(&u), "https://example.com/path");
    let u = url::Url::parse("https://example.com/").unwrap();
    assert_eq!(normalize_link(&u), "https://example.com");
}

#[test]
fn coordinates_are_range_checked() {
    assert!(LatLon::new(dec("41.88"), dec("-87.63")).is_ok());
    assert!(LatLon::new(dec("91"), dec("0")).is_err());
    assert!(LatLon::new(dec("0"), dec("-181")).is_err());
}

#[test]
fn fake_clock_ids_are_unique_and_v7() {
    let c = clock();
    let a = c.new_id();
    let b = c.new_id();
    assert_ne!(a, b);
    assert_eq!(a.0.get_version_num(), 7);
}

#[test]
fn fixed_offset_zones_keep_their_offset() {
    // P-02: a zone without an IANA name is stored as its offset, not as UTC.
    use idazmahai_core::tasks::TzName;
    let tz = jiff::tz::TimeZone::fixed(jiff::tz::offset(5));
    let name = TzName::from_tz(&tz);
    assert_eq!(name.as_str(), "+05:00");
    assert_eq!(TzName::parse("-03:30").unwrap().tz().to_fixed_offset().unwrap().seconds(), -(3 * 3600 + 1800));
    let dt: jiff::civil::DateTime = "2026-12-12T09:00".parse().unwrap();
    assert_eq!(dt.to_zoned(name.tz()).unwrap().timestamp().to_string(), "2026-12-12T04:00:00Z");
    assert!(TzName::parse("+5:00").is_err() && TzName::parse("Mars/Base").is_err());
    assert_eq!(TzName::from_tz(&jiff::tz::TimeZone::get("Europe/London").unwrap()).as_str(), "Europe/London");
}
