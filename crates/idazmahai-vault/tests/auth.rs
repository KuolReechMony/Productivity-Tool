//! Login and two-factor rules AU1–AU6.

use idazmahai_core::auth::AuthConfig;
use idazmahai_core::time::{Clock, FakeClock};
use idazmahai_core::types::NonEmptyString;
use idazmahai_vault::{DataKey, KdfParams, Vault, decrypt, encrypt};
use jiff::ToSpan;
use secrecy::{ExposeSecret, SecretString};
use totp_rs::{Algorithm, Secret, TOTP};

const PW: &str = "correct horse battery staple";

fn c() -> FakeClock {
    FakeClock::at("2026-12-11T14:00:00", "America/Chicago")
}
fn v() -> Vault {
    Vault::with_params(KdfParams::INSECURE_FOR_TESTS)
}
fn pw(s: &str) -> SecretString {
    SecretString::from(s.to_string())
}
fn setup(c: &FakeClock) -> (AuthConfig, DataKey) {
    let (a, k, _) = setup_with_key(c);
    (a, k)
}
fn setup_with_key(c: &FakeClock) -> (AuthConfig, DataKey, SecretString) {
    v().setup(c, NonEmptyString::parse("kuol").unwrap(), &pw(PW)).unwrap()
}
/// The code an authenticator app would show `offset` steps from now.
fn code(b32: &str, c: &FakeClock, offset: i64) -> String {
    let t = TOTP::new(Algorithm::SHA1, 6, 0, 30, Secret::Encoded(b32.into()).to_bytes().unwrap(), None, "x".into())
        .unwrap();
    t.generate((c.now().as_second() + offset * 30) as u64)
}
/// Sets up an account with TOTP enabled; returns the base32 secret and recovery codes.
fn with_totp(c: &FakeClock) -> (AuthConfig, DataKey, String, Vec<SecretString>) {
    let (mut a, k) = setup(c);
    let e = v().begin_totp_enrollment(&a, &k).unwrap();
    let b32 = e.base32.expose_secret().to_string();
    assert!(e.uri.expose_secret().starts_with("otpauth://totp/Idazmahai:kuol?"));
    let codes = v().confirm_totp(&mut a, c, &k, &e, &code(&b32, c, 0)).unwrap();
    (a, k, b32, codes)
}

#[test]
fn rfc6238_sha1_vectors() {
    let t = TOTP::new(Algorithm::SHA1, 8, 0, 30, b"12345678901234567890".to_vec(), None, "x".into()).unwrap();
    for (time, want) in [(59, "94287082"), (1111111109, "07081804"), (1234567890, "89005924"), (2000000000, "69279037")]
    {
        assert_eq!(t.generate(time), want);
    }
}

#[test]
fn rule_au1_account_cannot_be_trashed_or_archived() {
    let c = c();
    let (mut a, _) = setup(&c);
    a.meta.archive(&c).unwrap();
    assert!(a.validate(&c).unwrap_err().has_rule("AU1"));
}

#[test]
fn rule_au2_password_then_code_within_one_step_and_no_reuse() {
    let c = c();
    let (mut a, _) = setup(&c);
    assert!(v().unlock(&mut a, &c, &pw("nope"), None).unwrap_err().has_rule("AU2"));
    v().unlock(&mut a, &c, &pw(PW), None).unwrap();

    let (mut a, _, b32, _) = with_totp(&c);
    assert!(v().unlock(&mut a, &c, &pw(PW), None).unwrap_err().has_rule("AU2"));
    // the enrollment code's step was used: same code again is rejected
    assert!(v().unlock(&mut a, &c, &pw(PW), Some(&code(&b32, &c, 0))).unwrap_err().has_rule("AU2"));
    c.advance(2.minutes());
    assert!(v().unlock(&mut a, &c, &pw(PW), Some(&code(&b32, &c, -2))).unwrap_err().has_rule("AU2"));
    assert!(v().unlock(&mut a, &c, &pw(PW), Some(&code(&b32, &c, 2))).unwrap_err().has_rule("AU2"));
    v().unlock(&mut a, &c, &pw(PW), Some(&code(&b32, &c, -1))).unwrap();
    v().unlock(&mut a, &c, &pw(PW), Some(&code(&b32, &c, 1))).unwrap();
    // step +1 used, so the current step (lower) is now rejected
    assert!(v().unlock(&mut a, &c, &pw(PW), Some(&code(&b32, &c, 0))).unwrap_err().has_rule("AU2"));
    // right code, wrong password
    c.advance(1.minute());
    assert!(v().unlock(&mut a, &c, &pw("nope"), Some(&code(&b32, &c, 0))).unwrap_err().has_rule("AU2"));
}

#[test]
fn rule_au3_lockout_doubles_up_to_fifteen_minutes() {
    let c = c();
    let (mut a, _) = setup(&c);
    for _ in 0..4 {
        assert!(v().unlock(&mut a, &c, &pw("another one"), None).unwrap_err().has_rule("AU2"));
    }
    assert!(a.locked_until.is_none());
    v().unlock(&mut a, &c, &pw("another one"), None).unwrap_err();
    assert_eq!(a.locked_until, Some(c.now() + 30.seconds()));
    // even the right password is refused while locked
    assert!(v().unlock(&mut a, &c, &pw(PW), None).unwrap_err().has_rule("AU3"));
    let mut last = 30;
    for _ in 0..8 {
        c.advance(16.minutes());
        v().unlock(&mut a, &c, &pw("another one"), None).unwrap_err();
        let secs = (a.locked_until.unwrap() - c.now()).get_seconds();
        assert_eq!(secs, (last * 2).min(900));
        last = secs;
    }
    c.advance(16.minutes());
    v().unlock(&mut a, &c, &pw(PW), None).unwrap();
    assert_eq!((a.failed_attempts, a.locked_until), (0, None));
}

#[test]
fn rule_au4_change_password_rewraps_data_key() {
    let c = c();
    let (mut a, k) = setup(&c);
    let stored = encrypt(&k, b"api-key-123");
    let salt_before = a.kek_salt.clone();
    c.advance(1.hour());
    assert!(v().change_password(&mut a, &c, &pw("wrong"), &pw("new password"), None).is_err());
    v().change_password(&mut a, &c, &pw(PW), &pw("new password"), None).unwrap();
    assert_ne!(a.kek_salt, salt_before);
    assert_eq!(a.password_changed_at, c.now());
    assert!(v().unlock(&mut a, &c, &pw(PW), None).is_err());
    let k2 = v().unlock(&mut a, &c, &pw("new password"), None).unwrap();
    // secrets were not re-encrypted and still open with the same data key
    assert_eq!(decrypt(&k2, &stored).unwrap().as_slice(), b"api-key-123");
}

#[test]
fn rule_au5_totp_saved_only_after_a_valid_code() {
    let c = c();
    let (mut a, k) = setup(&c);
    let e = v().begin_totp_enrollment(&a, &k).unwrap();
    assert!(v().confirm_totp(&mut a, &c, &k, &e, "000000").unwrap_err().has_rule("AU5"));
    assert!(a.totp.is_none());

    let (mut a, _, b32, _) = with_totp(&c);
    c.advance(1.minute());
    assert!(v().disable_totp(&mut a, &c, &pw("wrong"), &code(&b32, &c, 0)).is_err());
    assert!(a.totp.is_some());
    v().disable_totp(&mut a, &c, &pw(PW), &code(&b32, &c, 0)).unwrap();
    assert!(a.totp.is_none());
    v().unlock(&mut a, &c, &pw(PW), None).unwrap();
}

#[test]
fn rule_au6_recovery_codes_are_single_use() {
    let c = c();
    let (mut a, k, b32, codes) = with_totp(&c);
    assert_eq!(codes.len(), 10);
    let first = codes[0].expose_secret().to_string();
    v().unlock(&mut a, &c, &pw(PW), Some(&first)).unwrap();
    assert!(v().unlock(&mut a, &c, &pw(PW), Some(&first)).unwrap_err().has_rule("AU2"));
    let t = a.totp.as_ref().unwrap();
    assert_eq!(t.remaining_recovery_codes(), 9);
    assert!(!t.recovery_codes_low());
    for cd in &codes[1..7] {
        v().unlock(&mut a, &c, &pw(PW), Some(cd.expose_secret())).unwrap();
    }
    assert!(a.totp.as_ref().unwrap().recovery_codes_low());
    // regenerating needs an authenticator code, not a recovery code
    assert!(v().regenerate_recovery_codes(&mut a, &c, &k, codes[8].expose_secret()).is_err());
    c.advance(1.minute());
    let fresh = v().regenerate_recovery_codes(&mut a, &c, &k, &code(&b32, &c, 0)).unwrap();
    assert_eq!(a.totp.as_ref().unwrap().remaining_recovery_codes(), 10);
    assert!(v().unlock(&mut a, &c, &pw(PW), Some(codes[9].expose_secret())).is_err());
    v().unlock(&mut a, &c, &pw(PW), Some(fresh[0].expose_secret())).unwrap();
}

#[test]
fn secrets_never_appear_in_debug_or_serialized_record() {
    let c = c();
    let (fresh, _, phrase) = setup_with_key(&c);
    let shown = format!("{fresh:?}{}", serde_json::to_string(&fresh).unwrap());
    assert!(!shown.contains(phrase.expose_secret()) && !shown.contains("$argon2id$"));
    let (a, _, b32, codes) = with_totp(&c);
    let dbg = format!("{a:?}");
    let json = serde_json::to_string(&a).unwrap();
    for out in [&dbg, &json] {
        assert!(!out.contains(PW));
        assert!(!out.contains("$argon2id$"));
        assert!(!out.contains(&b32));
        assert!(!out.contains(codes[0].expose_secret()));
        assert!(
            !out.contains(phrase.expose_secret().split(' ').next().unwrap()) || !out.contains(phrase.expose_secret())
        );
    }
}

#[test]
fn change_password_accepts_a_recovery_code() {
    let c = c();
    let (mut a, _, _, codes) = with_totp(&c);
    v().change_password(&mut a, &c, &pw(PW), &pw("new password"), Some(codes[0].expose_secret())).unwrap();
    assert!(
        v().change_password(&mut a, &c, &pw("new password"), &pw("another one"), Some(codes[0].expose_secret()))
            .is_err()
    );
    assert_eq!(a.totp.as_ref().unwrap().remaining_recovery_codes(), 9);
}

#[test]
fn rule_au7_forgotten_password_reset_with_recovery_code_keeps_secrets() {
    let c = c();
    let (mut a, k, _, codes) = with_totp(&c);
    let stored = encrypt(&k, b"github-pat");
    assert!(
        v().reset_password_with_recovery_code(&mut a, &c, "aaaaa-aaaaa", &pw("new password"))
            .unwrap_err()
            .has_rule("AU7")
    );
    let k2 = v()
        .reset_password_with_recovery_code(&mut a, &c, &codes[3].expose_secret().to_uppercase(), &pw("new password"))
        .unwrap();
    assert_eq!(decrypt(&k2, &stored).unwrap().as_slice(), b"github-pat");
    // the code is used up, the old password is gone, the new one works (with 2FA still on)
    assert!(v().reset_password_with_recovery_code(&mut a, &c, codes[3].expose_secret(), &pw("once again")).is_err());
    assert!(v().unlock(&mut a, &c, &pw(PW), Some(codes[4].expose_secret())).is_err());
    v().unlock(&mut a, &c, &pw("new password"), Some(codes[4].expose_secret())).unwrap();
    // without 2FA there are no recovery codes
    let (mut plain, _) = setup(&c);
    assert!(
        v().reset_password_with_recovery_code(&mut plain, &c, codes[5].expose_secret(), &pw("new password"))
            .unwrap_err()
            .has_rule("AU7")
    );
}

#[test]
fn rule_au7_forgotten_password_reset_with_recovery_key_keeps_secrets() {
    let c = c();
    let (mut a, k, phrase) = setup_with_key(&c);
    let stored = encrypt(&k, b"api-key");
    assert_eq!(phrase.expose_secret().split_whitespace().count(), 24);
    // a valid 24-word key (all-zero entropy) that belongs to no one
    let wrong = pw(&format!("{}art", "abandon ".repeat(23)));
    assert!(v().reset_password_with_recovery_key(&mut a, &c, &wrong, &pw("new password")).unwrap_err().has_rule("AU7"));
    assert_eq!(a.failed_attempts, 1);
    // case and extra spaces don't matter
    let typed = pw(&format!("  {}  ", phrase.expose_secret().to_uppercase().replace(' ', "   ")));
    let k2 = v().reset_password_with_recovery_key(&mut a, &c, &typed, &pw("new password")).unwrap();
    assert_eq!(decrypt(&k2, &stored).unwrap().as_slice(), b"api-key");
    assert_eq!(a.failed_attempts, 0);
    v().unlock(&mut a, &c, &pw("new password"), None).unwrap();
    // the key still works after a reset (it isn't single-use)
    v().reset_password_with_recovery_key(&mut a, &c, &phrase, &pw("third password")).unwrap();
}

#[test]
fn rule_au8_recovery_key_replaced_only_when_logged_in() {
    let c = c();
    let (mut a, _, old) = setup_with_key(&c);
    assert!(v().regenerate_recovery_key(&mut a, &c, &pw("wrong"), None).is_err());
    let new = v().regenerate_recovery_key(&mut a, &c, &pw(PW), None).unwrap();
    assert_ne!(new.expose_secret(), old.expose_secret());
    assert!(v().reset_password_with_recovery_key(&mut a, &c, &old, &pw("another one")).is_err());
    v().reset_password_with_recovery_key(&mut a, &c, &new, &pw("another one")).unwrap();
}

#[test]
fn short_new_passwords_are_refused_without_using_anything_up() {
    let c = c();
    assert!(v().setup(&c, NonEmptyString::parse("kuol").unwrap(), &pw("1234567")).is_err());
    let (mut a, _, _, codes) = with_totp(&c);
    let code = codes[0].expose_secret();
    assert!(v().change_password(&mut a, &c, &pw(PW), &pw("1234567"), Some(code)).is_err());
    assert!(v().reset_password_with_recovery_code(&mut a, &c, code, &pw("1234567")).is_err());
    assert_eq!((a.failed_attempts, a.totp.as_ref().unwrap().remaining_recovery_codes()), (0, 10));
    // characters are counted, not bytes
    assert!(v().change_password(&mut a, &c, &pw(PW), &pw("ééééééé"), Some(code)).is_err());
    v().change_password(&mut a, &c, &pw(PW), &pw("éééééééé"), Some(code)).unwrap();
}
