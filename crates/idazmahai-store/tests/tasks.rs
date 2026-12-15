//! Store tests for tasks: round trip, DB backstops for T-rules, L4, T6–T8, T13 via the store.

mod common;

use common::{s, store};
use idazmahai_core::primitives::Tag;
use idazmahai_core::tasks::{AnyTask, NewTask, Task, TaskData, TaskStatus};
use idazmahai_core::time::SpanVal;
use idazmahai_core::{Id, Ref};
use idazmahai_store::{Repo, Store, StoreError};
use jiff::ToSpan;

fn dt(x: &str) -> jiff::civil::DateTime {
    x.parse().unwrap()
}

async fn tag(st: &Store, name: &str) -> Tag {
    let t = Tag::try_new(st.clock(), s(name)).unwrap();
    let mut tx = st.write().await.unwrap();
    tx.create(&t).await.unwrap();
    tx.commit().await.unwrap();
    t
}

async fn task(st: &Store, n: NewTask) -> Task<idazmahai_core::tasks::Todo> {
    let t = Task::try_new(st.clock(), n).unwrap();
    let mut tx = st.write().await.unwrap();
    tx.create_task(&t).await.unwrap();
    tx.commit().await.unwrap();
    t
}

fn draft(title: &str) -> NewTask {
    NewTask::new(s(title), dt("2026-12-19T17:00"))
}

async fn load(st: &Store, id: Id) -> TaskData {
    TaskData::get(&mut st.read().await.unwrap(), id).await.unwrap().unwrap()
}

/// Raw SQL insert of a minimal Todo row; `extra` overrides columns via an UPDATE.
async fn raw_err(st: &Store, update: &str) -> StoreError {
    let id = st.clock().new_id();
    sqlx::query(
        "INSERT INTO tasks (id, created_at, updated_at, title, status, due_date, original_due_date, tz)
         VALUES (?, 0, 0, 'x', 'Todo', '2026-12-19T17:00:00', '2026-12-19T17:00:00', 'UTC')",
    )
    .bind(id.0)
    .execute(st.raw_writer())
    .await
    .unwrap();
    StoreError::from(
        sqlx::query(sqlx::AssertSqlSafe(update.to_string())).bind(id.0).execute(st.raw_writer()).await.unwrap_err(),
    )
}

#[tokio::test]
async fn task_round_trip_with_refs() {
    let t = store().await;
    let st = &t.store;
    let a = tag(st, "admin").await;
    let b = tag(st, "travel").await;
    let dep = task(st, draft("photos")).await;
    let mut n = draft("Renew passport");
    n.tags = vec![Ref::new(b.meta.id), Ref::new(a.meta.id)];
    n.depends_on = vec![Ref::new(dep.id())];
    n.description = Some(s("DS-82"));
    n.estimate = Some(SpanVal(90.minutes()));
    n.review_date = Some(jiff::civil::date(2026, 12, 16));
    n.available_from = Some(dt("2026-12-12T09:00"));
    let x = task(st, n).await;
    let got = load(st, x.id()).await;
    assert_eq!(&got, x.data());
    assert_eq!(got.tags[0].id, b.meta.id, "order preserved");
}

#[tokio::test]
async fn rule_t1_db_rejects_fields_not_matching_status() {
    let t = store().await;
    let e = raw_err(&t.store, "UPDATE tasks SET status = 'InProgress' WHERE id = ?").await;
    assert!(e.has_rule("T1"), "{e}");
}

#[tokio::test]
async fn rule_t2_db_rejects_completion_before_start() {
    let t = store().await;
    let e = raw_err(&t.store, "UPDATE tasks SET status = 'Done', started_at = 10, completed_at = 5 WHERE id = ?").await;
    assert!(e.has_rule("T2"), "{e}");
}

#[tokio::test]
async fn rule_t4_db_rejects_review_after_due() {
    let t = store().await;
    let e = raw_err(&t.store, "UPDATE tasks SET review_date = '2026-12-20' WHERE id = ?").await;
    assert!(e.has_rule("T4"), "{e}");
}

#[tokio::test]
async fn rule_t11_db_rejects_available_after_due() {
    let t = store().await;
    let e = raw_err(&t.store, "UPDATE tasks SET available_from = '2026-12-20T00:00:00' WHERE id = ?").await;
    assert!(e.has_rule("T11"), "{e}");
}

#[tokio::test]
async fn rule_t6_db_original_due_is_immutable() {
    let t = store().await;
    let e = raw_err(&t.store, "UPDATE tasks SET original_due_date = '2026-12-25T17:00:00' WHERE id = ?").await;
    assert!(e.has_rule("T6"), "{e}");
}

#[tokio::test]
async fn rule_t6_due_moves_keep_original_in_store() {
    let t = store().await;
    let st = &t.store;
    let x = task(st, draft("x")).await;
    let moved = x.clone().try_update_due_date(st.clock(), dt("2026-12-22T17:00")).unwrap();
    let mut tx = st.write().await.unwrap();
    tx.save_task("update_due_date", x.data(), moved.data()).await.unwrap();
    tx.commit().await.unwrap();
    let got = load(st, x.id()).await;
    assert_eq!(got.due_date, dt("2026-12-22T17:00"));
    assert_eq!(got.original_due_date, dt("2026-12-19T17:00"));
}

#[tokio::test]
async fn rule_t7_store_rejects_cycles_and_self_dependency() {
    let t = store().await;
    let st = &t.store;
    let a = task(st, draft("a")).await;
    let mut n = draft("b");
    n.depends_on = vec![Ref::new(a.id())];
    let b = task(st, n).await;
    // a → b closes the cycle a → b → a
    let mut tx = st.write().await.unwrap();
    let g = tx.task_graph().await.unwrap();
    let e = a.clone().try_set_dependencies(st.clock(), vec![Ref::new(b.id())], &g).unwrap_err();
    assert!(e.has_rule("T7"));
    // bypassing the core check, the store still refuses the cycle
    let mut cyc = a.data().clone();
    cyc.depends_on = vec![Ref::new(b.id())];
    let e = tx.save_task("set_dependencies", a.data(), &cyc).await.unwrap_err();
    assert!(e.has_rule("T7"), "{e}");
    drop(tx);
    let e = StoreError::from(
        sqlx::query("INSERT INTO task_depends_on VALUES (?, ?, 0)")
            .bind(a.id().0)
            .bind(a.id().0)
            .execute(st.raw_writer())
            .await
            .unwrap_err(),
    );
    assert!(e.has_rule("T7"), "{e}");
}

#[tokio::test]
async fn rule_t8_a_task_is_reopened_at_most_once() {
    let t = store().await;
    let st = &t.store;
    let x = task(st, draft("x")).await;
    let mut tx = st.write().await.unwrap();
    let started = tx.start_task(x.id()).await.unwrap();
    let AnyTask::InProgress(p) = started else { panic!() };
    let done = p.clone().try_complete(st.clock()).unwrap();
    tx.save_task("complete", p.data(), done.data()).await.unwrap();
    let r1 = done.reopen_as_new(st.clock(), dt("2026-12-30T10:00"), None).unwrap();
    tx.create_task(&r1).await.unwrap();
    let r2 = done.reopen_as_new(st.clock(), dt("2026-12-31T10:00"), None).unwrap();
    let e = tx.create_task(&r2).await.unwrap_err();
    assert!(e.has_rule("T8"), "{e}");
}

#[tokio::test]
async fn rule_t13_start_checks_stored_dependency_status() {
    let t = store().await;
    let st = &t.store;
    let dep = task(st, draft("dep")).await;
    let mut n = draft("main");
    n.depends_on = vec![Ref::new(dep.id())];
    let main = task(st, n).await;
    let mut tx = st.write().await.unwrap();
    let e = tx.start_task(main.id()).await.unwrap_err();
    assert!(e.has_rule("T13"), "{e}");
    let c = dep.try_cancel(st.clock()).unwrap();
    let before = load_tx(&mut tx, c.id()).await;
    tx.save_task("cancel", &before, c.data()).await.unwrap();
    assert!(tx.start_task(main.id()).await.is_ok());
    tx.commit().await.unwrap();
    assert_eq!(load(st, main.id()).await.status, TaskStatus::InProgress);
}

async fn load_tx(tx: &mut idazmahai_store::WriteTx<'_>, id: Id) -> TaskData {
    tx.load_task(id).await.unwrap().into_data()
}

#[tokio::test]
async fn rule_l4_task_refs_must_be_active() {
    let t = store().await;
    let st = &t.store;
    let a = tag(st, "a").await;
    let mut tx = st.write().await.unwrap();
    let _: Tag = tx.archive(a.meta.id).await.unwrap();
    let mut n = draft("x");
    n.tags = vec![Ref::new(a.meta.id)];
    let x = Task::try_new(st.clock(), n).unwrap();
    assert!(tx.create_task(&x).await.unwrap_err().has_rule("L4"));
    // an existing ref to a since-archived tag is kept on later saves
    drop(tx);
    let b = tag(st, "b").await;
    let mut n = draft("y");
    n.tags = vec![Ref::new(b.meta.id)];
    let y = task(st, n).await;
    let mut tx = st.write().await.unwrap();
    let _: Tag = tx.archive(b.meta.id).await.unwrap();
    let y2 = y.clone().try_update_title(st.clock(), s("y2")).unwrap();
    tx.save_task("update_title", y.data(), y2.data()).await.unwrap();
}

#[tokio::test]
async fn task_change_log_actions_and_vec_refs_cleared_on_purge() {
    let t = store().await;
    let st = &t.store;
    let a = tag(st, "a").await;
    let mut n = draft("x");
    n.tags = vec![Ref::new(a.meta.id)];
    let x = task(st, n).await;
    let mut tx = st.write().await.unwrap();
    tx.start_task(x.id()).await.unwrap();
    // purging the tag removes it from the task's tags (Vec ref → CASCADE)
    tx.purge::<Tag>(a.meta.id).await.unwrap();
    tx.commit().await.unwrap();
    assert!(load(st, x.id()).await.tags.is_empty());
    let actions: Vec<String> = sqlx::query_scalar("SELECT action FROM change_log WHERE record_id = ? ORDER BY seq")
        .bind(x.id().0)
        .fetch_all(st.raw_writer())
        .await
        .unwrap();
    assert_eq!(actions, ["create", "start"]);
}

#[tokio::test]
async fn trashed_task_status_is_recoverable_from_change_log() {
    // Analytics needs the stage a task was trashed in (design/02-db-schema.md §6.3).
    let t = store().await;
    let st = &t.store;
    let x = task(st, draft("x")).await;
    let mut tx = st.write().await.unwrap();
    tx.start_task(x.id()).await.unwrap();
    let _: TaskData = tx.trash(x.id()).await.unwrap();
    tx.commit().await.unwrap();
    let after: String = sqlx::query_scalar("SELECT after FROM change_log WHERE record_id = ? AND action = 'trash'")
        .bind(x.id().0)
        .fetch_one(st.raw_writer())
        .await
        .unwrap();
    assert!(after.contains("trashed_at"));
    assert_eq!(load(st, x.id()).await.status, TaskStatus::InProgress);
}

#[tokio::test]
async fn generic_create_and_save_refuse_types_with_module_rules() {
    // P-03: the generic calls would skip L4/T7/T8; they point at the typed method instead.
    let t = common::store().await;
    let st = &t.store;
    let task = idazmahai_core::tasks::Task::try_new(
        st.clock(),
        idazmahai_core::tasks::NewTask::new(common::s("t"), "2026-12-20T09:00".parse().unwrap()),
    )
    .unwrap();
    let mut tx = st.write().await.unwrap();
    let e = tx.create(task.data()).await.unwrap_err();
    assert!(e.to_string().contains("create_task"), "{e}");
    tx.create_task(&task).await.unwrap();
    let e = tx.save("edit", task.data(), task.data()).await.unwrap_err();
    assert!(e.to_string().contains("save_task"), "{e}");
}
