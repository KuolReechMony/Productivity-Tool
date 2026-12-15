//! Settings, modes and UI state against the real schema.

mod common;

use common::{s, store};
use idazmahai_core::Record;
use idazmahai_core::settings::{Mode, Module, UserSettings};
use idazmahai_core::tasks::TzName;
use idazmahai_core::types::Availability;
use idazmahai_store::settings::{active_mode, list_modes, load_settings, ui_state};
use idazmahai_store::{Repo, StoreError};
use serde::{Deserialize, Serialize};

fn tz() -> TzName {
    TzName::parse("America/Chicago").unwrap()
}
fn hours() -> Availability {
    Availability::parse("Mo-Fr 09:00-17:00").unwrap()
}

async fn log_rows(st: &idazmahai_store::store::Store, rt: &str) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM change_log WHERE record_type = ?")
        .bind(rt)
        .fetch_one(st.raw_writer())
        .await
        .unwrap()
}

#[tokio::test]
async fn bootstrap_creates_settings_and_default_modes_once() {
    let t = store().await;
    let st = &t.store;
    let mut tx = st.write().await.unwrap();
    let a = tx.bootstrap(tz(), hours()).await.unwrap();
    let b = tx.bootstrap(TzName::parse("UTC").unwrap(), hours()).await.unwrap();
    assert_eq!(a, b);
    assert_eq!(load_settings(tx.conn()).await.unwrap().unwrap(), a);
    let modes = list_modes(tx.conn()).await.unwrap();
    assert_eq!(
        modes.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(),
        ["Work", "Study", "Personal", "Entertainment"]
    );
    assert_eq!(active_mode(tx.conn()).await.unwrap().unwrap().name.as_str(), "Work");
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn rule_us1_app_started_at_immutable_in_db() {
    let t = store().await;
    let st = &t.store;
    let mut tx = st.write().await.unwrap();
    tx.bootstrap(tz(), hours()).await.unwrap();
    tx.commit().await.unwrap();
    let e = StoreError::from(
        sqlx::query("UPDATE user_settings SET app_started_at = app_started_at - 1")
            .execute(st.raw_writer())
            .await
            .unwrap_err(),
    );
    assert!(e.has_rule("US1"), "{e}");
}

#[tokio::test]
async fn rule_us2_overrides_round_trip_and_db_requires_a_field() {
    let t = store().await;
    let st = &t.store;
    let mut tx = st.write().await.unwrap();
    let s0 = tx.bootstrap(tz(), hours()).await.unwrap();
    let now = st.clock().now();
    let o = idazmahai_core::settings::SettingsOverride {
        period: idazmahai_core::types::Range::new(now, now + jiff::SignedDuration::from_hours(48)).unwrap(),
        home_tz: Some(TzName::parse("Europe/London").unwrap()),
        active_hours: None,
    };
    let s1 = s0.clone().try_add_override(st.clock(), o).unwrap();
    tx.save_settings("add_override", &s0, &s1).await.unwrap();
    assert_eq!(UserSettings::get(tx.conn(), s1.meta.id).await.unwrap().unwrap(), s1);
    let e = StoreError::from(
        sqlx::query("UPDATE settings_overrides SET home_tz = NULL").execute(tx.conn()).await.unwrap_err(),
    );
    assert!(e.has_rule("US2"), "{e}");
}

#[tokio::test]
async fn rule_us3_settings_cannot_be_trashed_or_purged() {
    let t = store().await;
    let st = &t.store;
    let mut tx = st.write().await.unwrap();
    let s0 = tx.bootstrap(tz(), hours()).await.unwrap();
    assert!(tx.trash::<UserSettings>(s0.meta.id).await.unwrap_err().has_rule("US3"));
    assert!(tx.archive::<UserSettings>(s0.meta.id).await.unwrap_err().has_rule("US3"));
    assert!(tx.purge::<UserSettings>(s0.meta.id).await.unwrap_err().has_rule("US3"));
}

#[tokio::test]
async fn rule_md1_exactly_one_active_mode() {
    let t = store().await;
    let st = &t.store;
    let mut tx = st.write().await.unwrap();
    tx.bootstrap(tz(), hours()).await.unwrap();
    let modes = list_modes(tx.conn()).await.unwrap();
    let study = tx.activate_mode(modes[1].meta.id).await.unwrap();
    assert!(study.is_active);
    let active: i64 =
        sqlx::query_scalar("SELECT count(*) FROM modes WHERE is_active = 1").fetch_one(tx.conn()).await.unwrap();
    assert_eq!(active, 1);
    // the active mode can't be trashed or purged
    assert!(tx.trash::<Mode>(study.meta.id).await.unwrap_err().has_rule("MD1"));
    assert!(tx.purge::<Mode>(study.meta.id).await.unwrap_err().has_rule("MD1"));
    // is_active only changes through activate_mode
    let mut flipped = modes[2].clone();
    flipped.is_active = true;
    assert!(tx.save_mode("edit", &modes[2], &flipped).await.unwrap_err().has_rule("MD1"));
    // a second active row is rejected by the index
    let e = StoreError::from(sqlx::query("UPDATE modes SET is_active = 1").execute(tx.conn()).await.unwrap_err());
    assert!(e.has_rule("MD1"), "{e}");
    // a trashed mode can't be activated
    tx.trash::<Mode>(modes[3].meta.id).await.unwrap();
    assert!(tx.activate_mode(modes[3].meta.id).await.unwrap_err().has_rule("L3"));
    // switches are logged: 3 bootstrap-era creates aside, there are activate/deactivate rows
    tx.commit().await.unwrap();
    let switches: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM change_log WHERE record_type = 'Mode' AND action IN ('activate', 'deactivate')",
    )
    .fetch_one(st.raw_writer())
    .await
    .unwrap();
    let rows: Vec<(String, String)> =
        sqlx::query_as("SELECT action, coalesce(after, '') FROM change_log WHERE record_type = 'Mode'")
            .fetch_all(st.raw_writer())
            .await
            .unwrap();
    assert_eq!(switches, 3, "{rows:?}");
}

#[tokio::test]
async fn rule_md3_mode_names_unique() {
    let t = store().await;
    let st = &t.store;
    let mut tx = st.write().await.unwrap();
    tx.bootstrap(tz(), hours()).await.unwrap();
    let dup = Mode::try_new(st.clock(), s("work"), vec![Module::Account], 9).unwrap();
    assert!(tx.create_mode(&dup).await.unwrap_err().has_rule("MD3"));
    let ok = Mode::try_new(st.clock(), s("Travel"), vec![Module::Events, Module::Account], 9).unwrap();
    tx.create_mode(&ok).await.unwrap();
    assert_eq!(Mode::get(tx.conn(), ok.meta.id).await.unwrap().unwrap(), ok);
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct View {
    module: String,
    row: u32,
}

#[tokio::test]
async fn ui_state_round_trips_and_is_not_logged() {
    let t = store().await;
    let st = &t.store;
    let before = log_rows(st, "UiState").await + log_rows(st, "ui_state").await;
    let mut tx = st.write().await.unwrap();
    assert_eq!(ui_state::<View>(tx.conn()).await.unwrap(), None);
    tx.set_ui_state(&View { module: "Tasks".into(), row: 3 }).await.unwrap();
    tx.set_ui_state(&View { module: "Finance".into(), row: 1 }).await.unwrap();
    tx.commit().await.unwrap();
    let mut r = st.read().await.unwrap();
    assert_eq!(ui_state::<View>(&mut r).await.unwrap(), Some(View { module: "Finance".into(), row: 1 }));
    let total: i64 = sqlx::query_scalar("SELECT count(*) FROM change_log").fetch_one(st.raw_writer()).await.unwrap();
    assert_eq!(total, before);
    let _ = UserSettings::RECORD_TYPE;
}

#[tokio::test]
async fn rejected_purge_keeps_history_and_guard() {
    let t = store().await;
    let st = &t.store;
    let mut tx = st.write().await.unwrap();
    let s0 = tx.bootstrap(tz(), hours()).await.unwrap();
    tx.commit().await.unwrap();
    let before = log_rows(st, "UserSettings").await;
    assert!(before >= 1);
    let mut tx = st.write().await.unwrap();
    assert!(tx.purge::<UserSettings>(s0.meta.id).await.unwrap_err().has_rule("US3"));
    let guard: i64 = sqlx::query_scalar("SELECT active FROM _purge_guard").fetch_one(tx.conn()).await.unwrap();
    assert_eq!(guard, 0);
    tx.commit().await.unwrap();
    assert_eq!(log_rows(st, "UserSettings").await, before);
}
