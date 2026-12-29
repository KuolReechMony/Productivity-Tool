//! What every module gets from the shared layout: its settings, empty and error states, and
//! finding records.

use crate::common;

use common::Ui;
use gpui_kit::TestAppContext;
use idazmahai_app::shell::Shell;
use idazmahai_core::settings::Module;
use idazmahai_engine::action::Action;
use idazmahai_engine::options;

fn choice(s: &Shell, key: &str) -> String {
    let c = s.ws.choices().into_iter().find(|c| c.key == key).unwrap();
    s.ws.choice_value(&c)
}

#[gpui_kit::test]
fn columns_and_options_change_by_keys(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    // Settings is the tab before the first one.
    ui.press("g t left", cx);
    assert!(ui.read(cx, |s| s.settings));
    let shown = |cx: &mut TestAppContext| ui.read(cx, |s| s.ws.shown_columns().len());
    let before = shown(cx);
    // The first line is the name of the table; Recurring has another.
    ui.press("j space", cx);
    assert_eq!(shown(cx), before, "the first column is always shown");
    ui.press("j j j space", cx);
    assert_eq!(shown(cx), before - 1);
    ui.press("space", cx);
    assert_eq!(shown(cx), before);

    // The last line is the default sort, the one above it the default tab.
    ui.press("G k space", cx);
    assert!(ui.read(cx, |s| s.asking.is_some()), "asks which tab");
    ui.input("today", cx);
    ui.press("enter", cx);
    assert_eq!(ui.read(cx, |s| choice(s, options::TAB)), "Today");
    ui.press("j space", cx);
    ui.input("estimate", cx);
    ui.press("enter", cx);
    assert_eq!(ui.read(cx, |s| choice(s, options::SORT)), "Estimate");
    ui.press("right", cx);
    assert!(ui.read(cx, |s| s.ws.sort.is_some()));

    ui.press("ctrl-l", cx);
    ui.input("correct horse", cx);
    ui.press("enter", cx);
    ui.wait(cx);
    ui.press("g t", cx);
    assert_eq!(ui.read(cx, |s| s.view_name()), "Today", "after logging in again");
}

#[gpui_kit::test]
fn tables_of_a_module_fold(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    ui.press("g i left", cx);
    let folds = |cx: &mut TestAppContext| ui.read(cx, |s| s.settings_folds.len());
    ui.press("j enter", cx);
    assert_eq!((folds(cx), ui.read(cx, |s| s.settings_row)), (1, 0), "back on the table's name");
    ui.press("enter", cx);
    assert_eq!(folds(cx), 0);
}

#[gpui_kit::test]
fn a_record_is_found_from_anywhere(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    assert_eq!(ui.read(cx, |s| s.new_label()), None, "nothing is created in Notifications");
    ui.press("g t", cx);
    assert_eq!(ui.read(cx, |s| s.new_label()).as_deref(), Some("New task"));
    ui.press("n", cx);
    ui.input("Renew passport", cx);
    ui.press("ctrl-s g w ctrl-k", cx);
    ui.input("pass renew", cx);
    ui.press("enter", cx);
    let at = ui.read(cx, |s| (s.ws.module().module, s.ws.selected().map(|i| i.title.clone()), s.overlay.is_none()));
    assert_eq!(at, (Module::Tasks, Some("Renew passport".into()), true));
}

#[gpui_kit::test]
fn a_list_that_failed_can_be_read_again(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    ui.press("g t", cx);
    ui.shell.update(cx, |s, cx| {
        s.ws.load_error = Some("the disk is full".into());
        cx.notify();
    });
    cx.run_until_parked();
    ui.press("enter", cx);
    assert!(ui.read(cx, |s| s.ws.load_error.is_none()));
    // Without an error Enter opens the row, as always.
    ui.press("n", cx);
    ui.input("Call", cx);
    ui.press("ctrl-s enter", cx);
    assert!(ui.read(cx, |s| s.ws.details));
    ui.shell.update(cx, |s, _| s.ws.run(Action::Trash));
}
