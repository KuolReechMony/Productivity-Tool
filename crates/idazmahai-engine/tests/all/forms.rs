//! Forms: checks on each field, checks while typing (nothing staged yet), date ranges, and
//! options created on the way.

use crate::common;

use common::{T, fresh};
use idazmahai_core::finance::FinanceBudget;
use idazmahai_core::settings::Module;
use idazmahai_core::time::FakeClock;
use idazmahai_engine::action::Action;
use idazmahai_engine::form::{Field, Form, Kind, Out, check_text};
use idazmahai_engine::screen::Ask;
use idazmahai_store::queries::{EventView, TaskView, live};

#[test]
fn problems_name_their_field_without_rule_ids() {
    let mut t = fresh();
    t.go(Module::Tasks, "Open");
    t.new_form(&[]);
    assert!(!t.ws.form.as_ref().unwrap().can_save(), "title is required");
    assert!(!t.ws.save(), "and saving is refused");
    for (i, v) in [(0, "Plan trip"), (2, "2026-12-20 17:00"), (4, "2026-12-28")] {
        t.set(i, v);
    }
    let f = t.ws.form.as_ref().unwrap();
    let review: Vec<&str> = f.field_problems(4).collect();
    assert_eq!(review.len(), 1, "{:?}", f.problems);
    assert!(!review[0].contains("T4"), "{}", review[0]);
    assert!(f.field_problems(2).next().is_none(), "the due date itself is fine");
    assert!(!t.ws.save());
    assert!(t.ws.form.is_some());
    t.set(4, "");
    t.save();
}

/// What the form's own pane shows on every keystroke: all broken rules, with nothing staged.
#[test]
fn preview_checks_text_as_it_is_typed() {
    let mut t = fresh();
    t.go(Module::Tasks, "Open");
    t.new_form(&[(0, "Plan trip"), (2, "2026-12-20 17:00")]);
    let preview = |i: usize, text: &str| {
        let p = t.ws.form.as_ref().unwrap().preview(i, text, t.ws.clock());
        p.problems.into_iter().map(|p| (p.field, p.message)).collect::<Vec<_>>()
    };
    assert_eq!(preview(4, "2026-12-18"), []);
    let late = preview(4, "2026-12-28");
    assert_eq!(late.iter().map(|p| p.0).collect::<Vec<_>>(), [Some(4)], "after the due date: {late:?}");
    assert!(preview(2, "somed").iter().any(|p| p.0 == Some(2)), "unreadable");
    assert!(preview(0, "").iter().any(|p| p.0 == Some(0)), "required");
    let f = t.ws.form.as_ref().unwrap();
    assert!(f.can_save() && f.fields[4].value().is_none(), "nothing was staged");
    // Staging the same text gives the same verdict.
    let want = preview(4, "2026-12-28");
    t.set(4, "2026-12-28");
    let f = t.ws.form.as_ref().unwrap();
    assert_eq!(f.problems.iter().map(|p| (p.field, p.message.clone())).collect::<Vec<_>>(), want);
}

#[test]
fn single_answers_are_checked_as_typed_too() {
    let c = FakeClock::at("2026-12-14T10:00:00", "UTC");
    for (kind, good, bad) in [
        (Kind::Date, "+3d", "someday"),
        (Kind::DateTime, "fri 17:00", "fri 27:00"),
        (Kind::Time, "5pm", "25:00"),
        (Kind::Span, "1h30m", "long"),
        (Kind::Money, "42.50 EUR", "much"),
        (Kind::Money, "42.50", "42.50 EURO"),
        (Kind::Currency, "EUR", "E"),
        (Kind::Decimal, "1.5", "one"),
        (Kind::Percent, "92.5", "x%"),
        (Kind::Int, "12", "1.5"),
        (Kind::Url, "https://example.com", "example"),
        (Kind::Email, "a@example.com", "a@"),
        (Kind::Phone, "+49 30 1234567", "call me"),
        (Kind::Hours, "Mo-Fr 09:00-17:00", "whenever"),
    ] {
        assert_eq!(check_text(kind, good, &c), None, "{kind:?} {good}");
        assert!(check_text(kind, bad, &c).is_some(), "{kind:?} {bad}");
        assert_eq!(check_text(kind, "", &c), None, "{kind:?} empty");
        assert_eq!(Ask::new("", kind, "x").check(bad, &c), check_text(kind, bad, &c));
    }
}

#[test]
fn undo_and_discard() {
    let mut t = fresh();
    t.go(Module::Tasks, "Open");
    t.create(&[(0, "Taxes")]);
    t.act(Action::Edit);
    assert!(!t.ws.unsaved());
    t.set(0, "Tax return");
    assert!(t.ws.unsaved());
    let mut f = t.ws.form.take().unwrap();
    assert_eq!((f.changes(), f.fields[0].display_saved().as_str()), (1, "Taxes"));
    f.undo_field(t.ws.clock());
    assert!(!f.dirty() && f.fields[0].value() == Some("Taxes"));
    t.ws.form = Some(f);
    t.set(0, "Tax return");
    t.ws.discard();
    assert_eq!(t.titles(), ["Taxes"]);
}

#[test]
fn options_created_from_a_form() {
    let mut t = fresh();
    t.go(Module::Tasks, "Open");
    t.new_form(&[(0, "Taxes")]);
    assert!(t.ws.create_option("x").is_err(), "a title has no options");
    t.ws.form.as_mut().unwrap().sel = 6;
    let a = t.ws.create_option("finance").unwrap().key;
    let b = t.ws.create_option("gov").unwrap().key;
    t.ws.stage(&format!("{a},{b}"));
    assert_eq!(t.ws.form.as_ref().unwrap().fields[6].display(), "#finance, #gov");
    t.save();
    assert_eq!(t.ws.db().tasks(TaskView::Open).unwrap()[0].tags.len(), 2);
    // A place from the library is offered to events.
    t.go(Module::Account, "Places");
    t.create(&[(0, "Post office"), (1, "1 Main St")]);
    t.go(Module::Events, "Upcoming");
    t.new_form(&[]);
    assert!(t.ws.form.as_ref().unwrap().fields[1].opts.iter().any(|o| o.label.starts_with("Post office")));
}

fn budget(t: &mut T, title: &str) {
    t.go(Module::Finance, "Budgets");
    t.new_form(&[(0, title), (1, "groceries"), (2, "300 EUR")]);
}

#[test]
fn ranges_typed_whole_or_in_two_fields() {
    let mut t = fresh();
    for (typed, start, end) in [
        ("dec", "2026-12-01", "2026-12-31"),
        ("this month", "2026-12-01", "2026-12-31"),
        ("12-01..12-15", "2026-12-01", "2026-12-15"),
        ("jan..jun", "2026-01-01", "2026-06-30"),
    ] {
        budget(&mut t, typed);
        t.set(3, typed);
        assert_eq!((t.value(3), t.value(4)), (start, end), "{typed}");
        t.ws.discard();
    }
    budget(&mut t, "Next 30 days");
    t.set(3, "today");
    t.set(4, "+29d");
    t.save();
    let b: Vec<FinanceBudget> = t.ws.db().read(async |c| live::<FinanceBudget>(c, false).await).unwrap();
    assert_eq!((b[0].start.to_string(), b[0].end.to_string()), ("2026-12-14".into(), "2027-01-12".into()));
    t.go(Module::Events, "Upcoming");
    t.new_form(&[(0, "Dinner"), (3, "wed 18:00..20:30")]);
    assert_eq!((t.value(3), t.value(4)), ("2026-12-16 18:00", "2026-12-16 20:30"));
    t.save();
    // An end nobody typed moves with the start; a time alone counts from it, past midnight if
    // it must.
    t.new_form(&[(0, "Late show"), (3, "thu 22:00")]);
    assert!(t.value(4) > "2026-12-17 22:00" && t.value(4) < "2026-12-19", "{}", t.value(4));
    t.set(4, "01:30");
    t.save();
    let e = t.ws.db().events(EventView::Upcoming).unwrap();
    let show = e.iter().find(|e| e.title.as_str() == "Late show").unwrap();
    assert_eq!(
        (show.start.to_string(), show.end.to_string()),
        ("2026-12-17T22:00:00".into(), "2026-12-18T01:30:00".into())
    );
}

/// A field that depends on another one: no problem, no stop and no value while it is hidden.
#[test]
fn a_field_shows_only_when_another_asks_for_it() {
    let clock = FakeClock::at("2026-12-14T10:00:00", "Europe/Berlin");
    let form = |lent: Option<&str>| {
        Form::new("Item", "item", false)
            .field(Field::new("Title", Kind::Text).req().saved(Some("Drill")))
            .field(Field::new("Lent to", Kind::Text).req().saved(lent))
            .field(Field::new("Lent", Kind::Bool).saved(lent.map(|_| "yes")))
            .show_if(1, |p| p.choice(2) == Some("yes"))
            .save_label("Lend it")
            .plan(&clock, |v| {
                let (title, to) = (v.text(0), v.text(1));
                let cleared = v.changed(1) && to.is_none();
                v.stop()?;
                title?;
                if cleared {
                    v.warnings.push("nobody has it".into());
                }
                Some(Out::NoChange)
            })
    };
    let mut f = form(None);
    assert_eq!(f.save_label, "Lend it");
    assert!(!f.shown(1) && f.can_save(), "required only while shown: {:?}", f.problems);
    f.move_sel(1);
    assert_eq!(f.sel, 2, "skipped");
    f.stage("yes", &clock);
    assert!(f.shown(1));
    assert_eq!(f.field_problems(1).collect::<Vec<_>>(), ["required"]);
    f.move_sel(-1);
    assert_eq!(f.sel, 1);
    f.stage("Miren", &clock);
    assert!(f.can_save());

    let mut f = form(Some("Miren"));
    assert!(f.shown(1) && f.warnings.is_empty());
    f.sel = 2;
    f.stage("no", &clock);
    assert_eq!(f.warnings, ["nobody has it"], "a hidden field's saved value is cleared");
    f.stage("yes", &clock);
    assert_eq!((f.fields[1].value(), f.warnings.len()), (Some("Miren"), 0), "and comes back with it");
}
