//! What the Career and School tables, details and forms show, and which actions a row offers.

use crate::common;

use common::*;
use idazmahai_core::settings::Module;
use idazmahai_engine::action::Action;
use idazmahai_engine::screen::Detail;
use jiff::Span;

fn offered(t: &T) -> Vec<Action> {
    t.ws.actions().into_iter().map(|(a, _)| a).collect()
}

/// How many things of this kind are attached to the selected row.
fn attached(t: &T, kind: &str) -> usize {
    let found = t.ws.selected().unwrap().details.iter().find_map(|d| match d {
        Detail::Attached(k, v) if *k == kind => Some(v.len()),
        _ => None,
    });
    found.unwrap_or_else(|| panic!("no {kind}"))
}

fn shown(t: &T) -> Vec<&'static str> {
    let cols = t.ws.view().columns();
    t.ws.shown_columns().into_iter().map(|i| cols[i].name).collect()
}

fn problems(t: &T, i: usize) -> Vec<String> {
    t.ws.form.as_ref().unwrap().field_problems(i).map(Into::into).collect()
}

/// Every row has a cell for every column, also those that are off.
fn cells_match(t: &T) {
    let n = t.ws.view().columns().len();
    assert!(!t.ws.rows.is_empty());
    assert!(t.ws.rows.iter().all(|r| r.cells.len() == n), "{}", t.ws.view().name());
}

#[test]
fn a_prospect_says_what_is_wrong_before_it_is_complete() {
    let mut t = fresh();
    t.go(Module::Career, "Prospects");
    assert_eq!(shown(&t), ["Role", "Company", "Status", "Apply by", "Work mode"]);
    // Nothing required is filled in yet, and the pay and the location are judged all the same.
    t.new_form(&[(5, "On site"), (6, "95000 EUR"), (7, "85000 EUR")]);
    assert_eq!(problems(&t, 7), ["pay from can't be more than pay to"]);
    assert_eq!(problems(&t, 9), ["add a location unless the job is remote"]);
    t.set(3, "2026-12-20 09:00");
    t.set(4, "2026-12-19 09:00");
    assert_eq!(problems(&t, 4), ["apply by must be after it opens"]);
    t.ws.discard();
}

#[test]
fn career_rows_offer_what_can_be_done_next() {
    let mut t = fresh();
    t.go(Module::Career, "Prospects");
    t.create(&[(0, "Engineer"), (1, "Acme"), (2, "Role"), (4, "2026-12-18 18:00"), (11, "rust")]);
    cells_match(&t);
    assert_eq!(attached(&t, "Tags"), 1);
    assert_eq!(offered(&t), [Action::MarkReady, Action::Abandon]);
    t.done(Action::Abandon);
    assert_eq!(offered(&t), [Action::Revive]);
    t.done(Action::Revive);
    t.done(Action::MarkReady);
    assert_eq!(offered(&t)[0], Action::Apply);
    t.clock.advance(Span::new().hours(1));
    t.act(Action::Apply);
    t.set(0, "Dear Acme");
    t.save();
    assert!(offered(&t).is_empty(), "the application goes on from here");

    t.go(Module::Career, "Applications");
    assert_eq!(shown(&t), ["Role and company", "Stage", "Applied", "Respond by"]);
    assert_eq!((t.cell(0, 0), t.cell(0, 1)), ("Engineer · Acme", "Applied"));
    assert_eq!(attached(&t, "Prospect"), 1);
    for stage in ["Screening", "Interviewing"] {
        t.clock.advance(Span::new().hours(1));
        assert_eq!(offered(&t)[0], Action::NextStage);
        t.act(Action::NextStage);
        t.accept();
        assert_eq!(t.cell(0, 1), stage);
    }
    assert_eq!(offered(&t)[0], Action::RecordOffer);
    t.act(Action::RecordOffer);
    let (ask, _) = t.asked.as_ref().unwrap();
    assert!(ask.check("yesterday 9", t.ws.clock()).is_some(), "a deadline is still to come");
    t.answer("2026-12-18 17:00");
    assert_eq!(t.cell(0, 3), "2026-12-18 17:00");
    assert_eq!(offered(&t)[0], Action::Accept);
    t.act(Action::Accept);
    t.set(5, "172.5");
    assert_eq!(problems(&t, 5), ["hours per week must be more than 0 and at most 168"]);
    for (i, v) in [(3, "84000 EUR"), (5, "40"), (8, "Maite"), (9, "robotics"), (10, "Offer https://example.com")] {
        t.set(i, v);
    }
    t.save();
    assert!(offered(&t).is_empty());

    t.go(Module::Career, "Positions");
    cells_match(&t);
    assert_eq!(shown(&t), ["Title", "Company", "Start", "End", "Pay"]);
    assert_eq!((t.cell(0, 1), t.cell(0, 3)), ("Acme", "Present"));
    assert_eq!(["Contacts", "Location", "Tags", "Links"].map(|k| attached(&t, k)), [1, 0, 1, 1]);
    assert_eq!(offered(&t), [Action::EndPosition]);
    t.clock.advance(Span::new().days(400));
    t.ws.reload();
    let big = t.ws.rows[0].details.iter().find_map(|d| match d {
        Detail::Big { value, .. } => Some(value.clone()),
        _ => None,
    });
    assert_eq!(big.as_deref(), Some("1 yr 1 mo"));
    t.act(Action::EndPosition);
    t.accept();
    assert!(offered(&t).is_empty(), "it has ended");
}

#[test]
fn a_course_adds_up_its_sessions_and_grades() {
    let mut t = fresh();
    t.go(Module::College, "Courses");
    assert_eq!(shown(&t), ["Code", "Title", "Term", "Dates", "Phase"]);
    t.new_form(&[(0, "CS 412"), (1, "Systems"), (2, "Fall"), (3, "2026-12-01"), (4, "2026-11-01")]);
    assert_eq!(problems(&t, 4), ["a course can't end before it starts"]);
    for (i, v) in [(4, "2027-01-31"), (5, "Room 2, Campus"), (6, "Clocks"), (7, "Jon"), (8, "cs")] {
        t.set(i, v);
    }
    t.save();
    cells_match(&t);
    assert_eq!(t.cell(0, 4), "Active");

    t.go(Module::College, "Sessions");
    for day in ["2026-12-10", "2026-12-11", "2026-12-20"] {
        t.create(&[(0, "CS 412"), (3, day), (4, &format!("{day} 10:00")), (5, &format!("{day} 11:00"))]);
    }
    cells_match(&t);
    t.select("2026-12-20");
    assert_eq!((t.ws.selected().unwrap().status.as_str(), offered(&t)), ("Scheduled", vec![Action::Cancel]));
    t.select("2026-12-10");
    assert_eq!((t.ws.selected().unwrap().status.as_str(), offered(&t)), ("Missed", vec![Action::MarkAttended]));
    t.done(Action::MarkAttended);
    assert_eq!(offered(&t), [Action::UnmarkAttended]);
    t.act(Action::Edit);
    t.set(1, "Exam");
    t.set(3, "Midterm");
    t.save();
    t.select("Midterm");
    assert_eq!((t.cell(t.ws.cursor, 2), t.cell(t.ws.cursor, 4)), ("Exam", "Attended"));

    t.go(Module::College, "Assignments");
    for (title, grade) in [("One", "80"), ("Two", "91")] {
        t.create(&[(0, "CS 412"), (1, title), (3, "2026-12-01 09:00"), (4, "2026-12-20 17:00")]);
        t.select(title);
        t.done(Action::Submit);
        t.act(Action::Grade);
        t.answer(grade);
    }
    cells_match(&t);
    assert_eq!(offered(&t), [Action::Grade]);
    t.act(Action::Grade);
    assert_eq!(t.asked.as_ref().unwrap().0.prefill, "91", "a second look starts from the saved grade");
    t.accept();
    t.new_form(&[(5, "125")]);
    assert_eq!(problems(&t, 5), ["weight must be between 0 and 100 %"]);
    t.ws.discard();

    t.go(Module::College, "Courses");
    assert_eq!(attached(&t, "Assignments"), 2);
    let big = t.ws.rows[0].details.iter().find_map(|d| match d {
        Detail::Big { value, side, .. } => Some((value.clone(), side.clone())),
        _ => None,
    });
    let side = ["average grade".to_string(), "1 of 2 sessions attended".to_string()];
    assert_eq!(big, Some(("85.5".into(), side.to_vec())));
}

#[test]
fn an_assignment_counts_its_tasks_and_a_requirement_its_belonging() {
    let mut t = fresh();
    t.go(Module::College, "Courses");
    t.create(&[(0, "CS 412"), (1, "Systems"), (2, "Fall")]);
    t.go(Module::College, "Assignments");
    t.create(&[(0, "CS 412"), (1, "Lab")]);
    assert_eq!(attached(&t, "Tasks"), 0);
    t.act(Action::MakeTask);
    t.accept();
    assert_eq!(attached(&t, "Tasks"), 1);

    t.go(Module::Inventory, "Assets");
    t.create(&[(0, "Kleppmann book"), (1, "Paperback")]);
    t.go(Module::College, "Requirements");
    for title in ["Book", "Token"] {
        t.create(&[(0, "CS 412"), (3, title)]);
    }
    cells_match(&t);
    assert_eq!(offered(&t), [Action::Acquire, Action::MarkNotNeeded]);
    t.select("Book");
    t.act(Action::Acquire);
    let book = t.asked.as_ref().unwrap().0.opts[1].key.clone();
    t.answer(&book);
    t.select("Book");
    assert_eq!((attached(&t, "Belongings"), t.cell(t.ws.cursor, 6)), (1, "Kleppmann book"));
    assert_eq!(offered(&t), [Action::BackToNeeded]);
    // It can also be something that isn't among the belongings.
    t.select("Token");
    t.act(Action::Acquire);
    t.accept();
    t.select("Token");
    assert_eq!((t.ws.selected().unwrap().status.as_str(), attached(&t, "Belongings")), ("Acquired", 0));
}

#[test]
fn the_current_term_fills_in_and_comes_first() {
    let mut t = fresh();
    t.go(Module::College, "Courses");
    t.create(&[(0, "AA 1"), (1, "Old"), (2, "2026 Spring")]);
    t.create(&[(0, "CS 1"), (1, "New"), (2, "2026 Fall")]);
    let module = t.ws.module();
    let term = idazmahai_engine::options::of(module).into_iter().find(|c| c.key == "term").unwrap();
    let clock = t.clock.clone();
    assert_eq!(t.ws.options.value(Module::College, &term, &*clock), "", "none until it is set");
    t.ws.options.set(Module::College, &term, "2026 fall").unwrap();
    t.new_form(&[]);
    assert_eq!(t.value(2), "2026 fall");
    t.ws.discard();
    t.go(Module::College, "Assignments");
    t.new_form(&[]);
    let first = &t.ws.form.as_ref().unwrap().fields[0].opts[0].label;
    assert_eq!(first, "CS 1 New (2026 Fall)");
}
