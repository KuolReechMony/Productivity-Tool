//! Tab goes through the fields of the Items forms in the order they are shown.

use crate::common;

use common::Ui;
use gpui_kit::TestAppContext;

#[gpui_kit::test]
fn an_asset_then_its_document(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    ui.press("g i n", cx);
    ui.input("Laptop", cx);
    ui.press("tab", cx);
    ui.input("For work", cx);
    ui.press("ctrl-s l n", cx);
    assert_eq!(ui.read(cx, |s| s.view_name()), "Documents");
    ui.input("Warranty", cx);
    // The asset, found by typing; then the day it came, which can't be in the future.
    ui.press("tab", cx);
    ui.input("lap", cx);
    ui.press("enter ctrl-a", cx);
    ui.input("2026-12-15", cx);
    let problem = ui.read(cx, |s| s.ws.form.as_ref().unwrap().field_problems(2).next().map(String::from));
    assert_eq!(problem.as_deref(), Some("can't be in the future"));
    ui.press("ctrl-a", cx);
    ui.input("2026-12-14", cx);
    ui.press("ctrl-s", cx);
    assert!(ui.read(cx, |s| s.ws.form.is_none()), "{:?}", ui.read(cx, |s| s.ws.toast.clone()));
    assert_eq!(ui.read(cx, |s| s.ws.rows[0].cells[2].text.clone()), "Laptop");
}
