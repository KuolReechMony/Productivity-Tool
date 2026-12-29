//! Integrations in the store: IG1, IG2, CD3, CD4, CD5, AC1, AC3, fetch jobs.

use crate::common;

use common::{s, store};
use idazmahai_core::integrations::*;
use idazmahai_core::settings::Module;
use idazmahai_core::time::{Clock, SignedDuration};
use idazmahai_core::{Id, Ref};
use idazmahai_store::integrations::{calls_since, default_credential, due_jobs};
use idazmahai_store::{Repo, StoreError, WriteTx};
use idazmahai_vault::{DataKey, KdfParams, Vault, reveal, seal_secret};
use jiff::ToSpan;
use secrecy::{ExposeSecret, SecretString};

const API_KEY: &str = "bbd_live_9f8e7d6c5b4a3210";

fn key(c: &dyn Clock) -> DataKey {
    Vault::with_params(KdfParams::INSECURE_FOR_TESTS)
        .setup(c, s("me"), &SecretString::from("correct horse".to_string()))
        .unwrap()
        .1
}
async fn integration(tx: &mut WriteTx<'_>, name: &str) -> Integration {
    let i = Integration::try_new(
        tx.clock(),
        Provider::BigBallsData,
        s(name),
        "https://api.example.com".parse().unwrap(),
        AuthScheme::ApiKeyHeader { header: s("x-api-key") },
    )
    .unwrap();
    tx.create_integration(&i).await.unwrap();
    i
}
async fn credential(tx: &mut WriteTx<'_>, i: &Integration, k: &DataKey, secret: &str) -> CredentialData {
    let sealed = seal_secret(k, &SecretString::from(secret.to_string())).unwrap();
    let c = Credential::try_new(tx.clock(), i, s("free tier"), CredentialKind::ApiKey, sealed, None).unwrap();
    tx.create_credential(&c).await.unwrap()
}
fn call(c: &dyn Clock, i: &Integration, cred: Option<Id>, ms: u32, status: Option<u16>) -> ApiCall {
    ApiCall {
        id: c.new_id(),
        at: c.now(),
        integration_id: Ref::new(i.meta.id),
        credential_id: cred.map(Ref::new),
        job: s("soccer.live_poll"),
        method: s("GET"),
        endpoint: s("/v1/matches/live"),
        status,
        latency_ms: ms,
        response_bytes: 1000,
        records_changed: 1,
        rate_remaining: Some(99),
        error: None,
    }
}

#[tokio::test]
async fn rule_ig1_names_unique() {
    let t = store().await;
    let mut tx = t.store.write().await.unwrap();
    integration(&mut tx, "BigBallsData").await;
    let dup = Integration::try_new(
        tx.clock(),
        Provider::Custom,
        s("bigballsdata"),
        "https://x.example".parse().unwrap(),
        AuthScheme::None,
    )
    .unwrap();
    assert!(tx.create_integration(&dup).await.unwrap_err().has_rule("IG1"));
}

#[tokio::test]
async fn rule_ig2_enable_and_revoke_last_credential_disables() {
    let t = store().await;
    let mut tx = t.store.write().await.unwrap();
    let k = key(t.store.clock());
    let i = integration(&mut tx, "BigBallsData").await;
    assert!(tx.enable_integration(i.meta.id).await.unwrap_err().has_rule("IG2"));
    let cred = credential(&mut tx, &i, &k, API_KEY).await;
    assert!(cred.is_default, "the first credential becomes the default");
    assert!(tx.enable_integration(i.meta.id).await.unwrap().enabled);
    tx.revoke_credential(cred.meta.id).await.unwrap();
    assert!(!Integration::get(tx.conn(), i.meta.id).await.unwrap().unwrap().enabled);
}

#[tokio::test]
async fn rule_cd3_one_default_and_rotation() {
    let t = store().await;
    let mut tx = t.store.write().await.unwrap();
    let k = key(t.store.clock());
    let i = integration(&mut tx, "BigBallsData").await;
    let a = credential(&mut tx, &i, &k, API_KEY).await;
    let b = credential(&mut tx, &i, &k, "bbd_live_0000000000001111").await;
    assert!(!b.is_default);
    let mut both = b.clone();
    both.is_default = true;
    let e = tx.save_credential("edit", &b, &both).await.unwrap_err();
    assert!(e.has_rule("CD3"), "{e}");
    tx.set_default_credential(b.meta.id).await.unwrap();
    let now = t.store.clock().now();
    assert_eq!(default_credential(tx.conn(), i.meta.id, now).await.unwrap().unwrap().meta.id, b.meta.id);
    // revoking the default promotes the other active one
    tx.revoke_credential(b.meta.id).await.unwrap();
    assert_eq!(default_credential(tx.conn(), i.meta.id, now).await.unwrap().unwrap().meta.id, a.meta.id);
    // the stored secret decrypts back
    let loaded = CredentialData::get(tx.conn(), a.meta.id).await.unwrap().unwrap();
    assert_eq!(reveal(&k, &loaded).unwrap().expose_secret(), API_KEY);
    assert_eq!(loaded.fingerprint.as_str(), "…3210");
}

#[tokio::test]
async fn rule_cd4_change_log_has_fingerprint_only() {
    let t = store().await;
    let mut tx = t.store.write().await.unwrap();
    let k = key(t.store.clock());
    let i = integration(&mut tx, "BigBallsData").await;
    let cred = credential(&mut tx, &i, &k, API_KEY).await;
    let AnyCredential::Active(c) = tx.load_credential(cred.meta.id).await.unwrap() else { panic!() };
    let rotated = c
        .clone()
        .try_rotate(t.store.clock(), seal_secret(&k, &SecretString::from("bbd_live_rotated_5678".to_string())).unwrap())
        .unwrap();
    tx.save_credential("rotate", c.data(), rotated.data()).await.unwrap();
    tx.log_reveal(cred.meta.id).await.unwrap();
    tx.commit().await.unwrap();
    let rows: Vec<(String, Option<String>, Option<String>)> =
        sqlx::query_as("SELECT action, before, after FROM change_log WHERE record_type = 'Credential'")
            .fetch_all(t.store.raw_writer())
            .await
            .unwrap();
    let actions: Vec<&str> = rows.iter().map(|r| r.0.as_str()).collect();
    assert_eq!(actions, ["create", "rotate", "revealed"]);
    let all: String = rows.iter().map(|r| format!("{:?}{:?}", r.1, r.2)).collect();
    assert!(all.contains("…3210") && all.contains("…5678"), "{all}");
    for secret in [API_KEY, "bbd_live_rotated_5678", "ciphertext\":["] {
        assert!(!all.contains(secret), "leak: {secret} in {all}");
    }
}

#[tokio::test]
async fn rule_cd5_purge_overwrites_ciphertext() {
    let t = store().await;
    let mut tx = t.store.write().await.unwrap();
    let k = key(t.store.clock());
    let i = integration(&mut tx, "BigBallsData").await;
    let cred = credential(&mut tx, &i, &k, API_KEY).await;
    let secure: i64 = sqlx::query_scalar("PRAGMA secure_delete").fetch_one(tx.conn()).await.unwrap();
    assert_eq!(secure, 1);
    // capture what the row holds right before the DELETE
    sqlx::query("CREATE TEMP TABLE seen (ct BLOB)").execute(tx.conn()).await.unwrap();
    sqlx::query("CREATE TEMP TRIGGER peek BEFORE DELETE ON credentials BEGIN INSERT INTO seen VALUES (OLD.secret_ciphertext); END")
        .execute(tx.conn())
        .await
        .unwrap();
    tx.revoke_credential(cred.meta.id).await.unwrap();
    let _: CredentialData = tx.trash(cred.meta.id).await.unwrap();
    tx.purge::<CredentialData>(cred.meta.id).await.unwrap();
    let ct: Vec<u8> = sqlx::query_scalar("SELECT ct FROM seen").fetch_one(tx.conn()).await.unwrap();
    assert!(!ct.is_empty() && ct.iter().all(|b| *b == 0));
}

#[tokio::test]
async fn rule_ac1_api_calls_append_only() {
    let t = store().await;
    let mut tx = t.store.write().await.unwrap();
    let i = integration(&mut tx, "BigBallsData").await;
    let c = call(t.store.clock(), &i, None, 100, Some(200));
    tx.record_api_call(&c).await.unwrap();
    let e = StoreError::from(sqlx::query("UPDATE api_calls SET status = 500").execute(tx.conn()).await.unwrap_err());
    assert!(e.has_rule("AC1"), "{e}");
    let e = StoreError::from(sqlx::query("DELETE FROM api_calls").execute(tx.conn()).await.unwrap_err());
    assert!(e.has_rule("AC1"), "{e}");
    let mut bad = call(t.store.clock(), &i, None, 100, Some(200));
    bad.endpoint = s("/v1/x?key=abc");
    assert!(tx.record_api_call(&bad).await.unwrap_err().has_rule("AC2"));
}

#[tokio::test]
async fn rule_ac3_prune_rolls_up_daily() {
    let t = store().await;
    let mut tx = t.store.write().await.unwrap();
    let k = key(t.store.clock());
    let i = integration(&mut tx, "BigBallsData").await;
    let cred = credential(&mut tx, &i, &k, API_KEY).await;
    for (ms, st) in [(100, Some(200)), (300, Some(200)), (200, None), (900, Some(500))] {
        tx.record_api_call(&call(t.store.clock(), &i, Some(cred.meta.id), ms, st)).await.unwrap();
    }
    let since = t.store.clock().now() - SignedDuration::from_hours(1);
    assert_eq!(calls_since(tx.conn(), i.meta.id, since).await.unwrap(), 4);
    let used = CredentialData::get(tx.conn(), cred.meta.id).await.unwrap().unwrap();
    assert!(used.last_used_at.is_some());
    tx.commit().await.unwrap();
    t.clock.advance(91.days());
    let mut tx = t.store.write().await.unwrap();
    let cutoff = t.store.clock().now() - SignedDuration::from_hours(90 * 24);
    assert_eq!(tx.prune_api_calls(cutoff).await.unwrap(), 4);
    let (calls, errors, p50, p95): (i64, i64, i64, i64) =
        sqlx::query_as("SELECT calls, errors, p50_ms, p95_ms FROM api_call_daily").fetch_one(tx.conn()).await.unwrap();
    assert_eq!((calls, errors, p50, p95), (4, 2, 200, 900));
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM api_calls").fetch_one(tx.conn()).await.unwrap();
    assert_eq!(left, 0);
}

#[tokio::test]
async fn fetch_jobs_due_and_rescheduled() {
    let t = store().await;
    let mut tx = t.store.write().await.unwrap();
    let i = integration(&mut tx, "BigBallsData").await;
    let j = FetchJob::try_new(
        tx.clock(),
        s("soccer.fixtures"),
        &i,
        Module::Feeds,
        JobTrigger::Every { every: idazmahai_core::time::SpanVal(6.hours()) },
    )
    .unwrap();
    tx.create_fetch_job(&j).await.unwrap();
    assert_eq!(FetchJob::get(tx.conn(), j.meta.id).await.unwrap().unwrap(), j);
    assert!(due_jobs(tx.conn(), t.store.clock().now()).await.unwrap().is_empty());
    tx.commit().await.unwrap();
    t.clock.advance(7.hours());
    let mut tx = t.store.write().await.unwrap();
    let due = due_jobs(tx.conn(), t.store.clock().now()).await.unwrap();
    assert_eq!(due.len(), 1);
    let after = tx.record_job_run(j.meta.id, false, s("timeout"), &[]).await.unwrap();
    assert_eq!(after.next_run_at, Some(t.store.clock().now() + SignedDuration::from_mins(1)));
    assert!(due_jobs(tx.conn(), t.store.clock().now()).await.unwrap().is_empty());
}
