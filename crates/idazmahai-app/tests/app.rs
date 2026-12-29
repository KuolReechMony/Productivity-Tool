//! End-to-end flows through the UI state machine: keys in, database state out. Uses a temp
//! database, a fake clock and the cheap test KDF. Rendering is checked with ratatui's
//! `TestBackend` so every screen draws without panicking.

use std::sync::Arc;

use idazmahai_app::tui::app::{App, Effect, LineNumbers, Screen, SecretKind};
use idazmahai_app::tui::view;
use idazmahai_core::Clock;
use idazmahai_core::settings::Module;
use idazmahai_core::tasks::{TaskData, TaskStatus};
use idazmahai_core::time::{FakeClock, Span};
use idazmahai_engine::data::Db;
use idazmahai_engine::picker::Picker;
use idazmahai_store::queries::{EventView, TaskView};
use idazmahai_vault::{KdfParams, Vault};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use secrecy::ExposeSecret;

struct T {
    app: App,
    clock: Arc<FakeClock>,
    _dir: tempfile::TempDir,
}

fn open_at(dir: tempfile::TempDir, clock: Arc<FakeClock>) -> T {
    let db = Db::open(&dir.path().join("idazmahai.db"), clock.clone() as Arc<dyn Clock>).unwrap();
    let app = App::new(db, Vault::with_params(KdfParams::INSECURE_FOR_TESTS), LineNumbers::Relative).unwrap();
    T { app, clock, _dir: dir }
}

fn fresh() -> T {
    open_at(tempfile::tempdir().unwrap(), Arc::new(FakeClock::at("2026-12-14T10:00:00", "Europe/Berlin")))
}

fn key(t: &mut T, code: KeyCode) -> Effect {
    t.app.key(KeyEvent::new(code, KeyModifiers::NONE))
}

fn ctrl(t: &mut T, c: char) -> Effect {
    t.app.key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL))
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

fn go(t: &mut T, window: char) {
    key(t, KeyCode::Char('g'));
    key(t, KeyCode::Char(window));
}

/// Creates the account and lands on the main screen.
fn setup(t: &mut T) {
    assert!(matches!(t.app.screen, Screen::Setup));
    line(t, "kuol");
    line(t, "correct horse");
    line(t, "correct horse");
    assert!(matches!(t.app.screen, Screen::Secret(SecretKind::RecoveryKey, _)), "recovery key shown once after setup");
    key(t, KeyCode::Enter);
    assert!(matches!(t.app.screen, Screen::Main));
    assert!(t.app.unlocked());
    assert_eq!(t.app.module().module, Module::Notifications, "the app opens on what needs handling");
    go(t, '1');
}

fn render_at(t: &T, w: u16, h: u16) -> String {
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    term.draw(|f| view::draw(f, &t.app)).unwrap();
    let buf = term.backend().buffer().clone();
    buf.content().iter().map(|c| c.symbol()).collect()
}

fn render(t: &T) -> String {
    render_at(t, 140, 44)
}

/// Opens field `i` of the form for typing, with the prompt cleared.
fn edit_field(t: &mut T, i: usize) {
    let f = t.app.form.as_mut().expect("form");
    f.sel = i;
    key(t, KeyCode::Enter);
    ctrl(t, 'u');
}

#[test]
fn first_run_setup_then_lock_and_unlock() {
    let mut t = fresh();
    assert!(render(&t).contains("create your account"));
    setup(&mut t);
    assert!(render(&t).contains("IDAZMAHAI"));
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

/// All 24 words are visible on a small terminal (they wrap instead of being cut off).
#[test]
fn recovery_key_fits_small_screens_and_can_be_copied_or_saved() {
    let mut t = fresh();
    line(&mut t, "kuol");
    line(&mut t, "correct horse");
    line(&mut t, "correct horse");
    let phrase = match &t.app.screen {
        Screen::Secret(_, p) => p.expose_secret().to_string(),
        _ => panic!("no recovery key"),
    };
    assert_eq!(phrase.split_whitespace().count(), 24);
    for (w, h) in [(50, 40), (80, 24), (200, 50)] {
        let screen = render_at(&t, w, h);
        for word in phrase.split_whitespace() {
            assert!(screen.contains(word), "{word} missing at {w}×{h}");
        }
    }
    assert_eq!(key(&mut t, KeyCode::Char('y')), Effect::Copy(phrase.clone()));
    assert!(matches!(key(&mut t, KeyCode::Char('s')), Effect::SaveDialog(_)));
    // No desktop: the path is asked for on the command line instead.
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("key.txt");
    t.app.dialog_done(Err("no desktop session".into()));
    ctrl(&mut t, 'u');
    line(&mut t, file.to_str().unwrap());
    let saved = std::fs::read_to_string(&file).unwrap();
    assert!(saved.contains(&phrase) && saved.contains("kuol"));
    // A file picked in the dialog works the same way; existing files are never overwritten.
    t.app.dialog_done(Ok(Some(file.clone())));
    assert!(t.app.toast.as_ref().unwrap().1, "refuses to overwrite");
    key(&mut t, KeyCode::Enter);
    assert!(matches!(t.app.screen, Screen::Main));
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
    let db = Db::open(&path.join("idazmahai.db"), clock as Arc<dyn Clock>).unwrap();
    let auth = db.read(async |c| idazmahai_store::auth::load_auth(c).await).unwrap().unwrap();
    assert_eq!(auth.failed_attempts, 1);
}

#[test]
fn recover_with_the_recovery_key() {
    let mut t = fresh();
    line(&mut t, "kuol");
    line(&mut t, "correct horse");
    line(&mut t, "correct horse");
    let phrase = match &t.app.screen {
        Screen::Secret(_, p) => p.expose_secret().to_string(),
        _ => panic!("no recovery key"),
    };
    key(&mut t, KeyCode::Enter);
    key(&mut t, KeyCode::Char('L'));
    key(&mut t, KeyCode::Tab);
    line(&mut t, &phrase);
    line(&mut t, "battery staple");
    line(&mut t, "battery staple");
    assert!(matches!(t.app.screen, Screen::Main), "{:?}", t.app.auth_message);
    key(&mut t, KeyCode::Char('L'));
    line(&mut t, "battery staple");
    assert!(matches!(t.app.screen, Screen::Main));
}

#[test]
fn windows_have_fixed_numbers() {
    let mut t = fresh();
    setup(&mut t);
    for (k, m) in [
        ('2', Module::Events),
        ('7', Module::Wikis),
        ('3', Module::Finance),
        ('a', Module::Account),
        ('1', Module::Tasks),
    ] {
        go(&mut t, k);
        assert_eq!(t.app.module().module, m, "g{k}");
    }
    let s = render(&t);
    for name in ["Tasks", "Events", "Money", "Career", "School", "Food", "Wikis", "Lists", "Items", "Feeds", "Me"] {
        assert!(s.contains(name), "rail shows {name}");
    }
}

#[test]
fn create_start_complete_a_task() {
    let mut t = fresh();
    setup(&mut t);
    key(&mut t, KeyCode::Char('n'));
    assert!(t.app.form.is_some());
    assert!(!t.app.form.as_ref().unwrap().can_save(), "title is required");
    key(&mut t, KeyCode::Enter);
    line(&mut t, "Renew passport");
    assert!(t.app.form.as_ref().unwrap().can_save());
    assert!(render(&t).contains("Changes"));
    key(&mut t, KeyCode::Char('w'));
    assert!(t.app.form.is_none());
    assert_eq!(t.app.rows.len(), 1);
    key(&mut t, KeyCode::Char('s'));
    key(&mut t, KeyCode::Char('c'));
    let done = t.app.db().tasks(TaskView::Done).unwrap();
    assert_eq!(done.len(), 1);
    assert_eq!(done[0].status, TaskStatus::Done);
    let h = t.app.db().history::<TaskData>(done[0].meta.id, 10).unwrap();
    let actions: Vec<&str> = h.iter().rev().map(|(a, _)| a.as_str()).collect();
    assert_eq!(actions, ["create", "start", "complete"]);
}

/// Checks name the field and say what is wrong, without rule IDs.
#[test]
fn checks_are_per_field_without_rule_ids() {
    let mut t = fresh();
    setup(&mut t);
    key(&mut t, KeyCode::Char('n'));
    key(&mut t, KeyCode::Enter);
    line(&mut t, "Plan trip");
    edit_field(&mut t, 2);
    line(&mut t, "2026-12-20 17:00");
    edit_field(&mut t, 4);
    line(&mut t, "2026-12-28");
    let f = t.app.form.as_ref().unwrap();
    assert!(!f.can_save());
    let review: Vec<&str> = f.field_problems(4).collect();
    assert_eq!(review.len(), 1, "{:?}", f.problems);
    assert!(!review[0].contains("T4"), "no rule ids: {}", review[0]);
    assert!(f.field_problems(2).next().is_none(), "the due date itself is fine");
    let screen = render(&t);
    assert!(screen.contains("✗ Review date") && !screen.contains("T4"));
    key(&mut t, KeyCode::Char('w'));
    assert!(t.app.form.is_some(), "save refused");
    key(&mut t, KeyCode::Char('x'));
    assert!(t.app.form.as_ref().unwrap().can_save());
    key(&mut t, KeyCode::Char('w'));
    assert!(t.app.form.is_none());
}

#[test]
fn bad_input_is_reported_on_its_field() {
    let mut t = fresh();
    setup(&mut t);
    key(&mut t, KeyCode::Char('n'));
    edit_field(&mut t, 2);
    line(&mut t, "someday");
    let f = t.app.form.as_ref().unwrap();
    assert!(f.field_problems(2).next().is_some());
}

/// The calendar follows typing, and moving it rewrites the typed value.
#[test]
fn calendar_picker_for_dates() {
    let mut t = fresh();
    setup(&mut t);
    key(&mut t, KeyCode::Char('n'));
    edit_field(&mut t, 2);
    typ(&mut t, "2026-12-20 17:00");
    let Some(Picker::Calendar(c)) = &t.app.prompt.as_ref().unwrap().picker else { panic!("calendar") };
    assert_eq!(c.cursor.to_string(), "2026-12-20");
    key(&mut t, KeyCode::Right);
    key(&mut t, KeyCode::Down);
    t.app.key(KeyEvent::new(KeyCode::Up, KeyModifiers::SHIFT));
    assert_eq!(t.app.prompt.as_ref().unwrap().buf, "2026-12-28 17:15");
    assert!(render(&t).contains("December 2026"));
    key(&mut t, KeyCode::Enter);
    assert_eq!(t.app.form.as_ref().unwrap().fields[2].value(), Some("2026-12-28 17:15"));
}

/// Tags are picked from a list; new ones can be created from the picker.
#[test]
fn tags_picker_creates_and_selects() {
    let mut t = fresh();
    setup(&mut t);
    key(&mut t, KeyCode::Char('n'));
    key(&mut t, KeyCode::Enter);
    line(&mut t, "Taxes");
    edit_field(&mut t, 6);
    line(&mut t, "finance");
    line(&mut t, "gov");
    key(&mut t, KeyCode::Enter);
    assert_eq!(t.app.form.as_ref().unwrap().fields[6].display(), "#finance, #gov");
    key(&mut t, KeyCode::Char('w'));
    let task = &t.app.db().tasks(TaskView::Open).unwrap()[0];
    assert_eq!(task.tags.len(), 2);
}

#[test]
fn search_filter_and_sort() {
    let mut t = fresh();
    setup(&mut t);
    for (title, due) in [("Bravo", "2026-12-20 17:00"), ("Alpha", "2026-12-22 17:00"), ("Charlie", "2026-12-16 17:00")]
    {
        key(&mut t, KeyCode::Char('n'));
        key(&mut t, KeyCode::Enter);
        line(&mut t, title);
        edit_field(&mut t, 2);
        line(&mut t, due);
        key(&mut t, KeyCode::Char('w'));
    }
    let titles = |t: &T| t.app.rows.iter().map(|r| r.title.clone()).collect::<Vec<_>>();
    assert_eq!(titles(&t), ["Charlie", "Bravo", "Alpha"], "by due date");
    key(&mut t, KeyCode::Char('o'));
    key(&mut t, KeyCode::Enter);
    assert_eq!(titles(&t), ["Alpha", "Bravo", "Charlie"]);
    key(&mut t, KeyCode::Char('o'));
    assert_eq!(titles(&t), ["Charlie", "Bravo", "Alpha"], "o again flips");
    key(&mut t, KeyCode::Char('/'));
    typ(&mut t, "rav");
    assert_eq!(titles(&t), ["Bravo"]);
    key(&mut t, KeyCode::Enter);
    key(&mut t, KeyCode::Char('s'));
    key(&mut t, KeyCode::Esc);
    key(&mut t, KeyCode::Char('f'));
    typ(&mut t, "progress");
    key(&mut t, KeyCode::Enter);
    assert_eq!(titles(&t), ["Bravo"]);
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
    key(&mut t, KeyCode::Char(':'));
    line(&mut t, "restore");
    assert_eq!(t.app.view().name(), "Trash");
    assert_eq!(t.app.rows.len(), 1);
    key(&mut t, KeyCode::Char('D'));
    assert!(t.app.confirm.is_some(), "asks before deleting");
    key(&mut t, KeyCode::Esc);
    assert_eq!(t.app.rows.len(), 1, "Esc cancels");
    key(&mut t, KeyCode::Char('D'));
    key(&mut t, KeyCode::Char('x'));
    assert_eq!(t.app.rows.len(), 1, "any other key cancels too");
    key(&mut t, KeyCode::Char('D'));
    key(&mut t, KeyCode::Char('D'));
    assert_eq!(t.app.rows.len(), 0, "the same key twice deletes");
    assert!(t.app.db().tasks(TaskView::All).unwrap().is_empty());
}

#[test]
fn events_and_attendance() {
    let mut t = fresh();
    setup(&mut t);
    go(&mut t, '2');
    assert_eq!(t.app.module().module, Module::Events);
    key(&mut t, KeyCode::Char('n'));
    key(&mut t, KeyCode::Enter);
    line(&mut t, "Dentist");
    key(&mut t, KeyCode::Char('w'));
    assert_eq!(t.app.db().events(EventView::Upcoming).unwrap().len(), 1);
    key(&mut t, KeyCode::Char('a'));
    let (msg, err, _) = t.app.toast.clone().unwrap();
    assert!(err, "attended before the end is refused");
    assert!(!msg.contains("E2"), "no rule ids in toasts: {msg}");
    t.clock.advance(Span::new().hours(3));
    key(&mut t, KeyCode::Char(']'));
    key(&mut t, KeyCode::Char(']'));
    assert_eq!(t.app.view().name(), "Past");
    assert_eq!(t.app.rows.len(), 1);
    key(&mut t, KeyCode::Char('a'));
    assert!(t.app.db().events(EventView::Past).unwrap()[0].attended);
}

#[test]
fn wiki_notes_come_from_the_editor() {
    let mut t = fresh();
    setup(&mut t);
    go(&mut t, '7');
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
fn every_window_opens_and_the_active_one_is_green() {
    let mut t = fresh();
    setup(&mut t);
    for (w, m) in [('2', Module::Events), ('5', Module::College), ('6', Module::Nutrition), ('0', Module::Feeds)] {
        go(&mut t, w);
        assert_eq!(t.app.module().module, m, "no modes: every window can be opened");
    }
    // `m` no longer switches anything.
    key(&mut t, KeyCode::Char('m'));
    assert!(t.app.prompt.is_none());
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 40)).unwrap();
    term.draw(|f| idazmahai_app::tui::view::draw(f, &t.app)).unwrap();
    let buf = term.backend().buffer();
    let feeds = (0..40)
        .flat_map(|y| (110..120).map(move |x| (x, y)))
        .find(|&(x, y)| buf[(x, y)].symbol() == "F" && buf[(x + 1, y)].symbol() == "e")
        .expect("Feeds in the rail");
    assert_eq!(buf[feeds].fg, idazmahai_app::tui::style::OK, "the active window is green");
    let tasks = (0..40)
        .flat_map(|y| (110..120).map(move |x| (x, y)))
        .find(|&(x, y)| buf[(x, y)].symbol() == "T" && buf[(x + 1, y)].symbol() == "a")
        .expect("Tasks in the rail");
    assert_ne!(buf[tasks].fg, idazmahai_app::tui::style::OK);
}

#[test]
fn quit_asks_when_there_are_unsaved_changes() {
    let mut t = fresh();
    setup(&mut t);
    key(&mut t, KeyCode::Char('n'));
    key(&mut t, KeyCode::Enter);
    line(&mut t, "Unsaved");
    key(&mut t, KeyCode::Char('q'));
    assert!(t.app.confirm.is_some());
    key(&mut t, KeyCode::Esc);
    assert!(t.app.form.is_some(), "Esc keeps editing");
    key(&mut t, KeyCode::Char('q'));
    key(&mut t, KeyCode::Char('q'));
    assert!(t.app.form.is_none(), "q twice discards");
    key(&mut t, KeyCode::Char('n'));
    key(&mut t, KeyCode::Enter);
    line(&mut t, "Unsaved again");
    key(&mut t, KeyCode::Char(':'));
    assert_eq!(line(&mut t, "q"), Effect::None, ":q asks first");
    assert_eq!(key(&mut t, KeyCode::Char('q')), Effect::Quit);
}

#[test]
fn library_records_are_shared_by_pickers() {
    let mut t = fresh();
    setup(&mut t);
    go(&mut t, 'a');
    while t.app.view().name() != "Places" {
        key(&mut t, KeyCode::Char(']'));
    }
    key(&mut t, KeyCode::Char('n'));
    key(&mut t, KeyCode::Enter);
    line(&mut t, "Post office");
    edit_field(&mut t, 1);
    line(&mut t, "1 Main St");
    key(&mut t, KeyCode::Char('w'));
    assert_eq!(t.app.rows.len(), 1, "{:?}", t.app.toast);
    go(&mut t, '2');
    key(&mut t, KeyCode::Char('n'));
    let f = t.app.form.as_ref().unwrap();
    assert!(f.fields[4].opts.iter().any(|o| o.label.starts_with("Post office")));
}

#[test]
fn two_factor_setup_shows_codes_and_is_required_at_login() {
    let mut t = fresh();
    setup(&mut t);
    go(&mut t, 'a');
    key(&mut t, KeyCode::Char(']'));
    assert_eq!(t.app.view().name(), "Security");
    key(&mut t, KeyCode::Char('t'));
    let base32 = match &t.app.screen {
        Screen::Totp { base32, qr } => {
            assert!(qr.len() > 10, "QR code drawn");
            base32.expose_secret().to_string()
        }
        _ => panic!("enrolment screen: {:?}", t.app.toast),
    };
    assert!(render_at(&t, 120, 60).contains(&base32));
    let code = |t: &T| {
        let secret = totp_rs::Secret::Encoded(base32.clone()).to_bytes().unwrap();
        let totp = totp_rs::TOTP::new_unchecked(totp_rs::Algorithm::SHA1, 6, 0, 30, secret, None, String::new());
        totp.generate(t.clock.now().as_second() as u64)
    };
    let c = code(&t);
    line(&mut t, &c);
    assert!(matches!(t.app.screen, Screen::Secret(SecretKind::RecoveryCodes, _)), "{:?}", t.app.toast);
    key(&mut t, KeyCode::Enter);
    t.clock.advance(Span::new().minutes(1));
    key(&mut t, KeyCode::Char('L'));
    line(&mut t, "correct horse");
    assert!(matches!(t.app.screen, Screen::Login), "asks for the code");
    let c = code(&t);
    line(&mut t, &c);
    assert!(matches!(t.app.screen, Screen::Main), "{:?}", t.app.auth_message);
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

#[test]
fn every_screen_renders_at_many_sizes() {
    let mut t = fresh();
    setup(&mut t);
    for w in ['1', '2', '3', '4', '5', '6', '7', '8', '9', '0', 'a'] {
        go(&mut t, w);
        for _ in 0..t.app.module().views.len() {
            for (cols, rows) in [(80, 24), (106, 52), (213, 52), (40, 12)] {
                render_at(&t, cols, rows);
            }
            key(&mut t, KeyCode::Char('n'));
            render_at(&t, 120, 40);
            key(&mut t, KeyCode::Esc);
            if t.app.form.is_some() {
                key(&mut t, KeyCode::Char('q'));
                if t.app.confirm.is_some() {
                    key(&mut t, KeyCode::Char('q'));
                }
            }
            key(&mut t, KeyCode::Char(']'));
        }
    }
    key(&mut t, KeyCode::Char('?'));
    let s = render(&t);
    assert!(s.contains("Keys") && s.contains("[g1]"));
}

/// A long message on the status line is shortened, keeps its own style (no bold from the
/// key hints under it), and leaves the hints readable.
#[test]
fn long_messages_dont_garble_the_status_line() {
    let mut t = fresh();
    setup(&mut t);
    let long = "weather.hourly: something went wrong ".repeat(8);
    t.app.toast = Some((long, true, std::time::Instant::now()));
    let mut term = Terminal::new(TestBackend::new(120, 30)).unwrap();
    term.draw(|f| view::draw(f, &t.app)).unwrap();
    let buf = term.backend().buffer();
    let y = 29;
    let row: String = (0..120).map(|x| buf[(x, y)].symbol()).collect();
    assert!(row.contains("NORMAL") && row.contains('…'), "{row}");
    let start = row.find("weather").expect("message shown");
    let first = row[..start].chars().count() as u16;
    for x in first..120 {
        assert!(!buf[(x, y)].modifier.contains(ratatui::style::Modifier::BOLD), "bold leaked at {x}: {row}");
    }
}
