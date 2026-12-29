//! Events: the Calendar's weeks, its list and details, and a new event from the week on show.

use crate::common;

use common::Ui;
use gpui_kit::prelude::*;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{InputEvent, MouseMoveEvent, ScrollDelta, ScrollEvent, TestAppContext, point, px};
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
    ui.press("w w w", cx);
    assert_eq!(ui.read(cx, |s| s.view_name()), "Calendar", "the whole day, and back");
    ui.press("right", cx);
    assert_eq!(ui.read(cx, |s| s.view_name()), "Recurring");
}

#[gpui_kit::test]
fn the_calendar_scrolls_over_the_whole_day(cx: &mut TestAppContext) {
    // What is done, and then the time that the top of Wednesday is for.
    let first_hour = |keys: &str, wheel: f32, cx: &mut TestAppContext| {
        let ui = Ui::open(cx);
        ui.press("g e left left left left", cx);
        // The pointer is over an event, which must not stop the wheel.
        ui.press("n", cx);
        ui.input("Workshop", cx);
        ui.shell.update(cx, |s, _| {
            s.ws.type_into(3, "2026-12-15 09:00");
            s.ws.type_into(4, "2026-12-15 21:00");
        });
        // It scrolled to the new event; seeing the whole day and then less goes back to 07:00.
        ui.press("ctrl-s w w", cx);
        if !keys.is_empty() {
            ui.press(keys, cx);
        }
        let (position, free) = (point(px(220.), px(500.)), point(px(350.), px(152.)));
        cx.update_window(ui.window.into(), |_, window, cx| {
            let delta = ScrollDelta::Pixels(point(px(0.), px(wheel)));
            window.dispatch_event(MouseMoveEvent { position, ..Default::default() }.to_platform_input(), cx);
            window.render_frame(cx);
            window.dispatch_event(ScrollEvent { position, delta, ..Default::default() }.to_platform_input(), cx);
            window.render_frame(cx);
            window.drag(free, free, cx);
        })
        .unwrap();
        cx.run_until_parked();
        ui.field(3, cx)
    };
    assert_eq!(first_hour("", 0., cx), "2026-12-16 07:00");
    assert_eq!(first_hour("", 5000., cx), "2026-12-16 00:00");
    assert_eq!(first_hour("", -5000., cx), "2026-12-16 14:00", "ten hours are in view");
    assert_eq!(first_hour("w", -5000., cx), "2026-12-16 00:00", "nothing to scroll");
    assert_eq!(first_hour("pagedown", 0., cx), "2026-12-16 12:00");
    assert_eq!(first_hour("pagedown pageup pageup pageup", 0., cx), "2026-12-16 00:00");
}
