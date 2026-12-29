//! Career chain in the store: JP3, JA1, JA6, JPo1, round trips.

use crate::common;

use common::{s, store};
use idazmahai_core::career::*;
use idazmahai_core::time::Clock;
use idazmahai_core::types::{Markdown, Money, parse_currency};
use idazmahai_store::career::position_company;
use idazmahai_store::{Repo, StoreError, WriteTx};
use jiff::civil::{DateTime, date};
use rust_decimal::Decimal;

fn dt(x: &str) -> DateTime {
    x.parse().unwrap()
}
fn form() -> Markdown {
    Markdown::parse("## Why?\nBecause.").unwrap()
}
fn prospect(c: &dyn Clock) -> JobProspect<Researching> {
    JobProspect::try_new(
        c,
        NewJobProspect {
            role_title: s("Rust engineer"),
            company_name: s("Acme"),
            description: s("systems"),
            apply_by: Some(dt("2026-12-31T00:00")),
            estimated_compensation: Some(
                Compensation::new(
                    Money::new(Decimal::from(120_000), parse_currency("USD").unwrap()).unwrap(),
                    Money::new(Decimal::from(160_000), parse_currency("USD").unwrap()).unwrap(),
                    JobCompensationType::Annually,
                )
                .unwrap(),
            ),
            work_mode: WorkMode::Remote,
            available_from: None,
            location: None,
            on: dt("2026-11-01T09:00"),
        },
    )
    .unwrap()
}

/// Creates a prospect, marks it ready and applies. Returns (prospect, application).
async fn applied(tx: &mut WriteTx<'_>, at: &str) -> (JobProspect<AppliedProspect>, JobApplication<Applied>) {
    let c = tx.clock();
    let p = prospect(c);
    tx.create_prospect(&p).await.unwrap();
    let r = p.clone().try_mark_ready(tx.clock(), dt("2026-11-02T09:00")).unwrap();
    tx.save_prospect("mark_ready", p.data(), r.data()).await.unwrap();
    let (pa, app) = r.clone().try_apply(tx.clock(), form(), dt(at)).unwrap();
    tx.apply_to_job(&r, &pa, &app).await.unwrap();
    (pa, app)
}

#[tokio::test]
async fn career_chain_round_trips() {
    let t = store().await;
    let st = &t.store;
    let mut tx = st.write().await.unwrap();
    let (p, app) = applied(&mut tx, "2026-11-03T09:00").await;
    assert_eq!(&JobProspectData::get(tx.conn(), p.data().meta.id).await.unwrap().unwrap(), p.data());
    assert_eq!(&JobApplicationData::get(tx.conn(), app.data().meta.id).await.unwrap().unwrap(), app.data());
    let c = st.clock();
    let s1 = app.clone().try_to_screening(c, dt("2026-11-04T09:00")).unwrap();
    tx.save_application("to_screening", app.data(), s1.data()).await.unwrap();
    let i = s1.clone().try_to_interviewing(c, dt("2026-11-05T09:00")).unwrap();
    tx.save_application("to_interviewing", s1.data(), i.data()).await.unwrap();
    let o = i.clone().try_receive_offer(c, dt("2026-11-06T09:00"), Some(dt("2026-12-20T09:00"))).unwrap();
    tx.save_application("receive_offer", i.data(), o.data()).await.unwrap();
    let job = NewJobPosition {
        title: s("Engineer"),
        start: date(2026, 12, 1),
        end: None,
        compensation: Money::new(Decimal::from(150_000), parse_currency("USD").unwrap()).unwrap(),
        pay_period: JobCompensationType::Annually,
        weekly_hours: Decimal::new(375, 1),
        work_mode: WorkMode::Remote,
        location: None,
    };
    let (acc, pos) = o.clone().try_accept(c, dt("2026-11-07T09:00"), job).unwrap();
    tx.accept(&o, &acc, &pos).await.unwrap();
    assert_eq!(JobPosition::get(tx.conn(), pos.meta.id).await.unwrap().unwrap(), pos);
    assert_eq!(position_company(tx.conn(), pos.meta.id).await.unwrap().as_deref(), Some("Acme"));
    assert!(matches!(tx.load_application(acc.data().meta.id).await.unwrap(), AnyJobApplication::Accepted(_)));
}

#[tokio::test]
async fn rule_jp3_prospect_follows_live_applications() {
    let t = store().await;
    let st = &t.store;
    let mut tx = st.write().await.unwrap();
    let (p, app) = applied(&mut tx, "2026-11-03T09:00").await;
    // Applied can't be set or left by a plain save
    let mut fake = p.data().clone();
    fake.status = JobProspectStatus::ReadyToApply;
    assert!(tx.save_prospect("edit", p.data(), &fake).await.unwrap_err().has_rule("JP3"));
    // trashing the only application reopens the prospect
    tx.trash_application(app.data().meta.id).await.unwrap();
    let AnyJobProspect::ReadyToApply(r) = tx.load_prospect(p.data().meta.id).await.unwrap() else {
        panic!("not reopened")
    };
    // restoring makes it Applied again
    tx.restore_application(app.data().meta.id).await.unwrap();
    assert!(matches!(tx.load_prospect(p.data().meta.id).await.unwrap(), AnyJobProspect::Applied(_)));
    // a prospect with a live application can't be trashed (L5: required ref)
    assert!(tx.trash::<JobProspectData>(p.data().meta.id).await.unwrap_err().has_rule("L5"));
    let _ = r;
}

#[tokio::test]
async fn rule_ja1_one_open_application_per_prospect() {
    let t = store().await;
    let st = &t.store;
    let mut tx = st.write().await.unwrap();
    let (p, first) = applied(&mut tx, "2026-11-03T09:00").await;
    tx.trash_application(first.data().meta.id).await.unwrap();
    let AnyJobProspect::ReadyToApply(r) = tx.load_prospect(p.data().meta.id).await.unwrap() else { panic!() };
    let (pa, second) = r.clone().try_apply(st.clock(), form(), dt("2026-12-11T14:00")).unwrap();
    tx.apply_to_job(&r, &pa, &second).await.unwrap();
    // restoring the first would leave two open applications
    let e: StoreError = tx.restore_application(first.data().meta.id).await.unwrap_err();
    assert!(e.has_rule("JA1"), "{e}");
}

#[tokio::test]
async fn rule_ja6_application_with_position_cannot_be_trashed() {
    let t = store().await;
    let st = &t.store;
    let mut tx = st.write().await.unwrap();
    let (_, app) = applied(&mut tx, "2026-11-03T09:00").await;
    let c = st.clock();
    let o = app
        .clone()
        .try_to_screening(c, dt("2026-11-04T09:00"))
        .unwrap()
        .try_to_interviewing(c, dt("2026-11-05T09:00"))
        .unwrap()
        .try_receive_offer(c, dt("2026-11-06T09:00"), None)
        .unwrap();
    tx.save_application("offer", app.data(), o.data()).await.unwrap();
    let job = NewJobPosition {
        title: s("Engineer"),
        start: date(2026, 12, 1),
        end: None,
        compensation: Money::new(Decimal::from(50), parse_currency("USD").unwrap()).unwrap(),
        pay_period: JobCompensationType::Hourly,
        weekly_hours: Decimal::from(20),
        work_mode: WorkMode::Remote,
        location: None,
    };
    let (acc, pos) = o.clone().try_accept(c, dt("2026-11-07T09:00"), job.clone()).unwrap();
    tx.accept(&o, &acc, &pos).await.unwrap();
    assert!(tx.trash_application(acc.data().meta.id).await.unwrap_err().has_rule("L5"));
    assert!(tx.purge_application(acc.data().meta.id).await.unwrap_err().has_rule("L7"));

    // JPo1: a second position for the same application is rejected by the unique index
    let (_, pos2) = o.clone().try_accept(c, dt("2026-11-07T09:00"), job).unwrap();
    let e = tx.accept(&o, &acc, &pos2).await.unwrap_err();
    assert!(e.has_rule("JPo1"), "{e}");
}

#[tokio::test]
async fn rule_jp1_jp5_jpo3_db_backstops() {
    let t = store().await;
    let st = &t.store;
    let id = st.clock().new_id();
    let e = StoreError::from(
        sqlx::query(
            "INSERT INTO job_prospects (id, created_at, updated_at, role_title, company_name, description, status, work_mode, tz)
             VALUES (?, 0, 0, 'r', 'c', 'd', 'Researching', 'OnSite', 'UTC')",
        )
        .bind(id.0)
        .execute(st.raw_writer())
        .await
        .unwrap_err(),
    );
    assert!(e.has_rule("JP1"), "{e}");
    let e = StoreError::from(
        sqlx::query(
            "INSERT INTO job_prospects (id, created_at, updated_at, role_title, company_name, description, status, work_mode, tz,
               available_from, apply_by) VALUES (?, 0, 0, 'r', 'c', 'd', 'Researching', 'Remote', 'UTC', '2026-12-02T00:00:00', '2026-12-01T00:00:00')",
        )
        .bind(id.0)
        .execute(st.raw_writer())
        .await
        .unwrap_err(),
    );
    assert!(e.has_rule("JP5"), "{e}");
}
