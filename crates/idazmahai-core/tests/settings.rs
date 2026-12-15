//! UserSettings (US1–US3) and Mode (MD1–MD5) rules.

use idazmahai_core::settings::*;
use idazmahai_core::tasks::TzName;
use idazmahai_core::time::{Clock, FakeClock};
use idazmahai_core::types::{Availability, NonEmptyString, Range};
use jiff::ToSpan;

fn c() -> FakeClock {
    FakeClock::at("2026-12-11T14:00:00", "America/Chicago")
}
fn tz(s: &str) -> TzName {
    TzName::parse(s).unwrap()
}
fn hours(s: &str) -> Availability {
    Availability::parse(s).unwrap()
}
fn settings(c: &FakeClock) -> UserSettings {
    UserSettings::first_run(c, tz("America/Chicago"), hours("Mo-Fr 09:00-17:00")).unwrap()
}
fn ov(c: &FakeClock, from_days: i64, to_days: i64, z: Option<&str>) -> SettingsOverride {
    let now = c.now();
    SettingsOverride {
        period: Range::new(now + (from_days * 24).hours(), now + (to_days * 24).hours()).unwrap(),
        home_tz: z.map(tz),
        active_hours: None,
    }
}

#[test]
fn rule_us1_app_started_at_set_at_first_run() {
    let c = c();
    let s = settings(&c);
    assert_eq!(s.app_started_at, s.meta.created_at);
    let mut bad = s.clone();
    bad.app_started_at = c.now() + 1.hour();
    assert!(bad.validate(&c).unwrap_err().has_rule("US1"));
}

#[test]
fn rule_us2_overrides_dont_overlap_and_change_something() {
    let c = c();
    let s = settings(&c).try_add_override(&c, ov(&c, 1, 5, Some("Europe/London"))).unwrap();
    assert!(s.clone().try_add_override(&c, ov(&c, 4, 8, Some("Asia/Tokyo"))).unwrap_err().has_rule("US2"));
    assert!(s.clone().try_add_override(&c, ov(&c, 6, 8, None)).unwrap_err().has_rule("US2"));
    // touching periods are fine (half-open)
    let s = s.try_add_override(&c, ov(&c, 5, 8, Some("Asia/Tokyo"))).unwrap();
    let (z, h) = s.effective_settings(c.now() + 48.hours());
    assert_eq!((z.as_str(), h.as_str()), ("Europe/London", "Mo-Fr 09:00-17:00"));
    assert_eq!(s.effective_settings(c.now() + (5 * 24).hours()).0.as_str(), "Asia/Tokyo");
    assert_eq!(s.effective_settings(c.now()).0.as_str(), "America/Chicago");
    let s = s.try_remove_override(&c, 0).unwrap();
    assert_eq!(s.overrides.len(), 1);
}

#[test]
fn rule_us3_settings_cannot_be_trashed() {
    let c = c();
    let mut s = settings(&c);
    s.meta.trash(&c).unwrap();
    assert!(s.validate(&c).unwrap_err().has_rule("US3"));
}

fn name(s: &str) -> NonEmptyString {
    NonEmptyString::parse(s).unwrap()
}

#[test]
fn rule_md1_active_mode_must_be_live() {
    let c = c();
    let mut m = Mode::try_new(&c, name("Work"), vec![Module::Account], 0).unwrap().with_active(&c, true).unwrap();
    m.meta.trash(&c).unwrap();
    assert!(m.validate(&c).unwrap_err().has_rule("MD1"));
}

#[test]
fn rule_md2_account_always_enabled() {
    let c = c();
    assert!(Mode::try_new(&c, name("X"), vec![Module::Tasks], 0).unwrap_err().has_rule("MD2"));
    assert!(Mode::defaults(&c).iter().all(|m| m.modules.contains(&Module::Account)));
}

#[test]
fn rule_md3_modules_unique() {
    let c = c();
    let e = Mode::try_new(&c, name("X"), vec![Module::Account, Module::Tasks, Module::Tasks], 0).unwrap_err();
    assert!(e.has_rule("MD3"));
}

#[test]
fn rule_md4_disabled_module_cannot_be_opened() {
    let c = c();
    let study = &Mode::defaults(&c)[1];
    assert!(study.can_open(Module::College));
    assert!(!study.can_open(Module::Finance));
}

#[test]
fn rule_md5_jobs_of_disabled_modules_paused() {
    let c = c();
    let work = Mode::defaults(&c).remove(0);
    assert!(!work.runs_jobs_of(Module::Feeds));
    assert!(work.runs_jobs_of(Module::Finance));
    let m = work.clone();
    let work = work.try_update(&c, m.name, m.modules, false).unwrap();
    assert!(work.runs_jobs_of(Module::Feeds));
}
