//! The Stats sub-view: statistics listed in the right pane, compared across up to three
//! periods typed in any form (`jan..jun; jan..today`), one stat or several picked with Space.

use std::sync::Arc;

use idazmahai_app::tui::app::{App, LineNumbers, Screen};
use idazmahai_core::Clock;
use idazmahai_core::tasks::{AnyTask, NewTask, Task, Todo};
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

fn new_task(c: &dyn Clock, title: &str, due: jiff::civil::DateTime) -> Task<Todo> {
    Task::<Todo>::try_new(
        c,
        NewTask {
            title: NonEmptyString::parse(title).unwrap(),
            description: None,
            review_date: None,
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

fn complete(db: &Db, id: idazmahai_core::Id) {
    let c = db.clock();
    db.write(async |tx| {
        let AnyTask::InProgress(t) = tx.start_task(id).await? else { panic!("started") };
        let before = t.data().clone();
        let after = t.try_complete(c)?.into_data();
        tx.save_task("complete", &before, &after).await
    })
    .unwrap();
}

/// Two tasks done in January (one late), one done late in August; the app opens in December.
fn fresh() -> T {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(FakeClock::at("2026-01-10T09:00:00", "Europe/Berlin"));
    let db = Db::open(&dir.path().join("idazmahai.db"), clock.clone() as Arc<dyn Clock>).unwrap();
    let a = new_task(&*clock, "On time", date(2026, 2, 1).at(17, 0, 0, 0));
    let b = new_task(&*clock, "Late in January", date(2026, 1, 15).at(17, 0, 0, 0));
    db.write(async |tx| {
        tx.create_task(&a).await?;
        tx.create_task(&b).await
    })
    .unwrap();
    clock.advance(10.days());
    complete(&db, a.data().meta.id);
    complete(&db, b.data().meta.id);
    clock.set("2026-07-10T09:00:00+02:00[Europe/Berlin]".parse::<jiff::Zoned>().unwrap().timestamp());
    let c = new_task(&*clock, "Late in August", date(2026, 7, 20).at(17, 0, 0, 0));
    db.write(async |tx| tx.create_task(&c).await).unwrap();
    clock.advance(22.days());
    complete(&db, c.data().meta.id);
    clock.set("2026-12-17T10:00:00+01:00[Europe/Berlin]".parse::<jiff::Zoned>().unwrap().timestamp());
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
fn render(t: &T, w: u16, h: u16) -> String {
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(w, h)).unwrap();
    term.draw(|f| idazmahai_app::tui::view::draw(f, &t.app)).unwrap();
    let buf = term.backend().buffer();
    (0..h).map(|y| (0..w).map(|x| buf[(x, y)].symbol()).collect::<String>() + "\n").collect()
}
fn to_stats(t: &mut T, window: char) {
    key(t, KeyCode::Char('g'));
    key(t, KeyCode::Char(window));
    for _ in 0..10 {
        if t.app.view().name() == "Stats" {
            return;
        }
        key(t, KeyCode::Char(']'));
    }
    panic!("no Stats sub-view in window {window}");
}
fn at_stat(t: &mut T, name: &str) {
    t.app.cursor = t.app.rows.iter().position(|r| r.title == name).unwrap_or_else(|| panic!("no stat {name}"));
}
/// The line of the main pane that shows `period`'s value.
fn period_line(screen: &str, period: &str) -> String {
    screen.lines().find(|l| l.contains(&format!("  {period} "))).unwrap_or_default().to_string()
}

#[test]
fn compare_one_stat_over_any_periods() {
    let mut t = fresh();
    to_stats(&mut t, '1');
    let screen = render(&t, 160, 40);
    for s in ["Completed", "Completed late", "Days late (average)", "Created"] {
        assert!(screen.contains(s), "{s} in the stats list:\n{screen}");
    }
    // `p` sets the periods: the first half of the year and the year so far.
    key(&mut t, KeyCode::Char('p'));
    t.app.key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
    line(&mut t, "jan..jun; jan..today");
    assert!(!t.app.toast.as_ref().unwrap().1, "{:?}", t.app.toast);
    at_stat(&mut t, "Completed");
    let screen = render(&t, 160, 40);
    let (h1, ytd) = (period_line(&screen, "jan..jun"), period_line(&screen, "jan..today"));
    assert!(h1.contains(" 2 ") && h1.contains('█'), "two done in the first half: {h1:?}\n{screen}");
    assert!(ytd.contains(" 3 ") && ytd.contains('█'), "three this year: {ytd:?}");
    at_stat(&mut t, "Completed late");
    let screen = render(&t, 160, 40);
    assert!(period_line(&screen, "jan..jun").contains(" 1 "));
    assert!(period_line(&screen, "jan..today").contains(" 2 "));
    // j moves through the stats list.
    let before = t.app.cursor;
    key(&mut t, KeyCode::Char('j'));
    assert_eq!(t.app.cursor, before + 1);
}

#[test]
fn pick_several_stats_and_reject_bad_periods() {
    let mut t = fresh();
    to_stats(&mut t, '1');
    at_stat(&mut t, "Completed");
    key(&mut t, KeyCode::Char(' '));
    at_stat(&mut t, "Created");
    key(&mut t, KeyCode::Char(' '));
    at_stat(&mut t, "Cancelled");
    let screen = render(&t, 160, 40);
    assert!(screen.contains("2 picked"), "{screen}");
    let main: String = screen.lines().map(|l| l.chars().take(100).collect::<String>() + "\n").collect();
    assert!(main.contains("Completed") && main.contains("Created"), "both picked stats compared:\n{main}");
    assert!(!main.contains("Cancelled"), "the highlighted one isn't added when some are picked");
    // More than three periods, or one that doesn't parse, is refused and the old ones stay.
    for bad in ["jan; feb; mar; apr", "jan..someday"] {
        key(&mut t, KeyCode::Char('p'));
        t.app.key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
        line(&mut t, bad);
        assert!(t.app.toast.as_ref().unwrap().1, "{bad} is refused");
    }
    assert!(render(&t, 160, 40).contains("this month"));
    key(&mut t, KeyCode::Char('x'));
    assert!(!render(&t, 160, 40).contains("picked ·"));
}

#[test]
fn every_module_but_notifications_has_stats() {
    let mut t = fresh();
    for w in ['1', '2', '3', '4', '5', '6', '7', '8', '9', '0', 'a'] {
        to_stats(&mut t, w);
        assert!(!t.app.rows.is_empty(), "window {w} has statistics");
        render(&t, 160, 40);
        render(&t, 80, 24);
    }
    key(&mut t, KeyCode::Char('g'));
    key(&mut t, KeyCode::Char('n'));
    for _ in 0..10 {
        assert_ne!(t.app.view().name(), "Stats");
        key(&mut t, KeyCode::Char(']'));
    }
}
