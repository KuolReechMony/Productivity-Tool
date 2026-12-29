//! The app driven by keys in a window without a screen: sign up, lock, every tab of every
//! module, and a task from new to done.

mod common;

use common::Ui;
use gpui_kit::TestAppContext;
use idazmahai_app::keys;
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
