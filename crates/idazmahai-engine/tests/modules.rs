//! One flow through each module: records made with forms, moved on with actions.

mod common;

use common::fresh;
use idazmahai_core::nutrition::Recipe;
use idazmahai_core::settings::Module;
use idazmahai_core::time::Span;
use idazmahai_engine::action::Action;

#[test]
fn money_accounts_balance_and_reversal() {
    let mut t = fresh();
    t.go(Module::Finance, "Transactions");
    t.new_form(&[(1, "Coffee"), (2, "3.20 EUR")]);
    let f = t.ws.form.as_ref().unwrap();
    assert!(f.field_problems(3).next().is_some() && f.field_problems(2).next().is_none(), "needs an account");
    t.ws.discard();
    t.go(Module::Finance, "Accounts");
    t.create(&[(0, "Cash"), (1, "Main"), (2, "Everyday account")]);
    t.act(Action::RecordOpeningBalance);
    t.answer("1000");
    t.ok();
    assert_eq!(t.cell(0, 2), "1000.00");
    t.go(Module::Finance, "Transactions");
    t.create(&[(1, "Groceries"), (2, "42.50"), (3, "Main")]);
    t.go(Module::Finance, "Accounts");
    assert_eq!(t.cell(0, 2), "957.50");
    t.go(Module::Finance, "Transactions");
    t.select("Groceries");
    t.act(Action::Reverse);
    t.accept();
    t.ok();
    t.go(Module::Finance, "Accounts");
    assert_eq!(t.cell(0, 2), "1000.00");
}

#[test]
fn money_budget_and_subscription_payment() {
    let mut t = fresh();
    t.go(Module::Finance, "Accounts");
    t.create(&[(0, "Cash"), (1, "Card"), (2, "Credit card")]);
    t.go(Module::Finance, "Budgets");
    t.create(&[(0, "Streaming"), (1, "Films and music"), (2, "30")]);
    assert_eq!(t.ws.rows[0].status, "Active");
    t.go(Module::Finance, "Subscriptions");
    t.create(&[(0, "Music"), (1, "Music service"), (2, "9.99"), (3, "Card"), (7, "2026-12-14")]);
    t.act(Action::RecordPayment);
    t.accept(); // paid now
    t.accept(); // next billing: a month later
    t.ok();
    assert_eq!(t.cell(0, 2), "2027-01-14");
    t.go(Module::Finance, "Transactions");
    assert_eq!(t.ws.rows.len(), 1);
}

#[test]
fn career_prospect_to_position() {
    let mut t = fresh();
    t.go(Module::Career, "Prospects");
    t.create(&[(0, "Rust developer"), (1, "Acme"), (2, "Backend role")]);
    t.act(Action::Apply);
    t.refused();
    t.done(Action::MarkReady);
    t.clock.advance(Span::new().hours(1));
    t.act(Action::Apply);
    t.set(0, "Dear Acme,\nI'd like to apply.");
    t.save();
    t.go(Module::Career, "Applications");
    // Trashing the application puts its prospect back, and undo applies again.
    t.done(Action::Trash);
    t.go(Module::Career, "Prospects");
    assert_eq!(t.ws.rows[0].status, "Ready to apply");
    t.go(Module::Career, "Applications");
    t.done(Action::UndoTrash);
    for _ in 0..2 {
        t.clock.advance(Span::new().days(1));
        t.act(Action::NextStage);
        t.answer("today 9");
        t.ok();
    }
    t.clock.advance(Span::new().days(1));
    t.act(Action::RecordOffer);
    t.accept();
    t.ok();
    assert_eq!(t.ws.rows[0].status, "Offer");
    t.act(Action::Accept);
    t.set(3, "65000 EUR");
    t.save();
    t.go(Module::Career, "Positions");
    assert_eq!(t.cell(0, 1), "Acme");
}

#[test]
fn school_course_assignment_and_requirement() {
    let mut t = fresh();
    t.go(Module::College, "Courses");
    t.create(&[(0, "CS101"), (1, "Programming"), (2, "WS26")]);
    t.go(Module::College, "Sessions");
    t.create(&[(0, "CS101")]);
    t.go(Module::College, "Assignments");
    t.create(&[(0, "CS101"), (1, "Homework 1")]);
    assert_eq!(t.ws.rows[0].status, "open");
    t.act(Action::MakeTask);
    t.accept();
    t.done(Action::Submit);
    t.act(Action::Grade);
    t.answer("92.5");
    t.ok();
    assert_eq!((t.ws.rows[0].status.as_str(), t.cell(0, 5)), ("submitted", "92.5%"));
    t.go(Module::College, "Requirements");
    t.create(&[(0, "CS101"), (2, "Rust book")]);
    t.done(Action::Acquire);
    assert_eq!(t.ws.rows[0].status, "Acquired");
    t.go(Module::Tasks, "Open");
    assert!(t.titles().contains(&"Homework 1"));
    // Trashing a course takes its sessions and assignments with it.
    t.go(Module::College, "Courses");
    t.done(Action::Trash);
    t.go(Module::College, "Assignments");
    assert!(t.ws.rows.is_empty());
}

#[test]
fn food_recipe_scales_and_logs_cooking() {
    let mut t = fresh();
    t.go(Module::Nutrition, "Recipes");
    t.create(&[
        (0, "Pancakes"),
        (1, "Sunday breakfast"),
        (5, "200 g flour\n2 eggs\n300 ml milk\nsalt (optional)"),
        (6, "Mix\nRest 10 minutes\nFry"),
    ]);
    let details = |t: &common::T| format!("{:?}", t.ws.rows[0].details);
    assert!(details(&t).contains("200 g flour"));
    for _ in 0..2 {
        t.done(Action::MoreServings);
    }
    assert!(details(&t).contains("400 g flour"), "from 2 to 4 servings");
    t.done(Action::ResetServings);
    assert!(details(&t).contains("200 g flour"));
    t.act(Action::LogCooked);
    t.accept();
    t.ok();
    assert_eq!(t.ws.db().history::<Recipe>(t.ws.rows[0].id, 5).unwrap()[0].0, "log_cooked");
}

#[test]
fn lists_template_run_to_completion() {
    let mut t = fresh();
    t.go(Module::Checklists, "Templates");
    t.create(&[(0, "Leaving home"), (1, "Pack bag | 10m\nLock door")]);
    t.done(Action::StartRun);
    assert_eq!(t.ws.view().name(), "Runs");
    t.done(Action::CheckNext);
    assert!(t.cell(0, 1).contains("1/2"));
    t.done(Action::CheckNext);
    assert_eq!(t.ws.rows[0].status, "Completed");
}

#[test]
fn items_lend_return_and_expiry() {
    let mut t = fresh();
    t.go(Module::Inventory, "Lent");
    t.create(&[(0, "Drill"), (1, "Cordless drill"), (3, "Alex"), (5, "+3d")]);
    assert_eq!((t.ws.rows[0].status.as_str(), t.cell(0, 1)), ("Out", "Alex"));
    t.clock.advance(Span::new().days(4));
    t.act(Action::MarkReturned);
    t.answer("today 9");
    t.ok();
    assert_eq!(t.ws.rows[0].status, "Returned");
    t.done(Action::UndoReturn);
    assert_eq!(t.ws.rows[0].status, "Overdue");
    t.go(Module::Inventory, "Documents");
    t.create(&[(0, "Passport"), (1, "2020-01-10"), (2, "2026-12-30")]);
    assert_eq!(t.ws.rows[0].status, "Expiring soon");
    t.new_form(&[(0, "Future"), (1, "2027-01-01")]);
    assert!(t.ws.form.as_ref().unwrap().field_problems(1).next().is_some(), "received in the future");
}

#[test]
fn wiki_notes() {
    let mut t = fresh();
    t.go(Module::Wikis, "Pages");
    t.create(&[(0, "Rust notes"), (1, "# Ownership\n- one owner\n")]);
    assert!(t.ws.db().wikis().unwrap()[0].notes.as_str().starts_with("# Ownership"));
}

#[test]
fn films_watchlist_to_watched_and_back() {
    let mut t = fresh();
    t.go(Module::Feeds, "Watchlist");
    t.act(Action::New);
    t.answer("shawshank");
    assert!(t.refused().contains("Integrations"), "a title search needs a key");
    t.act(Action::New);
    t.answer("https://www.imdb.com/title/tt0111161/");
    t.ok();
    assert_eq!(t.cell(0, 0), "tt0111161");
    t.act(Action::LogWatched);
    t.accept();
    t.answer("9");
    t.ok();
    assert!(t.ws.rows.is_empty());
    t.go(Module::Feeds, "Watched");
    t.done(Action::RemoveLastViewing);
    t.go(Module::Feeds, "Watchlist");
    assert_eq!(t.ws.rows.len(), 1);
}
