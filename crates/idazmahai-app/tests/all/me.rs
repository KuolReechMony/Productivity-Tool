//! Me, driven by keys: the profile, a contact's checks, an API key tested on another thread and
//! hidden until asked for, and the trash.

use crate::common;

use std::sync::Arc;
use std::time::Duration;

use common::Ui;
use gpui_kit::TestAppContext;
use gpui_kit::prelude::*;
use idazmahai_app::shell::Shell;
use idazmahai_engine::action::Action;
use idazmahai_engine::feeds::http::Recorded;
use idazmahai_engine::workspace::Access;

/// Signed up, in Me → `tab`. The provider answers with `http`.
fn open(tab: &str, http: Recorded, cx: &mut TestAppContext) -> Ui {
    let ui = Ui::open(cx);
    cx.update(|cx| ui.shell.update(cx, |s, _| s.ws.set_http(Arc::new(http))));
    ui.press("g p", cx);
    go(&ui, tab, cx);
    ui
}

/// To another tab.
fn go(ui: &Ui, tab: &str, cx: &mut TestAppContext) {
    for _ in 0..12 {
        if ui.read(cx, |s| s.view_name() == tab) {
            return;
        }
        ui.press("right", cx);
    }
    panic!("no tab {tab}");
}

fn toast(ui: &Ui, cx: &mut TestAppContext) -> String {
    ui.read(cx, |s| s.ws.toast.as_ref().map(|t| t.0.clone()).unwrap_or_default())
}

/// A cell of the row called `title`.
fn cell(ui: &Ui, title: &str, col: usize, cx: &mut TestAppContext) -> String {
    ui.read(cx, |s| s.ws.rows.iter().find(|r| r.title == title).unwrap().cells[col].text.clone())
}

#[gpui_kit::test]
fn a_time_zone_is_picked_from_the_list(cx: &mut TestAppContext) {
    let ui = open("Profile", Recorded::new(), cx);
    ui.press("j e", cx);
    ui.input("madrid", cx);
    ui.press("enter ctrl-s", cx);
    assert_eq!(ui.read(cx, |s| s.ws.rows[1].cells[1].text.clone()), "Europe/Madrid (UTC+01:00)");
    assert_eq!(ui.read(cx, |s| s.ws.cursor), 1, "the selection stays");
}

#[gpui_kit::test]
fn a_contact_s_hours_are_optional(cx: &mut TestAppContext) {
    let ui = open("Contacts", Recorded::new(), cx);
    ui.press("n", cx);
    ui.input("Iker Zubizarreta", cx);
    ui.press("tab", cx);
    ui.input("iker@", cx);
    ui.press("tab tab", cx);
    ui.input("Mo-Fr 09:00-18:00", cx);
    ui.press("ctrl-s", cx);
    let problems = ui.read(cx, |s| {
        s.ws.form.as_ref().unwrap().problems.iter().map(|p| (p.field, p.message.clone())).collect::<Vec<_>>()
    });
    assert_eq!(
        problems,
        [
            (Some(1), "this is not a valid e-mail address".into()),
            (Some(2), "add the phone number for these hours".into())
        ]
    );
    // The number is enough without the hours.
    ui.press("ctrl-a backspace shift-tab", cx);
    ui.input("+34 629 140 773", cx);
    ui.press("shift-tab", cx);
    ui.input("example.com", cx);
    ui.press("ctrl-s", cx);
    assert_eq!(cell(&ui, "Iker Zubizarreta", 1, cx), "iker@example.com");
    ui.press("c", cx);
    assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "+34629140773");
}

#[gpui_kit::test]
fn a_key_is_tested_and_stays_hidden(cx: &mut TestAppContext) {
    let http = Recorded::new().route("i=tt0111161&apikey=bad", 401, "{}").route("apikey=down", 503, "{}").route(
        "i=tt0111161&apikey=good",
        200,
        r#"{"Response":"True","Title":"The Shawshank Redemption"}"#,
    );
    let ui = open("Integrations", http, cx);
    let omdb = ui.read(cx, |s| s.ws.rows.iter().position(|r| r.title == "OMDb").unwrap());
    cx.update_window(ui.window.into(), |_, _, cx| ui.shell.update(cx, |s, cx| s.select(omdb, cx))).unwrap();
    assert_eq!(cell(&ui, "OMDb", 2, cx), "Needs a key");
    ui.press("K", cx);
    ui.input("bad", cx);
    ui.press("enter", cx);
    assert_eq!(cell(&ui, "OMDb", 2, cx), "Failing", "a refused key shows at once");
    ui.press("j", cx);
    assert_eq!(ui.read(cx, |s| s.ws.cursor), omdb, "the form stays open, and has the keys");
    ui.press("ctrl-a", cx);
    ui.input("down", cx);
    ui.press("ctrl-s", cx);
    assert_eq!(cell(&ui, "OMDb", 2, cx), "Failing", "and so does a provider that is down");
    ui.press("ctrl-a", cx);
    ui.input("good0123456789", cx);
    ui.press("ctrl-s", cx);
    assert!(toast(&ui, cx).contains("works"), "{}", toast(&ui, cx));
    assert_eq!((cell(&ui, "OMDb", 2, cx), cell(&ui, "OMDb", 3, cx)), ("Working".into(), "Saved".into()));
    let leaks = |s: &Shell| format!("{:?} {:?}", s.ws.rows, s.ws.messages);
    assert!(!ui.read(cx, leaks).contains("6789"), "not even the end of the key is in a row or message");
    // The panel is closed: keys move the selection again. Revoking asks first.
    ui.press("X escape", cx);
    assert_eq!(cell(&ui, "OMDb", 3, cx), "Saved");
    ui.press("X X", cx);
    assert_eq!((cell(&ui, "OMDb", 2, cx), cell(&ui, "OMDb", 3, cx)), ("Needs a key".into(), "Missing".into()));
}

#[gpui_kit::test]
fn locking_forgets_a_typed_key(cx: &mut TestAppContext) {
    let ui = open("Integrations", Recorded::new(), cx);
    ui.press("K", cx);
    ui.input("half a key", cx);
    ui.press("ctrl-l", cx);
    assert_eq!(ui.read(cx, |s| s.ws.access()), Access::Locked);
    ui.input("correct horse", cx);
    ui.press("enter", cx);
    cx.executor().advance_clock(Duration::from_millis(100));
    cx.run_until_parked();
    assert_eq!(ui.read(cx, |s| s.ws.access()), Access::Open);
    let at = ui.read(cx, |s| s.ws.cursor);
    ui.press("j", cx);
    assert_eq!(ui.read(cx, |s| s.ws.cursor), at + 1, "the table has the keys, not the panel");
}

#[gpui_kit::test]
fn deleting_forever_asks_first(cx: &mut TestAppContext) {
    let ui = open("Tags", Recorded::new(), cx);
    ui.press("n", cx);
    ui.input("travel", cx);
    ui.press("ctrl-s n", cx);
    ui.input("#Travel", cx);
    let taken = ui.read(cx, |s| s.ws.form.as_ref().unwrap().problems[0].message.clone());
    assert_eq!(taken, "you already have a tag called travel");
    ui.press("escape q d", cx);
    go(&ui, "Trash", cx);
    assert_eq!(ui.read(cx, |s| s.ws.rows.len()), 1);
    ui.press("D escape", cx);
    assert_eq!(ui.read(cx, |s| s.ws.rows.len()), 1);
    ui.press("D j D", cx);
    assert!(ui.read(cx, |s| s.ws.rows.is_empty()));
    // From the button and the palette as well: the engine is never asked to delete by itself.
    go(&ui, "Tags", cx);
    ui.press("n", cx);
    ui.input("food", cx);
    ui.press("ctrl-s d", cx);
    go(&ui, "Trash", cx);
    cx.update_window(ui.window.into(), |_, window, cx| {
        ui.shell.update(cx, |s, cx| s.run(Action::DeleteForever, window, cx))
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(ui.read(cx, |s| s.ws.rows.len()), 1);
    ui.press("escape r", cx);
    assert!(ui.read(cx, |s| s.ws.rows.is_empty()), "restored");
}

#[gpui_kit::test]
fn the_server_is_connected_to_and_given_up(cx: &mut TestAppContext) {
    let http = Recorded::new().route("/api/login", 200, r#"{"token":"tok"}"#).route("/api/desktop", 200, "{}");
    let ui = open("Integrations", http, cx);
    let row = ui.read(cx, |s| s.ws.rows.iter().position(|r| r.title == "Idazmahai server").unwrap());
    cx.update_window(ui.window.into(), |_, _, cx| ui.shell.update(cx, |s, cx| s.select(row, cx))).unwrap();
    ui.press("K", cx);
    ui.input("home.example.com", cx);
    ui.press("tab", cx);
    ui.input("a long password", cx);
    ui.press("enter", cx);
    let server = |cx: &mut TestAppContext| (cell(&ui, "Idazmahai server", 2, cx), cell(&ui, "Idazmahai server", 3, cx));
    assert_eq!(server(cx), ("Working".into(), "Saved".into()), "{}", toast(&ui, cx));
    ui.press("X", cx);
    assert_eq!(server(cx).0, "Working", "it asks first");
    ui.press("X", cx);
    assert_eq!(server(cx), ("Off".into(), "Missing".into()));
}
