//! Events: the Calendar's weeks, its list and details, and a new event from the week on show.

mod common;

use common::Ui;
use gpui_kit::TestAppContext;
use jiff::civil::date;

fn first(ui: &Ui, cx: &mut TestAppContext) -> jiff::civil::Date {
    ui.read(cx, |s| s.ws.view().week().unwrap().first())
}

#[gpui_kit::test]
fn the_calendar_by_keys(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    // Settings, Stats, Recurring, Calendar: backwards from the first tab.
    ui.press("g e left left left left", cx);
    assert_eq!(ui.read(cx, |s| s.view_name()), "Calendar");
    assert_eq!(first(&ui, cx), date(2026, 12, 14));
    ui.press("l l h", cx);
    assert_eq!(first(&ui, cx), date(2026, 12, 21), "h and l change the week, not the tab");
    ui.press("n", cx);
    ui.input("Workshop", cx);
    assert_eq!(ui.field(3, cx), "2026-12-21 09:00");
    ui.press("ctrl-s", cx);
    let titles =
        |cx: &mut TestAppContext| ui.read(cx, |s| s.ws.rows.iter().map(|r| r.title.clone()).collect::<Vec<_>>());
    assert_eq!(titles(cx), ["Workshop"]);

    ui.press("enter", cx);
    assert!(ui.read(cx, |s| s.ws.details), "its details, instead of the week's list");
    ui.press("escape", cx);
    assert!(!ui.read(cx, |s| s.ws.details));
    ui.press("t", cx);
    assert_eq!((first(&ui, cx), titles(cx).len()), (date(2026, 12, 14), 0));
    ui.press("right", cx);
    assert_eq!(ui.read(cx, |s| s.view_name()), "Recurring");
}
