//! End-to-end flows through the UI state machine: keys in, database state out. Uses a temp
//! database, a fake clock and the cheap test KDF. Rendering is checked with ratatui's
//! `TestBackend` so every screen draws without panicking.

use std::sync::Arc;

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use termos_app::data::Db;
use termos_app::tui::app::{App, Effect, LineNumbers, Rows, Screen};
use termos_app::tui::view;
use termos_core::Clock;
use termos_core::settings::Module;
use termos_core::tasks::TaskStatus;
use termos_core::time::{FakeClock, Span};
use termos_store::queries::{EventView, TaskView};
use termos_vault::{KdfParams, Vault};

struct T {
    app: App,
    clock: Arc<FakeClock>,
    _dir: tempfile::TempDir,
}

fn open_at(dir: tempfile::TempDir, clock: Arc<FakeClock>) -> T {
    let db = Db::open(&dir.path().join("termos.db"), clock.clone() as Arc<dyn Clock>).unwrap();
    let app = App::new(db, Vault::with_params(KdfParams::INSECURE_FOR_TESTS), LineNumbers::Relative).unwrap();
    T { app, clock, _dir: dir }
}

fn fresh() -> T {
    open_at(tempfile::tempdir().unwrap(), Arc::new(FakeClock::at("2026-12-14T10:00:00", "Europe/Berlin")))
}

fn key(t: &mut T, code: KeyCode) -> Effect {
    t.app.key(KeyEvent::new(code, KeyModifiers::NONE))
}

fn typ(t: &mut T, s: &str) {
    for c in s.chars() {
        key(t, KeyCode::Char(c));
    }
}

fn line(t: &mut T, s: &str) -> Effect {
    typ(t, s);
    key(t, KeyCode::Enter)
}

/// Creates the account and lands on the main screen.
fn setup(t: &mut T) {
    assert!(matches!(t.app.screen, Screen::Setup));
    line(t, "kuol");
    line(t, "correct horse");
    line(t, "correct horse");
    assert!(matches!(t.app.screen, Screen::RecoveryKey(_)), "recovery key shown once after setup");
    key(t, KeyCode::Enter);
    assert!(matches!(t.app.screen, Screen::Main));
    assert!(t.app.unlocked());
}

fn render(t: &T) -> String {
    let mut term = Terminal::new(TestBackend::new(120, 40)).unwrap();
    term.draw(|f| view::draw(f, &t.app)).unwrap();
    let buf = term.backend().buffer().clone();
    buf.content().iter().map(|c| c.symbol()).collect()
}

#[test]
fn first_run_setup_then_lock_and_unlock() {
    let mut t = fresh();
    assert!(render(&t).contains("create your account"));
    setup(&mut t);
    assert!(render(&t).contains("TERMOS"));
    key(&mut t, KeyCode::Char('L'));
    assert!(matches!(t.app.screen, Screen::Login));
    assert!(render(&t).contains("locked"));
    line(&mut t, "correct horse");
    assert!(matches!(t.app.screen, Screen::Main));
}

#[test]
fn setup_rejects_mismatched_and_short_passwords() {
    let mut t = fresh();
    line(&mut t, "kuol");
    line(&mut t, "short");
    assert!(t.app.auth_message.as_deref().unwrap().contains("8 characters"));
    line(&mut t, "correct horse");
    line(&mut t, "correct horsf");
    assert!(t.app.auth_message.as_deref().unwrap().contains("don't match"));
    assert!(matches!(t.app.screen, Screen::Setup));
}

/// P-01: a failed unlock is saved (the lockout counter survives a restart).
#[test]
fn failed_unlock_is_saved() {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(FakeClock::at("2026-12-14T10:00:00", "Europe/Berlin"));
    let path = dir.path().to_path_buf();
    let mut t = open_at(dir, clock.clone());
    setup(&mut t);
    key(&mut t, KeyCode::Char('L'));
    line(&mut t, "wrong password");
    assert!(matches!(t.app.screen, Screen::Login));
    assert!(t.app.auth_message.is_some());
    drop(t.app);
    // Reopen the same database: the failure must have been written.
    let db = Db::open(&path.join("termos.db"), clock as Arc<dyn Clock>).unwrap();
    let auth = db
        .block_on(async {
            let mut c = db.store().read().await.unwrap();
            termos_store::auth::load_auth(&mut c).await
        })
        .unwrap()
        .unwrap();
    assert_eq!(auth.failed_attempts, 1);
}

#[test]
fn recover_with_the_recovery_key() {
    let mut t = fresh();
    line(&mut t, "kuol");
    line(&mut t, "correct horse");
    line(&mut t, "correct horse");
    let phrase = match &t.app.screen {
        Screen::RecoveryKey(p) => secrecy::ExposeSecret::expose_secret(p).to_string(),
        _ => panic!("no recovery key"),
    };
    key(&mut t, KeyCode::Enter);
    key(&mut t, KeyCode::Char('L'));
    key(&mut t, KeyCode::Tab); // forgot password → recovery key
    line(&mut t, &phrase);
    line(&mut t, "battery staple");
    line(&mut t, "battery staple");
    assert!(matches!(t.app.screen, Screen::Main), "{:?}", t.app.auth_message);
    key(&mut t, KeyCode::Char('L'));
    line(&mut t, "battery staple");
    assert!(matches!(t.app.screen, Screen::Main));
}

#[test]
fn create_start_complete_a_task() {
    let mut t = fresh();
    setup(&mut t);
    assert_eq!(t.app.module, Module::Tasks);
    key(&mut t, KeyCode::Char('n'));
    assert!(t.app.edit.is_some());
    assert!(!t.app.edit.as_ref().unwrap().can_save(), "title is required");
    key(&mut t, KeyCode::Enter); // edit Title
    line(&mut t, "Renew passport");
    assert!(t.app.edit.as_ref().unwrap().can_save());
    assert!(render(&t).contains("Changes"));
    key(&mut t, KeyCode::Char('w'));
    assert!(t.app.edit.is_none());
    assert_eq!(t.app.rows.len(), 1);
    key(&mut t, KeyCode::Char('s'));
    key(&mut t, KeyCode::Char('c'));
    let done = t.app.db().tasks(TaskView::Done).unwrap();
    assert_eq!(done.len(), 1);
    assert_eq!(done[0].status, TaskStatus::Done);
    assert_eq!(done[0].title.as_str(), "Renew passport");
    // The change log has create, start, complete.
    let h = t.app.db().history::<termos_core::tasks::TaskData>(done[0].meta.id, 10).unwrap();
    let actions: Vec<&str> = h.iter().rev().map(|(a, _)| a.as_str()).collect();
    assert_eq!(actions, ["create", "start", "complete"]);
}

#[test]
fn edit_session_shows_rule_violations_and_refuses_to_save() {
    let mut t = fresh();
    setup(&mut t);
    key(&mut t, KeyCode::Char('n'));
    key(&mut t, KeyCode::Enter);
    line(&mut t, "Plan trip");
    // Due date (field 3), then a review date after it → T4.
    key(&mut t, KeyCode::Char('j'));
    key(&mut t, KeyCode::Char('j'));
    key(&mut t, KeyCode::Enter);
    t.app.key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
    line(&mut t, "2026-12-20 17:00");
    key(&mut t, KeyCode::Char('j'));
    key(&mut t, KeyCode::Char('j'));
    key(&mut t, KeyCode::Enter);
    line(&mut t, "2026-12-28");
    let s = t.app.edit.as_ref().unwrap();
    assert!(!s.can_save());
    assert!(format!("{:?}", s.checks).contains("T4"), "{:?}", s.checks);
    key(&mut t, KeyCode::Char('w'));
    assert!(t.app.edit.is_some(), "save refused");
    key(&mut t, KeyCode::Char('x')); // clear the review date
    assert!(t.app.edit.as_ref().unwrap().can_save());
    key(&mut t, KeyCode::Char('w'));
    assert!(t.app.edit.is_none());
}

#[test]
fn bad_input_is_reported_with_the_expected_syntax() {
    let mut t = fresh();
    setup(&mut t);
    key(&mut t, KeyCode::Char('n'));
    key(&mut t, KeyCode::Char('j'));
    key(&mut t, KeyCode::Char('j'));
    key(&mut t, KeyCode::Enter);
    t.app.key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
    line(&mut t, "someday");
    let s = t.app.edit.as_ref().unwrap();
    assert!(s.checks.iter().any(|c| format!("{c:?}").contains("due date")));
}

#[test]
fn trash_undo_restore_and_purge() {
    let mut t = fresh();
    setup(&mut t);
    key(&mut t, KeyCode::Char('n'));
    key(&mut t, KeyCode::Enter);
    line(&mut t, "Throwaway");
    key(&mut t, KeyCode::Char('w'));
    key(&mut t, KeyCode::Char('d'));
    assert_eq!(t.app.rows.len(), 0);
    key(&mut t, KeyCode::Char('u'));
    assert_eq!(t.app.rows.len(), 1, "undo restores");
    key(&mut t, KeyCode::Char('d'));
    // Account → Trash
    key(&mut t, KeyCode::Char('g'));
    key(&mut t, KeyCode::Char('a'));
    key(&mut t, KeyCode::Char(']'));
    key(&mut t, KeyCode::Char(']'));
    assert!(matches!(&t.app.rows, Rows::Trash(v) if v.len() == 1));
    key(&mut t, KeyCode::Char('D'));
    line(&mut t, "wrong");
    assert_eq!(t.app.rows.len(), 1, "typed confirmation must match");
    key(&mut t, KeyCode::Char('D'));
    line(&mut t, "Throwaway");
    assert_eq!(t.app.rows.len(), 0);
    assert!(t.app.db().tasks(TaskView::All).unwrap().is_empty());
}

#[test]
fn events_and_attendance() {
    let mut t = fresh();
    setup(&mut t);
    key(&mut t, KeyCode::Char('g'));
    key(&mut t, KeyCode::Char('e'));
    assert_eq!(t.app.module, Module::Events);
    key(&mut t, KeyCode::Char('n'));
    key(&mut t, KeyCode::Enter);
    line(&mut t, "Dentist");
    key(&mut t, KeyCode::Char('w'));
    assert_eq!(t.app.db().events(EventView::Upcoming).unwrap().len(), 1);
    key(&mut t, KeyCode::Char('a'));
    assert!(t.app.toast.as_ref().unwrap().1, "attended before the end is refused");
    t.clock.advance(Span::new().hours(3));
    key(&mut t, KeyCode::Char(']')); // Past
    assert_eq!(t.app.rows.len(), 1);
    key(&mut t, KeyCode::Char('a'));
    assert!(t.app.db().events(EventView::Past).unwrap()[0].attended);
}

#[test]
fn wiki_notes_come_from_the_editor() {
    let mut t = fresh();
    setup(&mut t);
    key(&mut t, KeyCode::Char('g'));
    key(&mut t, KeyCode::Char('w'));
    key(&mut t, KeyCode::Char('n'));
    key(&mut t, KeyCode::Enter);
    line(&mut t, "Rust notes");
    key(&mut t, KeyCode::Char('j'));
    assert!(matches!(key(&mut t, KeyCode::Char('E')), Effect::Editor { .. }));
    t.app.editor_done(Some("# Ownership\n- one owner\n".into()));
    key(&mut t, KeyCode::Char('w'));
    let w = t.app.db().wikis().unwrap();
    assert_eq!(w.len(), 1);
    assert!(w[0].notes.as_str().starts_with("# Ownership"));
    key(&mut t, KeyCode::Enter);
    assert!(render(&t).contains("Ownership"));
}

#[test]
fn modes_disable_modules() {
    let mut t = fresh();
    setup(&mut t);
    let names: Vec<String> = t.app.modes.iter().map(|m| m.name.as_str().to_string()).collect();
    assert!(!names.is_empty());
    // Find a mode without Events, switch to it, and check `ge` is refused.
    let Some(m) = t.app.modes.iter().find(|m| !m.modules.contains(&Module::Events)).cloned() else {
        return;
    };
    key(&mut t, KeyCode::Char(':'));
    line(&mut t, &format!("mode {}", m.name.as_str()));
    assert_eq!(t.app.active_mode.as_ref().unwrap().meta.id, m.meta.id);
    key(&mut t, KeyCode::Char('g'));
    key(&mut t, KeyCode::Char('e'));
    assert_ne!(t.app.module, Module::Events);
    assert!(t.app.toast.as_ref().unwrap().1);
}

#[test]
fn quit_asks_when_there_are_unsaved_changes() {
    let mut t = fresh();
    setup(&mut t);
    key(&mut t, KeyCode::Char('n'));
    key(&mut t, KeyCode::Enter);
    line(&mut t, "Unsaved");
    key(&mut t, KeyCode::Char(':'));
    assert_eq!(line(&mut t, "q"), Effect::None);
    assert_eq!(line(&mut t, "y"), Effect::Quit);
}

#[test]
fn every_screen_renders_at_small_and_large_sizes() {
    let mut t = fresh();
    setup(&mut t);
    for (w, h) in [(80, 24), (106, 52), (213, 52), (40, 10)] {
        for m in ['t', 'e', 'w', 'f', 'a'] {
            key(&mut t, KeyCode::Char('g'));
            key(&mut t, KeyCode::Char(m));
            let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
            term.draw(|f| view::draw(f, &t.app)).unwrap();
        }
    }
    key(&mut t, KeyCode::Char('?'));
    assert!(render(&t).contains("Keys"));
}

#[test]
fn passwd_changes_the_password() {
    let mut t = fresh();
    setup(&mut t);
    key(&mut t, KeyCode::Char(':'));
    line(&mut t, "passwd");
    line(&mut t, "correct horse");
    line(&mut t, "new password!");
    line(&mut t, "new password!");
    assert!(!t.app.toast.as_ref().unwrap().1, "{:?}", t.app.toast);
    key(&mut t, KeyCode::Char('L'));
    line(&mut t, "new password!");
    assert!(matches!(t.app.screen, Screen::Main));
}
