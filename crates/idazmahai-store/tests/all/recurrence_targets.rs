//! Recurrence for CourseSession, Assignment, Transaction, Budget and ChecklistRun (SE6, SE7, AG5).

use crate::common;

use std::str::FromStr;

use common::{s, store};
use idazmahai_core::checklists::{Checklist, ChecklistStep};
use idazmahai_core::college::{AssignmentData, Course, CourseSessionData};
use idazmahai_core::finance::{FinanceAccount, FinanceAccountType, FinanceBudget, FinanceTransactionData, NewAccount};
use idazmahai_core::recurrence::*;
use idazmahai_core::tasks::TaskData;
use idazmahai_core::time::SpanVal;
use idazmahai_core::types::{Money, parse_currency};
use idazmahai_core::{Id, Ref};
use idazmahai_store::{Repo, WriteTx};
use jiff::ToSpan;
use jiff::civil::date;
use rust_decimal::Decimal;

fn usd(x: &str) -> Money {
    Money::new(Decimal::from_str(x).unwrap(), parse_currency("USD").unwrap()).unwrap()
}
fn series(
    target: SeriesTarget,
    parent: Option<Id>,
    template: serde_json::Value,
    pattern: Repeat,
    anchor: &str,
    end: SeriesEnd,
) -> NewSeries {
    NewSeries {
        target,
        parent_id: parent,
        template,
        offsets: Offsets::default(),
        pattern,
        anchor: anchor.parse().unwrap(),
        end,
        mode: RepeatFrom::Schedule,
        horizon: Some(SpanVal(3.months())),
    }
}
async fn course(tx: &mut WriteTx<'_>) -> Course {
    let c = Course::try_new(
        tx.clock(),
        s("CS 341"),
        s("Algorithms"),
        s("Spring 2027"),
        date(2026, 12, 14),
        date(2027, 1, 29),
    )
    .unwrap();
    tx.create_course(&c).await.unwrap();
    c
}
async fn account(tx: &mut WriteTx<'_>, name: &str) -> FinanceAccount {
    let a = FinanceAccount::try_new(
        tx.clock(),
        NewAccount {
            institute_id: None,
            account_type: FinanceAccountType::Cash,
            title: s(name),
            description: s("d"),
            account_no_last4: None,
            currency: parse_currency("USD").unwrap(),
            interest_rate: None,
            review_date: date(2027, 6, 1),
        },
    )
    .unwrap();
    tx.create_account(&a).await.unwrap();
    a
}
async fn count(tx: &mut WriteTx<'_>, table: &str, series: Id) -> i64 {
    let sql = format!("SELECT count(*) FROM {table} WHERE series_id = ? AND trashed_at IS NULL");
    sqlx::query_scalar(sqlx::AssertSqlSafe(sql)).bind(series.0).fetch_one(tx.conn()).await.unwrap()
}
async fn ids(tx: &mut WriteTx<'_>, table: &str, series: Id) -> Vec<Id> {
    let sql = format!("SELECT id FROM {table} WHERE series_id = ? ORDER BY series_occurrence");
    let v: Vec<uuid::Uuid> =
        sqlx::query_scalar(sqlx::AssertSqlSafe(sql)).bind(series.0).fetch_all(tx.conn()).await.unwrap();
    v.into_iter().map(Id).collect()
}
fn weekly(day: Day) -> Repeat {
    Repeat::Weekly { every_n_weeks: 1, days: vec![day] }
}

#[tokio::test]
async fn rule_se6_course_series_inside_course_dates() {
    let t = store().await;
    let mut tx = t.store.write().await.unwrap();
    let c = course(&mut tx).await;
    let lab = serde_json::json!({ "kind": "Lab" });
    // starts before the course
    let early = Series::try_new(
        t.store.clock(),
        series(
            SeriesTarget::CourseSession,
            Some(c.meta.id),
            lab.clone(),
            weekly(Day::Tue),
            "2026-12-08T10:00",
            SeriesEnd::Until(date(2027, 1, 26)),
        ),
    )
    .unwrap();
    assert!(tx.create_series(&early).await.unwrap_err().has_rule("SE6"));
    // never ends
    let open = Series::try_new(
        t.store.clock(),
        series(
            SeriesTarget::CourseSession,
            Some(c.meta.id),
            lab.clone(),
            weekly(Day::Tue),
            "2026-12-15T10:00",
            SeriesEnd::Never,
        ),
    )
    .unwrap();
    assert!(tx.create_series(&open).await.unwrap_err().has_rule("SE6"));
    // too many by count
    let many = Series::try_new(
        t.store.clock(),
        series(
            SeriesTarget::CourseSession,
            Some(c.meta.id),
            lab.clone(),
            weekly(Day::Tue),
            "2026-12-15T10:00",
            SeriesEnd::Count(9),
        ),
    )
    .unwrap();
    assert!(tx.create_series(&many).await.unwrap_err().has_rule("SE6"));
    let ok = Series::try_new(
        t.store.clock(),
        series(
            SeriesTarget::CourseSession,
            Some(c.meta.id),
            lab,
            weekly(Day::Tue),
            "2026-12-15T10:00",
            SeriesEnd::Until(c.end),
        ),
    )
    .unwrap();
    let made = tx.create_series(&ok).await.unwrap();
    assert_eq!(made.len(), 7); // Dec 15 … Jan 26
    let first = CourseSessionData::get(tx.conn(), made[0]).await.unwrap().unwrap();
    assert_eq!(first.end.to_string(), "2026-12-15T11:00:00");
    assert_eq!(first.series.unwrap().occurrence, date(2026, 12, 15));
}

#[tokio::test]
async fn assignment_series_checks_weights_for_the_whole_series() {
    let t = store().await;
    let mut tx = t.store.write().await.unwrap();
    let c = course(&mut tx).await;
    let ps = |w: i64| serde_json::json!({ "title": "Problem set", "weight": w.to_string() });
    let heavy = Series::try_new(
        t.store.clock(),
        series(
            SeriesTarget::Assignment,
            Some(c.meta.id),
            ps(15),
            weekly(Day::Mon),
            "2026-12-14T09:00",
            SeriesEnd::Until(c.end),
        ),
    )
    .unwrap();
    assert!(tx.create_series(&heavy).await.unwrap_err().has_rule("AG5")); // 7 × 15 = 105
    let ok = Series::try_new(
        t.store.clock(),
        series(
            SeriesTarget::Assignment,
            Some(c.meta.id),
            ps(10),
            weekly(Day::Mon),
            "2026-12-14T09:00",
            SeriesEnd::Until(c.end),
        ),
    )
    .unwrap();
    let made = tx.create_series(&ok).await.unwrap();
    assert_eq!(made.len(), 7);
    let a = AssignmentData::get(tx.conn(), made[0]).await.unwrap().unwrap();
    assert_eq!(a.due.to_string(), "2026-12-21T09:00:00"); // default due: a week after opening
}

#[tokio::test]
async fn rule_se7_finance_series_fixed_fields() {
    let t = store().await;
    let mut tx = t.store.write().await.unwrap();
    let checking = account(&mut tx, "Checking").await;
    let other = account(&mut tx, "Savings").await;
    let rent = |from: Id, amount: &str| serde_json::json!({ "transaction_type": "Expense", "money": usd(amount), "description": "Rent", "account_from": Ref::<FinanceAccount>::new(from) });
    let s0 = Series::try_new(
        t.store.clock(),
        series(
            SeriesTarget::Transaction,
            None,
            rent(checking.meta.id, "1500"),
            Repeat::MonthlyOnDay { every_n_months: 1, day: 1 },
            "2027-01-01T09:00",
            SeriesEnd::Never,
        ),
    )
    .unwrap();
    let made = tx.create_series(&s0).await.unwrap();
    assert_eq!(made.len(), 3); // Jan, Feb, Mar 1 (window ends Mar 11)
    let first = FinanceTransactionData::get(tx.conn(), made[0]).await.unwrap().unwrap();
    assert_eq!(first.money, usd("1500"));
    // a new amount is fine; a different account isn't
    assert!(
        tx.edit_future(
            s0.meta.id,
            date(2027, 2, 1),
            rent(other.meta.id, "1500"),
            Offsets::default(),
            Repeat::MonthlyOnDay { every_n_months: 1, day: 1 }
        )
        .await
        .unwrap_err()
        .has_rule("SE7")
    );
    let new_id = tx
        .edit_future(
            s0.meta.id,
            date(2027, 2, 1),
            rent(checking.meta.id, "1600"),
            Offsets::default(),
            Repeat::MonthlyOnDay { every_n_months: 1, day: 1 },
        )
        .await
        .unwrap();
    let new = ids(&mut tx, "finance_transactions", new_id).await;
    assert_eq!(new.len(), 2);
    assert_eq!(FinanceTransactionData::get(tx.conn(), new[0]).await.unwrap().unwrap().money, usd("1600"));
    assert_eq!(count(&mut tx, "finance_transactions", s0.meta.id).await, 1);
}

#[tokio::test]
async fn budget_series_periods_and_rollover_links() {
    let t = store().await;
    let mut tx = t.store.write().await.unwrap();
    let food = serde_json::json!({ "title": "Groceries", "description": "food", "money": usd("400"), "rollover_unused": true });
    let s0 = Series::try_new(
        t.store.clock(),
        series(
            SeriesTarget::Budget,
            None,
            food,
            Repeat::MonthlyOnDay { every_n_months: 1, day: 1 },
            "2027-01-01T00:00",
            SeriesEnd::Never,
        ),
    )
    .unwrap();
    let made = tx.create_series(&s0).await.unwrap();
    assert_eq!(made.len(), 3);
    let jan = FinanceBudget::get(tx.conn(), made[0]).await.unwrap().unwrap();
    let feb = FinanceBudget::get(tx.conn(), made[1]).await.unwrap().unwrap();
    assert_eq!((jan.start, jan.end), (date(2027, 1, 1), date(2027, 1, 31)));
    assert_eq!((feb.start, feb.end), (date(2027, 2, 1), date(2027, 2, 28)));
    assert_eq!(jan.rolls_into.map(|r| r.id), Some(feb.meta.id));
    assert!(!jan.series.unwrap().detached, "linking the rollover isn't an edit");
}

#[tokio::test]
async fn checklist_run_series_creates_run_tasks() {
    let t = store().await;
    let mut tx = t.store.write().await.unwrap();
    let cl = Checklist::try_new(
        t.store.clock(),
        s("Weekly review"),
        vec![ChecklistStep { title: s("Inbox zero"), duration_to_next_step: None }],
    )
    .unwrap();
    tx.create_checklist(&cl).await.unwrap();
    let s0 = Series::try_new(
        t.store.clock(),
        series(
            SeriesTarget::ChecklistRun,
            Some(cl.meta.id),
            serde_json::json!({}),
            weekly(Day::Fri),
            "2026-12-18T17:00",
            SeriesEnd::Count(2),
        ),
    )
    .unwrap();
    let made = tx.create_series(&s0).await.unwrap();
    assert_eq!(made.len(), 2);
    let task = TaskData::get(tx.conn(), made[0]).await.unwrap().unwrap();
    assert_eq!(task.title.as_str(), "Run Weekly review");
    tx.stop_series(s0.meta.id, date(2026, 12, 19)).await.unwrap();
    assert_eq!(count(&mut tx, "tasks", s0.meta.id).await, 1);
}

#[tokio::test]
async fn editing_a_session_on_its_own_detaches_it() {
    let t = store().await;
    let mut tx = t.store.write().await.unwrap();
    let c = course(&mut tx).await;
    let s0 = Series::try_new(
        t.store.clock(),
        series(
            SeriesTarget::CourseSession,
            Some(c.meta.id),
            serde_json::json!({ "kind": "Lecture" }),
            weekly(Day::Wed),
            "2026-12-16T10:00",
            SeriesEnd::Until(c.end),
        ),
    )
    .unwrap();
    let made = tx.create_series(&s0).await.unwrap();
    let before = CourseSessionData::get(tx.conn(), made[1]).await.unwrap().unwrap();
    let mut after = before.clone();
    after.start += 1.hour();
    after.end += 1.hour();
    tx.save_session("reschedule", &before, &after).await.unwrap();
    assert!(CourseSessionData::get(tx.conn(), made[1]).await.unwrap().unwrap().series.unwrap().detached);
}
