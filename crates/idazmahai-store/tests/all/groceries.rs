//! Store tests for food that is bought: round trip, GR2, and the database's own GR1 and GR3.

use crate::common;

use common::{s, store};
use idazmahai_core::nutrition::Grocery;
use idazmahai_store::{Repo, Store, StoreError};
use rust_decimal::Decimal;

fn bread(st: &Store, title: &str) -> Grocery {
    Grocery::try_new(st.clock(), s(title), Decimal::ONE, Some(s("loaf")), 10).unwrap()
}

#[tokio::test]
async fn groceries_keep_their_purchases() {
    let t = store().await;
    let st = &t.store;
    let new = bread(st, "Bread");
    let mut tx = st.write().await.unwrap();
    tx.create_grocery(&new).await.unwrap();
    assert_eq!(Grocery::get(tx.conn(), new.meta.id).await.unwrap().unwrap(), new);
    let day = st.clock().today().checked_add(jiff::Span::new().days(5)).unwrap();
    let bought = new.clone().try_buy(st.clock(), Some(day)).unwrap().try_buy(st.clock(), None).unwrap();
    let bought = bought.try_use_up(st.clock()).unwrap();
    tx.save_grocery("buy", &new, &bought).await.unwrap();
    assert_eq!(Grocery::get(tx.conn(), new.meta.id).await.unwrap().unwrap(), bought);
}

#[tokio::test]
async fn rule_gr2_grocery_titles_unique() {
    let t = store().await;
    let st = &t.store;
    let mut tx = st.write().await.unwrap();
    tx.create_grocery(&bread(st, "Bread")).await.unwrap();
    assert!(tx.create_grocery(&bread(st, "Milk")).await.is_ok());
    assert!(tx.create_grocery(&bread(st, "bread")).await.unwrap_err().has_rule("GR2"));
}

#[tokio::test]
async fn rule_gr1_gr3_db_backstops() {
    let t = store().await;
    let st = &t.store;
    let g = bread(st, "Bread");
    let mut tx = st.write().await.unwrap();
    tx.create_grocery(&g).await.unwrap();
    tx.commit().await.unwrap();
    for (values, rule) in [
        ("'2026-12-11', NULL, NULL, '0', NULL, 1", "GR1"),
        ("'2026-12-11', NULL, NULL, '1', NULL, 0", "GR1"),
        ("'2026-12-11', '2026-12-10', NULL, '1', NULL, 1", "GR3"),
        ("'2026-12-11', NULL, '2026-12-10', '1', NULL, 1", "GR3"),
    ] {
        let sql = format!("INSERT INTO grocery_purchases VALUES (?, 0, {values})");
        let e = sqlx::query(sqlx::AssertSqlSafe(sql)).bind(g.meta.id.0).execute(st.raw_writer()).await.unwrap_err();
        let e = StoreError::from(e);
        assert!(e.has_rule(rule), "{values}: {e}");
    }
}

/// Migration 20 was in the app a little earlier than 19.
#[tokio::test]
async fn a_database_that_skipped_the_migration_gets_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.db");
    let clock: std::sync::Arc<dyn idazmahai_core::Clock> =
        std::sync::Arc::new(idazmahai_core::time::FakeClock::at("2026-12-11T14:00:00", "UTC"));
    let st = Store::open(&path, clock.clone()).await.unwrap();
    for sql in [
        "DROP TABLE grocery_tags",
        "DROP TABLE grocery_purchases",
        "DROP TABLE groceries",
        "DELETE FROM _sqlx_migrations WHERE version = 19",
    ] {
        sqlx::query(sql).execute(st.raw_writer()).await.unwrap();
    }
    st.raw_writer().close().await;
    drop(st);
    let st = Store::open(&path, clock).await.unwrap();
    let mut tx = st.write().await.unwrap();
    tx.create_grocery(&bread(&st, "Bread")).await.unwrap();
}
