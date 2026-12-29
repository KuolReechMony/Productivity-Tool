//! Notifications: what is due shows up there, and its settings.

use crate::common;

use common::Ui;
use gpui_kit::TestAppContext;
use idazmahai_core::settings::Module;

#[gpui_kit::test]
fn what_is_due_is_listed_handled_and_opened(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    ui.press("g t n", cx);
    ui.input("Renew passport", cx);
    ui.press("ctrl-s g e n", cx);
    ui.input("Dentist", cx);
    ui.press("ctrl-s g n", cx);
    assert_eq!(ui.read(cx, |s| (s.ws.rows.len(), s.ws.left)), (2, 2));
    ui.press("G J", cx);
    let at = ui.read(cx, |s| (s.ws.module().module, s.ws.selected().unwrap().title.clone()));
    assert!([(Module::Tasks, "Renew passport".into()), (Module::Events, "Dentist".into())].contains(&at), "{at:?}");

    // Settings: four columns, then a switch for Tasks.
    ui.press("g n left j j j j space", cx);
    assert_eq!(ui.read(cx, |s| s.ws.left), 1, "Tasks are switched off");
    ui.press("space right", cx);
    assert_eq!(ui.read(cx, |s| s.ws.left), 2);
    ui.press("d", cx);
    assert!(ui.read(cx, |s| s.ws.rows.len()) <= 2);
}
