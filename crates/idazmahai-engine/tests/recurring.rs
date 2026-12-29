//! The Recurring tabs of Tasks and Events.

mod common;

use common::*;
use idazmahai_core::settings::Module;
use idazmahai_engine::action::Action;
use idazmahai_engine::modules::recurring::*;
use jiff::Span;

fn offered(t: &T) -> Vec<Action> {
    t.ws.actions().into_iter().map(|(a, _)| a).collect()
}

/// The first column of the open tab, in order.
fn dates(t: &T) -> Vec<String> {
    let mut v: Vec<String> = t.ws.rows.iter().map(|r| r.cells[0].text.clone()).collect();
    v.sort();
    v
}

fn pick(t: &mut T, date: &str) {
    let i = t.ws.rows.iter().position(|r| r.cells[0].text.starts_with(date));
    t.ws.select_row(i.unwrap_or_else(|| panic!("none on {date}: {:?}", dates(t))));
}

fn problems(t: &T, i: usize) -> Vec<String> {
    t.ws.form.as_ref().unwrap().field_problems(i).map(Into::into).collect()
}

#[test]
fn a_recurring_event_is_made_changed_skipped_and_stopped() {
    let mut t = fresh();
    t.go(Module::Events, "Recurring");
    t.new_form(&[(TITLE, "Choir"), (FIRST, "2026-12-13 18:00")]);
    assert_eq!(problems(&t, FIRST), ["must be in the future"]);
    for (i, v) in [(FIRST, "2026-12-15 18:00"), (END, "2026-12-15 20:00"), (DAYS, "Mon,Wed"), (LOCS, "Hall, Main St 1")]
    {
        t.set(i, v);
    }
    assert_eq!(t.ws.form.as_ref().unwrap().warnings, ["the first one is on 2026-12-16, the next day that fits"]);
    t.set(ENDS, "On a date");
    t.set(UNTIL, "2027-01-20");
    t.save();
    assert_eq!((t.cell(0, 1), t.cell(0, 2)), ("Every week on Mon, Wed", "2026-12-16 18:00"));
    assert_eq!((t.cell(0, 3), t.cell(0, 4), t.cell(0, 8)), ("Active", "2027-01-20", "11"));
    assert!(t.ws.rows.iter().all(|r| r.cells.len() == t.ws.view().columns().len()));
    assert_eq!(offered(&t), [Action::SkipDate, Action::StopRepeating]);

    t.go(Module::Events, "Upcoming");
    assert_eq!(t.ws.rows.len(), 11);
    assert_eq!((t.cell(0, 0), t.cell(0, 3), t.cell(0, 4)), ("2026-12-16 18:00", "2h", "Hall"));
    // One is moved on its own.
    pick(&mut t, "2026-12-23");
    t.act(Action::Edit);
    t.set(3, "2026-12-23 12:00");
    t.save();

    t.go(Module::Events, "Recurring");
    t.act(Action::SkipDate);
    t.answer("2026-12-28");
    t.act(Action::SkipDate);
    t.answer("2026-12-23");
    assert!(t.refused().contains("changed already"));
    t.go(Module::Events, "Upcoming");
    assert_eq!(t.ws.rows.len(), 10);

    // From the next one on: an hour later, and Fridays instead of Wednesdays.
    t.go(Module::Events, "Recurring");
    t.act(Action::Edit);
    assert_eq!((t.value(FIRST), t.value(END), t.value(DAYS)), ("2026-12-16 18:00", "2026-12-16 20:00", "Mon,Wed"));
    t.set(FIRST, "2026-12-16 19:00");
    t.set(DAYS, "Mon,Fri");
    t.save();
    assert_eq!(t.ws.rows.len(), 1, "the old one is out of the way");
    assert_eq!((t.cell(0, 1), t.cell(0, 2)), ("Every week on Mon, Fri", "2026-12-18 19:00"));
    t.go(Module::Events, "Upcoming");
    let want = [
        "2026-12-18 19:00",
        "2026-12-21 19:00",
        "2026-12-23 12:00",
        "2026-12-25 19:00",
        "2027-01-01 19:00",
        "2027-01-04 19:00",
        "2027-01-08 19:00",
        "2027-01-11 19:00",
        "2027-01-15 19:00",
        "2027-01-18 19:00",
    ];
    assert_eq!(dates(&t), want, "the skipped 28 December stays away");
    t.go(Module::Events, "Recurring");
    t.act(Action::UnskipDate);
    t.accept();
    assert_eq!(offered(&t), [Action::SkipDate, Action::StopRepeating]);
    t.go(Module::Events, "Upcoming");
    assert_eq!(dates(&t).len(), 11);
    assert!(dates(&t).contains(&"2026-12-28 19:00".to_string()));

    t.go(Module::Events, "Recurring");
    t.act(Action::Trash);
    assert!(t.refused().contains("stop it first"));
    t.act(Action::StopRepeating);
    t.answer("2026-12-26");
    t.go(Module::Events, "Upcoming");
    assert_eq!(dates(&t), want[..4]);
    t.go(Module::Events, "Recurring");
    assert_eq!(t.cell(0, 3), "Active", "until the last one is over");
    t.clock.advance(Span::new().hours(24 * 13));
    t.ws.reload();
    assert_eq!((t.cell(0, 3), offered(&t)), ("Ended", vec![]));
    t.act(Action::Edit);
    assert!(t.refused().contains("ended"));
    t.done(Action::Trash);
    assert!(t.ws.rows.is_empty());
    t.done(Action::UndoTrash);
    assert_eq!(t.ws.rows.len(), 1);
}

#[test]
fn a_recurring_task_fills_the_open_ones_a_month_ahead() {
    let mut t = fresh();
    t.go(Module::Tasks, "Recurring");
    t.new_form(&[(TITLE, "Pay rent"), (FIRST, "2026-12-31 12:00"), (LEAD, "3d")]);
    assert!(!t.ws.form.as_ref().unwrap().shown(END));
    t.set(REPEATS, "Months, on the date");
    t.set(ENDS, "After some");
    t.set(TIMES, "4");
    t.save();
    assert_eq!((t.cell(0, 1), t.cell(0, 4)), ("Every month on day 31", "After 4"));
    t.go(Module::Tasks, "Open");
    assert_eq!(t.titles(), ["Pay rent"]);
    // In February the next one is on the 28th; a change then keeps the 31st.
    t.clock.advance(Span::new().hours(24 * 60));
    t.ws.lock();
    t.ws.unlock(&pw(PASS), None).unwrap();
    t.go(Module::Tasks, "Recurring");
    t.act(Action::Edit);
    assert_eq!((t.value(FIRST), t.value(TIMES)), ("2027-02-28 12:00", "2"));
    t.set(TITLE, "Pay the rent");
    t.save();
    assert_eq!(
        (t.cell(0, 0), t.cell(0, 1), t.cell(0, 2)),
        ("Pay the rent", "Every month on day 31", "2027-02-28 12:00")
    );
    t.go(Module::Tasks, "Open");
    assert_eq!(t.ws.rows.len(), 3);
    t.clock.advance(Span::new().hours(24 * 60));
    t.ws.lock();
    t.ws.unlock(&pw(PASS), None).unwrap();
    t.go(Module::Tasks, "Open");
    assert_eq!(t.ws.rows.len(), 4, "December, January, February and March");
}

#[test]
fn a_task_that_counts_from_when_it_is_done() {
    let mut t = fresh();
    t.go(Module::Tasks, "Recurring");
    t.new_form(&[(TITLE, "Water plants"), (FIRST, "2026-12-15 12:00"), (REPEATS, "Days"), (EVERY, "3")]);
    t.set(COUNTS, "When it's done");
    t.save();
    assert_eq!(t.cell(0, 1), "Every 3 days, after the last one is done");
    assert_eq!(offered(&t), [Action::StopRepeating]);
    // It is under way when the series changes, and still leads to the next one.
    t.go(Module::Tasks, "Open");
    t.done(Action::Start);
    t.go(Module::Tasks, "Recurring");
    t.act(Action::Edit);
    t.set(EVERY, "5");
    t.save();
    assert_eq!((t.ws.rows.len(), t.cell(0, 2)), (1, "2026-12-15 12:00"));
    t.go(Module::Tasks, "Open");
    assert_eq!(t.ws.rows.len(), 1);
    t.clock.advance(Span::new().hours(48));
    t.done(Action::Complete);
    t.go(Module::Tasks, "Recurring");
    assert_eq!(t.cell(0, 2), "2026-12-21 12:00");
}
