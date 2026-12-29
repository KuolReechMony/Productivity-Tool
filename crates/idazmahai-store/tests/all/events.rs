//! Store tests for events: round trip, DB backstops for E1–E3, L4 on location.

use crate::common;

use common::{s, store};
use idazmahai_core::Ref;
use idazmahai_core::events::{AnyEvent, Event, EventData, NewEvent};
use idazmahai_core::primitives::{Location, Tag};
use idazmahai_store::{Repo, StoreError};
use jiff::ToSpan;

fn dt(x: &str) -> jiff::civil::DateTime {
    x.parse().unwrap()
}

#[tokio::test]
async fn event_round_trip_and_transitions() {
    let t = store().await;
    let st = &t.store;
    let loc = Location::try_new(st.clock(), s("Office"), s("1 Loop"), None, None).unwrap();
    let tag = Tag::try_new(st.clock(), s("work")).unwrap();
    let mut tx = st.write().await.unwrap();
    tx.create(&loc).await.unwrap();
    tx.create(&tag).await.unwrap();
    let mut n = NewEvent::new(s("1:1"), dt("2026-12-11T16:00"), dt("2026-12-11T17:00"));
    n.location = Some(Ref::new(loc.meta.id));
    n.tags = vec![Ref::new(tag.meta.id)];
    let e = Event::try_new(st.clock(), n).unwrap();
    tx.create_event(e.data()).await.unwrap();
    tx.commit().await.unwrap();
    let got = EventData::get(&mut st.read().await.unwrap(), e.data().meta.id).await.unwrap().unwrap();
    assert_eq!(&got, e.data());

    t.clock.advance(4.hours());
    let mut tx = st.write().await.unwrap();
    let p = tx.load_event(got.meta.id).await.unwrap().into_planned("mark_attended").unwrap();
    let a = p.clone().try_mark_attended(st.clock()).unwrap();
    tx.save_event("mark_attended", p.data(), a.data()).await.unwrap();
    tx.commit().await.unwrap();
    let mut tx = st.write().await.unwrap();
    assert!(matches!(tx.load_event(got.meta.id).await.unwrap(), AnyEvent::Planned(e) if e.data().attended));
}

async fn raw_err(st: &idazmahai_store::Store, update: &str) -> StoreError {
    let id = st.clock().new_id();
    sqlx::query(
        r#"INSERT INTO events (id, created_at, updated_at, title, status, start, "end", tz)
           VALUES (?, 0, 0, 'x', 'Planned', '2026-12-11T16:00:00', '2026-12-11T17:00:00', 'UTC')"#,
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
async fn rule_e1_db_rejects_end_before_start() {
    let t = store().await;
    assert!(raw_err(&t.store, r#"UPDATE events SET "end" = '2026-12-11T15:00:00' WHERE id = ?"#).await.has_rule("E1"));
}

#[tokio::test]
async fn rule_e2_db_rejects_attended_cancelled_event() {
    let t = store().await;
    let e =
        raw_err(&t.store, "UPDATE events SET status = 'Cancelled', cancelled_at = 1, attended = 1 WHERE id = ?").await;
    assert!(e.has_rule("E2"), "{e}");
}

#[tokio::test]
async fn rule_e3_db_rejects_cancelled_without_time() {
    let t = store().await;
    assert!(raw_err(&t.store, "UPDATE events SET status = 'Cancelled' WHERE id = ?").await.has_rule("E3"));
}

#[tokio::test]
async fn rule_l4_event_location_must_be_active() {
    let t = store().await;
    let st = &t.store;
    let loc = Location::try_new(st.clock(), s("Old"), s("2 Elm"), None, None).unwrap();
    let mut tx = st.write().await.unwrap();
    tx.create(&loc).await.unwrap();
    let _: Location = tx.trash(loc.meta.id).await.unwrap();
    let mut n = NewEvent::new(s("x"), dt("2026-12-12T10:00"), dt("2026-12-12T11:00"));
    n.location = Some(Ref::new(loc.meta.id));
    let e = Event::try_new(st.clock(), n).unwrap();
    assert!(tx.create_event(e.data()).await.unwrap_err().has_rule("L4"));
}
