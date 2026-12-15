//! Finance repositories and cross-record rules (design/02-db-schema.md §4.4).
//!
//! Rules enforced here: FI1/FA7 (unique indexes), FA2, FA3, FA4, FA5 (first completed
//! transaction becomes the opening transaction), FA6, FT3, FT6, FT7 (one reversal,
//! content), FT8 (budget currency and period), FT10, FB2, FB3 (chains), FB4, FB5, SU3, SU5,
//! and L4 on newly added references.

use std::collections::HashSet;
use std::str::FromStr;

use idazmahai_core::finance::*;
use idazmahai_core::primitives::{Contact, Location, Resource, Tag};
use idazmahai_core::tasks::TzName;
use idazmahai_core::time::{fmt_datetime, from_micros, parse_datetime, to_micros};
use idazmahai_core::types::{Last4, Money, NonEmptyString, Percent, RoutingNumber, parse_currency};
use idazmahai_core::{DomainError, Id, Ref};
use rust_decimal::Decimal;
use sqlx::SqliteConnection;

use crate::error::{StoreError, StoreResult};
use crate::repo::{MetaRow, Repo, meta_cols, parse};
use crate::store::WriteTx;

/// A `Money` as `(amount, currency)` columns (amount as exact decimal text).
fn money_cols(m: &Money) -> (String, String) {
    (m.amount().to_string(), m.currency().code().to_string())
}
/// Rebuilds a `Money` from its amount and currency columns.
fn money(table: &'static str, amount: &str, currency: &str) -> StoreResult<Money> {
    let a = parse(table, Decimal::from_str(amount))?;
    parse(table, Money::new(a, parse(table, parse_currency(currency))?))
}
/// Parses a stored non-empty string.
fn nes(table: &'static str, s: String) -> StoreResult<NonEmptyString> {
    parse(table, NonEmptyString::parse(s))
}
/// The ids of a list of refs.
fn ids<X>(v: &[Ref<X>]) -> Vec<Id> {
    v.iter().map(|r| r.id).collect()
}
/// Ids back into typed refs.
fn refs<X>(v: Vec<Id>) -> Vec<Ref<X>> {
    v.into_iter().map(Ref::new).collect()
}
/// Refs in `after` that `before` didn't hold (only those need the **L4** check).
fn added<X>(before: Option<&[Ref<X>]>, after: &[Ref<X>]) -> Vec<Id> {
    let had: HashSet<Id> = before.map(ids).unwrap_or_default().into_iter().collect();
    ids(after).into_iter().filter(|i| !had.contains(i)).collect()
}
/// Rebuilds a `Meta` from its five columns.
fn meta_row(id: uuid::Uuid, c: i64, u: i64, a: Option<i64>, t: Option<i64>) -> idazmahai_core::Meta {
    MetaRow { id, created_at: c, updated_at: u, archived_at: a, trashed_at: t }.into_meta()
}

// ───────────── join tables ─────────────

join_table!(
    ins_inst_locs,
    del_inst_locs,
    sel_inst_locs,
    "INSERT INTO finance_institute_locations (owner_id, target_id, position) VALUES (?, ?, ?)",
    "DELETE FROM finance_institute_locations WHERE owner_id = ?",
    r#"SELECT target_id as "t: uuid::Uuid" FROM finance_institute_locations WHERE owner_id = ? ORDER BY position"#
);
join_table!(
    ins_inst_res,
    del_inst_res,
    sel_inst_res,
    "INSERT INTO finance_institute_resources (owner_id, target_id, position) VALUES (?, ?, ?)",
    "DELETE FROM finance_institute_resources WHERE owner_id = ?",
    r#"SELECT target_id as "t: uuid::Uuid" FROM finance_institute_resources WHERE owner_id = ? ORDER BY position"#
);
join_table!(
    ins_inst_tags,
    del_inst_tags,
    sel_inst_tags,
    "INSERT INTO finance_institute_tags (owner_id, target_id, position) VALUES (?, ?, ?)",
    "DELETE FROM finance_institute_tags WHERE owner_id = ?",
    r#"SELECT target_id as "t: uuid::Uuid" FROM finance_institute_tags WHERE owner_id = ? ORDER BY position"#
);
join_table!(
    ins_acc_open,
    del_acc_open,
    sel_acc_open,
    "INSERT INTO finance_account_opening_transactions (owner_id, target_id, position) VALUES (?, ?, ?)",
    "DELETE FROM finance_account_opening_transactions WHERE owner_id = ?",
    r#"SELECT target_id as "t: uuid::Uuid" FROM finance_account_opening_transactions WHERE owner_id = ? ORDER BY position"#
);
join_table!(
    ins_acc_res,
    del_acc_res,
    sel_acc_res,
    "INSERT INTO finance_account_resources (owner_id, target_id, position) VALUES (?, ?, ?)",
    "DELETE FROM finance_account_resources WHERE owner_id = ?",
    r#"SELECT target_id as "t: uuid::Uuid" FROM finance_account_resources WHERE owner_id = ? ORDER BY position"#
);
join_table!(
    ins_acc_tags,
    del_acc_tags,
    sel_acc_tags,
    "INSERT INTO finance_account_tags (owner_id, target_id, position) VALUES (?, ?, ?)",
    "DELETE FROM finance_account_tags WHERE owner_id = ?",
    r#"SELECT target_id as "t: uuid::Uuid" FROM finance_account_tags WHERE owner_id = ? ORDER BY position"#
);
join_table!(
    ins_tx_tags,
    del_tx_tags,
    sel_tx_tags,
    "INSERT INTO finance_transaction_tags (owner_id, target_id, position) VALUES (?, ?, ?)",
    "DELETE FROM finance_transaction_tags WHERE owner_id = ?",
    r#"SELECT target_id as "t: uuid::Uuid" FROM finance_transaction_tags WHERE owner_id = ? ORDER BY position"#
);
join_table!(
    ins_bud_tags,
    del_bud_tags,
    sel_bud_tags,
    "INSERT INTO finance_budget_tags (owner_id, target_id, position) VALUES (?, ?, ?)",
    "DELETE FROM finance_budget_tags WHERE owner_id = ?",
    r#"SELECT target_id as "t: uuid::Uuid" FROM finance_budget_tags WHERE owner_id = ? ORDER BY position"#
);
join_table!(
    ins_sub_contacts,
    del_sub_contacts,
    sel_sub_contacts,
    "INSERT INTO subscription_contacts (owner_id, target_id, position) VALUES (?, ?, ?)",
    "DELETE FROM subscription_contacts WHERE owner_id = ?",
    r#"SELECT target_id as "t: uuid::Uuid" FROM subscription_contacts WHERE owner_id = ? ORDER BY position"#
);
join_table!(
    ins_sub_res,
    del_sub_res,
    sel_sub_res,
    "INSERT INTO subscription_resources (owner_id, target_id, position) VALUES (?, ?, ?)",
    "DELETE FROM subscription_resources WHERE owner_id = ?",
    r#"SELECT target_id as "t: uuid::Uuid" FROM subscription_resources WHERE owner_id = ? ORDER BY position"#
);
join_table!(
    ins_sub_tags,
    del_sub_tags,
    sel_sub_tags,
    "INSERT INTO subscription_tags (owner_id, target_id, position) VALUES (?, ?, ?)",
    "DELETE FROM subscription_tags WHERE owner_id = ?",
    r#"SELECT target_id as "t: uuid::Uuid" FROM subscription_tags WHERE owner_id = ? ORDER BY position"#
);

// ───────────── FinanceInstitute ─────────────

impl Repo for FinanceInstitute {
    const TABLE: &'static str = "finance_institutes";
    const TYPED_API: Option<&'static str> = Some("create_institute / save_institute");

    async fn insert(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, c, u, a, t) = meta_cols(&v.meta);
        let (title, ty, rn) = (v.title.as_str(), v.institute_type.as_str(), v.routing_no.as_ref().map(|r| r.as_str()));
        sqlx::query!(
            "INSERT INTO finance_institutes (id, created_at, updated_at, archived_at, trashed_at, title, institute_type, routing_no)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
            id, c, u, a, t, title, ty, rn
        )
        .execute(tx.conn())
        .await?;
        let conn = tx.conn();
        ins_inst_locs(conn, v.meta.id, &ids(&v.locations)).await?;
        ins_inst_res(conn, v.meta.id, &ids(&v.resources)).await?;
        ins_inst_tags(conn, v.meta.id, &ids(&v.tags)).await
    }

    async fn update(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, _, u, a, t) = meta_cols(&v.meta);
        let (title, ty, rn) = (v.title.as_str(), v.institute_type.as_str(), v.routing_no.as_ref().map(|r| r.as_str()));
        sqlx::query!(
            "UPDATE finance_institutes SET updated_at = ?, archived_at = ?, trashed_at = ?, title = ?, institute_type = ?,
               routing_no = ? WHERE id = ?",
            u, a, t, title, ty, rn, id
        )
        .execute(tx.conn())
        .await?;
        let conn = tx.conn();
        del_inst_locs(conn, v.meta.id).await?;
        del_inst_res(conn, v.meta.id).await?;
        del_inst_tags(conn, v.meta.id).await?;
        ins_inst_locs(conn, v.meta.id, &ids(&v.locations)).await?;
        ins_inst_res(conn, v.meta.id, &ids(&v.resources)).await?;
        ins_inst_tags(conn, v.meta.id, &ids(&v.tags)).await
    }

    async fn get(conn: &mut SqliteConnection, id: Id) -> StoreResult<Option<Self>> {
        const T: &str = "finance_institutes";
        let Some(r) = sqlx::query!(
            r#"SELECT id as "id: uuid::Uuid", created_at, updated_at, archived_at, trashed_at, title, institute_type, routing_no
               FROM finance_institutes WHERE id = ?"#,
            id.0
        )
        .fetch_optional(&mut *conn)
        .await?
        else {
            return Ok(None);
        };
        Ok(Some(FinanceInstitute {
            meta: meta_row(r.id, r.created_at, r.updated_at, r.archived_at, r.trashed_at),
            title: nes(T, r.title)?,
            institute_type: parse(T, FinanceInstituteType::parse(&r.institute_type))?,
            routing_no: r.routing_no.map(|x| parse(T, RoutingNumber::parse(x))).transpose()?,
            locations: refs(sel_inst_locs(conn, id).await?),
            resources: refs(sel_inst_res(conn, id).await?),
            tags: refs(sel_inst_tags(conn, id).await?),
        }))
    }
}

// ───────────── FinanceAccount ─────────────

impl Repo for FinanceAccount {
    const TABLE: &'static str = "finance_accounts";
    const TYPED_API: Option<&'static str> = Some("create_account / save_account");

    async fn insert(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, c, u, a, t) = meta_cols(&v.meta);
        let inst = v.institute_id.map(|r| r.id.0);
        let (ty, title, desc) = (v.account_type.as_str(), v.title.as_str(), v.description.as_str());
        let last4 = v.account_no_last4.as_ref().map(|x| x.as_str());
        let cur = v.currency.code();
        let rate = v.interest_rate.map(|p| p.value().to_string());
        let review = v.review_date.to_string();
        let lr = v.last_reviewed_at.map(to_micros);
        sqlx::query!(
            "INSERT INTO finance_accounts (id, created_at, updated_at, archived_at, trashed_at, institute_id, account_type, title,
               description, account_no_last4, currency, interest_rate, review_date, last_reviewed_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            id, c, u, a, t, inst, ty, title, desc, last4, cur, rate, review, lr
        )
        .execute(tx.conn())
        .await?;
        let conn = tx.conn();
        ins_acc_open(conn, v.meta.id, &ids(&v.opening_transaction_ids)).await?;
        ins_acc_res(conn, v.meta.id, &ids(&v.resources)).await?;
        ins_acc_tags(conn, v.meta.id, &ids(&v.tags)).await
    }

    async fn update(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, _, u, a, t) = meta_cols(&v.meta);
        let inst = v.institute_id.map(|r| r.id.0);
        let (ty, title, desc) = (v.account_type.as_str(), v.title.as_str(), v.description.as_str());
        let last4 = v.account_no_last4.as_ref().map(|x| x.as_str());
        let cur = v.currency.code();
        let rate = v.interest_rate.map(|p| p.value().to_string());
        let review = v.review_date.to_string();
        let lr = v.last_reviewed_at.map(to_micros);
        sqlx::query!(
            "UPDATE finance_accounts SET updated_at = ?, archived_at = ?, trashed_at = ?, institute_id = ?, account_type = ?,
               title = ?, description = ?, account_no_last4 = ?, currency = ?, interest_rate = ?, review_date = ?,
               last_reviewed_at = ? WHERE id = ?",
            u, a, t, inst, ty, title, desc, last4, cur, rate, review, lr, id
        )
        .execute(tx.conn())
        .await?;
        let conn = tx.conn();
        del_acc_open(conn, v.meta.id).await?;
        del_acc_res(conn, v.meta.id).await?;
        del_acc_tags(conn, v.meta.id).await?;
        ins_acc_open(conn, v.meta.id, &ids(&v.opening_transaction_ids)).await?;
        ins_acc_res(conn, v.meta.id, &ids(&v.resources)).await?;
        ins_acc_tags(conn, v.meta.id, &ids(&v.tags)).await
    }

    async fn get(conn: &mut SqliteConnection, id: Id) -> StoreResult<Option<Self>> {
        const T: &str = "finance_accounts";
        let Some(r) = sqlx::query!(
            r#"SELECT id as "id: uuid::Uuid", created_at, updated_at, archived_at, trashed_at,
                 institute_id as "institute_id: uuid::Uuid", account_type, title, description, account_no_last4, currency,
                 interest_rate, review_date, last_reviewed_at
               FROM finance_accounts WHERE id = ?"#,
            id.0
        )
        .fetch_optional(&mut *conn)
        .await?
        else {
            return Ok(None);
        };
        Ok(Some(FinanceAccount {
            meta: meta_row(r.id, r.created_at, r.updated_at, r.archived_at, r.trashed_at),
            institute_id: r.institute_id.map(|u| Ref::new(Id(u))),
            account_type: parse(T, FinanceAccountType::parse(&r.account_type))?,
            title: nes(T, r.title)?,
            description: nes(T, r.description)?,
            account_no_last4: r.account_no_last4.map(|x| parse(T, Last4::parse(x))).transpose()?,
            currency: parse(T, parse_currency(&r.currency))?,
            interest_rate: r.interest_rate.map(|x| parse(T, Percent::parse(&x))).transpose()?,
            opening_transaction_ids: refs(sel_acc_open(conn, id).await?),
            review_date: parse(T, r.review_date.parse())?,
            last_reviewed_at: r.last_reviewed_at.map(from_micros),
            resources: refs(sel_acc_res(conn, id).await?),
            tags: refs(sel_acc_tags(conn, id).await?),
        }))
    }
}

// ───────────── FinanceTransaction ─────────────

impl Repo for FinanceTransactionData {
    const TABLE: &'static str = "finance_transactions";
    const TYPED_API: Option<&'static str> = Some("create_transaction / save_transaction");

    async fn insert(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, c, u, a, t) = meta_cols(&v.meta);
        let (amt, cur) = money_cols(&v.money);
        let (amt_to, cur_to) = v.money_to.as_ref().map(money_cols).unzip();
        let (ty, st, desc) = (v.transaction_type.as_str(), v.status.as_str(), v.description.as_str());
        let (from, to) = (v.account_from.map(|r| r.id.0), v.account_to.map(|r| r.id.0));
        let (bud, sub, rev) =
            (v.budget_id.map(|r| r.id.0), v.subscription_id.map(|r| r.id.0), v.reverses.map(|r| r.id.0));
        let (planned, completed) = (fmt_datetime(v.planned_for), v.completed_at.map(fmt_datetime));
        let (canc, tz) = (v.cancelled_at.map(to_micros), v.tz.as_str());
        sqlx::query!(
            "INSERT INTO finance_transactions (id, created_at, updated_at, archived_at, trashed_at, transaction_type, status,
               amount, currency, amount_to, currency_to, description, account_from, account_to, budget_id, subscription_id,
               reverses, planned_for, completed_at, cancelled_at, tz)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            id, c, u, a, t, ty, st, amt, cur, amt_to, cur_to, desc, from, to, bud, sub, rev, planned, completed, canc, tz
        )
        .execute(tx.conn())
        .await?;
        ins_tx_tags(tx.conn(), v.meta.id, &ids(&v.tags)).await?;
        crate::recurrence::write_tx_link(tx.conn(), v.meta.id, &v.series).await
    }

    async fn update(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, _, u, a, t) = meta_cols(&v.meta);
        let (amt, cur) = money_cols(&v.money);
        let (amt_to, cur_to) = v.money_to.as_ref().map(money_cols).unzip();
        let (ty, st, desc) = (v.transaction_type.as_str(), v.status.as_str(), v.description.as_str());
        let (from, to) = (v.account_from.map(|r| r.id.0), v.account_to.map(|r| r.id.0));
        let (bud, sub, rev) =
            (v.budget_id.map(|r| r.id.0), v.subscription_id.map(|r| r.id.0), v.reverses.map(|r| r.id.0));
        let (planned, completed) = (fmt_datetime(v.planned_for), v.completed_at.map(fmt_datetime));
        let (canc, tz) = (v.cancelled_at.map(to_micros), v.tz.as_str());
        sqlx::query!(
            "UPDATE finance_transactions SET updated_at = ?, archived_at = ?, trashed_at = ?, transaction_type = ?, status = ?,
               amount = ?, currency = ?, amount_to = ?, currency_to = ?, description = ?, account_from = ?, account_to = ?,
               budget_id = ?, subscription_id = ?, reverses = ?, planned_for = ?, completed_at = ?, cancelled_at = ?, tz = ?
             WHERE id = ?",
            u, a, t, ty, st, amt, cur, amt_to, cur_to, desc, from, to, bud, sub, rev, planned, completed, canc, tz, id
        )
        .execute(tx.conn())
        .await?;
        del_tx_tags(tx.conn(), v.meta.id).await?;
        ins_tx_tags(tx.conn(), v.meta.id, &ids(&v.tags)).await?;
        crate::recurrence::write_tx_link(tx.conn(), v.meta.id, &v.series).await
    }

    async fn get(conn: &mut SqliteConnection, id: Id) -> StoreResult<Option<Self>> {
        const T: &str = "finance_transactions";
        let Some(r) = sqlx::query!(
            r#"SELECT id as "id: uuid::Uuid", created_at, updated_at, archived_at, trashed_at, transaction_type, status,
                 amount, currency, amount_to, currency_to, description,
                 account_from as "account_from: uuid::Uuid", account_to as "account_to: uuid::Uuid",
                 budget_id as "budget_id: uuid::Uuid", subscription_id as "subscription_id: uuid::Uuid",
                 reverses as "reverses: uuid::Uuid", planned_for, completed_at, cancelled_at, tz
               FROM finance_transactions WHERE id = ?"#,
            id.0
        )
        .fetch_optional(&mut *conn)
        .await?
        else {
            return Ok(None);
        };
        let money_to = match (r.amount_to, r.currency_to) {
            (Some(a), Some(c)) => Some(money(T, &a, &c)?),
            _ => None,
        };
        Ok(Some(FinanceTransactionData {
            meta: meta_row(r.id, r.created_at, r.updated_at, r.archived_at, r.trashed_at),
            transaction_type: parse(T, FinanceTransactionType::parse(&r.transaction_type))?,
            status: parse(T, FinanceTransactionStatus::parse(&r.status))?,
            money: money(T, &r.amount, &r.currency)?,
            money_to,
            description: nes(T, r.description)?,
            account_from: r.account_from.map(|u| Ref::new(Id(u))),
            account_to: r.account_to.map(|u| Ref::new(Id(u))),
            budget_id: r.budget_id.map(|u| Ref::new(Id(u))),
            subscription_id: r.subscription_id.map(|u| Ref::new(Id(u))),
            reverses: r.reverses.map(|u| Ref::new(Id(u))),
            planned_for: parse(T, parse_datetime(&r.planned_for))?,
            completed_at: r.completed_at.map(|x| parse(T, parse_datetime(&x))).transpose()?,
            cancelled_at: r.cancelled_at.map(from_micros),
            tz: parse(T, TzName::parse(&r.tz))?,
            tags: refs(sel_tx_tags(conn, id).await?),
            series: crate::recurrence::read_tx_link(conn, "finance_transactions", id).await?,
        }))
    }
}

// ───────────── FinanceBudget ─────────────

impl Repo for FinanceBudget {
    const TABLE: &'static str = "finance_budgets";
    const TYPED_API: Option<&'static str> = Some("create_budget / save_budget");

    async fn insert(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, c, u, a, t) = meta_cols(&v.meta);
        let (amt, cur) = money_cols(&v.money);
        let (title, desc) = (v.title.as_str(), v.description.as_str());
        let (start, end, roll, into) =
            (v.start.to_string(), v.end.to_string(), v.rollover_unused, v.rolls_into.map(|r| r.id.0));
        sqlx::query!(
            r#"INSERT INTO finance_budgets (id, created_at, updated_at, archived_at, trashed_at, title, description, amount,
                 currency, start, "end", rollover_unused, rolls_into)
               VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"#,
            id, c, u, a, t, title, desc, amt, cur, start, end, roll, into
        )
        .execute(tx.conn())
        .await?;
        ins_bud_tags(tx.conn(), v.meta.id, &ids(&v.tags)).await?;
        crate::recurrence::write_budget_link(tx.conn(), v.meta.id, &v.series).await
    }

    async fn update(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, _, u, a, t) = meta_cols(&v.meta);
        let (amt, cur) = money_cols(&v.money);
        let (title, desc) = (v.title.as_str(), v.description.as_str());
        let (start, end, roll, into) =
            (v.start.to_string(), v.end.to_string(), v.rollover_unused, v.rolls_into.map(|r| r.id.0));
        sqlx::query!(
            r#"UPDATE finance_budgets SET updated_at = ?, archived_at = ?, trashed_at = ?, title = ?, description = ?, amount = ?,
                 currency = ?, start = ?, "end" = ?, rollover_unused = ?, rolls_into = ? WHERE id = ?"#,
            u, a, t, title, desc, amt, cur, start, end, roll, into, id
        )
        .execute(tx.conn())
        .await?;
        del_bud_tags(tx.conn(), v.meta.id).await?;
        ins_bud_tags(tx.conn(), v.meta.id, &ids(&v.tags)).await?;
        crate::recurrence::write_budget_link(tx.conn(), v.meta.id, &v.series).await
    }

    async fn get(conn: &mut SqliteConnection, id: Id) -> StoreResult<Option<Self>> {
        const T: &str = "finance_budgets";
        let Some(r) = sqlx::query!(
            r#"SELECT id as "id: uuid::Uuid", created_at, updated_at, archived_at, trashed_at, title, description, amount, currency,
                 start, "end" as end_, rollover_unused as "rollover_unused: bool", rolls_into as "rolls_into: uuid::Uuid"
               FROM finance_budgets WHERE id = ?"#,
            id.0
        )
        .fetch_optional(&mut *conn)
        .await?
        else {
            return Ok(None);
        };
        Ok(Some(FinanceBudget {
            meta: meta_row(r.id, r.created_at, r.updated_at, r.archived_at, r.trashed_at),
            title: nes(T, r.title)?,
            description: nes(T, r.description)?,
            money: money(T, &r.amount, &r.currency)?,
            start: parse(T, r.start.parse())?,
            end: parse(T, r.end_.parse())?,
            rollover_unused: r.rollover_unused,
            rolls_into: r.rolls_into.map(|u| Ref::new(Id(u))),
            tags: refs(sel_bud_tags(conn, id).await?),
            series: crate::recurrence::read_budget_link(conn, "finance_budgets", id).await?,
        }))
    }
}

// ───────────── Subscription ─────────────

impl Repo for SubscriptionData {
    const TABLE: &'static str = "subscriptions";
    const TYPED_API: Option<&'static str> = Some("create_subscription / save_subscription");

    async fn insert(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, c, u, a, t) = meta_cols(&v.meta);
        let (amt, cur) = money_cols(&v.money);
        let (acc, bud, st) = (v.account_id.id.0, v.budget_id.map(|r| r.id.0), v.status.as_str());
        let (title, desc) = (v.title.as_str(), v.description.as_str());
        let (so, te, nb) =
            (v.started_on.to_string(), v.trial_end_date.map(|d| d.to_string()), v.next_billing_date.to_string());
        let (ar, pa, ca) = (v.auto_renew, v.paused_at.map(to_micros), v.cancelled_at.map(to_micros));
        sqlx::query!(
            "INSERT INTO subscriptions (id, created_at, updated_at, archived_at, trashed_at, account_id, budget_id, status, title,
               description, amount, currency, started_on, trial_end_date, next_billing_date, auto_renew, paused_at, cancelled_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            id, c, u, a, t, acc, bud, st, title, desc, amt, cur, so, te, nb, ar, pa, ca
        )
        .execute(tx.conn())
        .await?;
        let conn = tx.conn();
        ins_sub_contacts(conn, v.meta.id, &ids(&v.contacts)).await?;
        ins_sub_res(conn, v.meta.id, &ids(&v.resources)).await?;
        ins_sub_tags(conn, v.meta.id, &ids(&v.tags)).await
    }

    async fn update(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, _, u, a, t) = meta_cols(&v.meta);
        let (amt, cur) = money_cols(&v.money);
        let (acc, bud, st) = (v.account_id.id.0, v.budget_id.map(|r| r.id.0), v.status.as_str());
        let (title, desc) = (v.title.as_str(), v.description.as_str());
        let (so, te, nb) =
            (v.started_on.to_string(), v.trial_end_date.map(|d| d.to_string()), v.next_billing_date.to_string());
        let (ar, pa, ca) = (v.auto_renew, v.paused_at.map(to_micros), v.cancelled_at.map(to_micros));
        sqlx::query!(
            "UPDATE subscriptions SET updated_at = ?, archived_at = ?, trashed_at = ?, account_id = ?, budget_id = ?, status = ?,
               title = ?, description = ?, amount = ?, currency = ?, started_on = ?, trial_end_date = ?, next_billing_date = ?,
               auto_renew = ?, paused_at = ?, cancelled_at = ? WHERE id = ?",
            u, a, t, acc, bud, st, title, desc, amt, cur, so, te, nb, ar, pa, ca, id
        )
        .execute(tx.conn())
        .await?;
        let conn = tx.conn();
        del_sub_contacts(conn, v.meta.id).await?;
        del_sub_res(conn, v.meta.id).await?;
        del_sub_tags(conn, v.meta.id).await?;
        ins_sub_contacts(conn, v.meta.id, &ids(&v.contacts)).await?;
        ins_sub_res(conn, v.meta.id, &ids(&v.resources)).await?;
        ins_sub_tags(conn, v.meta.id, &ids(&v.tags)).await
    }

    async fn get(conn: &mut SqliteConnection, id: Id) -> StoreResult<Option<Self>> {
        const T: &str = "subscriptions";
        let Some(r) = sqlx::query!(
            r#"SELECT id as "id: uuid::Uuid", created_at, updated_at, archived_at, trashed_at, account_id as "account_id: uuid::Uuid",
                 budget_id as "budget_id: uuid::Uuid", status, title, description, amount, currency, started_on, trial_end_date,
                 next_billing_date, auto_renew as "auto_renew: bool", paused_at, cancelled_at
               FROM subscriptions WHERE id = ?"#,
            id.0
        )
        .fetch_optional(&mut *conn)
        .await?
        else {
            return Ok(None);
        };
        Ok(Some(SubscriptionData {
            meta: meta_row(r.id, r.created_at, r.updated_at, r.archived_at, r.trashed_at),
            account_id: Ref::new(Id(r.account_id)),
            budget_id: r.budget_id.map(|u| Ref::new(Id(u))),
            status: parse(T, SubscriptionStatus::parse(&r.status))?,
            title: nes(T, r.title)?,
            description: nes(T, r.description)?,
            money: money(T, &r.amount, &r.currency)?,
            started_on: parse(T, r.started_on.parse())?,
            trial_end_date: r.trial_end_date.map(|x| parse(T, x.parse())).transpose()?,
            next_billing_date: parse(T, r.next_billing_date.parse())?,
            auto_renew: r.auto_renew,
            paused_at: r.paused_at.map(from_micros),
            cancelled_at: r.cancelled_at.map(from_micros),
            contacts: refs(sel_sub_contacts(conn, id).await?),
            resources: refs(sel_sub_res(conn, id).await?),
            tags: refs(sel_sub_tags(conn, id).await?),
        }))
    }
}

// ───────────── operations with cross-record rules ─────────────

/// A domain rule violation as a `StoreError`.
fn rule(r: &'static str, m: impl Into<String>) -> StoreError {
    DomainError::rule(r, m).into()
}

impl<'s> WriteTx<'s> {
    /// Loads a record of any lifecycle state, or `NotFound`.
    async fn need<T: Repo>(&mut self, id: Id) -> StoreResult<T> {
        T::get(self.conn(), id).await?.ok_or(StoreError::NotFound { record_type: T::RECORD_TYPE, id })
    }

    /// Requires an Active record (L4-style guard) under `rule_id`.
    async fn active<T: Repo>(&mut self, rule_id: &'static str, id: Id) -> StoreResult<T> {
        let v: T = self.need(id).await.map_err(|_| rule(rule_id, format!("{} {id} not found", T::RECORD_TYPE)))?;
        if !v.meta().is_active() {
            return Err(rule(rule_id, format!("{} {id} is archived or trashed", T::RECORD_TYPE)));
        }
        Ok(v)
    }

    /// **L4** for tags, resources, locations and contacts.
    async fn l4_common(
        &mut self,
        tags: Vec<Id>,
        resources: Vec<Id>,
        locations: Vec<Id>,
        contacts: Vec<Id>,
    ) -> StoreResult<()> {
        for id in tags {
            self.ensure_ref_active::<Tag>("L4", id).await?;
        }
        for id in resources {
            self.ensure_ref_active::<Resource>("L4", id).await?;
        }
        for id in locations {
            self.ensure_ref_active::<Location>("L4", id).await?;
        }
        for id in contacts {
            self.ensure_ref_active::<Contact>("L4", id).await?;
        }
        Ok(())
    }

    // Institutes

    /// Saves a new institute (**L4** on tags, resources, locations) and logs `create`.
    pub async fn create_institute(&mut self, v: &FinanceInstitute) -> StoreResult<()> {
        self.l4_common(ids(&v.tags), ids(&v.resources), ids(&v.locations), vec![]).await?;
        self.create_raw(v).await
    }
    /// Saves an edited institute (**L4** on newly added refs) and logs `action`.
    pub async fn save_institute(
        &mut self,
        action: &str,
        b: &FinanceInstitute,
        a: &FinanceInstitute,
    ) -> StoreResult<()> {
        self.l4_common(
            added(Some(&b.tags), &a.tags),
            added(Some(&b.resources), &a.resources),
            added(Some(&b.locations), &a.locations),
            vec![],
        )
        .await?;
        self.save_raw(action, b, a).await
    }

    // Accounts

    /// **FA2**: the institute, if any, is Active.
    pub async fn create_account(&mut self, v: &FinanceAccount) -> StoreResult<()> {
        if let Some(i) = v.institute_id {
            self.active::<FinanceInstitute>("FA2", i.id).await?;
        }
        if !v.opening_transaction_ids.is_empty() {
            return Err(rule("FA3", "add opening transactions after the account exists"));
        }
        self.l4_common(ids(&v.tags), ids(&v.resources), vec![], vec![]).await?;
        self.create_raw(v).await
    }

    /// **FA6** (currency), **FA3**/**FA4** (new opening transactions).
    pub async fn save_account(&mut self, action: &str, b: &FinanceAccount, a: &FinanceAccount) -> StoreResult<()> {
        if b.currency != a.currency && !self.transactions_touching(a.meta.id).await?.is_empty() {
            return Err(rule("FA6", "currency can't change once a transaction touches the account"));
        }
        self.l4_common(added(Some(&b.tags), &a.tags), added(Some(&b.resources), &a.resources), vec![], vec![]).await?;
        self.save_raw(action, b, a).await?;
        for t in added(Some(&b.opening_transaction_ids), &a.opening_transaction_ids) {
            self.check_opening(a, t).await?;
        }
        self.check_fa4(a).await
    }

    /// **FA3**: the opening transaction is Completed, touches the account, same currency.
    async fn check_opening(&mut self, acc: &FinanceAccount, tx_id: Id) -> StoreResult<()> {
        let t: FinanceTransactionData = self.need(tx_id).await?;
        let touches =
            t.account_from.map(|r| r.id) == Some(acc.meta.id) || t.account_to.map(|r| r.id) == Some(acc.meta.id);
        let ok = t.status == FinanceTransactionStatus::Completed && touches && t.money.currency() == acc.currency;
        if ok {
            Ok(())
        } else {
            Err(rule("FA3", "an opening transaction must be Completed, touch the account and match its currency"))
        }
    }

    /// **FA4**: no Completed transaction on the account is earlier than its earliest opening
    /// transaction. **FA5**: opening list empty only while there are no Completed ones.
    async fn check_fa4(&mut self, acc: &FinanceAccount) -> StoreResult<()> {
        let txs = self.transactions_touching(acc.meta.id).await?;
        let completed: Vec<&FinanceTransactionData> =
            txs.iter().filter(|t| t.status == FinanceTransactionStatus::Completed && t.meta.is_live()).collect();
        let open: HashSet<Id> = ids(&acc.opening_transaction_ids).into_iter().collect();
        if open.is_empty() {
            if completed.is_empty() {
                return Ok(());
            }
            return Err(rule("FA5", "an account with completed transactions needs an opening transaction"));
        }
        let earliest = completed.iter().filter(|t| open.contains(&t.meta.id)).filter_map(|t| t.completed_at).min();
        if let Some(e) = earliest
            && completed.iter().any(|t| !open.contains(&t.meta.id) && t.completed_at.is_some_and(|c| c < e))
        {
            return Err(rule("FA4", "a completed transaction is earlier than the account's opening transaction"));
        }
        Ok(())
    }

    /// All transactions (any state) touching `account`.
    pub async fn transactions_touching(&mut self, account: Id) -> StoreResult<Vec<FinanceTransactionData>> {
        let rows = sqlx::query_scalar!(
            r#"SELECT id as "id: uuid::Uuid" FROM finance_transactions WHERE account_from = ? OR account_to = ? ORDER BY id"#,
            account.0,
            account.0
        )
        .fetch_all(self.conn())
        .await?;
        let mut out = vec![];
        for r in rows {
            out.push(self.need::<FinanceTransactionData>(Id(r)).await?);
        }
        Ok(out)
    }

    /// Balance from Live, Completed transactions (reversals subtract).
    pub async fn account_balance(&mut self, account: Id) -> StoreResult<Money> {
        let acc: FinanceAccount = self.need(account).await?;
        let txs = self.transactions_touching(account).await?;
        Ok(balance(account, acc.currency, txs.iter()))
    }

    // Transactions

    /// FT3, FT6 (accounts Active), FT7, FT8, L4 — on create and whenever relevant fields change.
    async fn check_transaction(
        &mut self,
        before: Option<&FinanceTransactionData>,
        t: &FinanceTransactionData,
    ) -> StoreResult<()> {
        let accounts_changed = before.is_none_or(|b| {
            b.account_from != t.account_from
                || b.account_to != t.account_to
                || b.money != t.money
                || b.money_to != t.money_to
        });
        let reinstated_or_completed =
            before.is_some_and(|b| b.status != t.status && t.status != FinanceTransactionStatus::Cancelled);
        let mut from_cur = None;
        let mut to_cur = None;
        if accounts_changed || reinstated_or_completed {
            if let Some(f) = t.account_from {
                from_cur = Some(self.active::<FinanceAccount>("FT6", f.id).await?.currency);
            }
            if let Some(x) = t.account_to {
                to_cur = Some(self.active::<FinanceAccount>("FT6", x.id).await?.currency);
            }
            check_currencies(t, from_cur, to_cur)?;
        }
        if let Some(b) = t.budget_id
            && before.is_none_or(|x| {
                x.budget_id != t.budget_id || x.effective_date() != t.effective_date() || x.money != t.money
            })
        {
            let bud: FinanceBudget = self.need(b.id).await?;
            if bud.money.currency() != t.money.currency() || !bud.covers(t.effective_date().date()) {
                return Err(rule("FT8", "the budget's currency and period must cover the transaction"));
            }
        }
        if let Some(r) = t.reverses
            && before.is_none_or(|b| b.reverses != t.reverses)
        {
            let orig: FinanceTransactionData = self.need(r.id).await?;
            check_reversal(t, &orig)?;
        }
        if let Some(s) = t.subscription_id
            && before.is_none_or(|b| b.subscription_id != t.subscription_id)
        {
            self.ensure_ref_active::<SubscriptionData>("L4", s.id).await?;
        }
        for id in added(before.map(|b| b.tags.as_slice()), &t.tags) {
            self.ensure_ref_active::<Tag>("L4", id).await?;
        }
        Ok(())
    }

    /// When a transaction becomes Completed: the account's first Completed transaction
    /// becomes its opening transaction (**FA5**); otherwise **FA4** must still hold.
    async fn after_completion(&mut self, t: &FinanceTransactionData) -> StoreResult<()> {
        for acc_id in [t.account_from, t.account_to].into_iter().flatten().map(|r| r.id) {
            let acc: FinanceAccount = self.need(acc_id).await?;
            if acc.opening_transaction_ids.is_empty() {
                let clock = self.store.clock.clone();
                let mut after = acc.clone();
                after.opening_transaction_ids.push(Ref::new(t.meta.id));
                after.meta.touch(&*clock);
                self.save_raw("add_opening_transaction", &acc, &after).await?;
            } else {
                self.check_fa4(&acc).await?;
            }
        }
        Ok(())
    }

    /// Saves a new transaction (FT3, FT6, FT7, FT8, L4). If it is Completed, the account's first Completed transaction becomes its opening transaction (**FA5**), otherwise **FA4** is re-checked.
    pub async fn create_transaction(&mut self, t: &FinanceTransactionData) -> StoreResult<()> {
        self.check_transaction(None, t).await?;
        self.create_raw(t).await?;
        if t.status == FinanceTransactionStatus::Completed {
            self.after_completion(t).await?;
        }
        Ok(())
    }

    /// Saves an edited or transitioned transaction, re-running the checks of [`WriteTx::create_transaction`] for the fields that changed; completion triggers the same **FA4**/**FA5** handling.
    pub async fn save_transaction(
        &mut self,
        action: &str,
        b: &FinanceTransactionData,
        a: &FinanceTransactionData,
    ) -> StoreResult<()> {
        let edited = crate::recurrence::detach_if_edited(
            b,
            a,
            a.series,
            &["money", "money_to", "description", "planned_for", "tags"],
            |x, l| x.series = Some(l),
        );
        let a = edited.as_ref().unwrap_or(a);
        self.check_transaction(Some(b), a).await?;
        self.save_raw(action, b, a).await?;
        if b.status != FinanceTransactionStatus::Completed && a.status == FinanceTransactionStatus::Completed {
            self.after_completion(a).await?;
        }
        Ok(())
    }

    /// **FT10**: a Completed transaction can't be trashed while a reversal or an account's
    /// opening list refers to it.
    pub async fn trash_transaction(&mut self, id: Id) -> StoreResult<FinanceTransactionData> {
        self.trash::<FinanceTransactionData>(id).await.map_err(|e| ft10(e, "trash"))
    }
    /// **FT10** for purge.
    pub async fn purge_transaction(&mut self, id: Id) -> StoreResult<()> {
        self.purge::<FinanceTransactionData>(id).await.map_err(|e| ft10(e, "purge"))
    }

    // Budgets

    /// FB2 (target rules), FB3 (no cycles), FB4 (period covers linked transactions),
    /// FB5 (currency fixed once transactions are linked), L4.
    async fn check_budget(&mut self, before: Option<&FinanceBudget>, v: &FinanceBudget) -> StoreResult<()> {
        if let Some(next) = v.rolls_into
            && before.is_none_or(|b| {
                b.rolls_into != v.rolls_into || b.end != v.end || b.money.currency() != v.money.currency()
            })
        {
            let n: FinanceBudget = self.active("L4", next.id).await?;
            v.check_rolls_into(&n)?;
            // walk the chain from `next`; reaching `v` again is a cycle
            let mut cur = n.rolls_into;
            let mut seen = HashSet::from([v.meta.id, n.meta.id]);
            while let Some(r) = cur {
                if !seen.insert(r.id) {
                    return Err(rule("FB3", "the rollover chain would form a cycle"));
                }
                cur = self.need::<FinanceBudget>(r.id).await?.rolls_into;
            }
        }
        if let Some(b) = before {
            let linked = self.budget_transactions(v.meta.id).await?;
            if (b.start != v.start || b.end != v.end) && linked.iter().any(|t| !v.covers(t.effective_date().date())) {
                return Err(rule("FB4", "linked transactions must stay inside the budget period"));
            }
            if b.money.currency() != v.money.currency() && !linked.is_empty() {
                return Err(rule("FB5", "currency can't change once transactions are linked"));
            }
        }
        for id in added(before.map(|b| b.tags.as_slice()), &v.tags) {
            self.ensure_ref_active::<Tag>("L4", id).await?;
        }
        Ok(())
    }

    /// All transactions (any state, Live or Trashed) linked to `budget`.
    pub async fn budget_transactions(&mut self, budget: Id) -> StoreResult<Vec<FinanceTransactionData>> {
        let rows = sqlx::query_scalar!(
            r#"SELECT id as "id: uuid::Uuid" FROM finance_transactions WHERE budget_id = ?"#,
            budget.0
        )
        .fetch_all(self.conn())
        .await?;
        let mut out = vec![];
        for r in rows {
            out.push(self.need(Id(r)).await?);
        }
        Ok(out)
    }

    /// Σ Live, Completed expenses of the budget, net of reversals.
    pub async fn budget_spent(&mut self, budget: Id) -> StoreResult<Money> {
        let b: FinanceBudget = self.need(budget).await?;
        let mut total = Decimal::ZERO;
        for t in self.budget_transactions(budget).await? {
            if t.status == FinanceTransactionStatus::Completed && t.meta.is_live() {
                let sign = if t.reverses.is_some() { -Decimal::ONE } else { Decimal::ONE };
                total += sign * t.money.amount();
            }
        }
        Ok(Money::new(total, b.money.currency())?)
    }

    /// Saves a new budget (FB2, FB3, L4) and logs `create`.
    pub async fn create_budget(&mut self, v: &FinanceBudget) -> StoreResult<()> {
        self.check_budget(None, v).await?;
        self.create_raw(v).await
    }
    /// Saves an edited budget (FB2–FB5, L4) and logs `action`.
    pub async fn save_budget(&mut self, action: &str, b: &FinanceBudget, a: &FinanceBudget) -> StoreResult<()> {
        let edited = crate::recurrence::detach_if_edited(
            b,
            a,
            a.series,
            &["title", "description", "money", "start", "end", "tags"],
            |x, l| x.series = Some(l),
        );
        let a = edited.as_ref().unwrap_or(a);
        self.check_budget(Some(b), a).await?;
        self.save_raw(action, b, a).await
    }

    // Subscriptions

    /// **SU3** currency matches the account; **SU5** account Active on create and on
    /// reactivate; L4 on new refs.
    async fn check_subscription(&mut self, before: Option<&SubscriptionData>, v: &SubscriptionData) -> StoreResult<()> {
        let reactivated = before
            .is_some_and(|b| b.status == SubscriptionStatus::Cancelled && v.status != SubscriptionStatus::Cancelled);
        if before.is_none() || reactivated || before.is_some_and(|b| b.account_id != v.account_id) {
            let acc: FinanceAccount = self.active("SU5", v.account_id.id).await?;
            if acc.currency != v.money.currency() {
                return Err(rule("SU3", "subscription currency must match the account"));
            }
        } else if before.is_some_and(|b| b.money.currency() != v.money.currency()) {
            let acc: FinanceAccount = self.need(v.account_id.id).await?;
            if acc.currency != v.money.currency() {
                return Err(rule("SU3", "subscription currency must match the account"));
            }
        }
        if let Some(bud) = v.budget_id
            && before.is_none_or(|b| b.budget_id != v.budget_id)
        {
            self.ensure_ref_active::<FinanceBudget>("L4", bud.id).await?;
        }
        let (bt, br, bc) = (
            before.map(|b| b.tags.as_slice()),
            before.map(|b| b.resources.as_slice()),
            before.map(|b| b.contacts.as_slice()),
        );
        self.l4_common(added(bt, &v.tags), added(br, &v.resources), vec![], added(bc, &v.contacts)).await
    }

    /// Saves a new subscription: account Active (**SU5**) with the same currency (**SU3**); **L4** on refs.
    pub async fn create_subscription(&mut self, v: &SubscriptionData) -> StoreResult<()> {
        self.check_subscription(None, v).await?;
        self.create_raw(v).await
    }
    /// Saves an edited or transitioned subscription; re-checks **SU5**/**SU3** on reactivation or an account/currency change.
    pub async fn save_subscription(
        &mut self,
        action: &str,
        b: &SubscriptionData,
        a: &SubscriptionData,
    ) -> StoreResult<()> {
        self.check_subscription(Some(b), a).await?;
        self.save_raw(action, b, a).await
    }
}

/// Re-labels an **L5**/**L7** block on a transaction as **FT10** (a reversal or opening list refers to it).
fn ft10(e: StoreError, action: &str) -> StoreError {
    if e.has_rule("L5") || e.has_rule("L7") {
        rule(
            "FT10",
            format!("cannot {action}: a reversal or an account's opening list refers to this transaction ({e})"),
        )
    } else {
        e
    }
}
