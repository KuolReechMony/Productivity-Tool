//! One flow through each module: records made with forms, moved on with actions.

use crate::common;

use common::fresh;
use idazmahai_core::nutrition::Recipe;
use idazmahai_core::settings::Module;
use idazmahai_core::time::Span;
use idazmahai_engine::action::Action;
use idazmahai_engine::modules::finance::account_figures;
use idazmahai_engine::options;
use idazmahai_engine::screen::Detail;

#[test]
fn money_accounts_balance_and_reversal() {
    let mut t = fresh();
    t.go(Module::Finance, "Transactions");
    t.new_form(&[(1, "Coffee"), (2, "3.20 EUR")]);
    let f = t.ws.form.as_ref().unwrap();
    assert!(f.field_problems(3).next().is_some() && f.field_problems(2).next().is_none(), "needs an account");
    assert!(!f.shown(4) && !f.shown(5) && f.shown(8), "an expense goes into no account");
    t.ws.discard();
    t.go(Module::Finance, "Accounts");
    t.create(&[(0, "Cash"), (1, "Main"), (2, "Everyday account")]);
    t.act(Action::RecordOpeningBalance);
    t.answer("1000");
    t.ok();
    assert_eq!(t.cell(0, 1), "1,000.00 EUR");
    t.go(Module::Finance, "Transactions");
    t.create(&[(1, "Groceries"), (2, "42.50"), (3, "Main")]);
    t.go(Module::Finance, "Accounts");
    assert_eq!(t.cell(0, 1), "957.50 EUR");
    t.go(Module::Finance, "Transactions");
    t.select("Groceries");
    t.act(Action::Reverse);
    t.accept();
    t.ok();
    t.go(Module::Finance, "Accounts");
    assert_eq!(t.cell(0, 1), "1,000.00 EUR");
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
    assert_eq!(t.value(1), "2027-01-14", "a month after the one being paid");
    t.save();
    assert_eq!(t.cell(0, 2), "2027-01-14");
    t.go(Module::Finance, "Transactions");
    assert_eq!(t.ws.rows.len(), 1);
}

/// Problems of field `i` of the open form.
fn wrong(t: &common::T, i: usize) -> String {
    t.ws.form.as_ref().unwrap().field_problems(i).collect::<Vec<_>>().join("; ")
}

/// The number of things attached under `kind` to the selected row.
fn attached(t: &common::T, kind: &str) -> usize {
    let one = |d: &Detail| match d {
        Detail::Attached(k, v) if *k == kind => v.len(),
        _ => 0,
    };
    t.ws.selected().unwrap().details.iter().map(one).sum()
}

fn offered(t: &common::T) -> Vec<Action> {
    t.ws.actions().into_iter().map(|a| a.0).collect()
}

#[test]
fn money_says_what_is_wrong_while_typing() {
    let mut t = fresh();
    t.go(Module::Finance, "Institutes");
    t.create(&[(0, "Kutxabank")]);
    t.go(Module::Finance, "Accounts");
    t.new_form(&[(1, "Reserve"), (2, "Savings"), (4, "48A1")]);
    assert_eq!(wrong(&t, 4), "last 4 digits must be 4 numbers");
    assert!(wrong(&t, 3).starts_with("choose the institute"));
    t.set(4, "4821");
    t.set(3, "Kutxabank");
    t.save();
    t.create(&[(0, "Cash"), (1, "Dollars"), (2, "Travel"), (5, "USD")]);
    t.create(&[(0, "Cash"), (1, "Wallet"), (2, "Pocket money")]);

    t.go(Module::Finance, "Transactions");
    t.new_form(&[(1, "Nails"), (2, "0 USD"), (3, "Reserve (EUR)")]);
    assert_eq!(wrong(&t, 2), "amount must be more than 0; currency must match the account (EUR)");
    // A transfer: two accounts, and the amount received only between currencies.
    t.set(0, "Transfer");
    t.set(2, "500");
    t.set(4, "Reserve (EUR)");
    assert_eq!(wrong(&t, 4), "choose two different accounts");
    t.set(4, "Wallet (EUR)");
    let f = t.ws.form.as_ref().unwrap();
    assert!(f.can_save() && !f.shown(5) && !f.shown(8), "{:?}", f.problems);
    t.set(4, "Dollars (USD)");
    assert_eq!(wrong(&t, 5), "enter the amount received in USD");
    t.set(5, "542.50");
    t.save();
    assert_eq!((t.cell(0, 2), t.cell(0, 4)), ("500.00 EUR", "Reserve → Dollars"));
    // Income only needs the account it goes into, and is counted in its currency.
    t.create(&[(0, "Income"), (1, "Refund"), (2, "20"), (4, "Dollars (USD)")]);
    t.select("Refund");
    assert_eq!(t.cell(t.ws.cursor, 2), "+20.00 USD");

    t.go(Module::Finance, "Budgets");
    t.create(&[(0, "December"), (1, "Food"), (2, "300"), (3, "2026-12-01"), (4, "2026-12-31")]);
    t.new_form(&[(0, "January"), (1, "Food"), (2, "300"), (3, "2027-01-01"), (4, "2027-01-31")]);
    assert!(!t.ws.form.as_ref().unwrap().shown(6), "nothing rolls over");
    t.set(5, "yes");
    t.set(6, "December (2026-12-01 – 2026-12-31)");
    assert_eq!(wrong(&t, 6), "the next budget must start after this one ends");
}

#[test]
fn money_uses_the_chosen_currency() {
    let mut t = fresh();
    let i = t.ws.modules.iter().position(|m| m.module == Module::Finance).unwrap();
    let currency = options::of(&t.ws.modules[i]).into_iter().find(|c| c.key == "currency").unwrap();
    t.go(Module::Finance, "Accounts");
    t.create(&[(0, "Cash"), (1, "Wallet"), (2, "Pocket money")]);
    assert_eq!(t.cell(0, 2), "EUR");
    t.ws.options.set(Module::Finance, &currency, "usd").unwrap();
    t.create(&[(0, "Cash"), (1, "Dollars"), (2, "Travel")]);
    assert_eq!(t.cell(t.ws.cursor, 2), "USD");
    t.go(Module::Finance, "Budgets");
    t.create(&[(0, "Trip"), (1, "Trip"), (2, "300")]);
    assert_eq!(t.cell(0, 1), "300.00 USD");
    t.go(Module::Finance, "Transactions");
    t.create(&[(1, "Coffee"), (2, "3"), (3, "Wallet")]);
    assert_eq!(t.cell(0, 2), "-3.00 EUR", "an account's own currency comes first");
}

#[test]
fn money_offers_what_a_record_can_do_next() {
    let mut t = fresh();
    t.go(Module::Finance, "Accounts");
    t.create(&[(0, "Cash"), (1, "Main"), (2, "Everyday")]);
    assert!(offered(&t).contains(&Action::RecordOpeningBalance));
    t.act(Action::RecordOpeningBalance);
    t.answer("100");
    t.ok();
    assert_eq!(offered(&t), [Action::MarkReviewed]);
    t.go(Module::Finance, "Budgets");
    t.create(&[(0, "Snacks"), (1, "Coffee and cake"), (2, "10")]);
    t.go(Module::Finance, "Transactions");
    t.create(&[(1, "Coffee"), (2, "12"), (3, "Main"), (7, "Planned"), (8, "Snacks")]);
    t.select("Coffee");
    assert_eq!(offered(&t), [Action::Complete, Action::Cancel]);
    t.done(Action::Cancel);
    assert_eq!(offered(&t), [Action::Reinstate]);
    t.done(Action::Reinstate);
    t.act(Action::Complete);
    t.accept();
    t.ok();
    t.go(Module::Finance, "Budgets");
    assert_eq!((t.ws.rows[0].status.as_str(), t.cell(0, 3)), ("Over", "-2.00 EUR"));
    assert_eq!((t.ws.rows[0].cells[2].share, attached(&t, "Transactions")), (Some(1.0), 1));
    t.go(Module::Finance, "Transactions");
    t.select("Coffee");
    t.act(Action::Reverse);
    t.accept();
    t.ok();
    t.select("Coffee");
    assert_eq!((t.ws.selected().unwrap().status.as_str(), offered(&t).len()), ("Reversed", 0));
    t.go(Module::Finance, "Budgets");
    assert_eq!((t.ws.rows[0].status.as_str(), t.cell(0, 2)), ("Active", "0.00 EUR"));
}

#[test]
fn money_subscription_dates_and_payments() {
    let mut t = fresh();
    t.go(Module::Finance, "Accounts");
    t.create(&[(0, "Cash"), (1, "Card"), (2, "Card")]);
    t.go(Module::Finance, "Subscriptions");
    t.create(&[(0, "Mail"), (1, "E-mail"), (2, "50"), (3, "Card"), (5, "2026-01-14"), (7, "2026-12-14")]);
    assert_eq!(offered(&t), [Action::RecordPayment, Action::Pause, Action::Cancel]);
    t.act(Action::RecordPayment);
    t.set(1, "2026-12-14");
    assert!(wrong(&t, 1).starts_with("must be after"));
    t.set(1, "2027-12-14");
    t.save();
    assert_eq!(attached(&t, "Payments"), 1);
    let paid =
        t.ws.selected().unwrap().details.iter().any(|d| matches!(d, Detail::Big { value, .. } if value == "50.00 EUR"));
    assert!(paid);
    t.act(Action::Edit);
    t.set(7, "2025-12-30");
    assert_eq!(wrong(&t, 7), "next billing can't be before the start date");
    t.set(7, "2027-01-14");
    t.save();
    assert_eq!(t.cell(0, 2), "2027-01-14");
    t.done(Action::Pause);
    assert_eq!((t.cell(0, 2), offered(&t)), ("—", vec![Action::Resume, Action::Cancel]));
}

#[test]
fn money_account_figures_follow_its_transactions() {
    let mut t = fresh();
    t.go(Module::Finance, "Institutes");
    t.create(&[(0, "Kutxabank")]);
    t.go(Module::Finance, "Accounts");
    t.create(&[(1, "Main"), (2, "Everyday"), (3, "Kutxabank")]);
    t.go(Module::Finance, "Transactions");
    t.create(&[(0, "Income"), (1, "Pay"), (2, "1500"), (4, "Main"), (6, "2026-11-02 09:00")]);
    t.create(&[(1, "Rent"), (2, "600"), (3, "Main"), (6, "2026-12-01 09:00")]);
    t.create(&[(1, "Trip"), (2, "300"), (3, "Main"), (6, "2026-12-30 09:00"), (7, "Planned")]);
    t.go(Module::Finance, "Accounts");
    let id = t.ws.selected().unwrap().id;
    let f = account_figures(&t.ws.cx(), id).unwrap().unwrap();
    let months: Vec<_> = f.months.iter().map(|m| (m.0.as_str(), m.1)).collect();
    assert_eq!(months, [("Sep", 0.0), ("Oct", 0.0), ("Nov", 1500.0), ("Dec", 900.0)]);
    let latest: Vec<_> = f.latest.iter().map(|x| (x.0.as_str(), x.2.as_str())).collect();
    assert_eq!(latest, [("Rent", "-600.00 EUR"), ("Pay", "+1,500.00 EUR")], "what is planned isn't there yet");
    t.go(Module::Finance, "Institutes");
    assert_eq!((t.cell(0, 2), attached(&t, "Accounts")), ("1", 1));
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
    assert_eq!(t.ws.rows[0].status, "Open");
    t.act(Action::MakeTask);
    t.accept();
    t.done(Action::Submit);
    t.act(Action::Grade);
    t.answer("92.5");
    t.ok();
    assert_eq!((t.ws.rows[0].status.as_str(), t.cell(0, 5)), ("Graded", "92.5%"));
    t.go(Module::College, "Requirements");
    t.create(&[(0, "CS101"), (3, "Rust book")]);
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
        (7, "200 g flour\n2 eggs\n300 ml milk\nsalt (optional)"),
        (8, "Mix\nRest 10 minutes\nFry"),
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
    t.act(Action::LogCooked);
    t.answer("2026-12-01 19:00");
    assert_eq!((t.cell(0, 4), t.cell(0, 8)), ("2026-12-14", "2"), "the last day it was cooked, not the last entry");
}

#[test]
fn food_ingredients_in_columns() {
    let mut t = fresh();
    t.go(Module::Nutrition, "Recipes");
    t.new_form(&[(0, "Miso eggplant"), (1, "Roasted")]);
    let problems = |t: &common::T, i| t.ws.form.as_ref().unwrap().field_problems(i).collect::<Vec<_>>().join("; ");
    assert_eq!(
        (problems(&t, 7), problems(&t, 8)),
        ("add at least one ingredient".into(), "add at least one step".into())
    );
    t.set(8, "Roast");
    t.set(7, "\ttbsp\tWhite miso\t\n2\tlarge\tEggplants\t");
    assert_eq!(problems(&t, 7), "a unit needs a quantity");
    t.set(7, "3\ttbsp\tMiso\t\n2\t\tmiso\t");
    assert_eq!(problems(&t, 7), "miso is listed twice");
    t.set(7, "1,5\ttbsp\tMiso\t\n2\tlarge\tEggplants\t\n\t\tSesame\toptional");
    t.save();
    // A unit nobody listed survives an edit, and scaling shows no more than two decimals.
    t.act(Action::Edit);
    assert_eq!(t.value(7), "1.5\ttbsp\tMiso\t\n2\tlarge\tEggplants\t\n\t\tSesame\toptional");
    t.ws.discard();
    t.done(Action::MoreServings);
    let details = format!("{:?}", t.ws.rows[0].details);
    assert!(details.contains("2.25 tbsp Miso") && details.contains("3 large Eggplants"), "{details}");
}

#[test]
fn food_groceries_are_bought_and_used_up() {
    let mut t = fresh();
    t.go(Module::Nutrition, "Groceries");
    t.create(&[(0, "Bread"), (2, "loaf"), (3, "10")]);
    t.create(&[(0, "Rice"), (1, "0.5"), (2, "kg"), (3, "6")]);
    t.select("Bread");
    let offered = |t: &common::T| t.ws.actions().iter().map(|x| x.0).collect::<Vec<_>>();
    assert!(offered(&t).contains(&Action::Buy) && !offered(&t).contains(&Action::UseUp), "none at home");
    t.act(Action::Buy);
    t.answer("2026-12-13");
    assert_eq!(t.refused(), "it can't expire before the day it was bought");
    for day in ["2026-12-24", "2026-12-16"] {
        t.act(Action::Buy);
        t.answer(day);
        t.ok();
    }
    assert_eq!(t.titles(), ["Bread", "Rice"], "what expires comes first");
    let row = |t: &common::T| [1, 2, 3, 4, 6, 8].map(|i| t.cell(0, i).to_string()).join("|");
    assert_eq!(row(&t), "1 loaf|10|2|In 2 days|20|2");
    assert_eq!(t.ws.rows[0].status, "Expiring soon");
    t.done(Action::UseUp);
    assert_eq!(row(&t), "1 loaf|10|1|2026-12-24|10|2", "the one that expired first is gone");
    t.done(Action::UndoUseUp);
    t.done(Action::UndoBuy);
    assert_eq!(row(&t), "1 loaf|10|1|2026-12-24|10|1", "the second purchase never happened");
    // Something that doesn't expire.
    t.select("Rice");
    t.act(Action::Buy);
    t.answer("");
    t.ok();
    t.select("Rice");
    assert_eq!(t.ws.selected().unwrap().status, "At home");
    // Another size from now on: what is at home stays as it was bought.
    t.act(Action::Edit);
    t.set(1, "0");
    assert!(t.ws.form.as_ref().unwrap().field_problems(1).next().is_some());
    t.set(1, "1");
    t.set(3, "12");
    t.save();
    let rice = t.ws.selected().unwrap();
    assert_eq!((rice.cells[1].text.as_str(), rice.cells[6].text.as_str()), ("1 kg", "6"));
}

#[test]
fn a_taken_title_is_refused_while_typing() {
    let mut t = fresh();
    for (module, view, what) in [
        (Module::Nutrition, "Recipes", "a recipe"),
        (Module::Nutrition, "Groceries", "a grocery"),
        (Module::Wikis, "Pages", "a page"),
        (Module::Checklists, "Templates", "a template"),
        (Module::Inventory, "Assets", "an asset"),
    ] {
        t.go(module, view);
        match module {
            Module::Nutrition if view == "Groceries" => t.create(&[(0, "Same")]),
            Module::Nutrition => t.create(&[(0, "Same"), (1, "x"), (7, "2 eggs"), (8, "Fry")]),
            Module::Checklists => t.create(&[(0, "Same"), (2, "Go")]),
            _ => t.create(&[(0, "Same"), (1, "x")]),
        }
        let first = |t: &common::T| t.ws.form.as_ref().unwrap().field_problems(0).next().map(String::from);
        t.new_form(&[(0, "same")]);
        assert_eq!(first(&t), Some(format!("you already have {what} with this title")));
        t.ws.discard();
        t.act(Action::Edit);
        t.set(0, "SAME");
        assert_eq!(first(&t), None, "its own title is free");
        t.ws.discard();
        t.act(Action::Trash);
        t.new_form(&[(0, "Same")]);
        assert_eq!(first(&t), Some(format!("{what} in the trash has this title: rename or restore that one")));
        t.ws.discard();
    }
}

#[test]
fn lists_template_run_to_completion() {
    let mut t = fresh();
    t.go(Module::Checklists, "Templates");
    t.create(&[(0, "Leaving home"), (2, "Pack bag | 10m\nLock door")]);
    t.done(Action::StartRun);
    assert_eq!(t.ws.view().name(), "Runs");
    assert_eq!(t.cell(0, 4), "", "the first step has no time to be due at");
    t.done(Action::CheckNext);
    assert_eq!((t.cell(0, 1), t.cell(0, 2), t.cell(0, 4)), ("In progress", "1 / 2", "2026-12-14 10:10"));
    t.clock.advance(Span::new().minutes(48));
    t.done(Action::CheckNext);
    assert_eq!(t.ws.rows[0].status, "Completed");
    assert!(t.ws.actions().is_empty(), "nothing left to do with it");
    t.go(Module::Checklists, "Templates");
    let details = format!("{:?}", t.ws.rows[0].details);
    assert!(details.contains("\"Average run\", \"48m\"") && details.contains("\"Total time\", \"10m\""), "{details}");
}

#[test]
fn lists_steps_in_columns() {
    let mut t = fresh();
    t.go(Module::Checklists, "Templates");
    t.new_form(&[(0, "Server"), (2, "Check | disks\t1d\nReboot\t10m")]);
    let first = |t: &common::T| t.ws.form.as_ref().unwrap().field_problems(2).next().map(String::from);
    assert_eq!(first(&t).as_deref(), Some("the last step can't have a time until the next one"));
    t.set(2, "\t10m\nReboot\t");
    assert_eq!(first(&t).as_deref(), Some("say what the step is"));
    t.set(2, "Check | disks\t1d\nReboot\t");
    t.save();
    t.act(Action::Edit);
    assert_eq!(t.value(2), "Check | disks\t1d\nReboot\t");
    t.ws.discard();
    t.done(Action::StartRun);
    t.done(Action::CheckNext);
    assert_eq!(t.cell(0, 4), "2026-12-15 10:00", "a day later");
    t.done(Action::Abandon);
    assert_eq!(t.ws.actions(), [(Action::Resume, "resume")]);
}

#[test]
fn items_lend_return_and_expiry() {
    let mut t = fresh();
    t.go(Module::Inventory, "Lent");
    t.create(&[(0, "Drill"), (3, "Cordless drill"), (2, "Alex"), (5, "+3d")]);
    assert_eq!((t.ws.rows[0].status.as_str(), t.cell(0, 2)), ("Out", "Alex"));
    t.clock.advance(Span::new().days(4));
    t.act(Action::MarkReturned);
    t.answer("today 9");
    t.ok();
    assert_eq!(t.ws.rows[0].status, "Returned");
    t.done(Action::UndoReturn);
    assert_eq!(t.ws.rows[0].status, "Overdue");
    t.go(Module::Inventory, "Documents");
    t.create(&[(0, "Passport"), (2, "2020-01-10"), (3, "2026-12-30")]);
    assert_eq!((t.ws.rows[0].status.as_str(), t.cell(0, 1)), ("Expiring soon", "Expires in 12 days"));
    t.new_form(&[(0, "Future"), (2, "2027-01-01")]);
    assert!(t.ws.form.as_ref().unwrap().field_problems(2).next().is_some(), "received in the future");
}

#[test]
fn items_an_asset_is_lent_once() {
    let mut t = fresh();
    t.go(Module::Inventory, "Assets");
    t.create(&[(0, "Drill"), (1, "Cordless")]);
    assert_eq!(t.ws.rows[0].status, "Not lent out");
    t.go(Module::Inventory, "Lent");
    let loan = [(0, "Drill"), (3, "With charger"), (2, "Alex"), (6, "Drill")];
    t.create(&loan);
    t.new_form(&loan);
    assert_eq!(t.ws.form.as_ref().unwrap().field_problems(6).next(), Some("someone has this asset already"));
    t.set(1, "I borrowed it");
    assert!(t.ws.form.as_ref().unwrap().can_save());
    t.ws.discard();
    assert_eq!(t.ws.actions(), [(Action::MarkReturned, "returned")]);
    t.go(Module::Inventory, "Assets");
    assert_eq!(t.ws.rows[0].status, "Lent out");
}

#[test]
fn wiki_notes() {
    let mut t = fresh();
    t.go(Module::Wikis, "Pages");
    t.create(&[(0, "Rust notes"), (1, "# Ownership\n- one owner\n")]);
    assert!(t.ws.db().wikis().unwrap()[0].notes.as_str().starts_with("# Ownership"));
}

#[test]
fn films_are_one_list_with_a_status() {
    let mut t = fresh();
    t.go(Module::Feeds, "Films");
    assert!(t.ws.search_films("shawshank").unwrap_err().contains("Integrations"), "a title search needs a key");
    t.new_form(&[(0, "shawshank")]);
    assert!(t.ws.form.as_ref().unwrap().fields[0].film_search);
    assert!(!t.ws.save(), "a title alone isn't a film");
    t.set(0, "https://www.imdb.com/title/tt0111161/?ref_=x");
    t.save();
    assert_eq!((t.cell(0, 0), t.cell(0, 1), t.cell(0, 6)), ("tt0111161", "To watch", "—"));
    t.new_form(&[(0, "tt0111161")]);
    let p: Vec<String> = t.ws.form.as_ref().unwrap().field_problems(0).map(String::from).collect();
    assert_eq!(p, ["this film is already in your list"]);
    // One already watched is added the same way.
    for (i, v) in [(0, "tt0068646"), (1, "Watched"), (2, "2026-12-15")] {
        t.set(i, v);
    }
    assert_eq!(t.ws.form.as_ref().unwrap().field_problems(2).collect::<Vec<_>>(), ["can't be in the future"]);
    t.set(2, "2026-12-01");
    t.set(3, "10");
    t.set(4, "Again soon");
    t.save();
    let row = |t: &common::T, title: &str| {
        let r = t.ws.rows.iter().find(|r| r.title == title).unwrap();
        r.cells.iter().take(7).map(|c| c.text.clone()).collect::<Vec<_>>()
    };
    assert_eq!(row(&t, "tt0068646"), ["tt0068646", "Watched", "—", "—", "", "10/10", "2026-12-01"]);
    assert_eq!(t.titles(), ["tt0111161", "tt0068646"], "what is still to watch comes first");
    assert_eq!(t.ws.statuses(), ["To watch", "Watched"]);
    let offers = |t: &common::T, a: Action| t.ws.actions().iter().find(|x| x.0 == a).map(|x| x.1);
    t.select("tt0111161");
    assert_eq!((offers(&t, Action::LogWatched), offers(&t, Action::RemoveLastViewing)), (Some("watched it"), None));
    t.act(Action::LogWatched);
    t.accept();
    t.answer("9");
    t.ok();
    t.select("tt0111161");
    assert_eq!(row(&t, "tt0111161"), ["tt0111161", "Watched", "—", "—", "", "9/10", "2026-12-14"]);
    assert_eq!(offers(&t, Action::LogWatched), Some("watched again"));
    t.done(Action::RemoveLastViewing);
    assert_eq!(row(&t, "tt0111161")[1], "To watch");
    assert_eq!(row(&t, "tt0111161")[5], "—", "a rating counts only while it is watched");
    t.act(Action::Edit);
    t.set(1, "Bring popcorn");
    t.save();
    assert!(format!("{:?}", t.ws.selected().unwrap().details).contains("popcorn"));
}

/// Films saved by the terminal app, exactly as it wrote them: opening them changes nothing.
#[test]
fn films_saved_by_the_terminal_app_show_up_unchanged() {
    const ROWS: &str = "SELECT hex(e.id) || e.updated_at || e.imdb_id || e.status || e.added_at || coalesce(e.my_rating, '')
        || coalesce(e.notes, '') || coalesce((SELECT group_concat(seq || \"on\" || coalesce(rating, '')) FROM film_viewings
        WHERE entry_id = e.id), '') FROM film_entries e ORDER BY e.id";
    let rows = |db: &idazmahai_engine::data::Db| -> Vec<String> {
        db.read(async |c| Ok(sqlx::query_scalar(ROWS).fetch_all(c).await?)).unwrap()
    };
    let clock = common::clock("2026-12-14T10:00:00", "Europe/Berlin");
    let mut before = vec![];
    let http = std::sync::Arc::new(idazmahai_engine::feeds::http::Recorded::new());
    let mut t = common::open_with(clock, http, |db| {
        db.write(async |tx| {
            for sql in [
                "INSERT INTO film_entries (id, created_at, updated_at, archived_at, trashed_at, imdb_id, status, added_at, my_rating, notes) VALUES
                 (x'00000000000000000000000000000001', 1000, 2000, NULL, NULL, 'tt0111161', 'Watchlist', 1000, NULL, 'with Sam'),
                 (x'00000000000000000000000000000002', 1000, 3000, NULL, NULL, 'tt0068646', 'Watched', 1000, 9, NULL),
                 (x'00000000000000000000000000000003', 1000, 4000, 4000, NULL, 'tt0071562', 'Watched', 1000, 8, NULL),
                 (x'00000000000000000000000000000004', 1000, 5000, NULL, 5000, 'tt0468569', 'Watchlist', 1000, NULL, NULL)",
                "INSERT INTO film_viewings (entry_id, seq, \"on\", rating) VALUES
                 (x'00000000000000000000000000000002', 0, '2025-01-02', 7), (x'00000000000000000000000000000002', 1, '2026-03-04', 9),
                 (x'00000000000000000000000000000003', 0, '2024-05-06', 8)",
            ] {
                sqlx::query(sql).execute(tx.conn()).await?;
            }
            Ok(())
        })
        .unwrap();
        before = rows(db);
    });
    assert_eq!(before.len(), 4);
    t.go(Module::Feeds, "Films");
    assert_eq!(t.titles(), ["tt0111161", "tt0068646"]);
    assert_eq!((t.cell(0, 1), t.cell(1, 1), t.cell(1, 6)), ("To watch", "Watched", "2026-03-04"));
    assert!(format!("{:?}", t.ws.rows[1].details).contains(r#""2025-01-02", "7 / 10""#), "every viewing is there");
    t.ws.set_show_archived(true);
    assert_eq!(t.ws.rows.len(), 3);
    t.go(Module::Account, "Trash");
    assert_eq!(t.titles(), ["tt0468569"]);
    assert_eq!(rows(t.ws.db()), before, "looking at them wrote nothing");
}
