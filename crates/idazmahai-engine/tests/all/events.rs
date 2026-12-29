//! Events: their states and actions, and the Calendar's weeks.

use crate::common;

use common::{T, fresh};
use idazmahai_core::settings::Module;
use idazmahai_core::time::Span;
use idazmahai_engine::action::Action;
use idazmahai_engine::options::Choice;
use jiff::civil::date;

fn add(t: &mut T, title: &str, start: &str, end: &str) {
    t.create(&[(0, title), (3, start), (4, end)]);
}

fn offered(t: &T) -> Vec<Action> {
    t.ws.actions().into_iter().map(|(a, _)| a).collect()
}

fn choice(t: &T, key: &str) -> Choice {
    t.ws.choices().into_iter().find(|c| c.key == key).unwrap()
}

#[test]
fn an_event_offers_what_its_state_allows() {
    let mut t = fresh();
    t.go(Module::Events, "Upcoming");
    add(&mut t, "Dentist", "2026-12-14 11:00", "2026-12-14 11:45");
    assert_eq!((t.cell(0, 2), t.cell(0, 3)), ("Planned", "45m"));
    assert_eq!(offered(&t), [Action::Reschedule, Action::Cancel]);
    t.done(Action::Cancel);
    t.go(Module::Events, "Cancelled");
    assert_eq!(offered(&t), [Action::Reinstate]);
    t.done(Action::Reinstate);
    t.clock.advance(Span::new().minutes(70));
    t.go(Module::Events, "Upcoming");
    assert_eq!(t.cell(0, 2), "Now");
    t.clock.advance(Span::new().hours(1));
    t.go(Module::Events, "Past");
    assert_eq!(t.cell(0, 2), "Missed");
    assert!(offered(&t).contains(&Action::MarkAttended));
    t.done(Action::MarkAttended);
    assert_eq!((t.cell(0, 2), offered(&t)), ("Attended", vec![Action::UnmarkAttended]));
    assert_eq!((t.ws.times("mark_attended"), t.ws.times("reschedule")), (1, 0));
}

#[test]
fn the_calendar_shows_one_week() {
    let mut t = fresh(); // Monday 14 December 2026
    t.go(Module::Events, "Upcoming");
    add(&mut t, "Sunday lunch", "2026-12-20 13:00", "2026-12-20 15:00");
    add(&mut t, "Night train", "2026-12-20 23:00", "2026-12-21 07:00");
    add(&mut t, "Party", "2026-12-31 21:00", "2027-01-01 02:00");
    t.go(Module::Events, "Calendar");
    let week = |t: &T| t.ws.view().week().map(|w| (w.first(), w.number())).unwrap();
    assert_eq!(week(&t), (date(2026, 12, 14), 51));
    assert_eq!(t.titles(), ["Sunday lunch", "Night train"]);
    t.ws.show_week(Some(date(2026, 12, 23)));
    assert_eq!((week(&t), t.titles()), ((date(2026, 12, 21), 52), vec!["Night train"]), "it goes on into Monday");
    t.ws.show_week(Some(date(2027, 1, 2)));
    assert_eq!((week(&t), t.titles()), ((date(2026, 12, 28), 53), vec!["Party"]));

    let c = choice(&t, "week_starts");
    let _ = t.ws.change_choice(c.key);
    let _ = t.ws.answer("option", None, "Sunday");
    assert_eq!(week(&t), (date(2026, 12, 27), 53));
    t.ws.show_week(None);
    assert_eq!((week(&t), t.titles()), ((date(2026, 12, 13), 51), vec![]));
}

#[test]
fn a_new_event_starts_in_the_week_on_show() {
    let mut t = fresh();
    t.go(Module::Events, "Calendar");
    t.new_form(&[]);
    assert_eq!((t.value(3), t.value(4)), ("2026-12-14 11:00", "2026-12-14 12:00"), "the next full hour");
    t.ws.discard();
    t.ws.show_week(Some(date(2027, 1, 5)));
    t.new_form(&[]);
    assert_eq!(t.value(3), "2027-01-04 09:00");
    t.ws.discard();
    let at = |h| date(2027, 1, 6).at(h, 30, 0, 0);
    t.ws.view().week().unwrap().pick(Some((at(14), at(16))));
    t.new_form(&[(0, "Workshop")]);
    assert_eq!((t.value(3), t.value(4)), ("2027-01-06 14:30", "2027-01-06 16:30"));
    t.set(3, "2027-02-10 14:30");
    t.set(4, "2027-02-10 15:30");
    t.save();
    assert_eq!(t.titles(), ["Workshop"], "the calendar goes to its week");
}

#[test]
fn course_sessions_are_in_the_calendar() {
    let mut t = fresh();
    t.go(Module::College, "Courses");
    t.create(&[(0, "CS 412"), (1, "Systems"), (2, "Fall"), (3, "2026-12-01"), (4, "2027-01-31")]);
    t.go(Module::College, "Sessions");
    for day in ["2026-12-15", "2026-12-16", "2026-12-22"] {
        t.create(&[(0, "CS 412"), (3, "Clocks"), (4, &format!("{day} 09:00")), (5, &format!("{day} 10:00"))]);
    }
    t.go(Module::Events, "Upcoming");
    add(&mut t, "Dentist", "2026-12-15 12:00", "2026-12-15 13:00");
    assert_eq!(t.titles(), ["Dentist"], "only the Calendar has sessions");
    t.go(Module::Events, "Calendar");
    let records = |t: &T| t.ws.rows.iter().map(|r| r.record).collect::<Vec<_>>();
    assert_eq!(records(&t), ["CourseSession", "Event", "CourseSession"], "of this week, by their start");
    assert!(t.ws.rows.iter().all(|r| r.cells.len() == t.ws.view().columns().len()));
    let id = t.ws.rows[0].id;
    let times = t.ws.view().week().unwrap().times(id).unwrap();
    assert_eq!(times, (date(2026, 12, 15).at(9, 0, 0, 0), date(2026, 12, 15).at(10, 0, 0, 0)));

    // They are School's: its actions and its form.
    t.ws.select_row(0);
    assert_eq!(offered(&t), [Action::Cancel, Action::OpenInModule]);
    t.act(Action::Edit);
    assert_eq!(t.ws.form.as_ref().unwrap().record, "session");
    t.ws.discard();
    t.done(Action::Cancel);
    assert_eq!(records(&t), ["Event", "CourseSession"], "a cancelled one isn't on");
    t.ws.select_row(1);
    let id = t.ws.rows[1].id;
    t.done(Action::OpenInModule);
    assert_eq!((t.ws.module().module, t.ws.view().name()), (Module::College, "Sessions"));
    assert_eq!(t.ws.selected().unwrap().id, id);
}
