//! The app driven by keys in a window without a screen: sign up, lock, every tab of every
//! module, and a task from new to done.

use crate::common;

use common::Ui;
use gpui_kit::TestAppContext;
use idazmahai_app::keys;
use idazmahai_engine::screen::Secret;
use idazmahai_engine::workspace::Access;

#[gpui_kit::test]
fn recovery_key_is_confirmed_and_the_lock_asks_for_the_password(cx: &mut TestAppContext) {
    let ui = Ui::new(cx);
    ui.sign_up(cx);
    assert!(ui.read(cx, |s| s.gate.showing_key()));
    ui.press("enter", cx);
    assert!(ui.read(cx, |s| s.gate.showing_key()), "only goes away once it is saved");
    ui.press("space enter", cx);
    assert!(!ui.read(cx, |s| s.gate.showing_key()));

    ui.press("ctrl-l", cx);
    assert_eq!(ui.read(cx, |s| s.ws.access()), Access::Locked);
    ui.input("wrong password", cx);
    ui.press("enter", cx);
    ui.wait(cx);
    assert_eq!(ui.read(cx, |s| s.ws.access()), Access::Locked);
    ui.press("ctrl-a", cx);
    ui.input("correct horse", cx);
    ui.press("enter", cx);
    ui.wait(cx);
    assert_eq!(ui.read(cx, |s| s.ws.access()), Access::Open);
}

#[gpui_kit::test]
fn every_tab_and_its_new_form_opens(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    let modules = ui.read(cx, |s| s.ws.modules.iter().map(|m| (m.module, m.views.len())).collect::<Vec<_>>());
    for (m, views) in modules {
        ui.press(&format!("g {}", keys::go(m)), cx);
        assert_eq!(ui.read(cx, |s| s.ws.module().module), m);
        for i in 0..views {
            assert_eq!(ui.read(cx, |s| (s.settings, s.ws.sub())), (false, i), "{m:?}");
            // The first Escape may only close a calendar or list that opened with the form.
            ui.press("n escape escape", cx);
            let open = ui.read(cx, |s| s.ws.form.is_some() || s.editors.is_some() || s.asking.is_some());
            assert!(!open, "{m:?} {i}: an untouched form closes without a question");
            // Not `l`: a tab may use it, like the calendar for its weeks.
            ui.press("right", cx);
        }
        assert!(ui.read(cx, |s| s.settings), "{m:?}: Settings is the last tab");
    }
}

#[gpui_kit::test]
fn a_task_from_new_to_done(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    ui.press("g t n ctrl-s", cx);
    assert!(ui.read(cx, |s| s.ws.form.is_some()), "a title is required");
    ui.input("Renew passport", cx);
    ui.press("ctrl-s", cx);
    assert!(ui.read(cx, |s| s.ws.form.is_none()), "{:?}", ui.read(cx, |s| s.ws.toast.clone()));
    assert_eq!(ui.read(cx, |s| s.ws.rows.len()), 1);
    ui.press("s c", cx);
    assert!(ui.read(cx, |s| s.ws.rows.is_empty()), "a done task leaves Open");
}

#[gpui_kit::test]
fn unsaved_changes_wait_for_an_answer(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    ui.press("g t n", cx);
    ui.input("Half a thought", cx);
    ui.press("escape", cx);
    assert!(ui.read(cx, |s| s.ws.form.is_some()), "asks first");
    ui.press("escape", cx);
    assert_eq!(ui.field(0, cx), "Half a thought");
}

#[gpui_kit::test]
fn a_statistic_over_two_chosen_periods(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    ui.press("g t n", cx);
    ui.input("Renew passport", cx);
    ui.press("ctrl-s h h space p", cx);
    let periods = |cx: &mut TestAppContext| ui.read(cx, |s| s.ws.periods().unwrap());
    // The other period.
    ui.press("alt-2 enter", cx);
    assert!(ui.read(cx, |s| s.period.is_some()), "last month is already the other period");
    // Tomorrow hasn't happened.
    ui.press("ctrl-a", cx);
    ui.input("2026-12-14..2026-12-15", cx);
    ui.press("enter", cx);
    assert!(ui.read(cx, |s| s.period.is_some()));
    ui.press("ctrl-a", cx);
    ui.input("2026-12-14", cx);
    // A first day, then the last one: there is no later day to move to.
    ui.press("space down", cx);
    assert!(ui.read(cx, |s| s.period.is_some()));
    ui.press("ctrl-a", cx);
    ui.input("this year", cx);
    ui.press("enter", cx);
    assert!(ui.read(cx, |s| s.period.is_none()));
    assert_eq!(periods(cx), ["this year", "last month"]);
}

#[gpui_kit::test]
fn security_shows_one_thing_at_a_time_and_a_new_key_once(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    ui.press("g p l", cx);
    assert_eq!(ui.read(cx, |s| s.view_name()), "Security");
    let peeked = |cx: &mut TestAppContext| ui.read(cx, |s| s.ws.peeked().map(|p| p.secret));
    ui.press("p", cx);
    assert_eq!(peeked(cx), None, "nothing can be changed before it is open");
    ui.press("enter", cx);
    assert_eq!(peeked(cx), Some(Secret::Password));

    // A new password.
    ui.press("p", cx);
    for text in ["correct horse", "battery staple", "battery staple"] {
        ui.input(text, cx);
        ui.press("enter", cx);
    }
    ui.wait(cx);
    assert_eq!(ui.read(cx, |s| s.ws.toast.clone().map(|t| t.0)).as_deref(), Some("password changed"));

    // A new recovery key needs it, and is shown until it is saved.
    ui.press("G enter K", cx);
    assert_eq!(peeked(cx), Some(Secret::RecoveryKey));
    ui.input("correct horse", cx);
    ui.press("enter", cx);
    ui.wait(cx);
    assert!(!ui.read(cx, |s| s.gate.showing_key()), "the old password is refused");
    ui.press("ctrl-a", cx);
    ui.input("battery staple", cx);
    ui.press("enter", cx);
    ui.wait(cx);
    assert!(ui.read(cx, |s| s.gate.showing_key()));
    ui.press("space enter", cx);
    assert!(!ui.read(cx, |s| s.gate.showing_key()));

    // Locking forgets a half-typed password.
    ui.press("g g enter p", cx);
    ui.input("half", cx);
    ui.press("ctrl-l", cx);
    ui.input("battery staple", cx);
    ui.press("enter", cx);
    ui.wait(cx);
    assert_eq!(ui.read(cx, |s| s.ws.access()), Access::Open);
    ui.press("j", cx);
    assert_eq!(ui.read(cx, |s| s.ws.cursor), 1, "the panel is gone, so keys move the list again");
}

#[gpui_kit::test]
fn a_forgotten_password_is_reset_with_the_key(cx: &mut TestAppContext) {
    let ui = Ui::new(cx);
    ui.sign_up(cx);
    ui.press("c space enter ctrl-l", cx);
    let key = cx.read_from_clipboard().and_then(|c| c.text()).expect("the key was copied");
    ui.press("alt-f", cx);
    ui.input(&key, cx);
    ui.press("enter", cx);
    for text in ["battery staple", "battery staple"] {
        ui.input(text, cx);
        ui.press("enter", cx);
    }
    ui.wait(cx);
    assert_eq!(ui.read(cx, |s| s.ws.access()), Access::Open);
    ui.press("ctrl-l", cx);
    ui.input("battery staple", cx);
    ui.press("enter", cx);
    ui.wait(cx);
    assert_eq!(ui.read(cx, |s| s.ws.access()), Access::Open);
}

#[gpui_kit::test]
fn two_factor_from_the_qr_code_to_logging_in(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    ui.press("g p l j enter t alt-c", cx);
    // The secret that the code shows, as the Copy button gives it.
    let base32 = cx.read_from_clipboard().and_then(|c| c.text()).expect("the secret was copied");
    let code = |cx: &mut TestAppContext| {
        let now = ui.read(cx, |s| s.ws.clock().now().as_second()) as u64;
        let secret = totp_rs::Secret::Encoded(base32.clone()).to_bytes().unwrap();
        totp_rs::TOTP::new_unchecked(totp_rs::Algorithm::SHA1, 6, 0, 30, secret, None, String::new()).generate(now)
    };
    // A wrong code can be corrected without scanning again.
    let good = code(cx);
    ui.input(if good == "000000" { "111111" } else { "000000" }, cx);
    ui.press("enter", cx);
    ui.wait(cx);
    assert!(!ui.read(cx, |s| s.ws.needs_code));
    ui.press("ctrl-a", cx);
    ui.input(&good, cx);
    ui.press("enter", cx);
    ui.wait(cx);
    assert!(ui.read(cx, |s| s.ws.needs_code && s.gate.showing_key()));
    ui.press("c space enter ctrl-l", cx);
    let codes = cx.read_from_clipboard().and_then(|c| c.text()).expect("the codes were copied");
    assert_eq!(codes.lines().count(), 10);

    // Without the phone, a recovery code opens the app, once.
    for (code, opens) in [(codes.lines().next().unwrap(), true), (codes.lines().next().unwrap(), false)] {
        ui.input("correct horse", cx);
        ui.press("enter", cx);
        ui.input(code, cx);
        ui.press("enter", cx);
        ui.wait(cx);
        assert_eq!(ui.read(cx, |s| s.ws.access() == Access::Open), opens);
        ui.press("ctrl-l", cx);
    }
}

#[gpui_kit::test]
fn an_error_stays_on_the_screen_it_was_about(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    ui.press("g r n", cx);
    assert!(ui.read(cx, |s| s.ws.toast.as_ref().is_some_and(|t| t.1)), "matches can't be made by hand");
    ui.press("g t", cx);
    assert!(ui.read(cx, |s| s.ws.toast.is_none()));
}
