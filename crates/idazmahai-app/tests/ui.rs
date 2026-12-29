//! The app driven by keys in a window without a screen: sign up, lock, every tab of every
//! module, and a task from new to done.

use std::sync::Arc;
use std::time::Duration;

use gpui_kit::base::Root;
use gpui_kit::prelude::*;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{Entity, TestAppContext, WindowHandle, px, size};
use idazmahai_app::shell::Shell;
use idazmahai_app::{keys, theme};
use idazmahai_core::Clock;
use idazmahai_core::time::FakeClock;
use idazmahai_engine::data::Db;
use idazmahai_engine::feeds::http::Recorded;
use idazmahai_engine::screen::Secret;
use idazmahai_engine::workspace::{Access, Workspace};
use idazmahai_vault::{KdfParams, Vault};

struct Ui {
    window: WindowHandle<Root>,
    shell: Entity<Shell>,
    _dir: tempfile::TempDir,
}

impl Ui {
    /// A new app on Monday 14 December 2026, 10:00, with nobody signed up.
    fn new(cx: &mut TestAppContext) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let clock: Arc<dyn Clock> = Arc::new(FakeClock::at("2026-12-14T10:00:00", "Europe/Berlin"));
        let db = Db::open(&dir.path().join("idazmahai.db"), clock).unwrap();
        let mut ws = Workspace::new(db, Vault::with_params(KdfParams::INSECURE_FOR_TESTS)).unwrap();
        ws.set_http(Arc::new(Recorded::new()));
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
        Self { window, shell: shell.unwrap(), _dir: dir }
    }

    /// Signed up and past the recovery key.
    fn open(cx: &mut TestAppContext) -> Self {
        let ui = Self::new(cx);
        ui.sign_up(cx);
        ui.press("space enter", cx);
        assert_eq!(ui.read(cx, |s| s.ws.access()), Access::Open);
        ui
    }

    fn sign_up(&self, cx: &mut TestAppContext) {
        self.input("ane", cx);
        self.press("tab", cx);
        self.input("correct horse", cx);
        self.press("tab", cx);
        self.input("correct horse", cx);
        self.press("enter", cx);
        self.wait(cx);
    }

    /// Presses these keys one after the other, drawing after each.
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

    /// Lets the work that waits for a "Checking…" to be drawn happen.
    fn wait(&self, cx: &mut TestAppContext) {
        cx.executor().advance_clock(Duration::from_millis(100));
        cx.run_until_parked();
    }

    fn read<R>(&self, cx: &mut TestAppContext, f: impl FnOnce(&Shell) -> R) -> R {
        self.shell.read_with(cx, |s, _| f(s))
    }

    /// The value of field `i` of the open form.
    fn field(&self, i: usize, cx: &mut TestAppContext) -> String {
        self.read(cx, |s| s.ws.form.as_ref().unwrap().fields[i].value().unwrap_or_default().to_string())
    }
}

#[gpui_kit::test]
fn recovery_key_is_confirmed_and_the_lock_asks_for_the_password(cx: &mut TestAppContext) {
    let ui = Ui::new(cx);
    ui.sign_up(cx);
    assert!(ui.read(cx, |s| s.gate.showing_key()));
    ui.press("enter", cx);
    assert!(ui.read(cx, |s| s.gate.showing_key()), "only goes away once it is saved");
    ui.press("space enter", cx);
    assert!(!ui.read(cx, |s| s.gate.showing_key()));

    ui.press("ctrl-l", cx);
    assert_eq!(ui.read(cx, |s| s.ws.access()), Access::Locked);
    ui.input("wrong password", cx);
    ui.press("enter", cx);
    ui.wait(cx);
    assert_eq!(ui.read(cx, |s| s.ws.access()), Access::Locked);
    ui.press("ctrl-a", cx);
    ui.input("correct horse", cx);
    ui.press("enter", cx);
    ui.wait(cx);
    assert_eq!(ui.read(cx, |s| s.ws.access()), Access::Open);
}

#[gpui_kit::test]
fn every_tab_and_its_new_form_opens(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    let modules = ui.read(cx, |s| s.ws.modules.iter().map(|m| (m.module, m.views.len())).collect::<Vec<_>>());
    for (m, views) in modules {
        ui.press(&format!("g {}", keys::go(m)), cx);
        assert_eq!(ui.read(cx, |s| s.ws.module().module), m);
        for i in 0..views {
            assert_eq!(ui.read(cx, |s| (s.settings, s.ws.sub())), (false, i), "{m:?}");
            // The first Escape may only close a calendar or list that opened with the form.
            ui.press("n escape escape", cx);
            let open = ui.read(cx, |s| s.ws.form.is_some() || s.editors.is_some() || s.asking.is_some());
            assert!(!open, "{m:?} {i}: an untouched form closes without a question");
            ui.press("right", cx);
        }
        assert!(ui.read(cx, |s| s.settings), "{m:?}: Settings is the last tab");
    }
}

#[gpui_kit::test]
fn a_task_from_new_to_done(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    ui.press("g t n ctrl-s", cx);
    assert!(ui.read(cx, |s| s.ws.form.is_some()), "a title is required");
    ui.input("Renew passport", cx);
    ui.press("ctrl-s", cx);
    assert!(ui.read(cx, |s| s.ws.form.is_none()), "{:?}", ui.read(cx, |s| s.ws.toast.clone()));
    assert_eq!(ui.read(cx, |s| s.ws.rows.len()), 1);
    ui.press("s c", cx);
    assert!(ui.read(cx, |s| s.ws.rows.is_empty()), "a done task leaves Open");
}

#[gpui_kit::test]
fn unsaved_changes_wait_for_an_answer(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    ui.press("g t n", cx);
    ui.input("Half a thought", cx);
    ui.press("escape", cx);
    assert!(ui.read(cx, |s| s.ws.form.is_some()), "asks first");
    ui.press("escape", cx);
    assert_eq!(ui.field(0, cx), "Half a thought");
}

#[gpui_kit::test]
fn a_statistic_over_two_chosen_periods(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    ui.press("g t n", cx);
    ui.input("Renew passport", cx);
    ui.press("ctrl-s h h space p", cx);
    let periods = |cx: &mut TestAppContext| ui.read(cx, |s| s.ws.periods().unwrap());
    // The other period.
    ui.press("alt-2 enter", cx);
    assert!(ui.read(cx, |s| s.period.is_some()), "last month is already the other period");
    // Tomorrow hasn't happened.
    ui.press("ctrl-a", cx);
    ui.input("2026-12-14..2026-12-15", cx);
    ui.press("enter", cx);
    assert!(ui.read(cx, |s| s.period.is_some()));
    ui.press("ctrl-a", cx);
    ui.input("2026-12-14", cx);
    // A first day, then the last one: there is no later day to move to.
    ui.press("space down", cx);
    assert!(ui.read(cx, |s| s.period.is_some()));
    ui.press("ctrl-a", cx);
    ui.input("this year", cx);
    ui.press("enter", cx);
    assert!(ui.read(cx, |s| s.period.is_none()));
    assert_eq!(periods(cx), ["this year", "last month"]);
}

#[gpui_kit::test]
fn security_shows_one_thing_at_a_time_and_a_new_key_once(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    ui.press("g p l", cx);
    assert_eq!(ui.read(cx, |s| s.view_name()), "Security");
    let peeked = |cx: &mut TestAppContext| ui.read(cx, |s| s.ws.peeked().map(|p| p.secret));
    ui.press("p", cx);
    assert_eq!(peeked(cx), None, "nothing can be changed before it is open");
    ui.press("enter", cx);
    assert_eq!(peeked(cx), Some(Secret::Password));

    // A new password.
    ui.press("p", cx);
    for text in ["correct horse", "battery staple", "battery staple"] {
        ui.input(text, cx);
        ui.press("enter", cx);
    }
    ui.wait(cx);
    assert_eq!(ui.read(cx, |s| s.ws.toast.clone().map(|t| t.0)).as_deref(), Some("password changed"));

    // A new recovery key needs it, and is shown until it is saved.
    ui.press("G enter K", cx);
    assert_eq!(peeked(cx), Some(Secret::RecoveryKey));
    ui.input("correct horse", cx);
    ui.press("enter", cx);
    ui.wait(cx);
    assert!(!ui.read(cx, |s| s.gate.showing_key()), "the old password is refused");
    ui.press("ctrl-a", cx);
    ui.input("battery staple", cx);
    ui.press("enter", cx);
    ui.wait(cx);
    assert!(ui.read(cx, |s| s.gate.showing_key()));
    ui.press("space enter", cx);
    assert!(!ui.read(cx, |s| s.gate.showing_key()));

    // Locking forgets a half-typed password.
    ui.press("g g enter p", cx);
    ui.input("half", cx);
    ui.press("ctrl-l", cx);
    ui.input("battery staple", cx);
    ui.press("enter", cx);
    ui.wait(cx);
    assert_eq!(ui.read(cx, |s| s.ws.access()), Access::Open);
    ui.press("j", cx);
    assert_eq!(ui.read(cx, |s| s.ws.cursor), 1, "the panel is gone, so keys move the list again");
}

#[gpui_kit::test]
fn a_forgotten_password_is_reset_with_the_key(cx: &mut TestAppContext) {
    let ui = Ui::new(cx);
    ui.sign_up(cx);
    ui.press("c space enter ctrl-l", cx);
    let key = cx.read_from_clipboard().and_then(|c| c.text()).expect("the key was copied");
    ui.press("alt-f", cx);
    ui.input(&key, cx);
    ui.press("enter", cx);
    for text in ["battery staple", "battery staple"] {
        ui.input(text, cx);
        ui.press("enter", cx);
    }
    ui.wait(cx);
    assert_eq!(ui.read(cx, |s| s.ws.access()), Access::Open);
    ui.press("ctrl-l", cx);
    ui.input("battery staple", cx);
    ui.press("enter", cx);
    ui.wait(cx);
    assert_eq!(ui.read(cx, |s| s.ws.access()), Access::Open);
}
