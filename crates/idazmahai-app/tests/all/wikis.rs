//! Writing a page in the app.

use crate::common;

use common::Ui;
use gpui_kit::TestAppContext;

#[gpui_kit::test]
fn a_page_with_signs_and_a_preview(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    ui.press("g w n", cx);
    ui.input("Keys", cx);
    ui.press("tab", cx);
    ui.input("Layers", cx);
    ui.press("alt-h enter", cx);
    ui.input("Press ", cx);
    ui.press("ctrl-b", cx);
    ui.input("Caps", cx);
    assert_eq!(ui.field(1, cx), "## Layers\nPress **Caps**");
    // Split still types; the preview doesn't.
    ui.press("alt-p", cx);
    ui.press("ctrl-end", cx);
    ui.input("!", cx);
    ui.press("alt-p", cx);
    ui.input("?", cx);
    assert_eq!(ui.field(1, cx), "## Layers\nPress **Caps**!");
    ui.press("alt-p", cx);
    ui.input(".", cx);
    assert_eq!(ui.field(1, cx), "## Layers\nPress **Caps**!.");
    ui.press("ctrl-s", cx);
    assert!(ui.read(cx, |s| s.ws.form.is_none()), "{:?}", ui.read(cx, |s| s.ws.toast.clone()));

    // The same title again is refused while it is typed.
    ui.press("n", cx);
    ui.input("keys", cx);
    let problem = ui.read(cx, |s| s.ws.form.as_ref().unwrap().field_problems(0).next().map(String::from));
    assert_eq!(problem.as_deref(), Some("you already have a page with this title"));
}
