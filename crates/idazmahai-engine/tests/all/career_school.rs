//! What the Career and School tables, details and forms show, and which actions a row offers.

use crate::common;

use common::*;
use idazmahai_core::settings::Module;
use idazmahai_engine::action::Action;
use idazmahai_engine::modules::college::*;
use idazmahai_engine::modules::schedule::{DATE, DAYS, FIRST, FROM, KIND, PER, PLACE, REPEATS as OFTEN, TO};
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
    for (i, v) in
        [(4, "2027-01-31"), (5, "Room 2, Campus"), (SYLLABUS, "Clocks"), (INSTRUCTORS, "Jon"), (COURSE_TAGS, "cs")]
    {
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
    t.select("CS 412 · 2026-12-20");
    assert_eq!((t.ws.selected().unwrap().status.as_str(), offered(&t)), ("Scheduled", vec![Action::Cancel]));
    t.select("CS 412 · 2026-12-10");
    assert_eq!((t.ws.selected().unwrap().status.as_str(), offered(&t)), ("Missed", vec![Action::MarkAttended]));
    t.done(Action::MarkAttended);
    assert_eq!(offered(&t), [Action::UnmarkAttended]);
    t.act(Action::Edit);
    t.set(1, "Exam");
    t.set(3, "Midterm");
    t.save();
    t.select("CS 412 · Midterm");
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

/// The field `i` of the course form's schedule slot `n`.
fn slot(n: usize, i: usize) -> usize {
    SCHEDULE + n * PER + i
}

fn count(t: &T, status: &str) -> usize {
    t.ws.rows.iter().filter(|r| r.status == status).count()
}

fn starts(t: &T) -> Vec<String> {
    let mut v: Vec<String> = t.ws.rows.iter().map(|r| r.cells[0].text.clone()).collect();
    v.sort();
    v
}

/// A course from 14 December to 29 January with a lecture on Mondays and Wednesdays, a recitation
/// every other Thursday and an exam.
fn scheduled(t: &mut T) {
    t.go(Module::College, "Courses");
    t.new_form(&[
        (0, "CS 1"),
        (1, "Algorithms"),
        (2, "Fall"),
        (3, "2026-12-14"),
        (4, "2027-01-29"),
        (5, "Hall, Campus"),
    ]);
    assert!(!t.ws.form.as_ref().unwrap().shown(slot(1, KIND)), "one free slot at a time");
    t.set(slot(0, KIND), "Lecture");
    for (i, v) in [(DAYS, "Mon,Wed"), (FROM, "10:00"), (TO, "9:30")] {
        t.set(slot(0, i), v);
    }
    assert_eq!(problems(t, slot(0, TO)), ["must be after it starts"]);
    t.set(slot(0, TO), "11:30");
    t.set(slot(1, KIND), "Recitation");
    t.set(slot(1, OFTEN), "Every 2 weeks");
    for (i, v) in [(DAYS, "Thu"), (FROM, "14:00"), (TO, "15:00"), (PLACE, "Lab 2, Building B"), (FIRST, "2026-12-25")] {
        t.set(slot(1, i), v);
    }
    assert_eq!(problems(t, slot(1, FIRST)), ["must be on one of the days above"]);
    t.set(slot(1, FIRST), "2026-12-24");
    t.set(slot(2, KIND), "Exam");
    t.set(slot(2, OFTEN), "Once");
    for (i, v) in [(DATE, "2027-01-28"), (FROM, "9:00"), (TO, "12:00")] {
        t.set(slot(2, i), v);
    }
    t.save();
}

#[test]
fn a_course_is_made_with_its_weekly_sessions() {
    let mut t = fresh();
    scheduled(&mut t);
    // 7 Mondays, 7 Wednesdays, 3 Thursdays and the exam.
    assert_eq!(attached(&t, "Sessions"), 18);
    let details = format!("{:?}", t.ws.rows[0].details);
    assert!(
        details.contains("Mon, Wed 10:00–11:30") && details.contains("Thu 14:00–15:00, every 2 weeks"),
        "{details}"
    );
    t.go(Module::College, "Sessions");
    let thu: Vec<_> = t.ws.rows.iter().filter(|r| r.title == "CS 1 · Recitation").collect();
    let days: Vec<_> = thu.iter().map(|r| r.cells[0].text.as_str()).collect();
    assert_eq!(days, ["2026-12-24 14:00", "2027-01-07 14:00", "2027-01-21 14:00"]);
    assert!(thu.iter().all(|r| r.cells[5].text.contains("Lab 2")));
    assert_eq!(t.cell(0, 5), "Hall");
    // Opening the app again makes no second copy.
    t.ws.lock();
    t.ws.unlock(&pw(PASS), None).unwrap();
    t.go(Module::College, "Sessions");
    assert_eq!(t.ws.rows.len(), 18);
}

#[test]
fn changing_the_schedule_keeps_what_was_done_to_single_sessions() {
    let mut t = fresh();
    scheduled(&mut t);
    t.go(Module::College, "Sessions");
    let at = |t: &mut T, start: &str| {
        let i = t.ws.rows.iter().position(|r| r.cells[0].text == start);
        t.ws.select_row(i.unwrap_or_else(|| panic!("none at {start}: {:?}", starts(t))));
    };
    // One moves, one is cancelled, one is deleted, and one gets a note.
    at(&mut t, "2026-12-21 10:00");
    t.act(Action::Edit);
    t.set(4, "2026-12-21 16:00");
    t.set(5, "2026-12-21 17:00");
    t.save();
    at(&mut t, "2026-12-23 10:00");
    t.done(Action::Cancel);
    at(&mut t, "2026-12-30 10:00");
    t.done(Action::Trash);
    at(&mut t, "2027-01-04 10:00");
    t.act(Action::Edit);
    t.set(6, "Read chapter 3");
    t.save();
    // A week later the lecture starts at 12:00, and the course ends a week sooner.
    t.clock.advance(Span::new().hours(96));
    t.go(Module::College, "Courses");
    t.act(Action::Edit);
    assert_eq!(
        (t.value(slot(0, KIND)), t.value(slot(0, DAYS)), t.value(slot(0, FROM))),
        ("Lecture", "Mon,Wed", "10:00")
    );
    assert!(!t.ws.form.as_ref().unwrap().dirty());
    t.set(slot(0, FROM), "12:00");
    t.set(slot(0, TO), "13:00");
    t.save();
    t.go(Module::College, "Sessions");
    let lectures: Vec<String> =
        starts(&t).into_iter().filter(|s| !s.ends_with("14:00") && !s.ends_with("09:00")).collect();
    let want = [
        "2026-12-14 10:00",
        "2026-12-16 10:00",
        "2026-12-21 16:00",
        "2026-12-23 10:00",
        "2026-12-28 12:00",
        "2027-01-04 12:00",
        "2027-01-06 12:00",
        "2027-01-11 12:00",
        "2027-01-13 12:00",
        "2027-01-18 12:00",
        "2027-01-20 12:00",
        "2027-01-25 12:00",
        "2027-01-27 12:00",
    ];
    assert_eq!(lectures, want);
    assert_eq!(count(&t, "Cancelled"), 1);
    at(&mut t, "2027-01-04 12:00");
    assert!(format!("{:?}", t.ws.selected().unwrap().details).contains("Read chapter 3"));

    // The exam was put in by hand, so the course can't end before it.
    t.go(Module::College, "Courses");
    t.act(Action::Edit);
    t.set(4, "2027-01-20");
    assert!(!t.ws.save());
    assert!(t.refused().contains("1 session(s) fall outside the new dates"), "{:?}", t.ws.toast);
    t.ws.discard();
    t.go(Module::College, "Sessions");
    t.select("CS 1 · Exam");
    t.done(Action::Trash);
    t.go(Module::College, "Courses");
    t.act(Action::Edit);
    t.set(4, "2027-01-20");
    t.save();
    t.go(Module::College, "Sessions");
    assert_eq!(starts(&t).last().unwrap(), "2027-01-20 12:00");
    // And longer again: the new weeks fill up, every other week as before.
    t.go(Module::College, "Courses");
    t.act(Action::Edit);
    t.set(4, "2027-02-05");
    t.save();
    t.go(Module::College, "Sessions");
    let all = starts(&t);
    assert_eq!(all.last().unwrap(), "2027-02-04 14:00", "{all:?}");
    let mut once = all.clone();
    once.dedup();
    assert_eq!(once, all, "no session is there twice");

    // Emptying a slot takes its later sessions away.
    t.go(Module::College, "Courses");
    t.act(Action::Edit);
    t.ws.form.as_mut().unwrap().sel = slot(0, KIND);
    t.ws.stage("");
    t.save();
    assert!(!format!("{:?}", t.ws.rows[0].details).contains("Mon, Wed"));
    t.go(Module::College, "Sessions");
    assert_eq!(t.ws.rows.iter().filter(|r| r.title == "CS 1 · Lecture").count(), 4);
    // Deleting the course ends the rest, and the app still opens.
    t.go(Module::College, "Courses");
    t.done(Action::Trash);
    t.ws.lock();
    t.ws.unlock(&pw(PASS), None).unwrap();
    t.ok();
}

#[test]
fn a_course_that_has_begun_gets_sessions_from_today_on() {
    let mut t = fresh();
    t.go(Module::College, "Courses");
    t.new_form(&[(0, "CS 1"), (1, "Late"), (2, "Fall"), (3, "2026-11-02"), (4, "2026-12-31")]);
    for (i, v) in [(KIND, "Discussion"), (DAYS, "Tue"), (FROM, "10:00"), (TO, "11:00")] {
        t.set(slot(0, i), v);
    }
    let f = t.ws.form.as_ref().unwrap();
    assert_eq!(f.warnings, ["the course has begun, so sessions are added from today on"]);
    t.save();
    t.go(Module::College, "Sessions");
    assert_eq!(starts(&t), ["2026-12-15 10:00", "2026-12-22 10:00", "2026-12-29 10:00"]);
}

#[test]
fn an_assignment_repeats_with_a_number() {
    let mut t = fresh();
    scheduled(&mut t);
    t.go(Module::College, "Assignments");
    t.new_form(&[(0, "CS 1"), (1, "Problem set"), (3, "2026-12-14 09:00"), (4, "2026-12-18 17:00"), (5, "20")]);
    assert!(!t.ws.form.as_ref().unwrap().shown(UNTIL));
    t.set(REPEATS, "Every week");
    assert_eq!(t.ws.form.as_ref().unwrap().warnings, ["makes 7 assignments, the last due 2027-01-29"]);
    t.set(UNTIL, "2027-03-01");
    assert_eq!(problems(&t, UNTIL), ["the course ends on 2027-01-29"]);
    t.set(UNTIL, "2027-01-29");
    assert!(!t.ws.save(), "7 × 20 % is too much");
    assert!(t.refused().contains("140"), "{:?}", t.ws.toast);
    t.set(5, "10");
    t.set(TAGS, "hw");
    t.save();
    let titles: Vec<String> = (1..=7).map(|n| format!("Problem set {n}")).collect();
    assert_eq!(t.titles(), titles);
    assert_eq!(t.cell(6, 0), "2027-01-29 17:00");
    assert_eq!(attached(&t, "Tags"), 1);

    // One of them on its own.
    t.select("Problem set 2");
    t.act(Action::Edit);
    t.set(1, "Project");
    t.save();
    // From the third on, another name and more time.
    t.select("Problem set 3");
    t.act(Action::Edit);
    t.set(SCOPE, "This and later");
    t.set(1, "Homework 3");
    t.set(4, "2027-01-02 17:00");
    t.save();
    let now = ["Problem set 1", "Project", "Homework 3", "Homework 4", "Homework 5", "Homework 6", "Homework 7"];
    assert_eq!(t.titles(), now);
    assert_eq!((t.cell(2, 0), t.cell(3, 0)), ("2027-01-02 17:00", "2027-01-09 17:00"));
    // No more after the fifth.
    t.select("Homework 5");
    assert!(offered(&t).contains(&Action::StopRepeating));
    t.done(Action::StopRepeating);
    assert_eq!(t.titles(), now[..5]);
    t.select("Homework 5");
    assert!(!offered(&t).contains(&Action::StopRepeating));
}
