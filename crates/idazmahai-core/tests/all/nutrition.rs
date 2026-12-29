//! Recipe rules IN1, RE1, RE3, RE4 and grocery rules GR1, GR3.

use idazmahai_core::nutrition::*;
use idazmahai_core::time::FakeClock;
use idazmahai_core::types::NonEmptyString;
use jiff::ToSpan;
use rust_decimal::Decimal;
use std::str::FromStr;

fn c() -> FakeClock {
    FakeClock::at("2026-12-11T14:00:00", "America/Chicago")
}
fn s(x: &str) -> NonEmptyString {
    NonEmptyString::parse(x).unwrap()
}
fn d(x: &str) -> Decimal {
    Decimal::from_str(x).unwrap()
}
fn ing(name: &str, q: Option<&str>, unit: Option<&str>) -> Ingredient {
    Ingredient::new(s(name), q.map(d), unit.map(s), false).unwrap()
}
pub fn recipe(c: &FakeClock) -> Recipe {
    Recipe::try_new(
        c,
        s("Pancakes"),
        s("fluffy"),
        10,
        15,
        2,
        vec![ing("flour", Some("200"), Some("g")), ing("egg", Some("2"), None)],
        vec![s("mix"), s("fry")],
    )
    .unwrap()
}

#[test]
fn rule_in1_quantity_positive_and_unit_needs_quantity() {
    assert!(Ingredient::new(s("salt"), Some(d("0")), None, false).unwrap_err().has_rule("IN1"));
    assert!(Ingredient::new(s("salt"), None, Some(s("g")), false).unwrap_err().has_rule("IN1"));
    assert!(Ingredient::new(s("salt"), None, None, true).is_ok());
}

#[test]
fn rule_re1_servings_and_non_empty_lists() {
    let c = c();
    assert!(
        Recipe::try_new(&c, s("x"), s("x"), 0, 0, 0, vec![ing("a", None, None)], vec![s("x")])
            .unwrap_err()
            .has_rule("RE1")
    );
    assert!(Recipe::try_new(&c, s("x"), s("x"), 0, 0, 1, vec![], vec![s("x")]).unwrap_err().has_rule("RE1"));
    assert!(
        Recipe::try_new(&c, s("x"), s("x"), 0, 0, 1, vec![ing("a", None, None)], vec![]).unwrap_err().has_rule("RE1")
    );
    let r = recipe(&c);
    let r = r.try_remove_ingredient(&c, 0).unwrap();
    assert!(r.try_remove_ingredient(&c, 0).unwrap_err().has_rule("RE1"), "can't remove the last ingredient");
}

#[test]
fn rule_re3_ingredient_names_unique() {
    let c = c();
    let r = recipe(&c);
    assert!(r.try_add_ingredient(&c, ing("Flour", None, None)).unwrap_err().has_rule("RE3"));
}

#[test]
fn rule_re4_cooked_log_not_in_future() {
    let c = c();
    assert!(CookedLog::new(&c, "2026-12-11T13:00".parse().unwrap(), 2).is_ok());
    assert!(CookedLog::new(&c, "2026-12-11T15:00".parse().unwrap(), 2).unwrap_err().has_rule("RE4"));
    assert!(CookedLog::new(&c, "2026-12-11T13:00".parse().unwrap(), 0).unwrap_err().has_rule("RE1"));
}

#[test]
fn scaling_is_view_only() {
    let c = c();
    let r = recipe(&c);
    let x = r.scaled(4);
    assert_eq!(x.ingredients[0].quantity, Some(d("400")));
    assert_eq!(x.servings, 4);
    assert_eq!(r.servings, 2);
    c.advance(1.minute());
    let r2 = r.clone().try_update_meta(&c, s("Crepes"), s("thin"), 5, 10, 3).unwrap();
    assert_eq!(r2.meta.updated_at, idazmahai_core::Clock::now(&c));
}

fn bread(c: &FakeClock) -> Grocery {
    Grocery::try_new(c, s("Bread"), d("1"), Some(s("loaf")), 10).unwrap()
}
fn day(x: &str) -> Option<idazmahai_core::time::Date> {
    Some(x.parse().unwrap())
}

#[test]
fn rule_gr1_quantity_and_servings_positive() {
    let c = c();
    assert!(Grocery::try_new(&c, s("Bread"), d("0"), None, 1).unwrap_err().has_rule("GR1"));
    assert!(Grocery::try_new(&c, s("Bread"), d("1"), None, 0).unwrap_err().has_rule("GR1"));
    assert!(bread(&c).try_update(&c, s("Bread"), d("-1"), None, 1).unwrap_err().has_rule("GR1"));
    assert!(Grocery::try_new(&c, s("Milk"), d("0.5"), Some(s("l")), 1).is_ok());
}

#[test]
fn rule_gr3_no_expiry_before_the_purchase() {
    let c = c();
    assert!(bread(&c).try_buy(&c, day("2026-12-10")).unwrap_err().has_rule("GR3"));
    let b = bread(&c).try_buy(&c, day("2026-12-11")).unwrap();
    assert!(!b.purchases[0].expired(&c), "good for the whole of its last day");
    c.advance(24.hours());
    assert!(b.purchases[0].expired(&c));
    let mut wrong = b.try_use_up(&c).unwrap();
    wrong.purchases[0].used_up_on = day("2026-12-10");
    assert!(wrong.validate(&c).unwrap_err().has_rule("GR3"));
}

#[test]
fn what_expires_first_is_used_up_first() {
    let c = c();
    let b = bread(&c);
    assert!(b.clone().try_use_up(&c).is_err() && b.clone().try_undo_buy(&c).is_err(), "nothing bought");
    let b = b.try_buy(&c, None).unwrap().try_buy(&c, day("2026-12-20")).unwrap();
    let b = b.try_buy(&c, day("2026-12-14")).unwrap();
    assert_eq!(b.expires_next(), day("2026-12-14"));
    let b = b.try_use_up(&c).unwrap();
    assert_eq!((b.expires_next(), b.at_home().count()), (day("2026-12-20"), 2));
    let b = b.try_use_up(&c).unwrap();
    assert_eq!((b.expires_next(), b.at_home().count()), (None, 1), "the one that doesn't expire is left");
    let b = b.try_undo_use_up(&c).unwrap();
    assert_eq!(b.expires_next(), day("2026-12-20"), "the last one used up");
    // Another size from now on; what was bought stays as it was.
    let b = b.try_update(&c, s("Bread"), d("2"), None, 20).unwrap().try_buy(&c, None).unwrap();
    assert_eq!(b.purchases.iter().map(|p| p.servings).collect::<Vec<_>>(), [10, 10, 10, 20]);
    assert_eq!(b.try_undo_buy(&c).unwrap().purchases.len(), 3);
}
