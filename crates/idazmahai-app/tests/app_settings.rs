//! The app settings, driven by keys. One test, because the look and the keys are the same for the
//! whole process.

// On its own, because it changes the look and the keys of the whole program.
#[path = "all/common/mod.rs"]
mod common;

use common::Ui;
use gpui_kit::TestAppContext;
use idazmahai_app::app_settings::AppSettings;
use idazmahai_app::keys;
use idazmahai_app::theme::{Choice, dates};
use idazmahai_core::settings::Module;
use idazmahai_engine::action::Action;
use idazmahai_engine::config::Config;
use idazmahai_engine::paths::Paths;

#[gpui_kit::test]
fn settings_hold_at_once_and_are_saved(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths { data_dir: dir.path().join("data"), config_dir: dir.path().join("config") };
    let ui = Ui::open(cx);
    ui.shell.update(cx, |s, _| s.app = AppSettings::new(Config::default(), Some(paths.clone())));

    // Appearance: the date format is the last row.
    ui.press("g ,", cx);
    assert!(ui.read(cx, |s| s.app.open));
    ui.press("j j j j l", cx);
    assert_eq!(dates("due 2026-12-15 17:00 (tomorrow)"), "due 15/12/2026 17:00 (tomorrow)");
    assert_eq!(dates("12026-12-15 · #2026-1"), "12026-12-15 · #2026-1", "only whole dates");
    ui.press("k l", cx);
    assert_eq!(Choice::RowNumbers.chosen(), 1);

    // Shortcuts: a taken key is refused, and says why.
    ui.press("2 /", cx);
    ui.input("complete", cx);
    ui.press("enter enter s", cx);
    assert_eq!(keys::key(Action::Complete), "c", "s starts a task");
    ui.press("n", cx);
    assert_eq!(keys::key(Action::Complete), "c", "n is new everywhere");
    ui.press("y", cx);
    assert_eq!(keys::key(Action::Complete), "y");

    // Locking: checked while it is typed.
    ui.press("3 enter ctrl-a", cx);
    ui.input("5s", cx);
    ui.press("enter escape enter ctrl-a", cx);
    ui.input("1h", cx);
    ui.press("enter", cx);
    // Modules: Tasks stays.
    ui.press("5 space j space", cx);
    assert!(!ui.read(cx, |s| s.app.on_rail(Module::Notifications)));
    assert!(ui.read(cx, |s| s.app.on_rail(Module::Tasks)));

    let c = Config::load(&paths.config_file()).unwrap();
    assert_eq!((c.app.dates.as_str(), c.app.row_numbers.as_str()), ("DD/MM/YYYY", "relative"));
    assert_eq!(c.keys.get("Complete").map(String::as_str), Some("y"));
    assert_eq!(c.security.auto_lock_after, "1h");
    assert_eq!(c.app.hidden, ["Notifications"]);

    // The new key works where the action does.
    ui.press("g t n", cx);
    assert!(!ui.read(cx, |s| s.app.open));
    ui.input("Renew passport", cx);
    ui.press("ctrl-s s y", cx);
    assert!(ui.read(cx, |s| s.ws.rows.is_empty()));

    // Everything back.
    ui.press("g , 2 R 1 R", cx);
    let c = Config::load(&paths.config_file()).unwrap();
    assert!(c.keys.is_empty() && c.app.dates == "YYYY-MM-DD");
    assert_eq!(keys::key(Action::Complete), "c");
}
