//! Store tests for recipes: round trip, RE2, RE3/IN1 DB backstops, log_cooked.

use crate::common;

use common::{s, store};
use idazmahai_core::nutrition::{CookedLog, Ingredient, Recipe};
use idazmahai_store::{Repo, StoreError};
use rust_decimal::Decimal;
use std::str::FromStr;

fn recipe(st: &idazmahai_store::Store, title: &str) -> Recipe {
    let flour = Ingredient::new(s("flour"), Some(Decimal::from_str("200").unwrap()), Some(s("g")), false).unwrap();
    let salt = Ingredient::new(s("salt"), None, None, true).unwrap();
    Recipe::try_new(st.clock(), s(title), s("d"), 10, 15, 2, vec![flour, salt], vec![s("mix"), s("bake")]).unwrap()
}

#[tokio::test]
async fn recipe_round_trip_and_update() {
    let t = store().await;
    let st = &t.store;
    let r = recipe(st, "Bread");
    let mut tx = st.write().await.unwrap();
    tx.create_recipe(&r).await.unwrap();
    assert_eq!(Recipe::get(tx.conn(), r.meta.id).await.unwrap().unwrap(), r);
    let r2 = r.clone().try_remove_ingredient(st.clock(), 1).unwrap();
    tx.save_recipe("remove_ingredient", &r, &r2).await.unwrap();
    assert_eq!(Recipe::get(tx.conn(), r.meta.id).await.unwrap().unwrap().ingredients.len(), 1);
}

#[tokio::test]
async fn rule_re2_recipe_titles_unique() {
    let t = store().await;
    let st = &t.store;
    let mut tx = st.write().await.unwrap();
    tx.create_recipe(&recipe(st, "Bread")).await.unwrap();
    assert!(tx.create_recipe(&recipe(st, "bread")).await.unwrap_err().has_rule("RE2"));
}

#[tokio::test]
async fn rule_re3_in1_db_backstops() {
    let t = store().await;
    let st = &t.store;
    let r = recipe(st, "Bread");
    let mut tx = st.write().await.unwrap();
    tx.create_recipe(&r).await.unwrap();
    tx.commit().await.unwrap();
    let e = StoreError::from(
        sqlx::query("INSERT INTO recipe_ingredients VALUES (?, 9, 'FLOUR', NULL, NULL, 0)")
            .bind(r.meta.id.0)
            .execute(st.raw_writer())
            .await
            .unwrap_err(),
    );
    assert!(e.has_rule("RE3"), "{e}");
    let e = StoreError::from(
        sqlx::query("INSERT INTO recipe_ingredients VALUES (?, 9, 'sugar', NULL, 'g', 0)")
            .bind(r.meta.id.0)
            .execute(st.raw_writer())
            .await
            .unwrap_err(),
    );
    assert!(e.has_rule("IN1"), "{e}");
}

#[tokio::test]
async fn log_cooked_writes_only_a_change_log_row() {
    let t = store().await;
    let st = &t.store;
    let r = recipe(st, "Bread");
    let mut tx = st.write().await.unwrap();
    tx.create_recipe(&r).await.unwrap();
    let entry = CookedLog::new(st.clock(), "2026-12-11T12:00".parse().unwrap(), 2).unwrap();
    tx.log_cooked(r.meta.id, &entry).await.unwrap();
    tx.commit().await.unwrap();
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM change_log WHERE record_id = ? AND action = 'log_cooked'")
        .bind(r.meta.id.0)
        .fetch_one(st.raw_writer())
        .await
        .unwrap();
    assert_eq!(n, 1);
}
