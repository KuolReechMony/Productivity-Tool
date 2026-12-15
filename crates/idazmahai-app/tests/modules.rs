//! Flows through the module screens added after v0: Money, Career, School, Food, Lists, Items
//! and Feeds. Same harness as `app.rs`: keys in, database state out, fake clock, temp database.

use std::sync::Arc;

use idazmahai_app::data::Db;
use idazmahai_app::tui::app::{App, Effect, LineNumbers, Screen};
use idazmahai_app::tui::view;
use idazmahai_core::Clock;
use idazmahai_core::nutrition::Recipe;
use idazmahai_core::time::{FakeClock, Span};
use idazmahai_vault::{KdfParams, Vault};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

struct T {
    app: App,
    clock: Arc<FakeClock>,
    _dir: tempfile::TempDir,
}

fn fresh() -> T {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(FakeClock::at("2026-12-14T10:00:00", "Europe/Berlin"));
    let db = Db::open(&dir.path().join("idazmahai.db"), clock.clone() as Arc<dyn Clock>).unwrap();
    let app = App::new(db, Vault::with_params(KdfParams::INSECURE_FOR_TESTS), LineNumbers::Relative).unwrap();
    let mut t = T { app, clock, _dir: dir };
    line(&mut t, "kuol");
    line(&mut t, "correct horse");
    line(&mut t, "correct horse");
    key(&mut t, KeyCode::Enter);
    assert!(matches!(t.app.screen, Screen::Main));
    t
}

fn key(t: &mut T, code: KeyCode) -> Effect {
    t.app.key(KeyEvent::new(code, KeyModifiers::NONE))
}

fn ctrl(t: &mut T, c: char) {
    t.app.key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL));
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

fn mode(t: &mut T, name: &str) {
    key(t, KeyCode::Char(':'));
    line(t, &format!("mode {name}"));
    assert!(t.app.active_mode.as_ref().unwrap().name.as_str().eq_ignore_ascii_case(name));
}

fn go(t: &mut T, window: char) {
    key(t, KeyCode::Char('g'));
    key(t, KeyCode::Char(window));
}

/// Moves to the sub-view called `name` with `]`.
fn sub(t: &mut T, name: &str) {
    for _ in 0..8 {
        if t.app.view().name() == name {
            return;
        }
        key(t, KeyCode::Char(']'));
    }
    panic!("no sub-view {name}");
}

/// Types `value` into field `i` (prompt cleared first). For a list field, typing filters
/// and `Enter` picks the highlighted option.
fn set(t: &mut T, i: usize, value: &str) {
    t.app.form.as_mut().expect("form").sel = i;
    key(t, KeyCode::Enter);
    ctrl(t, 'u');
    line(t, value);
}

/// Sets a multi-line field as `$EDITOR` would.
fn set_long(t: &mut T, i: usize, value: &str) {
    t.app.form.as_mut().expect("form").sel = i;
    assert!(matches!(key(t, KeyCode::Char('E')), Effect::Editor { .. }));
    t.app.editor_done(Some(value.into()));
}

/// `w`, asserting the form saved.
fn save(t: &mut T) {
    let problems = t.app.form.as_ref().map(|f| format!("{:?}", f.problems)).unwrap_or_default();
    key(t, KeyCode::Char('w'));
    assert!(t.app.form.is_none(), "not saved: {problems} / {:?}", t.app.toast);
}

fn ok(t: &T) {
    if let Some((m, err, _)) = &t.app.toast {
        assert!(!err, "error: {m}");
    }
}

fn cell(t: &T, row: usize, col: usize) -> String {
    t.app.rows[row].cells[col].text.clone()
}

fn render(t: &T, w: u16, h: u16) -> String {
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    term.draw(|f| view::draw(f, &t.app)).unwrap();
    term.backend().buffer().content().iter().map(|c| c.symbol()).collect()
}

#[test]
fn money_accounts_transactions_balance_and_reversal() {
    let mut t = fresh();
    go(&mut t, '3');
    sub(&mut t, "Accounts");
    key(&mut t, KeyCode::Char('n'));
    set(&mut t, 0, "Cash");
    set(&mut t, 1, "Main");
    set(&mut t, 2, "Everyday account");
    save(&mut t);
    key(&mut t, KeyCode::Char('B'));
    line(&mut t, "1000");
    ok(&t);
    assert_eq!(cell(&t, 0, 2), "1000.00");
    sub(&mut t, "Transactions");
    assert_eq!(t.app.rows.len(), 1, "the opening balance");
    key(&mut t, KeyCode::Char('n'));
    set(&mut t, 1, "Groceries");
    set(&mut t, 2, "42.50");
    set(&mut t, 3, "Main");
    save(&mut t);
    assert_eq!(t.app.rows.len(), 2);
    sub(&mut t, "Accounts");
    assert_eq!(cell(&t, 0, 2), "957.50");
    // Reverse the groceries.
    sub(&mut t, "Transactions");
    let i = t.app.rows.iter().position(|r| r.title == "Groceries").unwrap();
    t.app.cursor = i;
    key(&mut t, KeyCode::Char('X'));
    key(&mut t, KeyCode::Enter);
    ok(&t);
    sub(&mut t, "Accounts");
    assert_eq!(cell(&t, 0, 2), "1000.00", "reversal cancels the expense");
}

#[test]
fn money_expense_needs_an_account_on_its_field() {
    let mut t = fresh();
    go(&mut t, '3');
    key(&mut t, KeyCode::Char('n'));
    set(&mut t, 1, "Coffee");
    set(&mut t, 2, "3.20 EUR");
    let f = t.app.form.as_ref().unwrap();
    assert!(f.field_problems(3).next().is_some(), "{:?}", f.problems);
    assert!(f.field_problems(2).next().is_none());
}

#[test]
fn money_budget_and_subscription_payment() {
    let mut t = fresh();
    go(&mut t, '3');
    sub(&mut t, "Accounts");
    key(&mut t, KeyCode::Char('n'));
    set(&mut t, 0, "Cash");
    set(&mut t, 1, "Card");
    set(&mut t, 2, "Credit card");
    save(&mut t);
    sub(&mut t, "Budgets");
    key(&mut t, KeyCode::Char('n'));
    set(&mut t, 0, "Streaming");
    set(&mut t, 1, "Films and music");
    set(&mut t, 2, "30");
    save(&mut t);
    assert_eq!(t.app.rows[0].status, "Active");
    sub(&mut t, "Subscriptions");
    key(&mut t, KeyCode::Char('n'));
    set(&mut t, 0, "Music");
    set(&mut t, 1, "Music service");
    set(&mut t, 2, "9.99");
    set(&mut t, 3, "Card");
    set(&mut t, 7, "2026-12-14");
    save(&mut t);
    key(&mut t, KeyCode::Char('$'));
    key(&mut t, KeyCode::Enter); // paid now
    key(&mut t, KeyCode::Enter); // next billing: a month later
    ok(&t);
    assert_eq!(cell(&t, 0, 2), "2027-01-14");
    sub(&mut t, "Transactions");
    assert_eq!(t.app.rows.len(), 1, "the payment is a transaction");
}

#[test]
fn career_prospect_to_position() {
    let mut t = fresh();
    go(&mut t, '4');
    key(&mut t, KeyCode::Char('n'));
    set(&mut t, 0, "Rust developer");
    set(&mut t, 1, "Acme");
    set(&mut t, 2, "Backend role");
    save(&mut t);
    key(&mut t, KeyCode::Char('p'));
    assert!(t.app.toast.as_ref().unwrap().1, "can't apply before it is ready");
    key(&mut t, KeyCode::Char('R'));
    ok(&t);
    t.clock.advance(Span::new().hours(1));
    key(&mut t, KeyCode::Char('p'));
    set_long(&mut t, 0, "Dear Acme,\nI'd like to apply.");
    save(&mut t);
    sub(&mut t, "Applications");
    assert_eq!(t.app.rows.len(), 1);
    for _ in 0..2 {
        t.clock.advance(Span::new().days(1));
        key(&mut t, KeyCode::Char('>'));
        ctrl(&mut t, 'u');
        line(&mut t, "today 9");
        ok(&t);
    }
    t.clock.advance(Span::new().days(1));
    key(&mut t, KeyCode::Char('$'));
    key(&mut t, KeyCode::Enter);
    ok(&t);
    assert_eq!(t.app.rows[0].status, "Offer");
    assert!(cell(&t, 0, 1).starts_with("A─S─I─O"));
    key(&mut t, KeyCode::Char('a'));
    assert!(t.app.form.is_some(), "{:?}", t.app.toast);
    set(&mut t, 3, "65000 EUR");
    save(&mut t);
    sub(&mut t, "Positions");
    assert_eq!(t.app.rows.len(), 1);
    assert_eq!(cell(&t, 0, 1), "Acme");
}

#[test]
fn school_course_session_assignment_and_requirement() {
    let mut t = fresh();
    mode(&mut t, "study");
    go(&mut t, '5');
    key(&mut t, KeyCode::Char('n'));
    set(&mut t, 0, "CS101");
    set(&mut t, 1, "Programming");
    set(&mut t, 2, "WS26");
    save(&mut t);
    sub(&mut t, "Sessions");
    key(&mut t, KeyCode::Char('n'));
    set(&mut t, 0, "CS101");
    save(&mut t);
    assert_eq!(t.app.rows.len(), 1);
    sub(&mut t, "Assignments");
    key(&mut t, KeyCode::Char('n'));
    set(&mut t, 0, "CS101");
    set(&mut t, 1, "Homework 1");
    save(&mut t);
    assert_eq!(t.app.rows[0].status, "open");
    key(&mut t, KeyCode::Char('t'));
    key(&mut t, KeyCode::Enter);
    ok(&t);
    key(&mut t, KeyCode::Char('S'));
    ok(&t);
    key(&mut t, KeyCode::Char('%'));
    line(&mut t, "92.5");
    ok(&t);
    assert_eq!(t.app.rows[0].status, "submitted");
    assert_eq!(cell(&t, 0, 5), "92.5%");
    sub(&mut t, "Requirements");
    key(&mut t, KeyCode::Char('n'));
    set(&mut t, 0, "CS101");
    set(&mut t, 2, "Rust book");
    save(&mut t);
    key(&mut t, KeyCode::Char('A'));
    ok(&t);
    assert_eq!(t.app.rows[0].status, "Acquired");
    // The linked task exists in Tasks.
    mode(&mut t, "study");
    go(&mut t, '1');
    assert!(t.app.rows.iter().any(|r| r.title == "Homework 1"));
}

#[test]
fn food_recipe_scales_and_logs_cooking() {
    let mut t = fresh();
    mode(&mut t, "personal");
    go(&mut t, '6');
    key(&mut t, KeyCode::Char('n'));
    set(&mut t, 0, "Pancakes");
    set(&mut t, 1, "Sunday breakfast");
    set_long(&mut t, 5, "200 g flour\n2 eggs\n300 ml milk\nsalt (optional)");
    set_long(&mut t, 6, "Mix\nRest 10 minutes\nFry");
    save(&mut t);
    key(&mut t, KeyCode::Enter);
    assert!(render(&t, 140, 44).contains("200 g flour"));
    key(&mut t, KeyCode::Char('+'));
    key(&mut t, KeyCode::Char('+'));
    assert!(render(&t, 140, 44).contains("400 g flour"), "scaled from 2 to 4 servings");
    key(&mut t, KeyCode::Char('c'));
    key(&mut t, KeyCode::Enter);
    ok(&t);
    let id = t.app.rows[0].id;
    let h = t.app.db().history::<Recipe>(id, 5).unwrap();
    assert_eq!(h[0].0, "log_cooked");
}

#[test]
fn lists_template_run_to_completion() {
    let mut t = fresh();
    go(&mut t, '8');
    key(&mut t, KeyCode::Char('n'));
    set(&mut t, 0, "Leaving home");
    set_long(&mut t, 1, "Pack bag | 10m\nLock door");
    save(&mut t);
    key(&mut t, KeyCode::Char('S'));
    ok(&t);
    assert_eq!(t.app.view().name(), "Runs");
    key(&mut t, KeyCode::Char(' '));
    assert!(cell(&t, 0, 1).contains("1/2"));
    key(&mut t, KeyCode::Char(' '));
    ok(&t);
    assert_eq!(t.app.rows[0].status, "Completed");
}

#[test]
fn items_lend_and_return() {
    let mut t = fresh();
    go(&mut t, '9');
    sub(&mut t, "Lent");
    key(&mut t, KeyCode::Char('n'));
    set(&mut t, 0, "Drill");
    set(&mut t, 1, "Cordless drill");
    set(&mut t, 3, "Alex");
    set(&mut t, 5, "+3d");
    save(&mut t);
    assert_eq!(t.app.rows[0].status, "Out");
    assert_eq!(cell(&t, 0, 1), "Alex");
    t.clock.advance(Span::new().days(4));
    key(&mut t, KeyCode::Char('R'));
    assert!(t.app.prompt.is_some());
    ctrl(&mut t, 'u');
    line(&mut t, "today 9");
    ok(&t);
    assert_eq!(t.app.rows[0].status, "Returned");
    key(&mut t, KeyCode::Char('U'));
    ok(&t);
    assert_eq!(t.app.rows[0].status, "Overdue", "back out, and past its due date");
}

#[test]
fn items_document_expiry() {
    let mut t = fresh();
    go(&mut t, '9');
    sub(&mut t, "Documents");
    key(&mut t, KeyCode::Char('n'));
    set(&mut t, 0, "Passport");
    set(&mut t, 1, "2020-01-10");
    set(&mut t, 2, "2026-12-30");
    save(&mut t);
    assert_eq!(t.app.rows[0].status, "Expiring soon");
    key(&mut t, KeyCode::Char('n'));
    set(&mut t, 0, "Future");
    set(&mut t, 1, "2027-01-01");
    let f = t.app.form.as_ref().unwrap();
    assert!(f.field_problems(1).next().is_some(), "received in the future");
}

#[test]
fn feeds_films_watchlist_to_watched() {
    let mut t = fresh();
    mode(&mut t, "personal");
    go(&mut t, '0');
    assert!(render(&t, 140, 44).contains("Following"), "soccer explains how to get matches");
    sub(&mut t, "Watchlist");
    key(&mut t, KeyCode::Char('n'));
    line(&mut t, "https://www.imdb.com/title/tt0111161/");
    ok(&t);
    assert_eq!(cell(&t, 0, 0), "tt0111161");
    key(&mut t, KeyCode::Char('l'));
    key(&mut t, KeyCode::Enter);
    line(&mut t, "9");
    ok(&t);
    assert!(t.app.rows.is_empty(), "moved off the watchlist");
    sub(&mut t, "Watched");
    assert_eq!(t.app.rows.len(), 1);
    key(&mut t, KeyCode::Char('-'));
    ok(&t);
    sub(&mut t, "Watchlist");
    assert_eq!(t.app.rows.len(), 1, "back on the watchlist");
}

#[test]
fn feeds_title_search_needs_a_key() {
    let mut t = fresh();
    mode(&mut t, "personal");
    go(&mut t, '0');
    sub(&mut t, "Watchlist");
    key(&mut t, KeyCode::Char('n'));
    line(&mut t, "shawshank");
    let (msg, err, _) = t.app.toast.clone().unwrap();
    assert!(err && msg.contains("Integrations"), "a title search needs an OMDb key: {msg}");
    assert!(t.app.rows.is_empty());
}

/// Every module and sub-view, in every default mode, draws at small and large sizes.
#[test]
fn every_module_and_sub_view_renders() {
    let mut t = fresh();
    for m in ["work", "study", "personal"] {
        mode(&mut t, m);
        for w in ['1', '2', '3', '4', '5', '6', '7', '8', '9', '0', 'a'] {
            go(&mut t, w);
            let n = t.app.module().views.len();
            for _ in 0..n {
                for (cols, rows) in [(80, 24), (213, 52)] {
                    render(&t, cols, rows);
                }
                key(&mut t, KeyCode::Char(']'));
            }
        }
    }
}

/// Trash and undo on an application go through the store's career methods, so the
/// prospect's status follows (back to ready, then applied again).
#[test]
fn trashing_an_application_updates_its_prospect() {
    let mut t = fresh();
    go(&mut t, '4');
    key(&mut t, KeyCode::Char('n'));
    set(&mut t, 0, "Analyst");
    set(&mut t, 1, "Initech");
    set(&mut t, 2, "Reports");
    save(&mut t);
    key(&mut t, KeyCode::Char('R'));
    t.clock.advance(Span::new().hours(1));
    key(&mut t, KeyCode::Char('p'));
    set_long(&mut t, 0, "Hello");
    save(&mut t);
    sub(&mut t, "Applications");
    key(&mut t, KeyCode::Char('d'));
    ok(&t);
    sub(&mut t, "Prospects");
    assert_eq!(t.app.rows[0].status, "Ready to apply");
    sub(&mut t, "Applications");
    key(&mut t, KeyCode::Char('u'));
    ok(&t);
    sub(&mut t, "Prospects");
    assert_eq!(t.app.rows[0].status, "Applied");
}

/// Trashing a course takes its sessions and assignments with it.
#[test]
fn trashing_a_course_trashes_its_children() {
    let mut t = fresh();
    mode(&mut t, "study");
    go(&mut t, '5');
    key(&mut t, KeyCode::Char('n'));
    set(&mut t, 0, "MA1");
    set(&mut t, 1, "Analysis");
    set(&mut t, 2, "WS26");
    save(&mut t);
    sub(&mut t, "Assignments");
    key(&mut t, KeyCode::Char('n'));
    set(&mut t, 0, "MA1");
    set(&mut t, 1, "Sheet 1");
    save(&mut t);
    sub(&mut t, "Courses");
    key(&mut t, KeyCode::Char('d'));
    ok(&t);
    sub(&mut t, "Assignments");
    assert!(t.app.rows.is_empty());
}
