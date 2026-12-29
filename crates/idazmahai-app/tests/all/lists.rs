//! A template with its steps, and a run of it.

use crate::common;

use common::Ui;
use gpui_kit::TestAppContext;
use idazmahai_engine::modules::checklists::STEPS;

#[gpui_kit::test]
fn a_template_and_its_run(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    ui.press("g l n", cx);
    ui.input("Bake", cx);
    ui.press("tab tab", cx);
    ui.input("Rise", cx);
    ui.press("tab", cx);
    ui.input("10m", cx);
    let problem = |cx: &mut TestAppContext| {
        ui.read(cx, |s| s.ws.form.as_ref().unwrap().field_problems(STEPS).next().map(String::from))
    };
    assert_eq!(problem(cx).as_deref(), Some("the last step can't have a time until the next one"));
    ui.press("enter", cx);
    ui.input("Bake", cx);
    assert_eq!((ui.field(STEPS, cx), problem(cx)), ("Rise\t10m\nBake\t".into(), None));
    ui.press("ctrl-s", cx);
    assert!(ui.read(cx, |s| s.ws.form.is_none()), "{:?}", ui.read(cx, |s| s.ws.toast.clone()));

    ui.press("S", cx);
    assert_eq!(ui.read(cx, |s| s.view_name()), "Runs");
    let status = |cx: &mut TestAppContext| ui.read(cx, |s| s.ws.selected().unwrap().status.clone());
    ui.press("space U space", cx);
    assert_eq!(status(cx), "In progress");
    ui.press("space", cx);
    assert_eq!(status(cx), "Completed");
}
