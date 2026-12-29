//! Recurrence in the store: SE1–SE5, G1–G4, skip/unskip, purge, stop, detach, edit_future.

use crate::common;

use common::{TestStore, store};
use idazmahai_core::Id;
use idazmahai_core::events::EventData;
use idazmahai_core::recurrence::*;
use idazmahai_core::tasks::{AnyTask, TaskData};
use idazmahai_core::time::SpanVal;
use idazmahai_store::{Repo, StoreError, WriteTx};
use jiff::ToSpan;
use jiff::civil::{Date, date};

fn new_series(target: SeriesTarget, pattern: Repeat, anchor: &str, end: SeriesEnd, mode: RepeatFrom) -> NewSeries {
    NewSeries {
        target,
        parent_id: None,
        template: serde_json::json!({ "title": "Water plants" }),
        offsets: Offsets { due: Some(SpanVal(2.hours())), ..Offsets::default() },
        pattern,
        anchor: anchor.parse().unwrap(),
        end,
        mode,
        horizon: Some(SpanVal(1.month())),
    }
}
fn mon_wed() -> Repeat {
    Repeat::Weekly { every_n_weeks: 1, days: vec![Day::Mon, Day::Wed] }
}
async fn occurrences(tx: &mut WriteTx<'_>, series: Id, table: &str) -> Vec<(String, bool)> {
    let sql = format!(
        "SELECT series_occurrence, trashed_at IS NOT NULL FROM {table} WHERE series_id = ? ORDER BY series_occurrence"
    );
    sqlx::query_as(sqlx::AssertSqlSafe(sql)).bind(series.0).fetch_all(tx.conn()).await.unwrap()
}
fn live(v: &[(String, bool)]) -> Vec<&str> {
    v.iter().filter(|(_, t)| !t).map(|(d, _)| d.as_str()).collect()
}
async fn weekly_tasks(t: &TestStore) -> (WriteTx<'_>, Series) {
    let mut tx = t.store.write().await.unwrap();
    let s = Series::try_new(
        t.store.clock(),
        new_series(SeriesTarget::Task, mon_wed(), "2026-12-14T09:00", SeriesEnd::Never, RepeatFrom::Schedule),
    )
    .unwrap();
    tx.create_series(&s).await.unwrap();
    (tx, s)
}

#[tokio::test]
async fn rule_g1_g2_g4_generate_window_once_and_log_it() {
    let t = store().await;
    let (mut tx, s) = weekly_tasks(&t).await;
    // window: today (Dec 11) + 1 month = Jan 11
    let got = occurrences(&mut tx, s.meta.id, "tasks").await;
    assert_eq!(
        live(&got),
        [
            "2026-12-14",
            "2026-12-16",
            "2026-12-21",
            "2026-12-23",
            "2026-12-28",
            "2026-12-30",
            "2027-01-04",
            "2027-01-06",
            "2027-01-11"
        ]
    );
    assert!(tx.generate_series(s.meta.id).await.unwrap().is_empty(), "G2: second run creates nothing");
    let id: uuid::Uuid = sqlx::query_scalar("SELECT id FROM tasks WHERE series_occurrence = '2026-12-16'")
        .fetch_one(tx.conn())
        .await
        .unwrap();
    let task = TaskData::get(tx.conn(), Id(id)).await.unwrap().unwrap();
    assert_eq!(task.due_date.to_string(), "2026-12-16T11:00:00");
    tx.commit().await.unwrap();
    let logged: i64 =
        sqlx::query_scalar("SELECT count(*) FROM change_log WHERE record_type = 'Task' AND action = 'generate'")
            .fetch_one(t.store.raw_writer())
            .await
            .unwrap();
    assert_eq!(logged, 9);
    // a week later only the new dates appear
    t.clock.advance(7.days());
    let mut tx = t.store.write().await.unwrap();
    let new = tx.generate_all().await.unwrap();
    assert_eq!(new.len(), 2); // Jan 13, Jan 18
}

#[tokio::test]
async fn rule_se1_se2_db_backstops() {
    let t = store().await;
    let id = t.store.clock().new_id();
    let e = StoreError::from(
        sqlx::query(
            "INSERT INTO series (id, created_at, updated_at, target, template, offsets, pattern, anchor, tz, end_kind, mode, horizon, generated_until)
             VALUES (?, 0, 0, 'Event', '{}', '{}', '{}', '2026-12-14T09:00:00', 'UTC', 'Never', 'Completion', 'P1M', '2026-12-13')",
        )
        .bind(id.0)
        .execute(t.store.raw_writer())
        .await
        .unwrap_err(),
    );
    assert!(e.has_rule("SE2"), "{e}");
    let e = StoreError::from(
        sqlx::query(
            "INSERT INTO series (id, created_at, updated_at, target, template, offsets, pattern, anchor, tz, end_kind, end_count, horizon, generated_until)
             VALUES (?, 0, 0, 'Task', '{}', '{}', '{}', '2026-12-14T09:00:00', 'UTC', 'Count', 0, 'P1M', '2026-12-13')",
        )
        .bind(id.0)
        .execute(t.store.raw_writer())
        .await
        .unwrap_err(),
    );
    assert!(e.has_rule("SE1"), "{e}");
}

#[tokio::test]
async fn rule_se3_one_instance_per_occurrence() {
    let t = store().await;
    let (mut tx, s) = weekly_tasks(&t).await;
    let dup = s.build_task(t.store.clock(), date(2026, 12, 14)).unwrap();
    let e = tx.create_task(&dup).await.unwrap_err();
    assert!(e.has_rule("SE3"), "{e}");
}

#[tokio::test]
async fn rule_se4_purged_instance_becomes_skipped_and_unskip_recreates() {
    let t = store().await;
    let (mut tx, s) = weekly_tasks(&t).await;
    let id: uuid::Uuid = sqlx::query_scalar("SELECT id FROM tasks WHERE series_occurrence = '2026-12-21'")
        .fetch_one(tx.conn())
        .await
        .unwrap();
    let _: TaskData = tx.trash(Id(id)).await.unwrap();
    tx.purge::<TaskData>(Id(id)).await.unwrap();
    let after = Series::get(tx.conn(), s.meta.id).await.unwrap().unwrap();
    assert_eq!(after.skipped, vec![date(2026, 12, 21)]);
    // skipping a future, not-yet-generated date
    tx.skip_occurrence(s.meta.id, date(2027, 2, 1)).await.unwrap();
    assert!(tx.skip_occurrence(s.meta.id, date(2026, 12, 16)).await.unwrap_err().has_rule("SE4"));
    // unskipping an already-passed date creates it now
    let back = tx.unskip_occurrence(s.meta.id, date(2026, 12, 21)).await.unwrap();
    assert!(back.is_some());
    assert!(live(&occurrences(&mut tx, s.meta.id, "tasks").await).contains(&"2026-12-21"));
}

#[tokio::test]
async fn rule_se5_template_must_build_a_valid_instance() {
    let t = store().await;
    let mut tx = t.store.write().await.unwrap();
    let mut n = new_series(SeriesTarget::Task, mon_wed(), "2026-12-14T09:00", SeriesEnd::Never, RepeatFrom::Schedule);
    n.template = serde_json::json!({ "title": "" });
    let s = Series::try_new(t.store.clock(), n).unwrap();
    assert!(tx.create_series(&s).await.unwrap_err().has_rule("SE5"));
    // a task series can't start in the past (T5 on the first instance)
    let past = Series::try_new(
        t.store.clock(),
        new_series(SeriesTarget::Task, mon_wed(), "2026-12-07T09:00", SeriesEnd::Never, RepeatFrom::Schedule),
    )
    .unwrap();
    assert!(tx.create_series(&past).await.unwrap_err().has_rule("T5"));
}

#[tokio::test]
async fn rule_g3_completion_mode_one_open_instance() {
    let t = store().await;
    let mut tx = t.store.write().await.unwrap();
    let s = Series::try_new(
        t.store.clock(),
        new_series(
            SeriesTarget::Task,
            Repeat::EveryNDays { n: 10 },
            "2026-12-14T09:00",
            SeriesEnd::Never,
            RepeatFrom::Completion,
        ),
    )
    .unwrap();
    let ids = tx.create_series(&s).await.unwrap();
    assert_eq!(ids.len(), 1);
    assert!(tx.generate_series(s.meta.id).await.unwrap().is_empty());
    t.clock.advance(4.days()); // Dec 15
    let AnyTask::InProgress(doing) = tx.start_task(ids[0]).await.unwrap() else { panic!() };
    let done = doing.clone().try_complete(t.store.clock()).unwrap();
    tx.save_task("complete", doing.data(), done.data()).await.unwrap();
    assert_eq!(live(&occurrences(&mut tx, s.meta.id, "tasks").await), ["2026-12-14", "2026-12-25"]);
}

#[tokio::test]
async fn stop_trashes_untouched_future_instances() {
    let t = store().await;
    let (mut tx, s) = weekly_tasks(&t).await;
    tx.stop_series(s.meta.id, date(2026, 12, 22)).await.unwrap();
    assert_eq!(live(&occurrences(&mut tx, s.meta.id, "tasks").await), ["2026-12-14", "2026-12-16", "2026-12-21"]);
    let after = Series::get(tx.conn(), s.meta.id).await.unwrap().unwrap();
    assert_eq!(after.end, SeriesEnd::Until(date(2026, 12, 21)));
    t.clock.advance(60.days());
    assert!(tx.generate_series(s.meta.id).await.unwrap().is_empty());
}

#[tokio::test]
async fn edit_future_moves_untouched_and_leaves_detached() {
    let t = store().await;
    let (mut tx, s) = weekly_tasks(&t).await;
    // detach Dec 23 by editing it on its own
    let id: uuid::Uuid = sqlx::query_scalar("SELECT id FROM tasks WHERE series_occurrence = '2026-12-23'")
        .fetch_one(tx.conn())
        .await
        .unwrap();
    let AnyTask::Todo(todo) = tx.load_task(Id(id)).await.unwrap() else { panic!() };
    let renamed = todo.clone().try_update_title(t.store.clock(), common::s("Water plants (balcony)")).unwrap();
    tx.save_task("edit", todo.data(), renamed.data()).await.unwrap();
    assert!(TaskData::get(tx.conn(), Id(id)).await.unwrap().unwrap().series.unwrap().detached);

    // from Dec 21: Mondays only, new title
    let new_id = tx
        .edit_future(
            s.meta.id,
            date(2026, 12, 21),
            serde_json::json!({ "title": "Water + feed plants" }),
            Offsets::default(),
            Repeat::Weekly { every_n_weeks: 1, days: vec![Day::Mon] },
        )
        .await
        .unwrap();
    let old = occurrences(&mut tx, s.meta.id, "tasks").await;
    assert_eq!(live(&old), ["2026-12-14", "2026-12-16", "2026-12-23"], "detached Dec 23 stays on the old series");
    let new = occurrences(&mut tx, new_id, "tasks").await;
    assert_eq!(live(&new), ["2026-12-21", "2026-12-28", "2027-01-04", "2027-01-11"]);
    let moved: uuid::Uuid =
        sqlx::query_scalar("SELECT id FROM tasks WHERE series_id = ? AND series_occurrence = '2026-12-21'")
            .bind(new_id.0)
            .fetch_one(tx.conn())
            .await
            .unwrap();
    let m = TaskData::get(tx.conn(), Id(moved)).await.unwrap().unwrap();
    assert_eq!(m.title.as_str(), "Water + feed plants");
    assert_eq!(m.due_date.to_string(), "2026-12-21T09:00:00");
    let trashed_wed: i64 =
        sqlx::query_scalar("SELECT count(*) FROM tasks WHERE series_id = ? AND trashed_at IS NOT NULL")
            .bind(s.meta.id.0)
            .fetch_one(tx.conn())
            .await
            .unwrap();
    assert_eq!(trashed_wed, 2, "Dec 30 and Jan 6 no longer match; detached Dec 23 is kept");
}

/// One edited on its own is the only one on its date after a change of the series.
#[tokio::test]
async fn edit_future_makes_no_second_copy_of_an_edited_one() {
    let t = store().await;
    let (mut tx, s) = weekly_tasks(&t).await;
    let id: uuid::Uuid = sqlx::query_scalar("SELECT id FROM tasks WHERE series_occurrence = '2026-12-23'")
        .fetch_one(tx.conn())
        .await
        .unwrap();
    let AnyTask::Todo(todo) = tx.load_task(Id(id)).await.unwrap() else { panic!() };
    let renamed = todo.clone().try_update_title(t.store.clock(), common::s("Water plants (balcony)")).unwrap();
    tx.save_task("edit", todo.data(), renamed.data()).await.unwrap();
    let template = serde_json::json!({ "title": "Water + feed plants" });
    tx.edit_future(s.meta.id, date(2026, 12, 21), template, Offsets::default(), s.pattern.clone()).await.unwrap();
    let on: i64 =
        sqlx::query_scalar("SELECT count(*) FROM tasks WHERE series_occurrence = '2026-12-23' AND trashed_at IS NULL")
            .fetch_one(tx.conn())
            .await
            .unwrap();
    assert_eq!(on, 1);
}

#[tokio::test]
async fn event_series_and_purged_series_leaves_standalone_instances() {
    let t = store().await;
    let mut tx = t.store.write().await.unwrap();
    let mut n = new_series(
        SeriesTarget::Event,
        Repeat::Weekdays,
        "2026-12-14T08:30",
        SeriesEnd::Count(5),
        RepeatFrom::Schedule,
    );
    n.template = serde_json::json!({ "title": "Standup" });
    n.offsets = Offsets { duration: Some(SpanVal(15.minutes())), ..Offsets::default() };
    let s = Series::try_new(t.store.clock(), n).unwrap();
    let ids = tx.create_series(&s).await.unwrap();
    assert_eq!(ids.len(), 5);
    let e = EventData::get(tx.conn(), ids[0]).await.unwrap().unwrap();
    assert_eq!(e.end.to_string(), "2026-12-14T08:45:00");
    tx.trash_series(s.meta.id).await.unwrap();
    tx.purge::<Series>(s.meta.id).await.unwrap();
    let e = EventData::get(tx.conn(), ids[4]).await.unwrap().unwrap();
    assert!(e.series.is_none(), "instances survive a purged series");
    let _: Date = e.start.date();
}
