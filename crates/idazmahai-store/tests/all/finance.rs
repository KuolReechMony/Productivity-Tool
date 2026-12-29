//! Store tests for finance cross-record rules.

use crate::common;

use common::{s, store};
use idazmahai_core::finance::sub::Active;
use idazmahai_core::finance::*;
use idazmahai_core::types::{Money, parse_currency};
use idazmahai_core::{Id, Ref};
use idazmahai_store::{Repo, Store, StoreError, WriteTx};
use jiff::civil::date;
use rust_decimal::Decimal;
use std::str::FromStr;

fn usd(x: &str) -> Money {
    Money::new(Decimal::from_str(x).unwrap(), parse_currency("USD").unwrap()).unwrap()
}
fn eur(x: &str) -> Money {
    Money::new(Decimal::from_str(x).unwrap(), parse_currency("EUR").unwrap()).unwrap()
}
fn dt(x: &str) -> jiff::civil::DateTime {
    x.parse().unwrap()
}

fn new_account(st: &Store, title: &str, cur: &str, inst: Option<Id>, ty: FinanceAccountType) -> FinanceAccount {
    FinanceAccount::try_new(
        st.clock(),
        NewAccount {
            institute_id: inst.map(Ref::new),
            account_type: ty,
            title: s(title),
            description: s("d"),
            account_no_last4: None,
            currency: parse_currency(cur).unwrap(),
            interest_rate: None,
            review_date: date(2027, 1, 1),
        },
    )
    .unwrap()
}

async fn cash(tx: &mut WriteTx<'_>, st: &Store, title: &str, cur: &str) -> FinanceAccount {
    let a = new_account(st, title, cur, None, FinanceAccountType::Cash);
    tx.create_account(&a).await.unwrap();
    a
}

fn completed(st: &Store, n: NewTransaction, at: &str) -> FinanceTransactionData {
    FinanceTransaction::try_new_completed(st.clock(), n, dt(at)).unwrap().into_data()
}

async fn acc(tx: &mut WriteTx<'_>, id: Id) -> FinanceAccount {
    FinanceAccount::get(tx.conn(), id).await.unwrap().unwrap()
}

#[tokio::test]
async fn finance_round_trips() {
    let t = store().await;
    let st = &t.store;
    let mut tx = st.write().await.unwrap();
    let inst = FinanceInstitute::try_new(st.clock(), s("Chase"), FinanceInstituteType::Bank, None).unwrap();
    tx.create_institute(&inst).await.unwrap();
    let a = new_account(st, "Checking", "USD", Some(inst.meta.id), FinanceAccountType::Checking);
    tx.create_account(&a).await.unwrap();
    let bud =
        FinanceBudget::try_new(st.clock(), s("Food"), s("g"), usd("300"), date(2026, 12, 1), date(2026, 12, 31), false)
            .unwrap();
    tx.create_budget(&bud).await.unwrap();
    let mut n = NewTransaction::expense(usd("42.50"), s("groceries"), a.meta.id, dt("2026-12-12T00:00"));
    n.budget_id = Some(Ref::new(bud.meta.id));
    let p = FinanceTransaction::try_new(st.clock(), n).unwrap().into_data();
    tx.create_transaction(&p).await.unwrap();
    let sub = Subscription::<Active>::try_new_active(
        st.clock(),
        NewSubscription {
            account_id: Ref::new(a.meta.id),
            budget_id: None,
            title: s("Music"),
            description: s("m"),
            money: usd("9.99"),
            started_on: date(2026, 12, 1),
            trial_end_date: None,
            next_billing_date: date(2027, 1, 1),
            auto_renew: true,
        },
    )
    .unwrap()
    .into_data();
    tx.create_subscription(&sub).await.unwrap();
    assert_eq!(FinanceInstitute::get(tx.conn(), inst.meta.id).await.unwrap().unwrap(), inst);
    assert_eq!(acc(&mut tx, a.meta.id).await, a);
    assert_eq!(FinanceBudget::get(tx.conn(), bud.meta.id).await.unwrap().unwrap(), bud);
    assert_eq!(FinanceTransactionData::get(tx.conn(), p.meta.id).await.unwrap().unwrap(), p);
    assert_eq!(SubscriptionData::get(tx.conn(), sub.meta.id).await.unwrap().unwrap(), sub);
}

#[tokio::test]
async fn rule_fi1_institute_titles_unique() {
    let t = store().await;
    let st = &t.store;
    let mut tx = st.write().await.unwrap();
    tx.create_institute(&FinanceInstitute::try_new(st.clock(), s("Chase"), FinanceInstituteType::Bank, None).unwrap())
        .await
        .unwrap();
    let e = tx
        .create_institute(&FinanceInstitute::try_new(st.clock(), s("chase"), FinanceInstituteType::Bank, None).unwrap())
        .await
        .unwrap_err();
    assert!(e.has_rule("FI1"), "{e}");
}

#[tokio::test]
async fn rule_fa1_db_rejects_cash_with_institute() {
    let t = store().await;
    let id = t.store.clock().new_id();
    let e = StoreError::from(
        sqlx::query("INSERT INTO finance_accounts (id, created_at, updated_at, account_type, title, description, currency, review_date)
                     VALUES (?, 0, 0, 'Checking', 'x', 'x', 'USD', '2027-01-01')")
            .bind(id.0)
            .execute(t.store.raw_writer())
            .await
            .unwrap_err(),
    );
    assert!(e.has_rule("FA1"), "{e}");
}

#[tokio::test]
async fn rule_fa2_institute_must_be_active() {
    let t = store().await;
    let st = &t.store;
    let mut tx = st.write().await.unwrap();
    let inst = FinanceInstitute::try_new(st.clock(), s("Old Bank"), FinanceInstituteType::Bank, None).unwrap();
    tx.create_institute(&inst).await.unwrap();
    let _: FinanceInstitute = tx.archive(inst.meta.id).await.unwrap();
    let a = new_account(st, "x", "USD", Some(inst.meta.id), FinanceAccountType::Savings);
    assert!(tx.create_account(&a).await.unwrap_err().has_rule("FA2"));
}

#[tokio::test]
async fn rule_fa5_first_completed_transaction_becomes_opening() {
    let t = store().await;
    let st = &t.store;
    let mut tx = st.write().await.unwrap();
    let a = cash(&mut tx, st, "Wallet", "USD").await;
    let (_, open) = a.clone().try_record_opening_balance(st.clock(), usd("100"), dt("2026-12-01T09:00")).unwrap();
    tx.create_transaction(open.data()).await.unwrap();
    let a2 = acc(&mut tx, a.meta.id).await;
    assert_eq!(a2.opening_transaction_ids, vec![Ref::new(open.data().meta.id)]);
    assert_eq!(tx.account_balance(a.meta.id).await.unwrap(), usd("100"));
    // a later expense doesn't change the opening list
    let e = completed(
        st,
        NewTransaction::expense(usd("30"), s("x"), a.meta.id, dt("2026-12-05T00:00")),
        "2026-12-05T00:00",
    );
    tx.create_transaction(&e).await.unwrap();
    assert_eq!(acc(&mut tx, a.meta.id).await.opening_transaction_ids.len(), 1);
    assert_eq!(tx.account_balance(a.meta.id).await.unwrap(), usd("70"));
}

#[tokio::test]
async fn rule_fa4_no_completed_transaction_before_the_opening_one() {
    let t = store().await;
    let st = &t.store;
    let mut tx = st.write().await.unwrap();
    let a = cash(&mut tx, st, "Wallet", "USD").await;
    let open = completed(
        st,
        NewTransaction::income(usd("100"), s("open"), a.meta.id, dt("2026-12-05T00:00")),
        "2026-12-05T00:00",
    );
    tx.create_transaction(&open).await.unwrap();
    let early =
        completed(st, NewTransaction::expense(usd("1"), s("x"), a.meta.id, dt("2026-12-01T00:00")), "2026-12-01T00:00");
    let e = tx.create_transaction(&early).await.unwrap_err();
    assert!(e.has_rule("FA4"), "{e}");
}

#[tokio::test]
async fn rule_fa3_opening_transaction_content() {
    let t = store().await;
    let st = &t.store;
    let mut tx = st.write().await.unwrap();
    let a = cash(&mut tx, st, "A", "USD").await;
    let b = cash(&mut tx, st, "B", "USD").await;
    let other =
        completed(st, NewTransaction::income(usd("5"), s("x"), b.meta.id, dt("2026-12-01T00:00")), "2026-12-01T00:00");
    tx.create_transaction(&other).await.unwrap();
    let after = a.clone().try_add_opening_transaction(st.clock(), Ref::new(other.meta.id)).unwrap();
    let e = tx.save_account("add_opening_transaction", &a, &after).await.unwrap_err();
    assert!(e.has_rule("FA3"), "{e}");
}

#[tokio::test]
async fn rule_fa6_currency_fixed_once_used() {
    let t = store().await;
    let st = &t.store;
    let mut tx = st.write().await.unwrap();
    let a = cash(&mut tx, st, "A", "USD").await;
    let p = FinanceTransaction::try_new(
        st.clock(),
        NewTransaction::expense(usd("5"), s("x"), a.meta.id, dt("2026-12-20T00:00")),
    )
    .unwrap();
    tx.create_transaction(p.data()).await.unwrap();
    let a = acc(&mut tx, a.meta.id).await;
    let changed = a.clone().try_set_currency(st.clock(), parse_currency("EUR").unwrap()).unwrap();
    assert!(tx.save_account("set_currency", &a, &changed).await.unwrap_err().has_rule("FA6"));
}

#[tokio::test]
async fn rule_fa7_account_title_unique_per_institute() {
    let t = store().await;
    let st = &t.store;
    let mut tx = st.write().await.unwrap();
    cash(&mut tx, st, "Wallet", "USD").await;
    let dup = new_account(st, "wallet", "USD", None, FinanceAccountType::Cash);
    assert!(tx.create_account(&dup).await.unwrap_err().has_rule("FA7"));
}

#[tokio::test]
async fn rule_ft3_store_checks_account_currencies() {
    let t = store().await;
    let st = &t.store;
    let mut tx = st.write().await.unwrap();
    let a = cash(&mut tx, st, "A", "USD").await;
    let p = FinanceTransaction::try_new(
        st.clock(),
        NewTransaction::expense(eur("5"), s("x"), a.meta.id, dt("2026-12-20T00:00")),
    )
    .unwrap();
    assert!(tx.create_transaction(p.data()).await.unwrap_err().has_rule("FT3"));
}

#[tokio::test]
async fn rule_ft6_accounts_must_be_active() {
    let t = store().await;
    let st = &t.store;
    let mut tx = st.write().await.unwrap();
    let a = cash(&mut tx, st, "A", "USD").await;
    let _: FinanceAccount = tx.archive(a.meta.id).await.unwrap();
    let p = FinanceTransaction::try_new(
        st.clock(),
        NewTransaction::expense(usd("5"), s("x"), a.meta.id, dt("2026-12-20T00:00")),
    )
    .unwrap();
    assert!(tx.create_transaction(p.data()).await.unwrap_err().has_rule("FT6"));
}

#[tokio::test]
async fn rule_ft7_one_reversal_and_balance_restored() {
    let t = store().await;
    let st = &t.store;
    let mut tx = st.write().await.unwrap();
    let a = cash(&mut tx, st, "A", "USD").await;
    let open = completed(
        st,
        NewTransaction::income(usd("100"), s("open"), a.meta.id, dt("2026-12-01T00:00")),
        "2026-12-01T00:00",
    );
    tx.create_transaction(&open).await.unwrap();
    let e = FinanceTransaction::try_new_completed(
        st.clock(),
        NewTransaction::expense(usd("40"), s("x"), a.meta.id, dt("2026-12-02T00:00")),
        dt("2026-12-02T00:00"),
    )
    .unwrap();
    tx.create_transaction(e.data()).await.unwrap();
    assert_eq!(tx.account_balance(a.meta.id).await.unwrap(), usd("60"));
    let r = e.try_reverse(st.clock(), s("refund")).unwrap();
    tx.create_transaction(r.data()).await.unwrap();
    assert_eq!(tx.account_balance(a.meta.id).await.unwrap(), usd("100"));
    let r2 = e.try_reverse(st.clock(), s("again")).unwrap();
    assert!(tx.create_transaction(r2.data()).await.unwrap_err().has_rule("FT7"));
}

#[tokio::test]
async fn rule_ft8_budget_currency_and_period() {
    let t = store().await;
    let st = &t.store;
    let mut tx = st.write().await.unwrap();
    let a = cash(&mut tx, st, "A", "USD").await;
    let bud =
        FinanceBudget::try_new(st.clock(), s("Dec"), s("g"), usd("100"), date(2026, 12, 1), date(2026, 12, 31), false)
            .unwrap();
    tx.create_budget(&bud).await.unwrap();
    let mut n = NewTransaction::expense(usd("5"), s("x"), a.meta.id, dt("2027-01-02T00:00"));
    n.budget_id = Some(Ref::new(bud.meta.id));
    let p = FinanceTransaction::try_new(st.clock(), n).unwrap();
    assert!(tx.create_transaction(p.data()).await.unwrap_err().has_rule("FT8"));
}

#[tokio::test]
async fn rule_ft9_db_freezes_completed_transactions() {
    let t = store().await;
    let st = &t.store;
    let mut tx = st.write().await.unwrap();
    let a = cash(&mut tx, st, "A", "USD").await;
    let open = completed(
        st,
        NewTransaction::income(usd("100"), s("open"), a.meta.id, dt("2026-12-01T00:00")),
        "2026-12-01T00:00",
    );
    tx.create_transaction(&open).await.unwrap();
    tx.commit().await.unwrap();
    let e = StoreError::from(
        sqlx::query("UPDATE finance_transactions SET amount = '1' WHERE id = ?")
            .bind(open.meta.id.0)
            .execute(st.raw_writer())
            .await
            .unwrap_err(),
    );
    assert!(e.has_rule("FT9"), "{e}");
}

#[tokio::test]
async fn rule_ft10_referenced_transactions_cannot_be_trashed_or_purged() {
    let t = store().await;
    let st = &t.store;
    let mut tx = st.write().await.unwrap();
    let a = cash(&mut tx, st, "A", "USD").await;
    let open = completed(
        st,
        NewTransaction::income(usd("100"), s("open"), a.meta.id, dt("2026-12-01T00:00")),
        "2026-12-01T00:00",
    );
    tx.create_transaction(&open).await.unwrap();
    assert!(tx.trash_transaction(open.meta.id).await.unwrap_err().has_rule("FT10"));
    assert!(tx.purge_transaction(open.meta.id).await.unwrap_err().has_rule("FT10"));
    // a planned one can be trashed freely
    let p = FinanceTransaction::try_new(
        st.clock(),
        NewTransaction::expense(usd("5"), s("x"), a.meta.id, dt("2026-12-20T00:00")),
    )
    .unwrap();
    tx.create_transaction(p.data()).await.unwrap();
    tx.trash_transaction(p.data().meta.id).await.unwrap();
}

#[tokio::test]
async fn rule_fb2_and_fb3_rollover_chain() {
    let t = store().await;
    let st = &t.store;
    let mut tx = st.write().await.unwrap();
    let mk = |n: &str, a: (i16, i8), b: (i16, i8)| {
        FinanceBudget::try_new(st.clock(), s(n), s("g"), usd("100"), date(a.0, a.1, 1), date(b.0, b.1, 28), true)
            .unwrap()
    };
    let dec = mk("dec", (2026, 12), (2026, 12));
    let jan = mk("jan", (2027, 1), (2027, 1));
    let nov = mk("nov", (2026, 11), (2026, 11));
    for b in [&dec, &jan, &nov] {
        tx.create_budget(b).await.unwrap();
    }
    let dec2 = dec.clone().try_set_rollover(st.clock(), true, Some(Ref::new(jan.meta.id))).unwrap();
    tx.save_budget("set_rollover", &dec, &dec2).await.unwrap();
    // backwards in time is rejected (FB2)
    let jan2 = jan.clone().try_set_rollover(st.clock(), true, Some(Ref::new(nov.meta.id))).unwrap();
    assert!(tx.save_budget("set_rollover", &jan, &jan2).await.unwrap_err().has_rule("FB2"));
    // two budgets rolling into the same one is rejected (FB3, one predecessor)
    let nov2 = nov.clone().try_set_rollover(st.clock(), true, Some(Ref::new(jan.meta.id))).unwrap();
    assert!(tx.save_budget("set_rollover", &nov, &nov2).await.unwrap_err().has_rule("FB3"));
}

#[tokio::test]
async fn rule_fb4_fb5_budget_edits_respect_linked_transactions() {
    let t = store().await;
    let st = &t.store;
    let mut tx = st.write().await.unwrap();
    let a = cash(&mut tx, st, "A", "USD").await;
    let bud =
        FinanceBudget::try_new(st.clock(), s("Dec"), s("g"), usd("100"), date(2026, 12, 1), date(2026, 12, 31), false)
            .unwrap();
    tx.create_budget(&bud).await.unwrap();
    let mut n = NewTransaction::expense(usd("5"), s("x"), a.meta.id, dt("2026-12-20T00:00"));
    n.budget_id = Some(Ref::new(bud.meta.id));
    tx.create_transaction(FinanceTransaction::try_new(st.clock(), n).unwrap().data()).await.unwrap();
    let shrunk = bud
        .clone()
        .try_update(st.clock(), s("Dec"), s("g"), usd("100"), date(2026, 12, 1), date(2026, 12, 15))
        .unwrap();
    assert!(tx.save_budget("update", &bud, &shrunk).await.unwrap_err().has_rule("FB4"));
    let euro = bud
        .clone()
        .try_update(st.clock(), s("Dec"), s("g"), eur("100"), date(2026, 12, 1), date(2026, 12, 31))
        .unwrap();
    assert!(tx.save_budget("update", &bud, &euro).await.unwrap_err().has_rule("FB5"));
}

fn sub_draft(account: Id, money: Money) -> NewSubscription {
    NewSubscription {
        account_id: Ref::new(account),
        budget_id: None,
        title: s("Music"),
        description: s("m"),
        money,
        started_on: date(2026, 12, 1),
        trial_end_date: None,
        next_billing_date: date(2027, 1, 1),
        auto_renew: true,
    }
}

#[tokio::test]
async fn rule_su3_currency_matches_account() {
    let t = store().await;
    let st = &t.store;
    let mut tx = st.write().await.unwrap();
    let a = cash(&mut tx, st, "A", "USD").await;
    let sub = Subscription::<Active>::try_new_active(st.clock(), sub_draft(a.meta.id, eur("9"))).unwrap();
    assert!(tx.create_subscription(sub.data()).await.unwrap_err().has_rule("SU3"));
}

#[tokio::test]
async fn rule_su5_account_active_on_create() {
    let t = store().await;
    let st = &t.store;
    let mut tx = st.write().await.unwrap();
    let a = cash(&mut tx, st, "A", "USD").await;
    let _: FinanceAccount = tx.archive(a.meta.id).await.unwrap();
    let sub = Subscription::<Active>::try_new_active(st.clock(), sub_draft(a.meta.id, usd("9"))).unwrap();
    assert!(tx.create_subscription(sub.data()).await.unwrap_err().has_rule("SU5"));
}

#[tokio::test]
async fn subscription_payment_creates_linked_expense() {
    let t = store().await;
    let st = &t.store;
    let mut tx = st.write().await.unwrap();
    let a = cash(&mut tx, st, "A", "USD").await;
    let open = completed(
        st,
        NewTransaction::income(usd("100"), s("open"), a.meta.id, dt("2026-12-01T00:00")),
        "2026-12-01T00:00",
    );
    tx.create_transaction(&open).await.unwrap();
    let sub = Subscription::<Active>::try_new_active(st.clock(), sub_draft(a.meta.id, usd("9.99"))).unwrap();
    tx.create_subscription(sub.data()).await.unwrap();
    let before = sub.data().clone();
    let (sub, pay) = sub.try_record_payment(st.clock(), dt("2026-12-11T09:00"), date(2027, 2, 1)).unwrap();
    tx.create_transaction(pay.data()).await.unwrap();
    tx.save_subscription("record_payment", &before, sub.data()).await.unwrap();
    assert_eq!(tx.account_balance(a.meta.id).await.unwrap(), usd("90.01"));
}
