//! Notifications: everything overdue or due within a month, from every module, in one list;
//! filtered by module with `[` / `]`; handled in place with the module's own keys; the count of
//! what's left in the title and the rail.

use std::sync::Arc;

use idazmahai_app::tui::app::{App, LineNumbers, Screen};
use idazmahai_core::Clock;
use idazmahai_core::inventory::Document;
use idazmahai_core::settings::Module;
use idazmahai_core::tasks::{NewTask, Task, Todo};
use idazmahai_core::time::FakeClock;
use idazmahai_core::types::NonEmptyString;
use idazmahai_engine::data::Db;
use idazmahai_vault::{KdfParams, Vault};
use jiff::ToSpan;
use jiff::civil::date;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

struct T {
    app: App,
    _dir: tempfile::TempDir,
}

fn n(s: &str) -> NonEmptyString {
    NonEmptyString::parse(s).unwrap()
}

fn task(c: &dyn Clock, title: &str, due: jiff::civil::DateTime, review: Option<jiff::civil::Date>) -> Task<Todo> {
    Task::<Todo>::try_new(
        c,
        NewTask {
            title: n(title),
            description: None,
            review_date: review,
            due_date: due,
            estimate: None,
            available_from: None,
            depends_on: vec![],
            tags: vec![],
            resources: vec![],
            locations: vec![],
        },
    )
    .unwrap()
}

/// Records made on 2026-12-01; the app opens on 2026-12-14 10:00 (Berlin).
fn fresh() -> T {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(FakeClock::at("2026-12-01T09:00:00", "Europe/Berlin"));
    let db = Db::open(&dir.path().join("idazmahai.db"), clock.clone() as Arc<dyn Clock>).unwrap();
    let c: &dyn Clock = &*clock;
    let tasks = [
        task(c, "Pay rent", date(2026, 12, 10).at(17, 0, 0, 0), None),
        task(c, "Renew passport", date(2026, 12, 14).at(17, 0, 0, 0), None),
        task(c, "Quarterly review", date(2026, 12, 30).at(9, 0, 0, 0), Some(date(2026, 12, 14))),
        task(c, "Next year plan", date(2027, 3, 1).at(9, 0, 0, 0), None),
    ];
    let doc = Document::try_new(c, n("Passport"), date(2016, 12, 20), Some(date(2026, 12, 20))).unwrap();
    db.write(async |tx| {
        for t in &tasks {
            tx.create_task(t).await?;
        }
        tx.create_document(&doc).await
    })
    .unwrap();
    clock.advance(13.days().hours(1));
    let app = App::new(db, Vault::with_params(KdfParams::INSECURE_FOR_TESTS), LineNumbers::Relative).unwrap();
    let mut t = T { app, _dir: dir };
    for s in ["kuol", "correct horse", "correct horse"] {
        line(&mut t, s);
    }
    key(&mut t, KeyCode::Enter);
    assert!(matches!(t.app.screen, Screen::Main));
    t
}

fn key(t: &mut T, code: KeyCode) {
    t.app.key(KeyEvent::new(code, KeyModifiers::NONE));
}
fn line(t: &mut T, s: &str) {
    for c in s.chars() {
        key(t, KeyCode::Char(c));
    }
    key(t, KeyCode::Enter);
}
fn go(t: &mut T, w: char) {
    key(t, KeyCode::Char('g'));
    key(t, KeyCode::Char(w));
}
fn rows(t: &T) -> Vec<(String, String, String)> {
    t.app.rows.iter().map(|r| (r.cells[0].text.clone(), r.cells[2].text.clone(), r.title.clone())).collect()
}
fn render(t: &T) -> String {
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(150, 40)).unwrap();
    term.draw(|f| idazmahai_app::tui::view::draw(f, &t.app)).unwrap();
    let buf = term.backend().buffer();
    (0..40).map(|y| (0..150).map(|x| buf[(x, y)].symbol()).collect::<String>() + "\n").collect()
}

#[test]
fn lists_what_needs_handling_and_items_leave_when_handled() {
    let mut t = fresh();
    go(&mut t, 'n');
    assert_eq!(t.app.module().module, Module::Notifications);
    let want = [
        ("overdue 3d", "due", "Pay rent"),
        ("today", "review", "Quarterly review"),
        ("today 17:00", "due", "Renew passport"),
        ("Sun 20 Dec", "expires", "Passport"),
        ("Wed 30 Dec 09:00", "due", "Quarterly review"),
    ];
    let got = rows(&t);
    assert_eq!(
        got.iter().map(|(a, b, c)| (a.as_str(), b.as_str(), c.as_str())).collect::<Vec<_>>(),
        want,
        "overdue first; the March task is more than a month away"
    );
    let screen = render(&t);
    assert!(screen.contains("5 left"), "the title counts what's left:\n{screen}");
    assert!(screen.contains("! 5"), "and the rail shows it from anywhere");

    // Handle the overdue task right here with the Tasks keys: `s` starts it, `c` completes it.
    t.app.cursor = 0;
    assert!(t.app.hints().iter().any(|(k, a)| *k == "c" && *a == "complete"), "the row's module keys");
    key(&mut t, KeyCode::Char('s'));
    assert_eq!(t.app.selected().unwrap().title, "Pay rent", "a started task is still due, and stays selected");
    key(&mut t, KeyCode::Char('c'));
    let got = rows(&t);
    assert!(!got.iter().any(|r| r.2 == "Pay rent"), "a completed task leaves the list");
    assert!(render(&t).contains("4 left"));
    // `R` marks the review done (no next review): only its due date stays.
    t.app.cursor = 0;
    assert_eq!(rows(&t)[0].1, "review");
    key(&mut t, KeyCode::Char('R'));
    if t.app.prompt.is_some() {
        key(&mut t, KeyCode::Enter);
    }
    assert!(!rows(&t).iter().any(|r| r.1 == "review"), "{:?} {:?}", rows(&t), t.app.toast);
    assert!(render(&t).contains("3 left"));
}

#[test]
fn filter_by_module_and_open_in_the_module() {
    let mut t = fresh();
    go(&mut t, 'n');
    key(&mut t, KeyCode::Char(']'));
    assert_eq!(t.app.view().name(), "Tasks");
    assert!(rows(&t).iter().all(|r| r.2 != "Passport"), "only tasks");
    assert_eq!(rows(&t).len(), 4);
    assert!(render(&t).contains("5 left"), "the count is still everything");
    for _ in 0..6 {
        key(&mut t, KeyCode::Char(']'));
    }
    assert_eq!(t.app.view().name(), "Items");
    assert_eq!(rows(&t).len(), 1);
    // J opens the document in Items → Documents with its details.
    key(&mut t, KeyCode::Char('J'));
    assert_eq!(t.app.module().module, Module::Inventory);
    assert_eq!(t.app.view().name(), "Documents");
    assert_eq!(t.app.selected().unwrap().title, "Passport");
    assert!(t.app.details);
}
