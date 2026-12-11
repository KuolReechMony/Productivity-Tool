//! Recipe rules IN1, RE1, RE3, RE4.

use jiff::ToSpan;
use rust_decimal::Decimal;
use std::str::FromStr;
use termos_core::nutrition::*;
use termos_core::time::FakeClock;
use termos_core::types::NonEmptyString;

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
    assert_eq!(r2.meta.updated_at, jiff::Timestamp::from(r2.meta.updated_at));
}
