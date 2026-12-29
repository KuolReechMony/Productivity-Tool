//! Writing, scaling and cooking a recipe, and buying food, with the keyboard.

use crate::common;

use common::Ui;
use gpui_kit::{ClipboardItem, TestAppContext};
use idazmahai_engine::modules::nutrition::{INGR, STEPS};

/// Opens a new recipe with a title and description, at its first ingredient.
fn new_recipe(ui: &Ui, cx: &mut TestAppContext) {
    ui.press("g f n", cx);
    ui.input("Soup", cx);
    ui.press("tab", cx);
    ui.input("Warm", cx);
    // Preparation in steps of five, then past the other numbers, the tags and the links.
    ui.press("tab up tab tab tab tab tab", cx);
}

#[gpui_kit::test]
fn a_recipe_in_rows(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    new_recipe(&ui, cx);
    assert_eq!(ui.field(2, cx), "15");
    for text in ["300", "g", "lentils"] {
        ui.input(text, cx);
        ui.press("tab", cx);
    }
    // The switch, then a second row whose unit has no quantity.
    ui.press("space enter tab", cx);
    ui.input("tbsp", cx);
    ui.press("tab", cx);
    ui.input("oil", cx);
    assert_eq!(ui.field(INGR, cx), "300\tg\tlentils\toptional\n\ttbsp\toil\t");
    let problems = |ui: &Ui, i: usize, cx: &mut TestAppContext| {
        ui.read(cx, |s| s.ws.form.as_ref().unwrap().field_problems(i).map(String::from).collect::<Vec<_>>())
    };
    assert_eq!(problems(&ui, INGR, cx), ["a unit needs a quantity"]);
    ui.press("shift-tab shift-tab", cx);
    ui.input("2", cx);
    assert!(problems(&ui, INGR, cx).is_empty());
    ui.press("alt-up", cx);
    assert!(ui.field(INGR, cx).starts_with("2\ttbsp\toil"), "the row moved up");

    // Enter adds a row; on an empty last one it goes on to the steps.
    ui.press("down enter enter", cx);
    ui.input("Chop", cx);
    ui.press("enter", cx);
    ui.input("Boil", cx);
    ui.press("enter", cx);
    ui.input("Eat", cx);
    ui.press("ctrl-d", cx);
    assert_eq!(ui.field(STEPS, cx), "Chop\nBoil");
    ui.press("ctrl-s", cx);
    assert!(ui.read(cx, |s| s.ws.form.is_none()), "{:?}", ui.read(cx, |s| s.ws.toast.clone()));

    // For three instead of two.
    ui.press("+", cx);
    let shown = ui.read(cx, |s| format!("{:?}", s.ws.selected().unwrap().details));
    assert!(shown.contains("450 g lentils"), "{shown}");
}

#[gpui_kit::test]
fn a_pasted_list_becomes_rows(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    new_recipe(&ui, cx);
    cx.write_to_clipboard(ClipboardItem::new_string("300 g lentils\n\n2 carrots\nsalt (optional)\n".into()));
    ui.press("ctrl-v", cx);
    assert_eq!(ui.field(INGR, cx), "300\tg\tlentils\t\n2\t\tcarrots\t\n\t\tsalt\toptional");
    // Past the last row's columns and switch.
    ui.press("tab tab tab tab", cx);
    cx.write_to_clipboard(ClipboardItem::new_string("1. Chop\n2) Boil\n- 30 g salt".into()));
    ui.press("ctrl-v", cx);
    assert_eq!(ui.field(STEPS, cx), "Chop\nBoil\n30 g salt");
}

#[gpui_kit::test]
fn bread_is_bought_and_used_up(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    ui.press("g f right n", cx);
    assert_eq!(ui.read(cx, |s| s.view_name()), "Groceries");
    ui.input("Bread", cx);
    ui.press("tab tab", cx);
    ui.input("loaf", cx);
    // The servings go up one at a time.
    ui.press("tab up up", cx);
    assert_eq!((ui.field(1, cx).as_str(), ui.field(3, cx).as_str()), ("1", "3"));
    ui.press("ctrl-s", cx);
    let row = |ui: &Ui, cx: &mut TestAppContext| {
        ui.read(cx, |s| s.ws.selected().unwrap().cells[3..5].iter().map(|c| c.text.clone()).collect::<Vec<_>>())
    };
    assert_eq!(row(&ui, cx), ["0", ""]);

    // Buying asks when it expires; a day that is over isn't taken.
    ui.press("b", cx);
    ui.input("2026-12-01", cx);
    ui.press("enter", cx);
    assert!(ui.read(cx, |s| s.asking.is_some()), "still asking");
    ui.press("escape b", cx);
    ui.input("+2d", cx);
    ui.press("enter", cx);
    assert!(ui.read(cx, |s| s.asking.is_none()));
    assert_eq!(row(&ui, cx), ["1", "In 2 days"]);
    // No day: it doesn't expire.
    ui.press("b enter", cx);
    assert_eq!(row(&ui, cx), ["2", "In 2 days"]);
    ui.press("x", cx);
    assert_eq!(row(&ui, cx), ["1", "Doesn't expire"]);
    ui.press("X B", cx);
    assert_eq!(row(&ui, cx), ["1", "In 2 days"]);
}
