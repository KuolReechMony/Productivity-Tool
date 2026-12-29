//! Me, driven by keys: the profile, a contact's checks, an API key tested on another thread and
//! hidden until asked for, and the trash.

use std::sync::Arc;
use std::time::Duration;

use gpui_kit::base::Root;
use gpui_kit::prelude::*;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{Entity, TestAppContext, WindowHandle, px, size};
use idazmahai_app::shell::Shell;
use idazmahai_app::theme;
use idazmahai_core::Clock;
use idazmahai_core::time::FakeClock;
use idazmahai_engine::action::Action;
use idazmahai_engine::data::Db;
use idazmahai_engine::feeds::http::Recorded;
use idazmahai_engine::workspace::{Access, Workspace};
use idazmahai_vault::{KdfParams, Vault};

struct Ui {
    window: WindowHandle<Root>,
    shell: Entity<Shell>,
    _dir: tempfile::TempDir,
}

impl Ui {
    /// Signed up on Monday 14 December 2026, 10:00, in Me → `tab`. The provider answers with
    /// `http`.
    fn open(tab: &str, http: Recorded, cx: &mut TestAppContext) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let clock: Arc<dyn Clock> = Arc::new(FakeClock::at("2026-12-14T10:00:00", "Europe/Berlin"));
        let db = Db::open(&dir.path().join("idazmahai.db"), clock).unwrap();
        let mut ws = Workspace::new(db, Vault::with_params(KdfParams::INSECURE_FOR_TESTS)).unwrap();
        ws.set_http(Arc::new(http));
        cx.update(|cx| {
            gpui_kit::init(cx);
            theme::apply(cx);
        });
        let mut shell = None;
        let window = cx.open_window(size(px(1440.), px(900.)), |window, cx| {
            let view = cx.new(|cx| Shell::new(ws, None, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        cx.run_until_parked();
        let ui = Self { window, shell: shell.unwrap(), _dir: dir };
        ui.input("ane", cx);
        ui.press("tab", cx);
        ui.input("correct horse", cx);
        ui.press("tab", cx);
        ui.input("correct horse", cx);
        ui.press("enter", cx);
        cx.executor().advance_clock(Duration::from_millis(100));
        cx.run_until_parked();
        ui.press("space enter g p", cx);
        ui.tab(tab, cx);
        ui
    }

    fn tab(&self, name: &str, cx: &mut TestAppContext) {
        for _ in 0..12 {
            if self.read(cx, |s| s.view_name() == name) {
                return;
            }
            self.press("right", cx);
        }
        panic!("no tab {name}");
    }

    fn press(&self, keys: &str, cx: &mut TestAppContext) {
        for k in keys.split(' ') {
            cx.update_window(self.window.into(), |_, window, cx| window.press(k, cx)).unwrap();
            cx.run_until_parked();
        }
    }

    fn input(&self, text: &str, cx: &mut TestAppContext) {
        cx.update_window(self.window.into(), |_, window, cx| window.input(text, cx)).unwrap();
        cx.run_until_parked();
    }

    fn read<R>(&self, cx: &mut TestAppContext, f: impl FnOnce(&Shell) -> R) -> R {
        self.shell.read_with(cx, |s, _| f(s))
    }

    fn toast(&self, cx: &mut TestAppContext) -> String {
        self.read(cx, |s| s.ws.toast.as_ref().map(|t| t.0.clone()).unwrap_or_default())
    }

    /// A cell of the row called `title`.
    fn cell(&self, title: &str, col: usize, cx: &mut TestAppContext) -> String {
        self.read(cx, |s| s.ws.rows.iter().find(|r| r.title == title).unwrap().cells[col].text.clone())
    }
}

#[gpui_kit::test]
fn a_time_zone_is_picked_from_the_list(cx: &mut TestAppContext) {
    let ui = Ui::open("Profile", Recorded::new(), cx);
    ui.press("j e", cx);
    ui.input("madrid", cx);
    ui.press("enter ctrl-s", cx);
    assert_eq!(ui.read(cx, |s| s.ws.rows[1].cells[1].text.clone()), "Europe/Madrid (UTC+01:00)");
    assert_eq!(ui.read(cx, |s| s.ws.cursor), 1, "the selection stays");
}

#[gpui_kit::test]
fn a_contact_needs_hours_with_its_number(cx: &mut TestAppContext) {
    let ui = Ui::open("Contacts", Recorded::new(), cx);
    ui.press("n", cx);
    ui.input("Iker Zubizarreta", cx);
    ui.press("tab", cx);
    ui.input("iker@", cx);
    ui.press("tab", cx);
    ui.input("+34 629 140 773", cx);
    ui.press("ctrl-s", cx);
    let problems = ui.read(cx, |s| {
        s.ws.form.as_ref().unwrap().problems.iter().map(|p| (p.field, p.message.clone())).collect::<Vec<_>>()
    });
    assert_eq!(
        problems,
        [
            (Some(1), "this is not a valid e-mail address".into()),
            (Some(3), "add reachable hours for this phone number".into())
        ]
    );
    ui.press("tab", cx);
    ui.input("Mo-Fr 09:00-18:00", cx);
    ui.press("shift-tab shift-tab", cx);
    ui.input("example.com", cx);
    ui.press("ctrl-s", cx);
    assert_eq!(ui.cell("Iker Zubizarreta", 1, cx), "iker@example.com");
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
    let ui = Ui::open("Integrations", http, cx);
    let omdb = ui.read(cx, |s| s.ws.rows.iter().position(|r| r.title == "OMDb").unwrap());
    cx.update_window(ui.window.into(), |_, _, cx| ui.shell.update(cx, |s, cx| s.select(omdb, cx))).unwrap();
    assert_eq!(ui.cell("OMDb", 2, cx), "Needs a key");
    ui.press("K", cx);
    ui.input("bad", cx);
    ui.press("enter", cx);
    assert_eq!(ui.cell("OMDb", 2, cx), "Failing", "a refused key shows at once");
    ui.press("j", cx);
    assert_eq!(ui.read(cx, |s| s.ws.cursor), omdb, "the form stays open, and has the keys");
    ui.press("ctrl-a", cx);
    ui.input("down", cx);
    ui.press("ctrl-s", cx);
    assert_eq!(ui.cell("OMDb", 2, cx), "Failing", "and so does a provider that is down");
    ui.press("ctrl-a", cx);
    ui.input("good0123456789", cx);
    ui.press("ctrl-s", cx);
    assert!(ui.toast(cx).contains("works"), "{}", ui.toast(cx));
    assert_eq!((ui.cell("OMDb", 2, cx), ui.cell("OMDb", 3, cx)), ("Working".into(), "Saved".into()));
    let leaks = |s: &Shell| format!("{:?} {:?}", s.ws.rows, s.ws.messages);
    assert!(!ui.read(cx, leaks).contains("6789"), "not even the end of the key is in a row or message");
    // The panel is closed: keys move the selection again. Revoking asks first.
    ui.press("X escape", cx);
    assert_eq!(ui.cell("OMDb", 3, cx), "Saved");
    ui.press("X X", cx);
    assert_eq!((ui.cell("OMDb", 2, cx), ui.cell("OMDb", 3, cx)), ("Needs a key".into(), "Missing".into()));
}

#[gpui_kit::test]
fn locking_forgets_a_typed_key(cx: &mut TestAppContext) {
    let ui = Ui::open("Integrations", Recorded::new(), cx);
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
    let ui = Ui::open("Tags", Recorded::new(), cx);
    ui.press("n", cx);
    ui.input("travel", cx);
    ui.press("ctrl-s n", cx);
    ui.input("#Travel", cx);
    let taken = ui.read(cx, |s| s.ws.form.as_ref().unwrap().problems[0].message.clone());
    assert_eq!(taken, "you already have a tag called travel");
    ui.press("escape q d", cx);
    ui.tab("Trash", cx);
    assert_eq!(ui.read(cx, |s| s.ws.rows.len()), 1);
    ui.press("D escape", cx);
    assert_eq!(ui.read(cx, |s| s.ws.rows.len()), 1);
    ui.press("D j D", cx);
    assert!(ui.read(cx, |s| s.ws.rows.is_empty()));
    // From the button and the palette as well: the engine is never asked to delete by itself.
    ui.tab("Tags", cx);
    ui.press("n", cx);
    ui.input("food", cx);
    ui.press("ctrl-s d", cx);
    ui.tab("Trash", cx);
    cx.update_window(ui.window.into(), |_, window, cx| {
        ui.shell.update(cx, |s, cx| s.run(Action::DeleteForever, window, cx))
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(ui.read(cx, |s| s.ws.rows.len()), 1);
    ui.press("escape r", cx);
    assert!(ui.read(cx, |s| s.ws.rows.is_empty()), "restored");
}
