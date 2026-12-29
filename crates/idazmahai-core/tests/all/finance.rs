//! Finance rules (single-record parts) and transitions.

use idazmahai_core::finance::sub::{Active, Trial};
use idazmahai_core::finance::*;
use idazmahai_core::time::{Clock, FakeClock};
use idazmahai_core::types::*;
use idazmahai_core::{Id, Ref};
use jiff::{ToSpan, civil::date};
use rust_decimal::Decimal;
use std::str::FromStr;

fn clock() -> FakeClock {
    FakeClock::at("2026-12-11T14:00:00", "America/Chicago")
}
fn s(x: &str) -> NonEmptyString {
    NonEmptyString::parse(x).unwrap()
}
fn usd(x: &str) -> Money {
    Money::new(Decimal::from_str(x).unwrap(), parse_currency("USD").unwrap()).unwrap()
}
fn eur(x: &str) -> Money {
    Money::new(Decimal::from_str(x).unwrap(), parse_currency("EUR").unwrap()).unwrap()
}
fn dt(x: &str) -> jiff::civil::DateTime {
    x.parse().unwrap()
}
fn account(c: &FakeClock, ty: FinanceAccountType, inst: Option<Id>) -> FinanceAccount {
    FinanceAccount::try_new(
        c,
        NewAccount {
            institute_id: inst.map(Ref::new),
            account_type: ty,
            title: s("Main"),
            description: s("everyday"),
            account_no_last4: None,
            currency: parse_currency("USD").unwrap(),
            interest_rate: None,
            review_date: date(2027, 1, 1),
        },
    )
    .unwrap()
}

#[test]
fn rule_fa1_cash_iff_no_institute() {
    let c = clock();
    let n = |ty, inst: Option<Id>| NewAccount {
        institute_id: inst.map(Ref::new),
        account_type: ty,
        title: s("x"),
        description: s("x"),
        account_no_last4: None,
        currency: parse_currency("USD").unwrap(),
        interest_rate: None,
        review_date: date(2027, 1, 1),
    };
    assert!(FinanceAccount::try_new(&c, n(FinanceAccountType::Cash, None)).is_ok());
    assert!(FinanceAccount::try_new(&c, n(FinanceAccountType::Cash, Some(c.new_id()))).unwrap_err().has_rule("FA1"));
    assert!(FinanceAccount::try_new(&c, n(FinanceAccountType::Checking, None)).unwrap_err().has_rule("FA1"));
}

#[test]
fn rule_fa5_opening_transactions_have_no_duplicates() {
    let c = clock();
    let a = account(&c, FinanceAccountType::Cash, None);
    let r = Ref::new(c.new_id());
    let a = a.try_add_opening_transaction(&c, r).unwrap();
    assert!(a.try_add_opening_transaction(&c, r).unwrap_err().has_rule("FA5"));
}

#[test]
fn rule_fa8_next_review_after_today() {
    let c = clock();
    let a = account(&c, FinanceAccountType::Cash, None);
    assert!(a.clone().try_mark_reviewed(&c, date(2026, 12, 11)).unwrap_err().has_rule("FA8"));
    let a = a.try_mark_reviewed(&c, date(2027, 3, 1)).unwrap();
    assert_eq!(a.last_reviewed_at, Some(c.now()));
}

#[test]
fn opening_balance_income_for_assets_expense_for_debt() {
    let c = clock();
    let a = account(&c, FinanceAccountType::Cash, None);
    let (a, tx) = a.try_record_opening_balance(&c, usd("100"), dt("2026-12-01T00:00")).unwrap();
    assert_eq!(a.opening_transaction_ids, vec![Ref::new(tx.data().meta.id)]);
    assert_eq!(tx.data().transaction_type, FinanceTransactionType::Income);
    assert_eq!(balance(a.meta.id, a.currency, [tx.data()]), usd("100"));
    let loan = account(&c, FinanceAccountType::Loan, Some(c.new_id()));
    let (loan, tx) = loan.try_record_opening_balance(&c, usd("5000"), dt("2026-12-01T00:00")).unwrap();
    assert_eq!(balance(loan.meta.id, loan.currency, [tx.data()]), usd("-5000"));
    let cash = account(&c, FinanceAccountType::Cash, None);
    assert!(cash.try_record_opening_balance(&c, eur("1"), dt("2026-12-01T00:00")).unwrap_err().has_rule("FA3"));
}

#[test]
fn rule_ft1_amounts_positive() {
    let c = clock();
    let n = NewTransaction::expense(usd("0"), s("x"), c.new_id(), dt("2026-12-12T00:00"));
    assert!(FinanceTransaction::try_new(&c, n).unwrap_err().has_rule("FT1"));
}

#[test]
fn rule_ft2_accounts_by_type() {
    let c = clock();
    let (a, b) = (c.new_id(), c.new_id());
    let when = dt("2026-12-12T00:00");
    assert!(FinanceTransaction::try_new(&c, NewTransaction::income(usd("1"), s("x"), a, when)).is_ok());
    let mut bad = NewTransaction::income(usd("1"), s("x"), a, when);
    bad.account_from = Some(Ref::new(b));
    assert!(FinanceTransaction::try_new(&c, bad).unwrap_err().has_rule("FT2"));
    assert!(
        FinanceTransaction::try_new(&c, NewTransaction::transfer(usd("1"), s("x"), a, a, when))
            .unwrap_err()
            .has_rule("FT2")
    );
    assert!(FinanceTransaction::try_new(&c, NewTransaction::transfer(usd("1"), s("x"), a, b, when)).is_ok());
}

#[test]
fn rule_ft3_currencies_match_accounts() {
    let c = clock();
    let (a, b) = (c.new_id(), c.new_id());
    let u = parse_currency("USD").unwrap();
    let e = parse_currency("EUR").unwrap();
    let t =
        FinanceTransaction::try_new(&c, NewTransaction::expense(usd("5"), s("x"), a, dt("2026-12-12T00:00"))).unwrap();
    assert!(check_currencies(t.data(), Some(u), None).is_ok());
    assert!(check_currencies(t.data(), Some(e), None).unwrap_err().has_rule("FT3"));
    // cross-currency transfer needs money_to in the destination currency
    let mut n = NewTransaction::transfer(usd("10"), s("fx"), a, b, dt("2026-12-12T00:00"));
    let t = FinanceTransaction::try_new(&c, n.clone()).unwrap();
    assert!(check_currencies(t.data(), Some(u), Some(e)).unwrap_err().has_rule("FT3"));
    n.money_to = Some(eur("9.20"));
    let t = FinanceTransaction::try_new(&c, n).unwrap();
    assert!(check_currencies(t.data(), Some(u), Some(e)).is_ok());
    assert!(
        check_currencies(t.data(), Some(u), Some(u)).unwrap_err().has_rule("FT3"),
        "money_to only when currencies differ"
    );
    // money_to on a non-transfer
    let mut n = NewTransaction::expense(usd("1"), s("x"), a, dt("2026-12-12T00:00"));
    n.money_to = Some(eur("1"));
    assert!(FinanceTransaction::try_new(&c, n).unwrap_err().has_rule("FT3"));
}

#[test]
fn rule_ft4_status_timestamps() {
    let c = clock();
    let t =
        FinanceTransaction::try_new(&c, NewTransaction::expense(usd("1"), s("x"), c.new_id(), dt("2026-12-12T00:00")))
            .unwrap();
    let mut d = t.into_data();
    d.completed_at = Some(dt("2026-12-10T00:00"));
    assert!(AnyTransaction::from_data(d.clone()).unwrap_err().has_rule("FT4"));
    assert!(d.validate(c.now()).unwrap_err().has_rule("FT4"));
}

#[test]
fn rule_ft5_completion_not_in_future() {
    let c = clock();
    let t =
        FinanceTransaction::try_new(&c, NewTransaction::expense(usd("1"), s("x"), c.new_id(), dt("2026-12-12T00:00")))
            .unwrap();
    assert!(t.clone().try_complete(&c, dt("2026-12-12T00:00")).unwrap_err().has_rule("FT5"));
    assert!(t.try_complete(&c, dt("2026-12-11T09:00")).is_ok());
}

#[test]
fn rule_ft7_reversal_negates_and_cannot_be_reversed() {
    let c = clock();
    let a = c.new_id();
    let t = FinanceTransaction::try_new_completed(
        &c,
        NewTransaction::expense(usd("30"), s("x"), a, dt("2026-12-10T00:00")),
        dt("2026-12-10T00:00"),
    )
    .unwrap();
    let r = t.try_reverse(&c, s("refund")).unwrap();
    assert_eq!(r.data().reverses, Some(Ref::new(t.data().meta.id)));
    let u = parse_currency("USD").unwrap();
    assert_eq!(balance(a, u, [t.data(), r.data()]), usd("0"));
    assert!(r.try_reverse(&c, s("again")).unwrap_err().has_rule("FT7"));
    let mut fake = r.data().clone();
    fake.money = usd("1");
    assert!(check_reversal(&fake, t.data()).unwrap_err().has_rule("FT7"));
}

#[test]
fn rule_ft8_only_expenses_in_budgets() {
    let c = clock();
    let mut n = NewTransaction::income(usd("1"), s("x"), c.new_id(), dt("2026-12-12T00:00"));
    n.budget_id = Some(Ref::new(c.new_id()));
    assert!(FinanceTransaction::try_new(&c, n).unwrap_err().has_rule("FT8"));
}

/// The compile-time half of FT9 is a compile_fail doctest in `finance.rs`.
#[test]
fn rule_ft9_completed_transactions_change_only_description_and_tags() {
    let c = clock();
    let t = FinanceTransaction::try_new_completed(
        &c,
        NewTransaction::expense(usd("3"), s("x"), c.new_id(), dt("2026-12-10T00:00")),
        dt("2026-12-10T00:00"),
    )
    .unwrap();
    let t2 = t.clone().try_update_description(&c, s("coffee")).unwrap();
    assert_eq!(t2.data().money, t.data().money);
    assert_eq!(t2.data().description.as_str(), "coffee");
}

#[test]
fn transition_transaction_cancel_and_reinstate() {
    let c = clock();
    let t =
        FinanceTransaction::try_new(&c, NewTransaction::expense(usd("1"), s("x"), c.new_id(), dt("2026-12-12T00:00")))
            .unwrap();
    let x = t.try_cancel(&c).unwrap();
    assert!(x.data().cancelled_at.is_some());
    let p = x.try_reinstate(&c).unwrap();
    assert!(p.data().cancelled_at.is_none());
}

#[test]
fn rule_fb1_budget_period_and_amount() {
    let c = clock();
    assert!(
        FinanceBudget::try_new(&c, s("g"), s("g"), usd("100"), date(2027, 1, 2), date(2027, 1, 1), false)
            .unwrap_err()
            .has_rule("FB1")
    );
    assert!(FinanceBudget::try_new(&c, s("g"), s("g"), usd("100"), date(2027, 1, 1), date(2027, 1, 1), false).is_ok());
}

#[test]
fn rule_fb2_rollover_target_rules() {
    let c = clock();
    let a =
        FinanceBudget::try_new(&c, s("dec"), s("g"), usd("100"), date(2026, 12, 1), date(2026, 12, 31), true).unwrap();
    let b =
        FinanceBudget::try_new(&c, s("jan"), s("g"), usd("100"), date(2027, 1, 1), date(2027, 1, 31), true).unwrap();
    assert!(a.check_rolls_into(&b).is_ok());
    let overlapping =
        FinanceBudget::try_new(&c, s("x"), s("g"), usd("1"), date(2026, 12, 31), date(2027, 1, 5), true).unwrap();
    assert!(a.check_rolls_into(&overlapping).unwrap_err().has_rule("FB2"));
    let euro = FinanceBudget::try_new(&c, s("e"), s("g"), eur("1"), date(2027, 1, 1), date(2027, 1, 5), true).unwrap();
    assert!(a.check_rolls_into(&euro).unwrap_err().has_rule("FB2"));
    let no_flag =
        FinanceBudget::try_new(&c, s("n"), s("g"), usd("1"), date(2026, 12, 1), date(2026, 12, 2), false).unwrap();
    assert!(no_flag.try_set_rollover(&c, false, Some(Ref::new(b.meta.id))).unwrap_err().has_rule("FB2"));
}

#[test]
fn rule_fb3_budget_cannot_roll_into_itself() {
    let c = clock();
    let a =
        FinanceBudget::try_new(&c, s("dec"), s("g"), usd("100"), date(2026, 12, 1), date(2026, 12, 31), true).unwrap();
    let id = a.meta.id;
    assert!(a.try_set_rollover(&c, true, Some(Ref::new(id))).unwrap_err().has_rule("FB3"));
}

#[test]
fn rule_fb6_ended_budget_is_frozen() {
    let c = clock();
    let a =
        FinanceBudget::try_new(&c, s("nov"), s("g"), usd("100"), date(2026, 11, 1), date(2026, 11, 30), false).unwrap();
    assert_eq!(a.phase(&c), BudgetPhase::Ended);
    assert!(
        a.try_update(&c, s("x"), s("x"), usd("1"), date(2026, 11, 1), date(2026, 11, 30)).unwrap_err().has_rule("FB6")
    );
}

fn new_sub(c: &FakeClock, trial: Option<jiff::civil::Date>) -> NewSubscription {
    NewSubscription {
        account_id: Ref::new(c.new_id()),
        budget_id: None,
        title: s("Music"),
        description: s("streaming"),
        money: usd("9.99"),
        started_on: date(2026, 12, 1),
        trial_end_date: trial,
        next_billing_date: date(2027, 1, 1),
        auto_renew: true,
    }
}

#[test]
fn rule_su1_trial_needs_end_date_after_start() {
    let c = clock();
    assert!(Subscription::<Trial>::try_new(&c, new_sub(&c, None)).unwrap_err().has_rule("SU1"));
    assert!(Subscription::<Trial>::try_new(&c, new_sub(&c, Some(date(2026, 11, 1)))).unwrap_err().has_rule("SU1"));
    assert!(Subscription::<Trial>::try_new(&c, new_sub(&c, Some(date(2026, 12, 31)))).is_ok());
}

#[test]
fn rule_su2_status_timestamps() {
    let c = clock();
    let a = Subscription::<Active>::try_new_active(&c, new_sub(&c, None)).unwrap();
    let p = a.try_pause(&c).unwrap();
    assert!(p.data().paused_at.is_some());
    let x = p.try_cancel(&c).unwrap();
    assert!(x.data().paused_at.is_none() && x.data().cancelled_at.is_some());
    let mut d = x.into_data();
    d.cancelled_at = None;
    assert!(AnySubscription::from_data(d).unwrap_err().has_rule("SU2"));
}

#[test]
fn rule_su3_amount_positive() {
    let c = clock();
    let mut n = new_sub(&c, None);
    n.money = usd("0");
    assert!(Subscription::<Active>::try_new_active(&c, n).unwrap_err().has_rule("SU3"));
}

#[test]
fn rule_su4_billing_dates_move_forward() {
    let c = clock();
    let mut n = new_sub(&c, None);
    n.next_billing_date = date(2026, 11, 30);
    assert!(Subscription::<Active>::try_new_active(&c, n).unwrap_err().has_rule("SU4"));
    let a = Subscription::<Active>::try_new_active(&c, new_sub(&c, None)).unwrap();
    assert!(a.clone().try_record_payment(&c, dt("2026-12-11T09:00"), date(2027, 1, 1)).unwrap_err().has_rule("SU4"));
    let (a, tx) = a.try_record_payment(&c, dt("2026-12-11T09:00"), date(2027, 2, 1)).unwrap();
    assert_eq!(a.data().next_billing_date, date(2027, 2, 1));
    assert_eq!(tx.data().subscription_id, Some(Ref::new(a.data().meta.id)));
    assert_eq!(tx.data().transaction_type, FinanceTransactionType::Expense);
}

#[test]
fn rule_su6_resume_date_not_in_past() {
    let c = clock();
    let p = Subscription::<Active>::try_new_active(&c, new_sub(&c, None)).unwrap().try_pause(&c).unwrap();
    assert!(p.clone().try_resume(&c, date(2026, 12, 1)).unwrap_err().has_rule("SU6"));
    let x = p.clone().try_cancel(&c).unwrap();
    assert!(x.clone().try_reactivate(&c, date(2026, 12, 1)).unwrap_err().has_rule("SU6"));
    c.advance(1.day());
    assert!(p.try_resume(&c, date(2026, 12, 20)).is_ok());
    assert!(x.try_reactivate(&c, date(2026, 12, 20)).is_ok());
}

#[test]
fn transition_subscription_trial_convert() {
    let c = clock();
    let t = Subscription::<Trial>::try_new(&c, new_sub(&c, Some(date(2026, 12, 31)))).unwrap();
    let a = t.try_convert(&c).unwrap();
    assert_eq!(a.data().status, SubscriptionStatus::Active);
}
