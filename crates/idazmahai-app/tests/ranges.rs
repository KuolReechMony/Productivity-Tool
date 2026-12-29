//! From/to dates in forms: the start and end can be typed separately (short dates read
//! sensibly: the end counts from the start), or the whole range typed into the start field.

use std::sync::Arc;

use idazmahai_app::tui::app::{App, LineNumbers, Screen};
use idazmahai_core::Clock;
use idazmahai_core::events::EventData;
use idazmahai_core::finance::FinanceBudget;
use idazmahai_core::time::FakeClock;
use idazmahai_engine::data::Db;
use idazmahai_engine::picker::Picker;
use idazmahai_store::queries::live;
use idazmahai_vault::{KdfParams, Vault};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

struct T {
    app: App,
    _dir: tempfile::TempDir,
}

/// Thursday 17 December 2026.
fn fresh() -> T {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(FakeClock::at("2026-12-17T10:00:00", "Europe/Berlin"));
    let db = Db::open(&dir.path().join("idazmahai.db"), clock as Arc<dyn Clock>).unwrap();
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
fn go(t: &mut T, w: char, view: &str) {
    key(t, KeyCode::Char('g'));
    key(t, KeyCode::Char(w));
    for _ in 0..10 {
        if t.app.view().name() == view {
            return;
        }
        key(t, KeyCode::Char(']'));
    }
    panic!("no {view}");
}
/// Types `text` into field `i` of the open form.
fn set(t: &mut T, i: usize, text: &str) {
    t.app.form.as_mut().unwrap().sel = i;
    key(t, KeyCode::Enter);
    t.app.key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
    line(t, text);
}
fn value(t: &T, i: usize) -> String {
    t.app.form.as_ref().unwrap().fields[i].value().unwrap_or_default().to_string()
}
fn save(t: &mut T) {
    key(t, KeyCode::Char('w'));
    assert!(t.app.form.is_none(), "saved: {:?} {:?}", t.app.toast, t.app.form.as_ref().map(|f| &f.problems));
}
fn budgets(t: &T) -> Vec<(String, String)> {
    let mut b: Vec<FinanceBudget> = t.app.db().read(async |c| live::<FinanceBudget>(c, false).await).unwrap();
    b.sort_by_key(|b| b.meta.created_at);
    b.iter().map(|b| (b.start.to_string(), b.end.to_string())).collect()
}
fn new_budget(t: &mut T, title: &str) {
    go(t, '3', "Budgets");
    key(t, KeyCode::Char('n'));
    set(t, 0, title);
    set(t, 1, "groceries and eating out");
    set(t, 2, "300 EUR");
}

#[test]
fn start_and_end_typed_separately() {
    let mut t = fresh();
    new_budget(&mut t, "December");
    // `12-01` on 17 December is this December for a start (not next year's), and `12-31`
    // for the end counts from the start.
    set(&mut t, 3, "12-01");
    set(&mut t, 4, "12-31");
    save(&mut t);
    new_budget(&mut t, "Next 30 days");
    set(&mut t, 3, "today");
    set(&mut t, 4, "+29d");
    save(&mut t);
    assert_eq!(budgets(&t), [("2026-12-01".into(), "2026-12-31".into()), ("2026-12-17".into(), "2027-01-15".into())]);
}

#[test]
fn whole_range_in_the_start_field() {
    let mut t = fresh();
    for (typed, start, end) in [
        ("dec", "2026-12-01", "2026-12-31"),
        ("this month", "2026-12-01", "2026-12-31"),
        ("12-01..12-15", "2026-12-01", "2026-12-15"),
        ("2027-01-01..2027-06-30", "2027-01-01", "2027-06-30"),
        ("jan..jun", "2026-01-01", "2026-06-30"),
    ] {
        new_budget(&mut t, typed);
        set(&mut t, 3, typed);
        assert_eq!((value(&t, 3).as_str(), value(&t, 4).as_str()), (start, end), "{typed}");
        key(&mut t, KeyCode::Char('q'));
        key(&mut t, KeyCode::Char('q'));
        assert!(t.app.form.is_none());
    }
    // A single date in the start field stays a single date; the end you typed stays put.
    new_budget(&mut t, "single");
    set(&mut t, 4, "2027-01-31");
    set(&mut t, 3, "2026-12-20");
    assert_eq!((value(&t, 3).as_str(), value(&t, 4).as_str()), ("2026-12-20", "2027-01-31"));
}

#[test]
fn event_times_as_a_range_or_from_the_start() {
    let mut t = fresh();
    go(&mut t, '2', "Upcoming");
    key(&mut t, KeyCode::Char('n'));
    set(&mut t, 0, "Dinner");
    set(&mut t, 2, "fri 18:00..20:30");
    assert_eq!((value(&t, 2).as_str(), value(&t, 3).as_str()), ("2026-12-18 18:00", "2026-12-18 20:30"));
    save(&mut t);
    key(&mut t, KeyCode::Char('n'));
    set(&mut t, 0, "Late show");
    let default_len = {
        let f = t.app.form.as_ref().unwrap();
        (f.fields[2].value().unwrap().to_string(), f.fields[3].value().unwrap().to_string())
    };
    set(&mut t, 2, "sat 22:00");
    // The default end moved with the start (same length as before).
    let end = value(&t, 3);
    assert!(end.starts_with("2026-12-19") || end.starts_with("2026-12-20"), "{end} after {default_len:?}");
    // The end's calendar opens on the start's day, and a time alone is on that day (or after
    // midnight, the next).
    t.app.form.as_mut().unwrap().sel = 3;
    key(&mut t, KeyCode::Enter);
    match t.app.prompt.as_ref().and_then(|p| p.picker.as_ref()) {
        Some(Picker::Calendar(c)) => assert_eq!(c.cursor.to_string(), "2026-12-19"),
        other => panic!("calendar: {other:?}"),
    }
    t.app.key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
    line(&mut t, "01:30");
    save(&mut t);
    let mut es: Vec<EventData> = t.app.db().read(async |c| live::<EventData>(c, false).await).unwrap();
    es.sort_by_key(|e| e.start);
    let got: Vec<(String, String)> = es.iter().map(|e| (e.start.to_string(), e.end.to_string())).collect();
    assert_eq!(
        got,
        [
            ("2026-12-18T18:00:00".into(), "2026-12-18T20:30:00".into()),
            ("2026-12-19T22:00:00".into(), "2026-12-20T01:30:00".into()),
        ]
    );
}
