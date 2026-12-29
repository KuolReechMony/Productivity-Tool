//! Account storage: AU1 singleton, persisted lockout, and no secret in the change log.

use crate::common;

use common::{s, store};
use idazmahai_core::auth::AuthConfig;
use idazmahai_store::Repo;
use idazmahai_store::auth::load_auth;
use idazmahai_vault::{KdfParams, Vault};
use secrecy::{ExposeSecret, SecretString};
use totp_rs::{Algorithm, Secret, TOTP};

const PW: &str = "correct horse battery staple";

fn v() -> Vault {
    Vault::with_params(KdfParams::INSECURE_FOR_TESTS)
}
fn pw(x: &str) -> SecretString {
    SecretString::from(x.to_string())
}
fn code(b32: &str, now: jiff::Timestamp) -> String {
    TOTP::new(Algorithm::SHA1, 6, 0, 30, Secret::Encoded(b32.into()).to_bytes().unwrap(), None, "x".into())
        .unwrap()
        .generate(now.as_second() as u64)
}

#[tokio::test]
async fn auth_round_trip_with_totp() {
    let t = store().await;
    let st = &t.store;
    let (mut a, k, _) = v().setup(st.clock(), s("kuol"), &pw(PW)).unwrap();
    let mut tx = st.write().await.unwrap();
    tx.create_auth(&a).await.unwrap();
    assert_eq!(load_auth(tx.conn()).await.unwrap().unwrap(), a);
    let before = a.clone();
    let e = v().begin_totp_enrollment(&a, &k).unwrap();
    let b32 = e.base32.expose_secret().to_string();
    v().confirm_totp(&mut a, st.clock(), &k, &e, &code(&b32, st.clock().now())).unwrap();
    tx.save_auth("enable_totp", &before, &a).await.unwrap();
    let loaded = AuthConfig::get(tx.conn(), a.meta.id).await.unwrap().unwrap();
    assert_eq!(loaded, a);
    // the stored record still unlocks: recovery code path, with the loaded hashes
    let mut l = loaded.clone();
    v().unlock(&mut l, st.clock(), &pw(PW), Some("zzzzz-zzzzz")).unwrap_err();
    tx.save_auth("unlock_failed", &loaded, &l).await.unwrap();
    assert_eq!(load_auth(tx.conn()).await.unwrap().unwrap().failed_attempts, 1);
}

#[tokio::test]
async fn rule_au1_single_account_never_trashed_or_purged() {
    let t = store().await;
    let st = &t.store;
    let (a, _, _) = v().setup(st.clock(), s("kuol"), &pw(PW)).unwrap();
    let (b, _, _) = v().setup(st.clock(), s("other"), &pw(PW)).unwrap();
    let mut tx = st.write().await.unwrap();
    tx.create_auth(&a).await.unwrap();
    assert!(tx.create_auth(&b).await.unwrap_err().has_rule("AU1"));
    assert!(tx.trash::<AuthConfig>(a.meta.id).await.unwrap_err().has_rule("AU1"));
    assert!(tx.archive::<AuthConfig>(a.meta.id).await.unwrap_err().has_rule("AU1"));
    assert!(tx.purge::<AuthConfig>(a.meta.id).await.unwrap_err().has_rule("AU1"));
}

#[tokio::test]
async fn rule_au3_lockout_survives_restart() {
    let t = store().await;
    let st = &t.store;
    let (a, _, _) = v().setup(st.clock(), s("kuol"), &pw(PW)).unwrap();
    let mut tx = st.write().await.unwrap();
    tx.create_auth(&a).await.unwrap();
    for _ in 0..5 {
        let before = load_auth(tx.conn()).await.unwrap().unwrap();
        let mut after = before.clone();
        v().unlock(&mut after, st.clock(), &pw("x"), None).unwrap_err();
        tx.save_auth("unlock_failed", &before, &after).await.unwrap();
    }
    tx.commit().await.unwrap();
    let mut r = st.read().await.unwrap();
    let mut a = load_auth(&mut r).await.unwrap().unwrap();
    assert!(v().unlock(&mut a, st.clock(), &pw(PW), None).unwrap_err().has_rule("AU3"));
}

#[tokio::test]
async fn no_secret_reaches_the_change_log() {
    let t = store().await;
    let st = &t.store;
    let (mut a, k, _) = v().setup(st.clock(), s("kuol"), &pw(PW)).unwrap();
    let mut tx = st.write().await.unwrap();
    tx.create_auth(&a).await.unwrap();
    let before = a.clone();
    let e = v().begin_totp_enrollment(&a, &k).unwrap();
    let b32 = e.base32.expose_secret().to_string();
    let codes = v().confirm_totp(&mut a, st.clock(), &k, &e, &code(&b32, st.clock().now())).unwrap();
    tx.save_auth("enable_totp", &before, &a).await.unwrap();
    let before = a.clone();
    v().change_password(
        &mut a,
        st.clock(),
        &pw(PW),
        &pw("n3w passw0rd"),
        Some(&code(&b32, st.clock().now() + jiff::SignedDuration::from_secs(30))),
    )
    .unwrap();
    tx.save_auth("change_password", &before, &a).await.unwrap();
    tx.commit().await.unwrap();

    let rows: Vec<(Option<String>, Option<String>)> =
        sqlx::query_as("SELECT before, after FROM change_log WHERE record_type = 'AuthConfig'")
            .fetch_all(st.raw_writer())
            .await
            .unwrap();
    assert_eq!(rows.len(), 3);
    let all: String =
        rows.iter().flat_map(|(b, a)| [b.clone().unwrap_or_default(), a.clone().unwrap_or_default()]).collect();
    assert!(all.contains("password_changed_at"), "{all}");
    for secret in [PW, "n3w passw0rd", b32.as_str(), codes[1].expose_secret(), "$argon2id$"] {
        assert!(!all.contains("recovery_key\":{\"hash\":\"$"), "{all}");
        assert!(!all.contains(secret), "change log leaks {secret:?}: {all}");
    }
}

#[tokio::test]
async fn rule_au7_au8_recovery_escrows_round_trip() {
    let t = store().await;
    let st = &t.store;
    let (mut a, k, phrase) = v().setup(st.clock(), s("kuol"), &pw(PW)).unwrap();
    let mut tx = st.write().await.unwrap();
    tx.create_auth(&a).await.unwrap();
    let before = a.clone();
    let e = v().begin_totp_enrollment(&a, &k).unwrap();
    let b32 = e.base32.expose_secret().to_string();
    let codes = v().confirm_totp(&mut a, st.clock(), &k, &e, &code(&b32, st.clock().now())).unwrap();
    tx.save_auth("enable_totp", &before, &a).await.unwrap();
    tx.commit().await.unwrap();

    // a fresh load (as after a restart) can still reset with either method
    let mut r = st.read().await.unwrap();
    let loaded = load_auth(&mut r).await.unwrap().unwrap();
    assert_eq!(loaded, a);
    let mut x = loaded.clone();
    v().reset_password_with_recovery_key(&mut x, st.clock(), &phrase, &pw("first new one")).unwrap();
    let mut y = loaded.clone();
    v().reset_password_with_recovery_code(&mut y, st.clock(), codes[2].expose_secret(), &pw("second new one")).unwrap();
    // AU8: an account row without a recovery key is rejected
    let e = idazmahai_store::StoreError::from(
        sqlx::query("UPDATE auth_config SET recovery_key_hash = NULL").execute(st.raw_writer()).await.unwrap_err(),
    );
    assert!(e.has_rule("AU8"), "{e}");
}
