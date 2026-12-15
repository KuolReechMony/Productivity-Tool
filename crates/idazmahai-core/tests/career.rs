//! Career chain rules: JP1, JP2, JP4–JP6, JA2–JA5, JA7, JPo1–JPo4.

use idazmahai_core::Ref;
use idazmahai_core::career::*;
use idazmahai_core::time::{Clock, FakeClock};
use idazmahai_core::types::{Markdown, Money, NonEmptyString, parse_currency};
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
fn usd(x: i64) -> Money {
    Money::new(Decimal::from(x), parse_currency("USD").unwrap()).unwrap()
}
fn form() -> Markdown {
    Markdown::parse("## Why us?\nBecause.").unwrap()
}
fn new(_c: &FakeClock) -> NewJobProspect {
    NewJobProspect {
        role_title: s("Rust engineer"),
        company_name: s("Acme"),
        description: s("systems"),
        apply_by: None,
        estimated_compensation: None,
        work_mode: WorkMode::Remote,
        available_from: None,
        location: None,
        on: dt("2026-11-01T09:00"),
    }
}

fn ready(c: &FakeClock) -> JobProspect<ReadyToApply> {
    JobProspect::try_new(c, new(c)).unwrap().try_mark_ready(c, dt("2026-11-02T09:00")).unwrap()
}
fn offer(c: &FakeClock) -> JobApplication<Offer> {
    let (_, a) = ready(c).try_apply(c, form(), dt("2026-11-03T09:00")).unwrap();
    a.try_to_screening(c, dt("2026-11-05T09:00"))
        .unwrap()
        .try_to_interviewing(c, dt("2026-11-10T09:00"))
        .unwrap()
        .try_receive_offer(c, dt("2026-11-20T09:00"), Some(dt("2026-12-20T09:00")))
        .unwrap()
}
fn job(start: jiff::civil::Date) -> NewJobPosition {
    NewJobPosition {
        title: s("Engineer"),
        start,
        end: None,
        compensation: usd(150_000),
        pay_period: JobCompensationType::Annually,
        weekly_hours: Decimal::from(40),
        work_mode: WorkMode::Remote,
        location: None,
    }
}

#[test]
fn rule_jp1_onsite_needs_location() {
    let c = c();
    let mut n = new(&c);
    n.work_mode = WorkMode::Hybrid;
    assert!(JobProspect::try_new(&c, n.clone()).unwrap_err().has_rule("JP1"));
    n.location = Some(Ref::new(c.new_id()));
    assert!(JobProspect::try_new(&c, n).is_ok());
}

#[test]
fn rule_jp2_compensation_single_currency() {
    let eur = Money::new(Decimal::from(10), parse_currency("EUR").unwrap()).unwrap();
    assert!(Compensation::new(usd(10), eur, JobCompensationType::Hourly).unwrap_err().has_rule("JP2"));
    assert!(Compensation::new(usd(20), usd(10), JobCompensationType::Hourly).unwrap_err().has_rule("R1"));
    assert!(Compensation::new(usd(10), usd(20), JobCompensationType::Hourly).is_ok());
}

#[test]
fn rule_jp4_status_log_walks_without_skipping() {
    let c = c();
    let p = JobProspect::try_new(&c, new(&c)).unwrap();
    // dates must not go backwards or into the future
    assert!(p.clone().try_mark_ready(&c, dt("2026-10-01T09:00")).unwrap_err().has_rule("JP4"));
    assert!(p.clone().try_mark_ready(&c, dt("2026-12-12T09:00")).unwrap_err().has_rule("JP4"));
    let back =
        p.try_mark_ready(&c, dt("2026-11-02T09:00")).unwrap().try_back_to_research(&c, dt("2026-11-03T09:00")).unwrap();
    let ab = back.try_abandon(&c, dt("2026-11-04T09:00")).unwrap();
    let rev = ab.try_revive(&c, dt("2026-11-05T09:00")).unwrap();
    let statuses: Vec<_> = rev.data().status_log.iter().map(|e| e.status).collect();
    use JobProspectStatus::*;
    assert_eq!(statuses, [Researching, ReadyToApply, Researching, Abandoned, Researching]);
    // a tampered log (Researching → Applied) is rejected
    let mut d = rev.into_data();
    d.status_log.push(idazmahai_core::career::StatusEntry { status: Applied, on: dt("2026-11-06T09:00") });
    d.status = Applied;
    assert!(d.validate(c.now()).unwrap_err().has_rule("JP4"));
}

#[test]
fn rule_jp5_available_before_apply_by() {
    let c = c();
    let mut n = new(&c);
    n.available_from = Some(dt("2026-12-10T00:00"));
    n.apply_by = Some(dt("2026-12-01T00:00"));
    assert!(JobProspect::try_new(&c, n).unwrap_err().has_rule("JP5"));
}

#[test]
fn rule_jp6_cannot_apply_before_available_from() {
    let c = c();
    let mut n = new(&c);
    n.available_from = Some(dt("2026-11-10T00:00"));
    let p = JobProspect::try_new(&c, n).unwrap().try_mark_ready(&c, dt("2026-11-02T09:00")).unwrap();
    assert!(p.clone().try_apply(&c, form(), dt("2026-11-09T09:00")).unwrap_err().has_rule("JP6"));
    let (p, a) = p.try_apply(&c, form(), dt("2026-11-10T09:00")).unwrap();
    assert_eq!(p.data().status, JobProspectStatus::Applied);
    assert_eq!(a.data().job_prospect_id.id, p.data().meta.id);
}

#[test]
fn rule_ja2_applied_after_ready() {
    let c = c();
    let p = ready(&c);
    assert!(p.try_apply(&c, form(), dt("2026-11-01T10:00")).unwrap_err().has_rule("JA2"));
}

#[test]
fn rule_ja3_stages_in_order_terminal_last() {
    let c = c();
    let o = offer(&c);
    let stages: Vec<_> = o.data().status_log.iter().map(|e| e.status).collect();
    use JobApplicationStatus::*;
    assert_eq!(stages, [Applied, Screening, Interviewing, Offer]);
    let rej = o.clone().try_reject(&c, dt("2026-11-21T09:00")).unwrap();
    assert_eq!(rej.data().application_status, Rejected);
    // stage dates can't go backwards
    assert!(o.try_decline(&c, dt("2026-11-19T09:00")).unwrap_err().has_rule("JA3"));
    // tampered: Accepted straight after Screening
    let (_, a) = ready(&c).try_apply(&c, form(), dt("2026-11-03T09:00")).unwrap();
    let mut d = a.try_to_screening(&c, dt("2026-11-04T09:00")).unwrap().into_data();
    d.status_log.push(StatusEntry { status: Accepted, on: dt("2026-11-05T09:00") });
    d.application_status = Accepted;
    assert!(d.validate(&c).unwrap_err().has_rule("JA3"));
}

#[test]
fn rule_ja4_feedback_date_between_applying_and_today() {
    let c = c();
    let (_, a) = ready(&c).try_apply(&c, form(), dt("2026-11-03T09:00")).unwrap();
    assert!(a.clone().try_record_feedback(&c, date(2026, 11, 2)).unwrap_err().has_rule("JA4"));
    assert!(a.clone().try_record_feedback(&c, date(2026, 12, 12)).unwrap_err().has_rule("JA4"));
    assert!(a.try_record_feedback(&c, date(2026, 12, 11)).is_ok());
}

#[test]
fn rule_ja5_response_deadline_only_while_interviewing_or_offer() {
    let c = c();
    let o = offer(&c);
    assert!(o.data().response_required_by.is_some());
    let d = o.try_decline(&c, dt("2026-11-25T09:00")).unwrap();
    assert!(d.data().response_required_by.is_none());
    let mut raw = d.into_data();
    raw.response_required_by = Some(dt("2026-12-20T09:00"));
    assert!(raw.validate(&c).unwrap_err().has_rule("JA5"));
}

#[test]
fn rule_ja7_application_form_editable_in_any_status() {
    assert!(Markdown::parse("   ").is_err());
    let c = c();
    let rej = offer(&c).try_reject(&c, dt("2026-11-21T09:00")).unwrap();
    let edited = rej.try_update_application_form(&c, Markdown::parse("## Q\nA (edited)").unwrap()).unwrap();
    assert!(edited.data().application_form.as_str().contains("edited"));
}

#[test]
fn rule_jpo1_position_only_from_accepted_offer() {
    let c = c();
    let (app, pos) = offer(&c).try_accept(&c, dt("2026-11-25T09:00"), job(date(2027, 1, 4))).unwrap();
    assert_eq!(app.data().application_status, JobApplicationStatus::Accepted);
    assert_eq!(pos.job_application_id.id, app.data().meta.id);
    assert_eq!(pos.phase(&c), PositionPhase::Upcoming);
}

#[test]
fn rule_jpo2_start_after_acceptance_end_after_start() {
    let c = c();
    assert!(offer(&c).try_accept(&c, dt("2026-11-25T09:00"), job(date(2026, 11, 24))).unwrap_err().has_rule("JPo2"));
    let (_, pos) = offer(&c).try_accept(&c, dt("2026-11-25T09:00"), job(date(2026, 12, 1))).unwrap();
    assert_eq!(pos.phase(&c), PositionPhase::Current);
    assert!(pos.clone().try_end(&c, date(2026, 12, 1)).unwrap_err().has_rule("JPo2"));
    let ended = pos.try_end(&c, date(2026, 12, 10)).unwrap();
    assert_eq!(ended.phase(&c), PositionPhase::Ended);
    assert!(ended.clone().try_end(&c, date(2026, 12, 11)).is_err());
    assert!(ended.try_clear_end(&c).unwrap().end.is_none());
}

#[test]
fn rule_jpo3_hours_and_pay_positive() {
    let c = c();
    let mut j = job(date(2026, 12, 1));
    j.weekly_hours = Decimal::from(169);
    assert!(offer(&c).try_accept(&c, dt("2026-11-25T09:00"), j.clone()).unwrap_err().has_rule("JPo3"));
    j.weekly_hours = Decimal::from(40);
    j.compensation = usd(0);
    assert!(offer(&c).try_accept(&c, dt("2026-11-25T09:00"), j).unwrap_err().has_rule("JPo3"));
}

#[test]
fn rule_jpo4_onsite_position_needs_location() {
    let c = c();
    let mut j = job(date(2026, 12, 1));
    j.work_mode = WorkMode::OnSite;
    assert!(offer(&c).try_accept(&c, dt("2026-11-25T09:00"), j).unwrap_err().has_rule("JPo4"));
}

#[test]
fn reopen_after_application_removed_logs_ready_again() {
    let c = c();
    let (p, _) = ready(&c).try_apply(&c, form(), dt("2026-11-03T09:00")).unwrap();
    let p = p.try_reopen(&c).unwrap();
    assert_eq!(p.data().status_log.last().unwrap().status, JobProspectStatus::ReadyToApply);
    let p = p.try_mark_applied_again(&c).unwrap();
    assert_eq!(p.data().status, JobProspectStatus::Applied);
}
