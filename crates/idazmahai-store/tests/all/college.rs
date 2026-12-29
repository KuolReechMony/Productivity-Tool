//! College in the store: CO2, CO3, CO4, AG1 trigger, AG5, T10, L5 with children.

use crate::common;

use common::{s, store};
use idazmahai_core::college::*;
use idazmahai_core::primitives::Contact;
use idazmahai_core::tasks::TaskData;
use idazmahai_core::types::Percent;
use idazmahai_core::{Record, Ref};
use idazmahai_store::{Repo, StoreError, WriteTx};
use jiff::civil::{DateTime, date};
use rust_decimal::Decimal;

fn dt(x: &str) -> DateTime {
    x.parse().unwrap()
}
fn pct(n: i64) -> Option<Percent> {
    Some(Percent::new(Decimal::from(n)).unwrap())
}
async fn course(tx: &mut WriteTx<'_>, code: &str) -> Course {
    let c = Course::try_new(tx.clock(), s(code), s("Algorithms"), s("Fall 2026"), date(2026, 9, 1), date(2026, 12, 20))
        .unwrap();
    tx.create_course(&c).await.unwrap();
    c
}
fn new_assignment(w: Option<Percent>) -> NewAssignment {
    NewAssignment {
        title: s("PS"),
        instructions: None,
        opens_at: dt("2026-12-01T00:00"),
        due: dt("2026-12-15T23:59"),
        weight: w,
    }
}

#[tokio::test]
async fn college_round_trips() {
    let t = store().await;
    let st = &t.store;
    let mut tx = st.write().await.unwrap();
    let prof = Contact::try_new(st.clock(), s("Dr. Knuth"), None, None).unwrap();
    tx.create(&prof).await.unwrap();
    let c0 =
        Course::try_new(st.clock(), s("CS 341"), s("Algorithms"), s("Fall 2026"), date(2026, 9, 1), date(2026, 12, 20))
            .unwrap();
    let c0 = c0.set_instructors(st.clock(), vec![Ref::new(prof.meta.id)]).unwrap();
    tx.create_course(&c0).await.unwrap();
    assert_eq!(Course::get(tx.conn(), c0.meta.id).await.unwrap().unwrap(), c0);
    let ses = CourseSession::try_new(
        st.clock(),
        &c0,
        NewCourseSession {
            kind: SessionKind::Lab,
            title: Some(s("Week 15")),
            start: dt("2026-12-10T10:00"),
            end: dt("2026-12-10T12:00"),
            location: None,
        },
    )
    .unwrap()
    .try_mark_attended(st.clock())
    .unwrap();
    tx.create_session(&ses).await.unwrap();
    assert_eq!(&CourseSessionData::get(tx.conn(), ses.data().meta.id).await.unwrap().unwrap(), ses.data());
    let a = Assignment::try_new(st.clock(), &c0, new_assignment(pct(30))).unwrap();
    tx.create_assignment(&a).await.unwrap();
    let sub = a.clone().try_submit(st.clock()).unwrap().try_record_grade(st.clock(), pct(97).unwrap()).unwrap();
    tx.save_assignment("submit", a.data(), sub.data()).await.unwrap();
    assert_eq!(&AssignmentData::get(tx.conn(), a.data().meta.id).await.unwrap().unwrap(), sub.data());
    let r = CourseRequirement::try_new(st.clock(), &c0, RequirementKind::Book, s("CLRS"), None, true).unwrap();
    tx.create_requirement(&r).await.unwrap();
    assert_eq!(&CourseRequirementData::get(tx.conn(), r.data().meta.id).await.unwrap().unwrap(), r.data());
}

#[tokio::test]
async fn rule_co2_code_and_term_unique() {
    let t = store().await;
    let mut tx = t.store.write().await.unwrap();
    course(&mut tx, "CS 341").await;
    let dup =
        Course::try_new(tx.clock(), s("cs 341"), s("Other"), s("fall 2026"), date(2026, 9, 1), date(2026, 12, 20))
            .unwrap();
    assert!(tx.create_course(&dup).await.unwrap_err().has_rule("CO2"));
    let other_term = Course::try_new(
        tx.clock(),
        s("CS 341"),
        s("Algorithms"),
        s("Spring 2027"),
        date(2027, 1, 10),
        date(2027, 5, 1),
    )
    .unwrap();
    tx.create_course(&other_term).await.unwrap();
}

#[tokio::test]
async fn rule_co3_course_dates_keep_sessions_inside() {
    let t = store().await;
    let mut tx = t.store.write().await.unwrap();
    let c0 = course(&mut tx, "CS 341").await;
    let ses = CourseSession::try_new(
        tx.clock(),
        &c0,
        NewCourseSession {
            kind: SessionKind::Exam,
            title: None,
            start: dt("2026-12-18T09:00"),
            end: dt("2026-12-18T11:00"),
            location: None,
        },
    )
    .unwrap();
    tx.create_session(&ses).await.unwrap();
    let shorter = c0
        .clone()
        .try_update(tx.clock(), s("CS 341"), s("Algorithms"), s("Fall 2026"), date(2026, 9, 1), date(2026, 12, 17))
        .unwrap();
    assert!(tx.save_course("edit", &c0, &shorter).await.unwrap_err().has_rule("CO3"));
    let ok = c0
        .clone()
        .try_update(tx.clock(), s("CS 341"), s("Algorithms"), s("Fall 2026"), date(2026, 9, 1), date(2026, 12, 18))
        .unwrap();
    tx.save_course("edit", &c0, &ok).await.unwrap();
}

#[tokio::test]
async fn rule_co4_instructors_outlive_the_course() {
    let t = store().await;
    let st = &t.store;
    let mut tx = st.write().await.unwrap();
    let prof = Contact::try_new(st.clock(), s("Dr. Hopper"), None, None).unwrap();
    tx.create(&prof).await.unwrap();
    let c0 = Course::try_new(st.clock(), s("CS 1"), s("Intro"), s("Fall 2026"), date(2026, 9, 1), date(2026, 12, 20))
        .unwrap()
        .set_instructors(st.clock(), vec![Ref::new(prof.meta.id)])
        .unwrap();
    tx.create_course(&c0).await.unwrap();
    tx.trash_course_with_children(c0.meta.id).await.unwrap();
    tx.purge::<Course>(c0.meta.id).await.unwrap();
    let still = Contact::get(tx.conn(), prof.meta.id).await.unwrap().unwrap();
    assert!(still.meta.is_active());
}

#[tokio::test]
async fn course_children_block_trash_until_trashed_together() {
    let t = store().await;
    let mut tx = t.store.write().await.unwrap();
    let c0 = course(&mut tx, "CS 341").await;
    let a = Assignment::try_new(tx.clock(), &c0, new_assignment(None)).unwrap();
    tx.create_assignment(&a).await.unwrap();
    assert!(tx.trash::<Course>(c0.meta.id).await.unwrap_err().has_rule("L5"));
    tx.trash_course_with_children(c0.meta.id).await.unwrap();
    assert!(AssignmentData::get(tx.conn(), a.data().meta.id).await.unwrap().unwrap().meta.trashed_at.is_some());
}

#[tokio::test]
async fn rule_ag1_original_due_immutable_in_db() {
    let t = store().await;
    let mut tx = t.store.write().await.unwrap();
    let c0 = course(&mut tx, "CS 341").await;
    let a = Assignment::try_new(tx.clock(), &c0, new_assignment(None)).unwrap();
    tx.create_assignment(&a).await.unwrap();
    let e = StoreError::from(
        sqlx::query("UPDATE assignments SET original_due = '2026-12-20T00:00:00'")
            .execute(tx.conn())
            .await
            .unwrap_err(),
    );
    assert!(e.has_rule("AG1"), "{e}");
}

#[tokio::test]
async fn rule_ag5_course_weights_at_most_100() {
    let t = store().await;
    let mut tx = t.store.write().await.unwrap();
    let c0 = course(&mut tx, "CS 341").await;
    let a = Assignment::try_new(tx.clock(), &c0, new_assignment(pct(60))).unwrap();
    tx.create_assignment(&a).await.unwrap();
    let b = Assignment::try_new(tx.clock(), &c0, new_assignment(pct(50))).unwrap();
    assert!(tx.create_assignment(&b).await.unwrap_err().has_rule("AG5"));
    let b = Assignment::try_new(tx.clock(), &c0, new_assignment(pct(40))).unwrap();
    tx.create_assignment(&b).await.unwrap();
    // trashing one frees its weight; restoring it while the space is taken is rejected
    let _: AssignmentData = tx.trash(b.data().meta.id).await.unwrap();
    let c = Assignment::try_new(tx.clock(), &c0, new_assignment(pct(40))).unwrap();
    tx.create_assignment(&c).await.unwrap();
    assert!(tx.restore_assignment(b.data().meta.id).await.unwrap_err().has_rule("AG5"));
}

#[tokio::test]
async fn rule_t10_task_course_matches_assignment_course() {
    let t = store().await;
    let mut tx = t.store.write().await.unwrap();
    let c1 = course(&mut tx, "CS 1").await;
    let c2 = course(&mut tx, "CS 2").await;
    let a = Assignment::try_new(tx.clock(), &c1, new_assignment(None)).unwrap();
    tx.create_assignment(&a).await.unwrap();
    let task = a.create_task(tx.clock(), s("Do PS"), dt("2026-12-14T20:00")).unwrap();
    tx.create_task(&task).await.unwrap();
    let loaded = TaskData::get(tx.conn(), task.data().meta.id).await.unwrap().unwrap();
    assert_eq!(&loaded, task.data());
    let wrong =
        task.clone().try_set_course(tx.clock(), Some(Ref::new(c2.meta.id)), Some(Ref::new(a.data().meta.id))).unwrap();
    assert!(tx.save_task("set_course", task.data(), wrong.data()).await.unwrap_err().has_rule("T10"));
    let e = StoreError::from(
        sqlx::query("UPDATE tasks SET course_id = ? WHERE id = ?")
            .bind(c2.meta.id.0)
            .bind(task.data().meta.id.0)
            .execute(tx.conn())
            .await
            .unwrap_err(),
    );
    assert!(e.has_rule("T10"), "{e}");
    let _ = TaskData::RECORD_TYPE;
}
