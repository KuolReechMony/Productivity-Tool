//! Lists and records: moving around, search, filter, sort, actions, trash, notifications and
//! statistics.

mod common;

use std::sync::Arc;

use common::{T, clock, fresh, open_with};
use idazmahai_core::Clock;
use idazmahai_core::inventory::Document;
use idazmahai_core::settings::Module;
use idazmahai_core::tasks::{AnyTask, NewTask, Task, TaskData, TaskStatus, Todo};
use idazmahai_core::time::Span;
use idazmahai_core::types::NonEmptyString;
use idazmahai_engine::action::Action;
use idazmahai_engine::charts::Chart;
use idazmahai_engine::data::Db;
use idazmahai_engine::feeds::http::Recorded;
use idazmahai_engine::screen::Flow;
use idazmahai_engine::stats::Comparison;
use idazmahai_store::queries::{EventView, TaskView};
use jiff::ToSpan;
use jiff::civil::{Date, DateTime, date};

fn task(c: &dyn Clock, title: &str, due: DateTime, review: Option<Date>) -> Task<Todo> {
    let new = NewTask {
        title: NonEmptyString::parse(title).unwrap(),
        description: None,
        review_date: review,
        due_date: due,
        estimate: None,
        available_from: None,
        depends_on: vec![],
        tags: vec![],
        resources: vec![],
        locations: vec![],
    };
    Task::<Todo>::try_new(c, new).unwrap()
}

#[test]
fn task_from_new_to_done() {
    let mut t = fresh();
    t.go(Module::Tasks, "Open");
    t.create(&[(0, "Renew passport")]);
    t.done(Action::Start);
    t.done(Action::Complete);
    let done = t.ws.db().tasks(TaskView::Done).unwrap();
    assert_eq!((done.len(), done[0].status), (1, TaskStatus::Done));
    let h = t.ws.db().history::<TaskData>(done[0].meta.id, 10).unwrap();
    assert_eq!(h.iter().rev().map(|(a, _)| a.as_str()).collect::<Vec<_>>(), ["create", "start", "complete"]);
}

#[test]
fn search_filter_and_sort() {
    let mut t = fresh();
    t.go(Module::Tasks, "Open");
    for (title, due) in [("Bravo", "2026-12-20 17:00"), ("Alpha", "2026-12-22 17:00"), ("Charlie", "2026-12-16 17:00")]
    {
        t.create(&[(0, title), (2, due)]);
    }
    assert_eq!(t.titles(), ["Charlie", "Bravo", "Alpha"], "by due date");
    let col = t.ws.view().columns().iter().position(|c| c.name.eq_ignore_ascii_case("title")).unwrap();
    t.ws.set_sort(Some((col, true)));
    assert_eq!(t.titles(), ["Alpha", "Bravo", "Charlie"]);
    t.ws.set_sort(Some((col, false)));
    assert_eq!(t.titles(), ["Charlie", "Bravo", "Alpha"]);
    t.ws.set_sort(None);
    t.ws.set_search("RAV");
    assert_eq!(t.titles(), ["Bravo"]);
    t.done(Action::Start);
    t.ws.clear_filters();
    assert_eq!(t.titles().len(), 3);
    let status = t.ws.rows.iter().find(|r| r.title == "Bravo").unwrap().status.clone();
    assert!(t.ws.statuses().contains(&status) && t.ws.statuses().len() == 2);
    t.ws.set_status_filter(Some(status));
    assert_eq!(t.titles(), ["Bravo"]);
}

#[test]
fn trash_undo_restore_and_purge() {
    let mut t = fresh();
    t.go(Module::Tasks, "Open");
    t.create(&[(0, "Throwaway")]);
    t.done(Action::Trash);
    assert!(t.ws.rows.is_empty());
    t.done(Action::UndoTrash);
    assert_eq!(t.titles(), ["Throwaway"]);
    t.done(Action::Archive);
    assert!(t.ws.rows.is_empty());
    t.ws.set_show_archived(true);
    t.done(Action::Unarchive);
    t.ws.set_show_archived(false);
    t.done(Action::Trash);
    t.go(Module::Account, "Trash");
    t.done(Action::Restore);
    t.go(Module::Tasks, "Open");
    t.done(Action::Trash);
    t.go(Module::Account, "Trash");
    let Some(Flow::Purge(rec, id, title)) = t.act(Action::DeleteForever) else { panic!("asks before deleting") };
    assert_eq!(t.ws.rows.len(), 1, "nothing is deleted yet");
    t.ws.purge(rec, id, &title);
    t.ok();
    assert!(t.ws.rows.is_empty() && t.ws.db().tasks(TaskView::All).unwrap().is_empty());
}

#[test]
fn an_event_is_attended_only_after_it_ends() {
    let mut t = fresh();
    t.go(Module::Events, "Upcoming");
    t.create(&[(0, "Dentist")]);
    t.act(Action::MarkAttended);
    let m = t.refused();
    assert!(!m.contains("E2"), "no rule ids in messages: {m}");
    t.clock.advance(Span::new().hours(3));
    t.go(Module::Events, "Past");
    t.done(Action::MarkAttended);
    assert!(t.ws.db().events(EventView::Past).unwrap()[0].attended);
}

/// Everything can be listed, opened and edited: no view needs a terminal.
#[test]
fn every_view_loads_and_opens_a_form() {
    let mut t = fresh();
    for m in 0..t.ws.modules.len() {
        t.ws.goto(m);
        for v in 0..t.ws.module().views.len() {
            t.ws.set_sub(v);
            t.ok();
            t.ws.set_show_archived(true);
            t.ws.set_show_archived(false);
            t.act(Action::New);
            t.asked = None;
            if let Some(f) = &t.ws.form {
                assert!(!f.fields.is_empty(), "{}", t.ws.view().name());
                t.ws.goto(0);
                assert_eq!(t.ws.cur, m, "a form keeps you in its module");
                t.ws.discard();
            }
            t.ws.toast = None;
        }
    }
}

fn pending() -> T {
    let clock = clock("2026-12-01T09:00:00", "Europe/Berlin");
    let c = clock.clone();
    let t = open_with(clock.clone(), Arc::new(Recorded::new()), |db| {
        let tasks = [
            task(&*c, "Pay rent", date(2026, 12, 10).at(17, 0, 0, 0), None),
            task(&*c, "Quarterly review", date(2026, 12, 30).at(9, 0, 0, 0), Some(date(2026, 12, 14))),
            task(&*c, "Next year plan", date(2027, 3, 1).at(9, 0, 0, 0), None),
        ];
        let name = NonEmptyString::parse("Passport").unwrap();
        let doc = Document::try_new(&*c, name, date(2016, 12, 20), Some(date(2026, 12, 20))).unwrap();
        db.write(async |tx| {
            for t in &tasks {
                tx.create_task(t).await?;
            }
            tx.create_document(&doc).await
        })
        .unwrap();
    });
    clock.advance(13.days().hours(1));
    t
}

#[test]
fn notifications_are_handled_in_place() {
    let mut t = pending();
    let all = t.ws.view().name();
    t.go(Module::Notifications, all);
    let rows = t.ws.rows.iter().map(|r| (r.cells[0].text.as_str(), r.cells[2].text.as_str(), r.title.as_str()));
    let rows: Vec<_> = rows.collect();
    assert_eq!(
        rows,
        [
            ("overdue 3d", "due", "Pay rent"),
            ("today", "review", "Quarterly review"),
            ("Sun 20 Dec", "expires", "Passport"),
            ("Wed 30 Dec 09:00", "due", "Quarterly review"),
        ]
    );
    assert_eq!(t.ws.left, 4);
    assert!(t.ws.actions().contains(&(Action::Complete, "complete")), "the row's own actions: {:?}", t.ws.actions());
    t.done(Action::Start);
    assert_eq!(t.ws.selected().unwrap().title, "Pay rent", "still due, and stays selected");
    t.done(Action::Complete);
    assert_eq!(t.ws.left, 3);
    t.go(Module::Notifications, "Items");
    t.done(Action::OpenInModule);
    assert_eq!((t.ws.module().module, t.ws.view().name()), (Module::Inventory, "Documents"));
    assert!(t.ws.details && t.ws.selected().unwrap().title == "Passport");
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

fn compared(t: &T) -> Comparison {
    let it = t.ws.selected().expect("a stat");
    match t.ws.view().chart(it) {
        Some(Chart::Comparison(c)) => (*c).clone(),
        _ => panic!("a comparison"),
    }
}

#[test]
fn statistics_over_any_periods() {
    let clock = clock("2026-01-10T09:00:00", "Europe/Berlin");
    let c = clock.clone();
    let mut t = open_with(clock.clone(), Arc::new(Recorded::new()), |db| {
        for (title, made, due) in [
            ("On time", "2026-01-10", date(2026, 2, 1)),
            ("Late", "2026-01-21", date(2026, 1, 25)),
            ("Late in August", "2026-07-10", date(2026, 7, 20)),
        ] {
            c.set(format!("{made}T09:00[Europe/Berlin]").parse::<jiff::Zoned>().unwrap().timestamp());
            let task = task(&*c, title, due.at(17, 0, 0, 0), None);
            db.write(async |tx| tx.create_task(&task).await).unwrap();
            c.advance(if title == "Late in August" { 22.days() } else { 10.days() });
            complete(db, task.data().meta.id);
        }
        c.set("2026-12-17T10:00[Europe/Berlin]".parse::<jiff::Zoned>().unwrap().timestamp());
    });
    t.go(Module::Tasks, "Stats");
    t.act(Action::SetPeriods);
    t.answer("jan..jun; jan..today");
    t.ok();
    for (stat, want) in [("Completed", ["2", "3"]), ("Completed late", ["1", "2"])] {
        t.select(stat);
        let c = compared(&t);
        assert_eq!(c.periods, ["jan..jun", "jan..today"]);
        assert_eq!(c.rows[0].0, stat);
        assert_eq!(c.rows[0].1.iter().map(|v| v.text()).collect::<Vec<_>>(), want);
        assert_eq!(c.max(0).to_string(), want[1]);
    }
    for bad in ["jan; feb; mar; apr", "jan..someday"] {
        t.act(Action::SetPeriods);
        t.answer(bad);
        t.refused();
    }
    assert_eq!(compared(&t).periods.len(), 2, "the old periods stay");
    t.ws.toast = None;
    for s in ["Completed", "Created"] {
        t.select(s);
        t.done(Action::PickStat);
    }
    t.select("Cancelled");
    let c = compared(&t);
    assert_eq!((c.picked, c.rows.iter().map(|r| r.0.as_str()).collect::<Vec<_>>()), (2, vec!["Completed", "Created"]));
    t.done(Action::ClearPicks);
    assert_eq!(compared(&t).picked, 0);
}

#[test]
fn every_module_but_notifications_has_statistics() {
    let mut t = fresh();
    for m in 0..t.ws.modules.len() {
        t.ws.goto(m);
        let stats = t.ws.module().views.iter().position(|v| v.name() == "Stats");
        assert_eq!(stats.is_none(), t.ws.module().module == Module::Notifications);
        if let Some(i) = stats {
            t.ws.set_sub(i);
            assert!(!t.ws.rows.is_empty(), "{}", t.ws.module().name);
        }
    }
}
