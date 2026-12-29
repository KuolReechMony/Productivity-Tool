//! The harness of the app's tests: a window without a screen, driven by keys.
#![allow(dead_code)]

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
use idazmahai_engine::data::Db;
use idazmahai_engine::feeds::http::Recorded;
use idazmahai_engine::workspace::{Access, Workspace};
use idazmahai_vault::{KdfParams, Vault};

/// The app in a window without a screen, on a temporary database.
pub struct Ui {
    pub window: WindowHandle<Root>,
    pub shell: Entity<Shell>,
    _dir: tempfile::TempDir,
}

impl Ui {
    /// A new app on Monday 14 December 2026, 10:00, with nobody signed up.
    pub fn new(cx: &mut TestAppContext) -> Self {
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
    pub fn open(cx: &mut TestAppContext) -> Self {
        let ui = Self::new(cx);
        ui.sign_up(cx);
        ui.press("space enter", cx);
        assert_eq!(ui.read(cx, |s| s.ws.access()), Access::Open);
        ui
    }

    /// Fills the sign up form.
    pub fn sign_up(&self, cx: &mut TestAppContext) {
        self.input("ane", cx);
        self.press("tab", cx);
        self.input("correct horse", cx);
        self.press("tab", cx);
        self.input("correct horse", cx);
        self.press("enter", cx);
        self.wait(cx);
    }

    /// Presses these keys one after the other, drawing after each.
    pub fn press(&self, keys: &str, cx: &mut TestAppContext) {
        for k in keys.split(' ') {
            cx.update_window(self.window.into(), |_, window, cx| window.press(k, cx)).unwrap();
            cx.run_until_parked();
        }
    }

    /// Types text into whatever has the keys.
    pub fn input(&self, text: &str, cx: &mut TestAppContext) {
        cx.update_window(self.window.into(), |_, window, cx| window.input(text, cx)).unwrap();
        cx.run_until_parked();
    }

    /// Lets the work that waits for a "Checking…" to be drawn happen.
    pub fn wait(&self, cx: &mut TestAppContext) {
        cx.executor().advance_clock(Duration::from_millis(100));
        cx.run_until_parked();
    }

    /// Looks at the window's state.
    pub fn read<R>(&self, cx: &mut TestAppContext, f: impl FnOnce(&Shell) -> R) -> R {
        self.shell.read_with(cx, |s, _| f(s))
    }

    /// The value of field `i` of the open form.
    pub fn field(&self, i: usize, cx: &mut TestAppContext) -> String {
        self.read(cx, |s| s.ws.form.as_ref().unwrap().fields[i].value().unwrap_or_default().to_string())
    }
}
