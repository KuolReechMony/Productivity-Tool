//! The Feeds screens, driven by keys, with recorded answers instead of the network.

use crate::common;
#[path = "../../../idazmahai-engine/tests/all/fixtures/feeds.rs"]
#[allow(dead_code)]
mod fixtures;

use std::sync::Arc;
use std::time::Duration;

use common::Ui;
use gpui_kit::TestAppContext;
use idazmahai_app::shell::Shell;
use idazmahai_core::settings::Module;
use idazmahai_engine::action::Action;
use idazmahai_engine::modules::feeds::film_field as at;
use idazmahai_engine::workspace::{Next, Workspace};

const FOUND: &str = r#"{"Search":[
    {"Title":"The Matrix","Year":"1999","imdbID":"tt0133093","Type":"movie"},
    {"Title":"The Matrix Reloaded","Year":"2003","imdbID":"tt0234215","Type":"movie"}],"Response":"True"}"#;

fn go(ws: &mut Workspace, m: Module, view: &str) {
    ws.goto_module(m);
    let i = ws.module().views.iter().position(|v| v.name() == view).unwrap();
    ws.set_sub(i);
}

fn key(ws: &mut Workspace, provider: &str, key: &str) {
    go(ws, Module::Account, "Integrations");
    let i = ws.rows.iter().position(|r| r.title == provider).unwrap();
    ws.select_row(i);
    let Next::Ask(a, id) = ws.run(Action::SetKey) else { panic!("asks for the key") };
    ws.answer(a.tag, id, key);
}

impl Ui {
    fn with(&self, cx: &mut TestAppContext, f: impl FnOnce(&mut Shell)) {
        self.shell.update(cx, |s, cx| {
            f(s);
            cx.notify();
        });
        cx.run_until_parked();
    }
    /// Everything synced once, on the Soccer tab.
    fn feeds(cx: &mut TestAppContext) -> Self {
        let ui = Self::open(cx);
        ui.with(cx, |s| {
            let ws = &mut s.ws;
            ws.set_http(Arc::new(fixtures::replies().route("s=neo", 200, FOUND)));
            key(ws, "BigBallsData Soccer", "bbs_a_12345678");
            key(ws, "BigBallsData F1", "bbs_b_12345678");
            key(ws, "OMDb", "omdb1234");
            go(ws, Module::Account, "Places");
            ws.run(Action::New);
            for (i, v) in [(0, "Home"), (1, "Alexanderplatz 1"), (3, "52.52, 13.41")] {
                ws.type_into(i, v);
            }
            assert!(ws.save(), "{:?}", ws.toast);
            ws.run(Action::UseForWeather);
            ws.sync_now(None);
        });
        ui.press(&format!("g {}", idazmahai_app::keys::go(Module::Feeds)), cx);
        ui
    }
    fn view(&self, cx: &mut TestAppContext) -> &'static str {
        self.read(cx, |s| s.ws.view().name())
    }
    fn rows(&self, cx: &mut TestAppContext) -> usize {
        self.read(cx, |s| s.ws.rows.len())
    }
    fn shown(&self, i: usize, cx: &mut TestAppContext) -> bool {
        self.read(cx, |s| s.ws.form.as_ref().unwrap().shown(i))
    }
    /// The pause before a search, and the search.
    fn pause(&self, cx: &mut TestAppContext) {
        cx.executor().advance_clock(Duration::from_millis(500));
        cx.run_until_parked();
    }
}

#[gpui_kit::test]
fn every_tab_draws_its_rows_and_details(cx: &mut TestAppContext) {
    let ui = Ui::feeds(cx);
    for name in ["Soccer", "Following", "F1", "Calendar", "Films", "Weather"] {
        assert_eq!(ui.view(cx), name);
        assert_eq!(ui.rows(cx) == 0, name == "Films", "{name}");
        // Every row's own panel is drawn once.
        for _ in 0..ui.rows(cx).min(5) {
            ui.press("j", cx);
        }
        ui.press("right", cx);
    }
}

#[gpui_kit::test]
fn f_goes_through_the_lists_of_soccer(cx: &mut TestAppContext) {
    let ui = Ui::feeds(cx);
    let all = ui.rows(cx);
    ui.press("f", cx);
    let favourite = ui.rows(cx);
    ui.press("f", cx);
    let others = ui.rows(cx);
    assert!(favourite > 0 && others > 0, "{favourite} {others}");
    assert_eq!(favourite + others, all);
    ui.press("f", cx);
    assert_eq!(ui.rows(cx), all);
}

#[gpui_kit::test]
fn weather_keys_move_between_days(cx: &mut TestAppContext) {
    let ui = Ui::feeds(cx);
    ui.with(cx, |s| go(&mut s.ws, Module::Feeds, "Weather"));
    let day = |cx: &mut TestAppContext| ui.read(cx, |s| s.ws.selected().unwrap().title.clone());
    let first = day(cx);
    ui.press("l", cx);
    assert_ne!(day(cx), first);
    assert_eq!(ui.view(cx), "Weather", "l is the next day here, not the next tab");
    ui.press("h", cx);
    assert_eq!(day(cx), first);
    ui.press("right", cx);
    assert_ne!(ui.view(cx), "Weather");
}

#[gpui_kit::test]
fn a_film_is_searched_picked_and_saved_as_watched(cx: &mut TestAppContext) {
    let ui = Ui::feeds(cx);
    ui.with(cx, |s| go(&mut s.ws, Module::Feeds, "Films"));
    ui.press("n", cx);
    assert!(!ui.shown(at::ON, cx) && !ui.shown(at::RATING, cx), "only once it is watched");
    ui.input("neo", cx);
    ui.pause(cx);
    ui.press("ctrl-s", cx);
    assert!(ui.read(cx, |s| s.ws.form.is_some()), "a title that isn't picked can't be saved");
    ui.press("down enter", cx);
    assert!(ui.field(at::FILM, cx).contains("tt0234215"), "{}", ui.field(at::FILM, cx));
    ui.press("tab right", cx);
    assert_eq!(ui.field(at::STATUS, cx), "Watched");
    assert!(ui.shown(at::ON, cx) && ui.shown(at::RATING, cx));
    assert_eq!(ui.field(at::ON, cx), "2026-12-14");
    ui.with(cx, |s| {
        s.ws.type_into(at::ON, "2026-12-15");
        assert!(!s.ws.save(), "not a day in the future");
        s.ws.type_into(at::ON, "2026-12-13");
        // The reply for the picked film, as the first search only named it.
        s.ws.type_into(at::FILM, "tt0133093");
        s.ws.type_into(at::RATING, "9");
    });
    ui.press("ctrl-s", cx);
    assert!(ui.read(cx, |s| s.ws.form.is_none()), "{:?}", ui.read(cx, |s| s.ws.toast.clone()));
    assert_eq!(ui.read(cx, |s| s.ws.rows[0].title.clone()), "The Matrix");
}

#[gpui_kit::test]
fn episodes_are_picked_in_a_box(cx: &mut TestAppContext) {
    let ui = Ui::feeds(cx);
    ui.with(cx, |s| {
        go(&mut s.ws, Module::Feeds, "Films");
        s.ws.run(Action::New);
        s.ws.type_into(at::FILM, "tt0903747");
        assert!(s.ws.save(), "{:?}", s.ws.toast);
        s.ws.sync_now(None);
    });
    let progress = |cx: &mut TestAppContext| ui.read(cx, |s| s.ws.rows[0].cells[4].text.clone());
    assert_eq!(progress(cx), "[0/7, 0/13]");
    ui.press("s space right space", cx);
    assert_eq!(progress(cx), "[2/7, 0/13]");
    ui.press("left space", cx);
    assert_eq!(progress(cx), "[1/7, 0/13]", "the first is taken back");
    ui.press("down a", cx);
    assert_eq!(progress(cx), "[1/7, 13/13]", "the keys belong to the box");
    ui.press("up 5 enter escape", cx);
    ui.press("s", cx);
    ui.press("G enter escape", cx);
    assert_eq!(progress(cx), "[7/7, 13/13]", "everything up to the last");
    assert_eq!(ui.read(cx, |s| s.ws.rows[0].status.clone()), "Watched");
    ui.press("right", cx);
    assert_eq!(ui.view(cx), "Weather", "closed, so the tabs have the arrows again");
}

#[gpui_kit::test]
fn an_unwatched_film_has_no_date_or_rating(cx: &mut TestAppContext) {
    let ui = Ui::feeds(cx);
    ui.with(cx, |s| go(&mut s.ws, Module::Feeds, "Films"));
    ui.press("n", cx);
    ui.input("tt0133093", cx);
    ui.press("tab right left", cx);
    assert!(!ui.shown(at::ON, cx), "back to To watch");
    ui.press("ctrl-s", cx);
    assert!(ui.read(cx, |s| s.ws.form.is_none()), "{:?}", ui.read(cx, |s| s.ws.toast.clone()));
    let cells = ui.read(cx, |s| s.ws.rows[0].cells.iter().map(|c| c.text.clone()).collect::<Vec<_>>());
    assert!(!cells.iter().any(|c| c == "2026-12-14" || c.contains("/10")), "{cells:?}");
}

#[gpui_kit::test]
fn the_unit_and_the_place_of_the_weather_are_settings(cx: &mut TestAppContext) {
    let ui = Ui::feeds(cx);
    ui.with(cx, |s| {
        go(&mut s.ws, Module::Account, "Places");
        s.ws.run(Action::New);
        for (i, v) in [(0, "Office"), (1, "Marienplatz 1"), (3, "48.14, 11.58")] {
            s.ws.type_into(i, v);
        }
        assert!(s.ws.save(), "{:?}", s.ws.toast);
        go(&mut s.ws, Module::Feeds, "Weather");
    });
    let unit =
        |cx: &mut TestAppContext| ui.read(cx, |s| s.ws.options.get(Module::Feeds, "temperature").map(String::from));
    ui.press("t", cx);
    assert_eq!(unit(cx).as_deref(), Some("°F"), "kept with the other settings");
    ui.press("t", cx);
    assert_eq!(unit(cx), None, "the default isn't written");

    let used = |cx: &mut TestAppContext| {
        ui.read(cx, |s| {
            idazmahai_engine::modules::weather::places(&s.ws.cx()).unwrap().into_iter().find(|p| p.used).unwrap().name
        })
    };
    assert_eq!(used(cx), "Home");
    // Past Stats to Settings, where the place is the last line.
    ui.press("right right end enter", cx);
    assert!(ui.read(cx, |s| s.settings && s.asking.is_some()));
    ui.press("down enter", cx);
    if ui.read(cx, |s| s.asking.is_some()) {
        ui.press("enter", cx);
    }
    assert_eq!(used(cx), "Office");
}
