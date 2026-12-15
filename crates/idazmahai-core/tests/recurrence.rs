//! Recurrence engine: patterns, SE1, SE2, SE4, SE8, G1, G3, stop and split.

use idazmahai_core::recurrence::*;
use idazmahai_core::time::FakeClock;
use jiff::civil::{Date, date};

fn c() -> FakeClock {
    FakeClock::at("2026-12-11T14:00:00", "America/Chicago")
}
fn series(
    c: &FakeClock,
    pattern: Repeat,
    anchor: &str,
    end: SeriesEnd,
    mode: RepeatFrom,
) -> idazmahai_core::rules::DomainResult<Series> {
    Series::try_new(
        c,
        NewSeries {
            target: SeriesTarget::Task,
            parent_id: None,
            template: serde_json::json!({}),
            offsets: Offsets::default(),
            pattern,
            anchor: anchor.parse().unwrap(),
            end,
            mode,
            horizon: None,
        },
    )
}
fn upto(s: &Series, d: Date) -> Vec<Date> {
    s.due_dates(d)
}

#[test]
fn patterns_clamp_and_count_weeks() {
    let a = date(2026, 1, 31);
    let m = Repeat::MonthlyOnDay { every_n_months: 1, day: 31 };
    assert!(m.matches(date(2026, 2, 28), a) && m.matches(date(2026, 4, 30), a) && !m.matches(date(2026, 4, 29), a));
    let y = Repeat::Yearly { month: 2, day: 29 };
    assert!(y.matches(date(2027, 2, 28), date(2024, 2, 29)) && y.matches(date(2028, 2, 29), date(2024, 2, 29)));
    let last_fri = Repeat::MonthlyOnWeekday { every_n_months: 1, nth: Nth::Last, day: Day::Fri };
    assert!(
        last_fri.matches(date(2026, 12, 25), date(2026, 1, 30))
            && !last_fri.matches(date(2026, 12, 18), date(2026, 1, 30))
    );
    let second_tue = Repeat::MonthlyOnWeekday { every_n_months: 1, nth: Nth::Second, day: Day::Tue };
    assert!(second_tue.matches(date(2026, 12, 8), date(2026, 12, 8)));
    let fortnight = Repeat::Weekly { every_n_weeks: 2, days: vec![Day::Mon, Day::Wed] };
    let a = date(2026, 12, 7); // Monday
    assert!(
        fortnight.matches(date(2026, 12, 9), a)
            && !fortnight.matches(date(2026, 12, 14), a)
            && fortnight.matches(date(2026, 12, 21), a)
    );
    assert!(Repeat::Weekdays.matches(date(2026, 12, 11), a) && !Repeat::Weekdays.matches(date(2026, 12, 12), a));
    let every3 = Repeat::EveryNDays { n: 3 };
    assert_eq!(every3.next_after(date(2026, 12, 7), a), Some(date(2026, 12, 10)));
}

#[test]
fn rule_se1_anchor_matches_and_ends_are_sane() {
    let c = c();
    let mon = Repeat::Weekly { every_n_weeks: 1, days: vec![Day::Mon] };
    assert!(
        series(&c, mon.clone(), "2026-12-08T09:00", SeriesEnd::Never, RepeatFrom::Schedule)
            .unwrap_err()
            .has_rule("SE1")
    );
    assert!(
        series(&c, mon.clone(), "2026-12-14T09:00", SeriesEnd::Until(date(2026, 12, 13)), RepeatFrom::Schedule)
            .unwrap_err()
            .has_rule("SE1")
    );
    assert!(
        series(&c, mon.clone(), "2026-12-14T09:00", SeriesEnd::Count(0), RepeatFrom::Schedule)
            .unwrap_err()
            .has_rule("SE1")
    );
    assert!(
        series(&c, Repeat::EveryNDays { n: 0 }, "2026-12-14T09:00", SeriesEnd::Never, RepeatFrom::Schedule)
            .unwrap_err()
            .has_rule("SE1")
    );
    let dup = Repeat::Weekly { every_n_weeks: 1, days: vec![Day::Mon, Day::Mon] };
    assert!(series(&c, dup, "2026-12-14T09:00", SeriesEnd::Never, RepeatFrom::Schedule).unwrap_err().has_rule("SE1"));
    assert!(
        series(&c, Repeat::Yearly { month: 2, day: 30 }, "2026-12-14T09:00", SeriesEnd::Never, RepeatFrom::Schedule)
            .unwrap_err()
            .has_rule("SE1")
    );
}

#[test]
fn rule_se2_completion_mode_only_for_tasks() {
    let c = c();
    let mut n = NewSeries {
        target: SeriesTarget::Event,
        parent_id: None,
        template: serde_json::json!({}),
        offsets: Offsets::default(),
        pattern: Repeat::EveryNDays { n: 7 },
        anchor: "2026-12-14T09:00".parse().unwrap(),
        end: SeriesEnd::Never,
        mode: RepeatFrom::Completion,
        horizon: None,
    };
    assert!(Series::try_new(&c, n.clone()).unwrap_err().has_rule("SE2"));
    n.target = SeriesTarget::Task;
    assert!(Series::try_new(&c, n).is_ok());
}

#[test]
fn rule_se4_skips_are_unique_matching_dates() {
    let c = c();
    let s = series(&c, Repeat::Weekdays, "2026-12-14T09:00", SeriesEnd::Never, RepeatFrom::Schedule).unwrap();
    assert!(s.clone().try_skip(&c, date(2026, 12, 19)).unwrap_err().has_rule("SE4")); // Saturday
    let s = s.try_skip(&c, date(2026, 12, 16)).unwrap();
    let mut dup = s.clone();
    dup.skipped.push(date(2026, 12, 16));
    assert!(dup.validate(&c).unwrap_err().has_rule("SE4"));
    let mut done = s.clone();
    done.mark_generated(&c, date(2026, 12, 20));
    assert!(done.try_skip(&c, date(2026, 12, 18)).unwrap_err().has_rule("SE4"));
    let back = s.try_unskip(&c, date(2026, 12, 16)).unwrap();
    assert!(back.skipped.is_empty());
}

#[test]
fn rule_se8_count_includes_skipped() {
    let c = c();
    let s =
        series(&c, Repeat::EveryNDays { n: 1 }, "2026-12-14T09:00", SeriesEnd::Count(3), RepeatFrom::Schedule).unwrap();
    let s = s.try_skip(&c, date(2026, 12, 15)).unwrap();
    assert_eq!(upto(&s, date(2027, 1, 31)), vec![date(2026, 12, 14), date(2026, 12, 16)]);
}

#[test]
fn rule_g1_only_after_high_water_mark() {
    let c = c();
    let mut s = series(
        &c,
        Repeat::Weekly { every_n_weeks: 1, days: vec![Day::Mon] },
        "2026-12-14T09:00",
        SeriesEnd::Never,
        RepeatFrom::Schedule,
    )
    .unwrap();
    let first = upto(&s, date(2026, 12, 31));
    assert_eq!(first, vec![date(2026, 12, 14), date(2026, 12, 21), date(2026, 12, 28)]);
    s.mark_generated(&c, date(2026, 12, 31));
    assert!(upto(&s, date(2026, 12, 31)).is_empty());
    assert_eq!(upto(&s, date(2027, 1, 11)), vec![date(2027, 1, 4), date(2027, 1, 11)]);
    assert_eq!(s.occurrence_at(date(2027, 1, 4)).to_string(), "2027-01-04T09:00:00");
    assert_eq!(s.window_end(&c), date(2027, 3, 11));
}

#[test]
fn rule_g3_completion_mode_counts_from_completion() {
    let c = c();
    let s = series(
        &c,
        Repeat::EveryNDays { n: 10 },
        "2026-12-14T09:00",
        SeriesEnd::Until(date(2027, 1, 10)),
        RepeatFrom::Completion,
    )
    .unwrap();
    assert!(upto(&s, date(2027, 3, 1)).is_empty());
    assert_eq!(s.next_after_completion(date(2026, 12, 20)), Some(date(2026, 12, 30)));
    assert_eq!(s.next_after_completion(date(2027, 1, 5)), None); // past the end
}

#[test]
fn stop_and_split() {
    let c = c();
    let s = series(&c, Repeat::Weekdays, "2026-12-14T09:00", SeriesEnd::Never, RepeatFrom::Schedule).unwrap();
    let stopped = s.clone().try_stop(&c, date(2026, 12, 17)).unwrap();
    assert_eq!(upto(&stopped, date(2027, 1, 31)), vec![date(2026, 12, 14), date(2026, 12, 15), date(2026, 12, 16)]);
    let s = s.try_skip(&c, date(2026, 12, 23)).unwrap();
    let (old, new) = s
        .try_split(
            &c,
            date(2026, 12, 19),
            serde_json::json!({"x": 1}),
            Offsets::default(),
            Repeat::Weekly { every_n_weeks: 1, days: vec![Day::Wed] },
        )
        .unwrap();
    assert_eq!(old.end, SeriesEnd::Until(date(2026, 12, 18)));
    assert_eq!(new.anchor.date(), date(2026, 12, 23));
    assert_eq!(new.skipped, vec![date(2026, 12, 23)]);
    assert_eq!(upto(&new, date(2027, 1, 6)), vec![date(2026, 12, 30), date(2027, 1, 6)]);
}

#[test]
fn rule_se6_course_bounds() {
    let c = c();
    let course = idazmahai_core::college::Course::try_new(
        &c,
        idazmahai_core::types::NonEmptyString::parse("CS").unwrap(),
        idazmahai_core::types::NonEmptyString::parse("Intro").unwrap(),
        idazmahai_core::types::NonEmptyString::parse("T").unwrap(),
        date(2026, 12, 14),
        date(2027, 1, 29),
    )
    .unwrap();
    let mon = Repeat::Weekly { every_n_weeks: 1, days: vec![Day::Mon] };
    let s = series(&c, mon.clone(), "2026-12-14T09:00", SeriesEnd::Count(7), RepeatFrom::Schedule).unwrap();
    assert!(s.check_course_bounds(&course).is_ok());
    let s = series(&c, mon.clone(), "2026-12-14T09:00", SeriesEnd::Count(8), RepeatFrom::Schedule).unwrap();
    assert!(s.check_course_bounds(&course).unwrap_err().has_rule("SE6"));
    let s = series(&c, mon, "2026-12-14T09:00", SeriesEnd::Until(date(2027, 2, 1)), RepeatFrom::Schedule).unwrap();
    assert!(s.check_course_bounds(&course).unwrap_err().has_rule("SE6"));
}

#[test]
fn rule_se7_finance_template_fixed_fields() {
    let c = c();
    let money = |amt: &str, cur: &str| {
        idazmahai_core::types::Money::new(amt.parse().unwrap(), idazmahai_core::types::parse_currency(cur).unwrap())
            .unwrap()
    };
    let tpl = |m: idazmahai_core::types::Money| serde_json::json!({ "title": "Food", "description": "d", "money": m });
    let mut n = NewSeries {
        target: SeriesTarget::Budget,
        parent_id: None,
        template: tpl(money("400", "USD")),
        offsets: Offsets::default(),
        pattern: Repeat::MonthlyOnDay { every_n_months: 1, day: 1 },
        anchor: "2027-01-01T00:00".parse().unwrap(),
        end: SeriesEnd::Never,
        mode: RepeatFrom::Schedule,
        horizon: None,
    };
    n.target = SeriesTarget::Budget;
    let s = Series::try_new(&c, n).unwrap();
    assert!(s.check_fixed_fields(&tpl(money("500", "USD"))).is_ok());
    assert!(s.check_fixed_fields(&tpl(money("400", "EUR"))).unwrap_err().has_rule("SE7"));
}
