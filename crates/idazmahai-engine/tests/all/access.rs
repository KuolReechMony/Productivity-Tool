//! Accounts: setup, lock and unlock, recovery, two-factor, and the checks on what is typed.

use crate::common;

use common::{PASS, clock, fresh, locked, pw, vault};
use idazmahai_core::Clock;
use idazmahai_core::settings::Module;
use idazmahai_core::time::Span;
use idazmahai_engine::action::Action;
use idazmahai_engine::data::Db;
use idazmahai_engine::screen::{Flow, Secret};
use idazmahai_engine::secret::{SecretKind, qr_squares};
use idazmahai_engine::workspace::{Access, RecoverWith, Workspace, check_password_pair, check_username};
use secrecy::ExposeSecret;

#[test]
fn setup_checks_what_is_typed() {
    assert!(check_username("  ").is_err() && check_username("kuol").is_ok());
    assert!(check_password_pair(&pw("short"), None).unwrap_err().contains("8 characters"));
    assert!(check_password_pair(&pw(PASS), Some(&pw("correct horsf"))).unwrap_err().contains("don't match"));
    let mut t = locked(clock("2026-12-14T10:00:00", "UTC"), |_| ());
    assert_eq!(t.ws.access(), Access::Setup);
    assert!(t.ws.setup(" ", &pw(PASS), &pw(PASS)).is_err());
    assert!(t.ws.setup("kuol", &pw("short"), &pw("short")).is_err());
    assert!(t.ws.setup("kuol", &pw(PASS), &pw("correct horsf")).is_err());
    assert_eq!(t.ws.access(), Access::Setup, "a refused setup creates nothing");
    let phrase = t.ws.setup(" kuol ", &pw(PASS), &pw(PASS)).unwrap();
    assert_eq!(phrase.expose_secret().split_whitespace().count(), 24);
    assert_eq!((t.ws.access(), t.ws.username.as_str()), (Access::Open, "kuol"));
    assert_eq!(t.ws.module().module, Module::Notifications, "opens on what needs handling");
}

#[test]
fn lock_keeps_the_form_and_a_failed_unlock_survives_a_restart() {
    let mut t = fresh();
    t.go(Module::Tasks, "Open");
    t.new_form(&[(0, "Half typed")]);
    assert!(t.ws.lock());
    assert!(!t.ws.lock(), "locked already");
    assert_eq!(t.ws.access(), Access::Locked);
    assert!(t.ws.unlock(&pw("wrong password"), None).is_err());
    assert!(t.ws.unsaved(), "the open form is kept");
    let path = t.dir.path().join("idazmahai.db");
    drop(t.ws);
    let db = Db::open(&path, t.clock.clone()).unwrap();
    let auth = db.read(async |c| idazmahai_store::auth::load_auth(c).await).unwrap().unwrap();
    assert_eq!(auth.failed_attempts, 1);
    let mut ws = Workspace::new(db, vault()).unwrap();
    assert_eq!((ws.access(), ws.username.as_str()), (Access::Locked, "kuol"));
    ws.unlock(&pw(PASS), None).unwrap();
    assert!(ws.unlocked());
}

#[test]
fn recovery_key_and_password_change() {
    let mut t = fresh();
    let phrase = pw(&t.phrase);
    t.ws.lock();
    let new = pw("battery staple");
    assert!(t.ws.recover(RecoverWith::Key, &phrase, &pw("short"), &pw("short")).is_err());
    assert!(t.ws.recover(RecoverWith::Key, &pw("not the key"), &new, &new).is_err());
    assert_eq!(t.ws.access(), Access::Locked);
    t.ws.recover(RecoverWith::Key, &phrase, &new, &new).unwrap();
    let third = pw("third password");
    assert!(t.ws.change_password(&pw(PASS), &third, &third, None).is_err(), "the old password is gone");
    assert!(t.ws.change_password(&new, &third, &pw("third passwort"), None).is_err());
    t.ws.change_password(&new, &third, &third, None).unwrap();
    t.ws.lock();
    t.ws.unlock(&third, None).unwrap();
}

#[test]
fn two_factor_from_start_to_end() {
    let mut t = fresh();
    t.go(Module::Account, "Security");
    assert!(t.act(Action::EnableTwoFactor).is_none());
    assert!(t.refused().contains("first"), "only what is open can be changed");
    t.ws.peek(Secret::TwoFactor).unwrap();
    assert!(t.act(Action::DisableTwoFactor).is_none(), "off already");
    assert!(t.refused().contains("already off"));
    assert!(matches!(t.act(Action::EnableTwoFactor), Some(Flow::EnableTwoFactor)));
    // Giving up leaves nothing behind.
    t.ws.begin_two_factor().unwrap();
    t.ws.cancel_two_factor();
    assert!(t.ws.confirm_two_factor("000000").is_err());
    assert!(!t.ws.needs_code);

    let s = t.ws.begin_two_factor().unwrap();
    let qr = qr_squares(s.uri.expose_secret()).expect("a QR code");
    assert!(qr.len() > 20 && qr.iter().all(|r| r.len() == qr.len()));
    let base32 = s.base32.expose_secret().to_string();
    let clock = t.clock.clone();
    let code = move || {
        let secret = totp_rs::Secret::Encoded(base32.clone()).to_bytes().unwrap();
        let totp = totp_rs::TOTP::new_unchecked(totp_rs::Algorithm::SHA1, 6, 0, 30, secret, None, String::new());
        totp.generate(clock.now().as_second() as u64)
    };
    let codes = t.ws.confirm_two_factor(&code()).unwrap();
    let codes: Vec<&str> = codes.expose_secret().lines().collect();
    assert_eq!(codes.len(), 10);
    assert!(t.act(Action::EnableTwoFactor).is_none(), "on already");
    assert!(t.ws.peeked().unwrap().lines[0].1.starts_with("on since"), "an open row shows its new state");

    t.ws.lock();
    t.clock.advance(Span::new().minutes(1));
    assert!(t.ws.unlock(&pw(PASS), None).is_err(), "needs a code now");
    t.ws.unlock(&pw(PASS), Some(&code())).unwrap();
    // A forgotten password, reset with a recovery code.
    t.ws.lock();
    let new = pw("battery staple");
    t.ws.recover(RecoverWith::Code, &pw(codes[0]), &new, &new).unwrap();
    t.clock.advance(Span::new().minutes(1));
    t.go(Module::Account, "Security");
    t.ws.peek(Secret::RecoveryCodes).unwrap();
    assert_eq!(t.ws.peeked().unwrap().lines, [("Unused", "9 of 10".to_string())]);
    let replaced = t.ws.new_recovery_codes(&code()).unwrap();
    assert_eq!(replaced.expose_secret().lines().count(), 10);
    assert_eq!(t.ws.peeked().unwrap().lines, [("Unused", "10 of 10".to_string())]);
    // The old codes stop working; a new one works.
    t.ws.lock();
    assert!(t.ws.recover(RecoverWith::Code, &pw(codes[1]), &new, &new).is_err());
    t.ws.recover(RecoverWith::Code, &pw(replaced.expose_secret().lines().next().unwrap()), &new, &new).unwrap();
    t.clock.advance(Span::new().minutes(1));
    t.ws.disable_two_factor(&new, &code()).unwrap();
    t.ws.lock();
    t.ws.unlock(&new, None).unwrap();
}

#[test]
fn a_new_recovery_key_is_shown_once_and_cancels_the_old_one() {
    let mut t = fresh();
    let (old, new) = (pw(&t.phrase), pw("battery staple"));
    assert!(t.ws.new_recovery_key(&pw("wrong password"), None).is_err());
    let made = t.ws.new_recovery_key(&pw(PASS), None).unwrap();
    assert_eq!(made.expose_secret().split_whitespace().count(), 24);
    t.go(Module::Account, "Security");
    t.ws.peek(Secret::RecoveryKey).unwrap();
    // Three in a row: one word of a phrase can be an everyday one that is on the screen anyway.
    let word = made.expose_secret().split_whitespace().take(3).collect::<Vec<_>>().join(" ");
    assert!(!format!("{:?}", t.ws.peeked()).contains(&word), "only when it was made");
    assert!(!t.ws.messages.iter().any(|m| m.contains(&word)));
    t.ws.lock();
    assert!(t.ws.recover(RecoverWith::Key, &old, &new, &new).is_err(), "cancelled");
    t.ws.recover(RecoverWith::Key, &made, &new, &new).unwrap();
}

#[test]
fn security_shows_names_and_one_open_row_for_a_moment() {
    let mut t = fresh();
    assert!(t.ws.peek(Secret::Password).is_err(), "only on the Security list");
    t.go(Module::Account, "Security");
    assert_eq!(t.titles(), ["Password", "Two-factor", "Recovery codes", "Recovery key"]);
    let row = &t.ws.rows[1];
    assert!(row.cells.len() == 1 && row.details.is_empty() && row.status.is_empty(), "no state: {row:?}");
    t.ws.select_row(0);
    assert_eq!(t.ws.actions(), [(Action::Open, "peek")]);
    t.done(Action::Open);
    assert_eq!(t.ws.peeked().unwrap().secret, Secret::Password);
    assert_eq!(t.ws.actions(), [(Action::ChangePassword, "change password")]);
    // Another row closes the first, and the first row's actions go with it.
    t.ws.peek(Secret::TwoFactor).unwrap();
    assert_eq!((t.ws.peeked().unwrap().secret, t.ws.cursor), (Secret::TwoFactor, 1));
    assert_eq!(t.ws.peeked().unwrap().lines, [("Two-factor", "off".to_string())]);
    t.ws.select_row(0);
    assert_eq!(t.ws.actions(), [(Action::Open, "peek")]);
    // 15 seconds without input.
    t.clock.advance(Span::new().seconds(14));
    t.ws.keep_peek();
    t.clock.advance(Span::new().seconds(14));
    assert!(t.ws.peeked().is_some());
    t.clock.advance(Span::new().seconds(1));
    assert!(t.ws.peeked().is_none());
    t.ws.keep_peek();
    assert!(t.ws.peeked().is_none(), "too late to keep it");
    // Leaving the tab, and locking.
    t.ws.peek(Secret::RecoveryKey).unwrap();
    t.go(Module::Account, "Tags");
    assert!(t.ws.peeked().is_none());
    t.go(Module::Account, "Security");
    t.ws.peek(Secret::RecoveryKey).unwrap();
    t.ws.lock();
    t.ws.unlock(&pw(PASS), None).unwrap();
    assert!(t.ws.peeked().is_none());
}

#[test]
fn secrets_are_saved_to_new_files_only() {
    let t = fresh();
    let file = t.dir.path().join(SecretKind::RecoveryKey.file_name());
    t.ws.save_secret(SecretKind::RecoveryKey, &pw(&t.phrase), &file).unwrap();
    let saved = std::fs::read_to_string(&file).unwrap();
    assert!(saved.contains(&t.phrase) && saved.contains("kuol"));
    assert!(t.ws.save_secret(SecretKind::RecoveryKey, &pw(&t.phrase), &file).is_err(), "never overwrites");
}

#[test]
fn a_recovery_key_is_checked_word_by_word() {
    use idazmahai_engine::workspace::check_recovery_words as check;
    let phrase = fresh().phrase;
    assert_eq!(check(&pw(&phrase)), Ok(24));
    assert_eq!(check(&pw("")), Ok(0));
    assert_eq!(check(&pw("ab")), Ok(1), "still typing");
    assert_eq!(check(&pw("ab ")), Err("word 1 is not in the word list".into()));
    assert_eq!(check(&pw("abandon xqzpt zoo")), Err("word 2 is not in the word list".into()));
    let mut w: Vec<&str> = phrase.split(' ').collect();
    w.push("zoo");
    assert!(check(&pw(&w.join(" "))).is_err(), "25 words");
}

#[test]
fn login_tries_run_out_and_come_back() {
    let mut t = fresh();
    t.ws.lock();
    assert_eq!((t.ws.login_tries().left, t.ws.login_tries().failed), (5, false));
    for left in [4, 3, 2, 1] {
        t.ws.unlock(&pw("wrong wrong"), None).unwrap_err();
        assert_eq!((t.ws.login_tries().left, t.ws.login_tries().wait), (left, 0));
    }
    t.ws.unlock(&pw("wrong wrong"), None).unwrap_err();
    assert_eq!(t.ws.login_tries().wait, 30);
}
