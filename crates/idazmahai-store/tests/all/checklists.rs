//! Checklist store tests: round trips, CL2, CR3 backstop, L5 (template held by runs).

use crate::common;

use common::{s, store};
use idazmahai_core::checklists::{AnyChecklistRun, Checklist, ChecklistRunData, ChecklistStep};
use idazmahai_core::time::SpanVal;
use idazmahai_store::{Repo, StoreError};

fn template(st: &idazmahai_store::Store, title: &str) -> Checklist {
    use jiff::ToSpan;
    let steps = vec![
        ChecklistStep { title: s("a"), duration_to_next_step: Some(SpanVal(10.minutes())) },
        ChecklistStep { title: s("b"), duration_to_next_step: None },
    ];
    Checklist::try_new(st.clock(), s(title), steps).unwrap()
}

#[tokio::test]
async fn checklist_and_run_round_trip() {
    let t = store().await;
    let st = &t.store;
    let cl = template(st, "Morning");
    let mut tx = st.write().await.unwrap();
    tx.create_checklist(&cl).await.unwrap();
    assert_eq!(Checklist::get(tx.conn(), cl.meta.id).await.unwrap().unwrap(), cl);
    let run = cl.start_run(st.clock()).unwrap();
    tx.create_run(run.data()).await.unwrap();
    let AnyChecklistRun::InProgress(r1) = run.clone().try_check_next(st.clock()).unwrap() else { panic!() };
    tx.save_run("check_next", run.data(), r1.data()).await.unwrap();
    let got = ChecklistRunData::get(tx.conn(), run.data().meta.id).await.unwrap().unwrap();
    assert_eq!(&got, r1.data());
}

#[tokio::test]
async fn rule_cl2_checklist_titles_unique() {
    let t = store().await;
    let st = &t.store;
    let mut tx = st.write().await.unwrap();
    tx.create_checklist(&template(st, "Morning")).await.unwrap();
    assert!(tx.create_checklist(&template(st, "MORNING")).await.unwrap_err().has_rule("CL2"));
}

#[tokio::test]
async fn rule_cr3_db_completed_needs_time() {
    let t = store().await;
    let st = &t.store;
    let cl = template(st, "Morning");
    let mut tx = st.write().await.unwrap();
    tx.create_checklist(&cl).await.unwrap();
    let run = cl.start_run(st.clock()).unwrap();
    tx.create_run(run.data()).await.unwrap();
    tx.commit().await.unwrap();
    let e = StoreError::from(
        sqlx::query("UPDATE checklist_runs SET status = 'Completed' WHERE id = ?")
            .bind(run.data().meta.id.0)
            .execute(st.raw_writer())
            .await
            .unwrap_err(),
    );
    assert!(e.has_rule("CR3"), "{e}");
}

#[tokio::test]
async fn template_with_live_runs_cannot_be_trashed() {
    let t = store().await;
    let st = &t.store;
    let cl = template(st, "Morning");
    let mut tx = st.write().await.unwrap();
    tx.create_checklist(&cl).await.unwrap();
    tx.create_run(cl.start_run(st.clock()).unwrap().data()).await.unwrap();
    assert!(tx.trash::<Checklist>(cl.meta.id).await.unwrap_err().has_rule("L5"));
}
