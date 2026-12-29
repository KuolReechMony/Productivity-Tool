//! Which days each date field and question allows: what a calendar greys out, and what typed text
//! is told.

use crate::common;

use common::{T, fresh};
use idazmahai_core::settings::Module;
use idazmahai_core::time::{Date, Span};
use idazmahai_engine::action::Action;

/// The first and last day from November 2026 to February 2027 that `problem` lets through. The
/// allowed days have no gaps.
fn allowed(problem: impl Fn(Date) -> Option<String>) -> (String, String) {
    let days: Vec<Date> = "2026-11-01".parse::<Date>().unwrap().series(Span::new().days(1)).take(120).collect();
    let open: Vec<Date> = days.iter().copied().filter(|d| problem(*d).is_none()).collect();
    let (Some(a), Some(b)) = (open.first(), open.last()) else { return ("none".into(), "none".into()) };
    assert_eq!(open.len() as i32, (*b - *a).get_days() + 1, "no gaps");
    let edge = |d: &Date, end: &Date| if d == end { "any".to_string() } else { d.to_string() };
    (edge(a, &days[0]), edge(b, &days[119]))
}

/// The days field `i` of the open form allows, checked against what typing them says: a blocked
/// day is refused at any time of day, and an open one is fine at some time.
fn field(t: &T, i: usize) -> (String, String) {
    let (f, c) = (t.ws.form.as_ref().expect("form"), t.ws.clock());
    allowed(|d| {
        let why = f.day_problem(i, d, c);
        let times = if f.fields[i].kind == idazmahai_engine::form::Kind::Date {
            vec![d.to_string()]
        } else {
            ["00:00", "09:59", "10:00", "10:01", "23:59"].iter().map(|h| format!("{d} {h}")).collect()
        };
        let said: Vec<Option<String>> = times
            .iter()
            .map(|x| f.preview(i, x, c).problems.into_iter().find(|p| p.field == Some(i)).map(|p| p.message))
            .collect();
        match &why {
            // At another time of the same day another reason may come first.
            Some(w) => {
                assert!(said.iter().all(Option::is_some) && said.contains(&Some(w.clone())), "{d}: {why:?}: {said:?}")
            }
            None => assert!(said.iter().any(Option::is_none), "{d} can be picked, typed: {said:?}"),
        }
        why
    })
}

/// The days the open question allows; then it is dropped.
fn question(t: &mut T) -> (String, String) {
    let (q, _) = t.asked.take().unwrap_or_else(|| panic!("nothing asked: {:?}", t.ws.toast));
    allowed(|d| {
        let why = q.day_problem(d, t.ws.clock());
        if why.is_some() {
            assert_eq!(q.check(&d.to_string(), t.ws.clock()), why);
        }
        why
    })
}

fn is(got: (String, String), first: &str, last: &str) {
    assert_eq!((got.0.as_str(), got.1.as_str()), (first, last));
}

// Today is 14 December 2026, 10:00.
const TODAY: &str = "2026-12-14";
const TOMORROW: &str = "2026-12-15";

#[test]
fn tasks() {
    let mut t = fresh();
    t.go(Module::Tasks, "Open");
    t.new_form(&[]);
    // Nothing else is filled in yet, and the limits hold already.
    is(field(&t, 2), TODAY, "any");
    t.set(2, "2026-12-20 17:00");
    is(field(&t, 3), "any", "2026-12-20");
    is(field(&t, 4), TODAY, "2026-12-20");
    t.set(2, "2026-12-24 17:00");
    is(field(&t, 4), TODAY, "2026-12-24");
    t.set(0, "Taxes");
    t.set(4, "2026-12-18");
    t.save();
    t.act(Action::MarkReviewed);
    is(question(&mut t), TODAY, "2026-12-24");
    t.act(Action::Duplicate);
    is(question(&mut t), TODAY, "any");
    // An edit may move the due date into the past, but not before the review.
    t.clock.advance(Span::new().days(30));
    t.act(Action::Edit);
    is(field(&t, 2), "2026-12-18", "any");
    t.set(0, "Tax return");
    assert!(t.ws.form.as_ref().unwrap().can_save(), "an old review date doesn't get in the way");
    t.save();
    t.done(Action::Start);
    t.act(Action::Edit);
    is(field(&t, 3), "none", "none");
    t.ws.discard();
    t.done(Action::Complete);
    t.go(Module::Tasks, "Done");
    t.act(Action::Reopen);
    is(question(&mut t), "2027-01-13", "any");
    t.act(Action::Edit);
    is(field(&t, 2), "none", "none");
}

#[test]
fn events() {
    let mut t = fresh();
    t.go(Module::Events, "Upcoming");
    t.new_form(&[(3, "2026-12-10 18:00")]);
    is(field(&t, 3), "any", "any");
    is(field(&t, 4), "2026-12-10", "any");
    t.set(0, "Dinner");
    t.save();
    t.go(Module::Events, "Past");
    t.done(Action::MarkAttended);
    t.act(Action::Edit);
    is(field(&t, 3), "none", "none");
}

#[test]
fn money() {
    let mut t = fresh();
    t.go(Module::Finance, "Accounts");
    t.create(&[(0, "Cash"), (1, "Main"), (2, "Everyday account")]);
    t.act(Action::MarkReviewed);
    is(question(&mut t), TOMORROW, "any");
    t.go(Module::Finance, "Budgets");
    t.new_form(&[(0, "Food"), (1, "Groceries"), (2, "300"), (3, "2026-12-05")]);
    is(field(&t, 4), "2026-12-05", "any");
    t.set(4, "2026-12-25");
    t.save();
    t.go(Module::Finance, "Transactions");
    t.new_form(&[(1, "Bread"), (2, "3")]);
    is(field(&t, 6), "any", TODAY);
    t.set(8, "Food");
    is(field(&t, 6), "2026-12-05", TODAY);
    t.set(7, "Planned");
    is(field(&t, 6), "2026-12-05", "2026-12-25");
    t.set(3, "Main");
    t.set(6, "2026-12-20 12:00");
    t.save();
    t.act(Action::Complete);
    is(question(&mut t), "2026-12-05", TODAY);
    t.act(Action::Edit);
    t.ws.form.as_mut().unwrap().sel = 8;
    t.ws.stage("");
    is(field(&t, 6), "any", "any");
    t.ws.discard();
    t.go(Module::Finance, "Subscriptions");
    t.new_form(&[(0, "Music"), (1, "Music service"), (2, "9.99"), (3, "Main"), (5, "2026-12-03")]);
    is(field(&t, 6), "2026-12-03", "any");
    is(field(&t, 7), "2026-12-03", "any");
    t.set(7, "2026-12-14");
    t.save();
    t.act(Action::RecordPayment);
    is(field(&t, 0), "any", TODAY);
    is(field(&t, 1), TOMORROW, "any");
    t.set(0, "2026-12-15 09:00");
    assert!(t.ws.form.as_ref().unwrap().field_problems(0).next().unwrap().contains("future"));
    t.ws.discard();
    t.done(Action::Pause);
    t.act(Action::Resume);
    is(question(&mut t), TODAY, "any");
}

#[test]
fn career() {
    let mut t = fresh();
    t.go(Module::Career, "Prospects");
    t.new_form(&[(0, "Rust developer"), (1, "Acme"), (2, "Backend role"), (3, "2026-12-16 09:00")]);
    is(field(&t, 4), "2026-12-16", "any");
    t.save();
    t.done(Action::MarkReady);
    t.clock.advance(Span::new().days(5));
    t.act(Action::Apply);
    t.set(0, "Dear Acme");
    is(field(&t, 1), "2026-12-16", "2026-12-19");
    t.set(1, "2026-12-17 10:00");
    t.save();
    t.go(Module::Career, "Applications");
    t.act(Action::RecordFeedback);
    is(question(&mut t), "2026-12-17", "2026-12-19");
    for day in ["2026-12-18 09:00", "2026-12-18 10:00"] {
        t.act(Action::NextStage);
        t.answer(day);
        t.ok();
    }
    t.act(Action::NextStage);
    is(question(&mut t), "2026-12-18", "2026-12-19");
    t.act(Action::RecordOffer);
    t.answer("");
    t.ok();
    t.act(Action::Accept);
    is(field(&t, 1), "2026-12-19", "any");
    is(field(&t, 2), "2026-12-20", "any");
    t.set(3, "65000 EUR");
    t.save();
    t.go(Module::Career, "Positions");
    t.act(Action::EndPosition);
    is(question(&mut t), "2026-12-20", "any");
    t.act(Action::Edit);
    let f = t.ws.form.as_ref().unwrap();
    is(allowed(|d| f.day_problem(1, d, t.ws.clock())), "none", "none");
    is(field(&t, 2), "2026-12-20", "any");
}

#[test]
fn school() {
    let mut t = fresh();
    t.go(Module::College, "Courses");
    t.new_form(&[(0, "CS101"), (1, "Programming"), (2, "WS26"), (3, "2026-12-01")]);
    is(field(&t, 4), "2026-12-01", "any");
    t.set(4, "2027-01-31");
    t.save();
    t.go(Module::College, "Sessions");
    t.new_form(&[(4, "2026-12-16 09:00")]);
    is(field(&t, 4), "any", "any");
    t.set(0, "CS101");
    is(field(&t, 4), "2026-12-01", "2027-01-31");
    is(field(&t, 5), "2026-12-16", "2027-01-31");
    t.ws.discard();
    t.go(Module::College, "Assignments");
    t.new_form(&[(0, "CS101"), (1, "Homework"), (3, "2026-12-10 09:00"), (4, "2026-12-20 17:00")]);
    is(field(&t, 4), "2026-12-10", "any");
    t.save();
    t.act(Action::Extend);
    is(question(&mut t), "2026-12-20", "any");
    t.act(Action::MakeTask);
    is(question(&mut t), TODAY, "any");
    t.act(Action::Edit);
    is(field(&t, 4), "2026-12-20", "any");
    t.ws.discard();
    t.done(Action::Submit);
    t.act(Action::Edit);
    is(field(&t, 4), "none", "none");
}

#[test]
fn food_items_films_and_links() {
    let mut t = fresh();
    t.go(Module::Nutrition, "Recipes");
    t.create(&[(0, "Pancakes"), (1, "Breakfast"), (7, "2 eggs"), (8, "Fry")]);
    t.act(Action::LogCooked);
    is(question(&mut t), "any", TODAY);
    t.go(Module::Nutrition, "Groceries");
    t.create(&[(0, "Bread")]);
    t.act(Action::Buy);
    is(question(&mut t), TODAY, "any");
    t.go(Module::Inventory, "Documents");
    t.new_form(&[(2, "2026-12-02")]);
    is(field(&t, 2), "any", TODAY);
    is(field(&t, 3), "2026-12-03", "any");
    t.ws.discard();
    t.go(Module::Inventory, "Lent");
    t.new_form(&[(0, "Drill"), (3, "Cordless"), (2, "Alex"), (4, "2026-12-08 12:00")]);
    is(field(&t, 4), "any", TODAY);
    is(field(&t, 5), "2026-12-08", "any");
    t.save();
    t.act(Action::MarkReturned);
    is(question(&mut t), "2026-12-08", TODAY);
    t.go(Module::Feeds, "Films");
    t.new_form(&[(1, "Watched")]);
    is(field(&t, 2), "any", TODAY);
    t.set(0, "tt0111161");
    t.save();
    t.act(Action::LogWatched);
    is(question(&mut t), "any", TODAY);
    t.go(Module::Account, "Links");
    t.new_form(&[]);
    is(field(&t, 2), TOMORROW, "any");
}
