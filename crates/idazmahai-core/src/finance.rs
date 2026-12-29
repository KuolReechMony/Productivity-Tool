//! Finance: institutes, accounts, transactions, budgets, subscriptions.
//!
//! Rules that need only one record are checked here; rules across records (FI1, FA2–FA5,
//! FA7, FT3, FT6–FT8, FT10, FB2–FB5, SU3, SU5) are checked by the store using the helper
//! functions in this module. `series` / `billing_series_id` / `review_pattern` (recurring
//! transactions, budgets and reviews) are not implemented yet; the Recurrence module
//! currently generates Tasks and Events only.
//!
//! **FT9**: a Completed transaction only offers description/tag changes and reversal:
//!
//! ```compile_fail
//! # use idazmahai_core::finance::*;
//! fn f(t: FinanceTransaction<Completed>, c: &dyn idazmahai_core::Clock, n: NewTransaction) { t.try_update(c, n); }
//! ```
//! ```compile_fail
//! # use idazmahai_core::finance::*;
//! fn f(t: FinanceTransaction<Completed>, c: &dyn idazmahai_core::Clock) { t.try_cancel(c); }
//! ```

use std::marker::PhantomData;

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::ids::{Id, Ref};
use crate::meta::{Meta, Record};
use crate::primitives::{Contact, Location, Resource, Tag, check_no_duplicate_refs};
use crate::rules::{Checks, DomainError, DomainResult};
use crate::str_enum;
use crate::tasks::TzName;
use crate::time::{Clock, Date, DateTime, Timestamp, instant};
use crate::types::{CurrencyCode, Last4, Money, NonEmptyString, Percent, RoutingNumber};

macro_rules! record {
    ($t:ty, $name:literal) => {
        impl Record for $t {
            const RECORD_TYPE: &'static str = $name;
            fn meta(&self) -> &Meta {
                &self.meta
            }
            fn meta_mut(&mut self) -> &mut Meta {
                &mut self.meta
            }
        }
    };
}

/// Runs `f` on an Active record, bumps `updated_at` and re-validates.
fn edit<T: Record>(
    mut v: T,
    clock: &dyn Clock,
    validate: impl Fn(&T, Timestamp) -> DomainResult<()>,
    f: impl FnOnce(&mut T) -> DomainResult<()>,
) -> DomainResult<T> {
    v.meta().ensure_active()?;
    f(&mut v)?;
    v.meta_mut().touch(clock);
    validate(&v, clock.now())?;
    Ok(v)
}

// ───────────────────────────── Institute ─────────────────────────────

str_enum! {
    /// Kind of financial institution.
    pub enum FinanceInstituteType {
        /// Bank.
        Bank,
        /// Credit union.
        CreditUnion,
        /// Lender (mortgage, car loan, …).
        Lender,
        /// Cryptocurrency exchange.
        CryptoExchange,
        /// Anything else.
        Other,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
/// A bank, credit union, lender or exchange. `(title)` uniqueness is store-enforced (**FI1**).
pub struct FinanceInstitute {
    /// Record header.
    pub meta: Meta,
    /// Name.
    pub title: NonEmptyString,
    /// Kind of institution.
    pub institute_type: FinanceInstituteType,
    /// Routing/sort code (validated, see [`RoutingNumber`]).
    pub routing_no: Option<RoutingNumber>,
    /// Branches (no duplicates, **TG2**).
    pub locations: Vec<Ref<Location>>,
    /// Linked resources (no duplicates, **TG2**).
    pub resources: Vec<Ref<Resource>>,
    /// Tags (no duplicates, **TG2**).
    pub tags: Vec<Ref<Tag>>,
}
record!(FinanceInstitute, "FinanceInstitute");

impl FinanceInstitute {
    /// A new institute with no locations, resources or tags.
    pub fn try_new(
        clock: &dyn Clock,
        title: NonEmptyString,
        institute_type: FinanceInstituteType,
        routing_no: Option<RoutingNumber>,
    ) -> DomainResult<Self> {
        let v = Self {
            meta: Meta::new(clock),
            title,
            institute_type,
            routing_no,
            locations: vec![],
            resources: vec![],
            tags: vec![],
        };
        v.validate(clock.now())?;
        Ok(v)
    }
    /// Single-record rules: **L1**/**L2**, **TG2**.
    pub fn validate(&self, now: Timestamp) -> DomainResult<()> {
        let mut c = Checks::new();
        c.extend(self.meta.validate(now));
        c.extend(check_no_duplicate_refs("TG2", &self.locations));
        c.extend(check_no_duplicate_refs("TG2", &self.resources));
        c.extend(check_no_duplicate_refs("TG2", &self.tags));
        c.finish()
    }
    /// Changes name, type and routing number.
    pub fn try_update(
        self,
        clock: &dyn Clock,
        title: NonEmptyString,
        institute_type: FinanceInstituteType,
        routing_no: Option<RoutingNumber>,
    ) -> DomainResult<Self> {
        edit(self, clock, Self::validate, |v| {
            v.title = title;
            v.institute_type = institute_type;
            v.routing_no = routing_no;
            Ok(())
        })
    }
    /// Replaces the locations (**TG2**).
    pub fn set_locations(self, clock: &dyn Clock, x: Vec<Ref<Location>>) -> DomainResult<Self> {
        edit(self, clock, Self::validate, |v| {
            v.locations = x;
            Ok(())
        })
    }
    /// Replaces the resources (**TG2**).
    pub fn set_resources(self, clock: &dyn Clock, x: Vec<Ref<Resource>>) -> DomainResult<Self> {
        edit(self, clock, Self::validate, |v| {
            v.resources = x;
            Ok(())
        })
    }
    /// Replaces the tags (**TG2**).
    pub fn set_tags(self, clock: &dyn Clock, x: Vec<Ref<Tag>>) -> DomainResult<Self> {
        edit(self, clock, Self::validate, |v| {
            v.tags = x;
            Ok(())
        })
    }
}

// ───────────────────────────── Account ─────────────────────────────

str_enum! {
    /// Kind of account. `CreditCard` and `Loan` are debt accounts ([`FinanceAccountType::is_debt`]); `Cash` has no institute (**FA1**).
    pub enum FinanceAccountType {
        /// Checking/current account.
        Checking,
        /// Savings account.
        Savings,
        /// Credit card (debt).
        CreditCard,
        /// High-yield savings account.
        HYSA,
        /// Health savings account.
        HSA,
        /// Loan (debt).
        Loan,
        /// Physical cash (no institute).
        Cash,
    }
}

impl FinanceAccountType {
    /// Accounts whose balance represents money owed.
    pub fn is_debt(self) -> bool {
        matches!(self, Self::CreditCard | Self::Loan)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
/// An account. Its balance is derived from Completed transactions (see [`balance`]); nothing stores it.
pub struct FinanceAccount {
    /// Record header.
    pub meta: Meta,
    /// The institute; `None` exactly for Cash accounts (**FA1**). Must be Active when set (**FA2**, store).
    pub institute_id: Option<Ref<FinanceInstitute>>,
    /// Checking, savings, credit card, …
    pub account_type: FinanceAccountType,
    /// Name; `(title, institute_id)` is unique (**FA7**, store).
    pub title: NonEmptyString,
    /// Description.
    pub description: NonEmptyString,
    /// Last 4 digits of the account number, for recognising it.
    pub account_no_last4: Option<Last4>,
    /// The account currency; changeable only while no transaction touches the account (**FA6**, store).
    pub currency: CurrencyCode,
    /// Interest rate (APR/APY).
    pub interest_rate: Option<Percent>,
    /// The transactions that set the first balance (**FA3**–**FA5**). The store adds the first Completed transaction here automatically.
    pub opening_transaction_ids: Vec<Ref<FinanceTransactionData>>,
    /// Next date to review the account.
    pub review_date: Date,
    /// When it was last marked reviewed.
    pub last_reviewed_at: Option<Timestamp>,
    /// Linked resources (no duplicates, **TG2**).
    pub resources: Vec<Ref<Resource>>,
    /// Tags (no duplicates, **TG2**).
    pub tags: Vec<Ref<Tag>>,
}
record!(FinanceAccount, "FinanceAccount");

/// Input for [`FinanceAccount::try_new`].
#[derive(Debug, Clone)]
pub struct NewAccount {
    /// Institute (`None` for Cash, **FA1**).
    pub institute_id: Option<Ref<FinanceInstitute>>,
    /// Account type.
    pub account_type: FinanceAccountType,
    /// Name.
    pub title: NonEmptyString,
    /// Description.
    pub description: NonEmptyString,
    /// Last 4 digits.
    pub account_no_last4: Option<Last4>,
    /// Currency.
    pub currency: CurrencyCode,
    /// Interest rate.
    pub interest_rate: Option<Percent>,
    /// First review date.
    pub review_date: Date,
}

impl FinanceAccount {
    /// A new account with no opening transactions yet; checks **FA1**.
    pub fn try_new(clock: &dyn Clock, n: NewAccount) -> DomainResult<Self> {
        let v = Self {
            meta: Meta::new(clock),
            institute_id: n.institute_id,
            account_type: n.account_type,
            title: n.title,
            description: n.description,
            account_no_last4: n.account_no_last4,
            currency: n.currency,
            interest_rate: n.interest_rate,
            opening_transaction_ids: vec![],
            review_date: n.review_date,
            last_reviewed_at: None,
            resources: vec![],
            tags: vec![],
        };
        v.validate(clock.now())?;
        Ok(v)
    }
    /// **FA1**, **FA5** (no duplicates), TG2.
    pub fn validate(&self, now: Timestamp) -> DomainResult<()> {
        let mut c = Checks::new();
        c.extend(self.meta.validate(now));
        c.require((self.account_type == FinanceAccountType::Cash) == self.institute_id.is_none(), "FA1", || {
            "Cash accounts have no institute; all other accounts need one".into()
        });
        c.extend(check_no_duplicate_refs("FA5", &self.opening_transaction_ids));
        c.extend(check_no_duplicate_refs("TG2", &self.resources));
        c.extend(check_no_duplicate_refs("TG2", &self.tags));
        c.finish()
    }
    /// Changes title, description, last 4 digits and interest rate.
    pub fn try_update(
        self,
        clock: &dyn Clock,
        title: NonEmptyString,
        description: NonEmptyString,
        last4: Option<Last4>,
        interest_rate: Option<Percent>,
    ) -> DomainResult<Self> {
        edit(self, clock, Self::validate, |v| {
            v.title = title;
            v.description = description;
            v.account_no_last4 = last4;
            v.interest_rate = interest_rate;
            Ok(())
        })
    }
    /// Changing currency is allowed only while no transaction touches the account (**FA6**,
    /// checked by the store).
    pub fn try_set_currency(self, clock: &dyn Clock, currency: CurrencyCode) -> DomainResult<Self> {
        edit(self, clock, Self::validate, |v| {
            v.currency = currency;
            Ok(())
        })
    }
    /// Sets the next review date.
    pub fn try_set_review_date(self, clock: &dyn Clock, d: Date) -> DomainResult<Self> {
        edit(self, clock, Self::validate, |v| {
            v.review_date = d;
            Ok(())
        })
    }
    /// `last_reviewed_at = now`; the next review date must be after today.
    pub fn try_mark_reviewed(self, clock: &dyn Clock, next_review_date: Date) -> DomainResult<Self> {
        if next_review_date <= clock.today() {
            return Err(DomainError::rule("FA8", "the next review date must be after today"));
        }
        let now = clock.now();
        edit(self, clock, Self::validate, |v| {
            v.last_reviewed_at = Some(now);
            v.review_date = next_review_date;
            Ok(())
        })
    }
    /// Appends an opening transaction (FA3–FA5 content checks are done by the store).
    pub fn try_add_opening_transaction(self, clock: &dyn Clock, tx: Ref<FinanceTransactionData>) -> DomainResult<Self> {
        edit(self, clock, Self::validate, |v| {
            v.opening_transaction_ids.push(tx);
            Ok(())
        })
    }
    /// Creates the transaction that sets the first balance and links it. Assets get an
    /// Income into the account; debt accounts (CreditCard, Loan) get an Expense out of it,
    /// so the balance shows the amount owed as negative.
    // An Expense, since a Transfer would need a second account.
    pub fn try_record_opening_balance(
        self,
        clock: &dyn Clock,
        money: Money,
        on: DateTime,
    ) -> DomainResult<(Self, FinanceTransaction<Completed>)> {
        if money.currency() != self.currency {
            return Err(DomainError::rule("FA3", "opening balance currency must match the account"));
        }
        let me = Some(Ref::new(self.meta.id));
        let (ty, from, to) = if self.account_type.is_debt() {
            (FinanceTransactionType::Expense, me, None)
        } else {
            (FinanceTransactionType::Income, None, me)
        };
        let n = NewTransaction {
            transaction_type: ty,
            money,
            money_to: None,
            description: NonEmptyString::parse("Opening balance")?,
            account_from: from,
            account_to: to,
            budget_id: None,
            subscription_id: None,
            planned_for: on,
            tags: vec![],
        };
        let tx = FinanceTransaction::try_new_completed(clock, n, on)?;
        let acc = self.try_add_opening_transaction(clock, Ref::new(tx.data().meta.id))?;
        Ok((acc, tx))
    }
    /// Replaces the resources (**TG2**).
    pub fn set_resources(self, clock: &dyn Clock, x: Vec<Ref<Resource>>) -> DomainResult<Self> {
        edit(self, clock, Self::validate, |v| {
            v.resources = x;
            Ok(())
        })
    }
    /// Replaces the tags (**TG2**).
    pub fn set_tags(self, clock: &dyn Clock, x: Vec<Ref<Tag>>) -> DomainResult<Self> {
        edit(self, clock, Self::validate, |v| {
            v.tags = x;
            Ok(())
        })
    }
}

// ───────────────────────────── Transaction ─────────────────────────────

str_enum! {
    /// Direction of a transaction; decides which accounts are set (**FT2**).
    pub enum FinanceTransactionType {
        /// Money in: `account_to` only.
        Income,
        /// Money out: `account_from` only.
        Expense,
        /// Between two different accounts: both set.
        Transfer,
    }
}
str_enum! {
    /// Stored status of a transaction. Only Completed transactions affect balances.
    pub enum FinanceTransactionStatus {
        /// Expected, not happened yet.
        Planned,
        /// Happened (`completed_at` set). Frozen except description and tags (**FT9**).
        Completed,
        /// Won't happen (`cancelled_at` set).
        Cancelled,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
/// The stored record of a money movement. Status Planned → Completed or Cancelled; a Completed transaction is corrected by a reversal, not edited (**FT7**, **FT9**).
pub struct FinanceTransactionData {
    /// Record header.
    pub meta: Meta,
    /// Income, Expense or Transfer; decides which accounts are set (**FT2**).
    pub transaction_type: FinanceTransactionType,
    /// Planned, Completed or Cancelled (**FT4**).
    pub status: FinanceTransactionStatus,
    /// The amount, positive (**FT1**), in the source account's currency (**FT3**, store).
    pub money: Money,
    /// For transfers between currencies: the amount received (**FT3**).
    pub money_to: Option<Money>,
    /// Description.
    pub description: NonEmptyString,
    /// Source account (Expense, Transfer).
    pub account_from: Option<Ref<FinanceAccount>>,
    /// Destination account (Income, Transfer).
    pub account_to: Option<Ref<FinanceAccount>>,
    /// Budget it counts against; Expenses only, dated inside the budget (**FT8**).
    pub budget_id: Option<Ref<FinanceBudget>>,
    /// The subscription it pays.
    pub subscription_id: Option<Ref<SubscriptionData>>,
    /// The Completed transaction this one reverses (**FT7**); its balance effect is negated.
    pub reverses: Option<Ref<FinanceTransactionData>>,
    /// When it is planned for (wall-clock in `tz`).
    pub planned_for: DateTime,
    /// When it happened; set exactly when Completed (**FT4**), not in the future (**FT5**).
    pub completed_at: Option<DateTime>,
    /// When it was cancelled; set exactly when Cancelled (**FT4**).
    pub cancelled_at: Option<Timestamp>,
    /// Effective time zone when the transaction was created.
    pub tz: TzName,
    /// Tags (no duplicates, **TG2**).
    pub tags: Vec<Ref<Tag>>,
    /// Set on instances generated by a recurring series.
    pub series: Option<crate::recurrence::SeriesLink>,
}
record!(FinanceTransactionData, "FinanceTransaction");

impl FinanceTransactionData {
    /// The date that places the transaction in time: `completed_at`, else `planned_for`.
    pub fn effective_date(&self) -> DateTime {
        self.completed_at.unwrap_or(self.planned_for)
    }

    /// Balance changes per account if this transaction is Completed. A reversal's effect
    /// is the negation of the original's (**FT7**).
    pub fn effects(&self) -> Vec<(Id, Money)> {
        let mut out = vec![];
        match self.transaction_type {
            FinanceTransactionType::Income => {
                if let Some(to) = self.account_to {
                    out.push((to.id, self.money));
                }
            }
            FinanceTransactionType::Expense => {
                if let Some(from) = self.account_from {
                    out.push((from.id, self.money.neg()));
                }
            }
            FinanceTransactionType::Transfer => {
                if let (Some(from), Some(to)) = (self.account_from, self.account_to) {
                    out.push((from.id, self.money.neg()));
                    out.push((to.id, self.money_to.unwrap_or(self.money)));
                }
            }
        }
        if self.reverses.is_some() {
            out.iter_mut().for_each(|(_, m)| *m = m.neg());
        }
        out
    }

    /// `[ALWAYS]` single-record rules: FT1, FT2, FT4, FT5, FT8 (type part), TG2.
    pub fn validate(&self, now: Timestamp) -> DomainResult<()> {
        use FinanceTransactionStatus as S;
        use FinanceTransactionType as Ty;
        let mut c = Checks::new();
        c.extend(self.meta.validate(now));
        c.require(self.money.is_positive() && self.money_to.is_none_or(|m| m.is_positive()), "FT1", || {
            "amounts must be > 0".into()
        });
        let (f, t) = (self.account_from, self.account_to);
        let ok = match self.transaction_type {
            Ty::Income => f.is_none() && t.is_some(),
            Ty::Expense => f.is_some() && t.is_none(),
            Ty::Transfer => f.is_some() && t.is_some() && f != t,
        };
        c.require(ok, "FT2", || format!("{:?} has the wrong accounts", self.transaction_type));
        c.require(self.money_to.is_none() || self.transaction_type == Ty::Transfer, "FT3", || {
            "money_to is only for transfers".into()
        });
        c.require(self.completed_at.is_some() == (self.status == S::Completed), "FT4", || {
            "completed_at is set exactly when Completed".into()
        });
        c.require(self.cancelled_at.is_some() == (self.status == S::Cancelled), "FT4", || {
            "cancelled_at is set exactly when Cancelled".into()
        });
        if let Some(at) = self.completed_at {
            c.require(instant(at, &self.tz.tz()) <= now, "FT5", || "completed_at must not be in the future".into());
        }
        c.require(self.budget_id.is_none() || self.transaction_type == Ty::Expense, "FT8", || {
            "only expenses can belong to a budget".into()
        });
        c.extend(check_no_duplicate_refs("TG2", &self.tags));
        c.finish()
    }
}

/// **FT3**: currencies match the accounts (`from`/`to` are the accounts' currencies).
pub fn check_currencies(
    t: &FinanceTransactionData,
    from: Option<CurrencyCode>,
    to: Option<CurrencyCode>,
) -> DomainResult<()> {
    let mut c = Checks::new();
    let source = from.or(to);
    c.require(source == Some(t.money.currency()), "FT3", || "amount currency must match the account".into());
    if t.transaction_type == FinanceTransactionType::Transfer
        && let (Some(f), Some(to)) = (from, to)
    {
        c.require(t.money_to.is_some() == (f != to), "FT3", || {
            "a second amount is needed exactly when the accounts' currencies differ".into()
        });
        let received = t.money_to.unwrap_or(t.money).currency();
        c.require(received == to, "FT3", || "received currency must match the destination account".into());
    }
    c.finish()
}

/// **FT7** content rules for a reversal `r` of `orig`.
pub fn check_reversal(r: &FinanceTransactionData, orig: &FinanceTransactionData) -> DomainResult<()> {
    let mut c = Checks::new();
    c.require(orig.status == FinanceTransactionStatus::Completed, "FT7", || {
        "only Completed transactions can be reversed".into()
    });
    c.require(orig.reverses.is_none(), "FT7", || "a reversal cannot itself be reversed".into());
    c.require(
        r.transaction_type == orig.transaction_type
            && r.account_from == orig.account_from
            && r.account_to == orig.account_to
            && r.money == orig.money
            && r.money_to == orig.money_to,
        "FT7",
        || "a reversal has the same type, accounts and amounts as the original".into(),
    );
    c.finish()
}

/// Typestate marker trait for [`FinanceTransaction`].
pub trait TxState {
    /// The stored status this marker stands for.
    const STATUS: FinanceTransactionStatus;
}
macro_rules! tx_state {
    ($n:ident) => {
        #[doc = concat!("Typestate marker: a transaction whose status is `", stringify!($n), "`.")]
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub struct $n;
        impl TxState for $n {
            const STATUS: FinanceTransactionStatus = FinanceTransactionStatus::$n;
        }
    };
}
tx_state!(Planned);
tx_state!(Completed);
tx_state!(Cancelled);

#[derive(Debug, Clone, PartialEq)]
/// A transaction in state `S`.
pub struct FinanceTransaction<S: TxState> {
    data: FinanceTransactionData,
    _s: PhantomData<S>,
}

#[derive(Debug, Clone)]
/// Input for creating or (while Planned) replacing a transaction. Start from [`NewTransaction::expense`], [`NewTransaction::income`] or [`NewTransaction::transfer`].
pub struct NewTransaction {
    /// Income, Expense or Transfer.
    pub transaction_type: FinanceTransactionType,
    /// Amount (> 0).
    pub money: Money,
    /// Received amount for cross-currency transfers.
    pub money_to: Option<Money>,
    /// Description.
    pub description: NonEmptyString,
    /// Source account.
    pub account_from: Option<Ref<FinanceAccount>>,
    /// Destination account.
    pub account_to: Option<Ref<FinanceAccount>>,
    /// Budget (Expenses only).
    pub budget_id: Option<Ref<FinanceBudget>>,
    /// Subscription paid.
    pub subscription_id: Option<Ref<SubscriptionData>>,
    /// Planned date-time.
    pub planned_for: DateTime,
    /// Tags.
    pub tags: Vec<Ref<Tag>>,
}

impl NewTransaction {
    /// An Expense out of account `from`.
    pub fn expense(money: Money, description: NonEmptyString, from: Id, when: DateTime) -> Self {
        Self::new(FinanceTransactionType::Expense, money, description, Some(from), None, when)
    }
    /// An Income into account `to`.
    pub fn income(money: Money, description: NonEmptyString, to: Id, when: DateTime) -> Self {
        Self::new(FinanceTransactionType::Income, money, description, None, Some(to), when)
    }
    /// A Transfer from `from` to `to` (set `money_to` if the currencies differ).
    pub fn transfer(money: Money, description: NonEmptyString, from: Id, to: Id, when: DateTime) -> Self {
        Self::new(FinanceTransactionType::Transfer, money, description, Some(from), Some(to), when)
    }
    /// Shared constructor behind `expense` / `income` / `transfer`.
    fn new(
        transaction_type: FinanceTransactionType,
        money: Money,
        description: NonEmptyString,
        from: Option<Id>,
        to: Option<Id>,
        planned_for: DateTime,
    ) -> Self {
        Self {
            transaction_type,
            money,
            money_to: None,
            description,
            account_from: from.map(Ref::new),
            account_to: to.map(Ref::new),
            budget_id: None,
            subscription_id: None,
            planned_for,
            tags: vec![],
        }
    }
    /// Turns the draft into a stored record with the given status (not validated here).
    fn build(
        self,
        clock: &dyn Clock,
        status: FinanceTransactionStatus,
        completed: Option<DateTime>,
    ) -> FinanceTransactionData {
        FinanceTransactionData {
            meta: Meta::new(clock),
            transaction_type: self.transaction_type,
            status,
            money: self.money,
            money_to: self.money_to,
            description: self.description,
            account_from: self.account_from,
            account_to: self.account_to,
            budget_id: self.budget_id,
            subscription_id: self.subscription_id,
            reverses: None,
            planned_for: self.planned_for,
            completed_at: completed,
            cancelled_at: None,
            tz: TzName::from_tz(&clock.tz()),
            tags: self.tags,
            series: None,
        }
    }
}

impl<S: TxState> FinanceTransaction<S> {
    /// Wraps a record whose status already matches `S` (no checks; callers guarantee it).
    fn wrap(data: FinanceTransactionData) -> Self {
        Self { data, _s: PhantomData }
    }
    /// The underlying record.
    pub fn data(&self) -> &FinanceTransactionData {
        &self.data
    }
    /// Unwraps the record (for saving).
    pub fn into_data(self) -> FinanceTransactionData {
        self.data
    }
    /// Applies `f`, sets the status to `T`, bumps `updated_at` and re-validates (**L3**, **L9**).
    fn to<T: TxState>(
        self,
        clock: &dyn Clock,
        f: impl FnOnce(&mut FinanceTransactionData) -> DomainResult<()>,
    ) -> DomainResult<FinanceTransaction<T>> {
        self.data.meta.ensure_active()?;
        let mut d = self.data;
        f(&mut d)?;
        d.status = T::STATUS;
        d.meta.touch(clock);
        d.validate(clock.now())?;
        Ok(FinanceTransaction::wrap(d))
    }
    /// Replaces the tags (allowed in every status, **FT9**).
    pub fn set_tags(self, clock: &dyn Clock, tags: Vec<Ref<Tag>>) -> DomainResult<Self> {
        self.to(clock, |d| {
            d.tags = tags;
            Ok(())
        })
    }
}

impl FinanceTransaction<Planned> {
    pub(crate) fn with_series(mut self, link: crate::recurrence::SeriesLink) -> Self {
        self.data.series = Some(link);
        self
    }
    /// A new Planned transaction. Single-record rules only; the store checks FT3, FT6, FT8 against the accounts and budget.
    pub fn try_new(clock: &dyn Clock, n: NewTransaction) -> DomainResult<Self> {
        let d = n.build(clock, FinanceTransactionStatus::Planned, None);
        d.validate(clock.now())?;
        Ok(Self::wrap(d))
    }
    /// Replaces the editable fields of a Planned transaction.
    pub fn try_update(self, clock: &dyn Clock, n: NewTransaction) -> DomainResult<Self> {
        self.to(clock, |d| {
            d.transaction_type = n.transaction_type;
            d.money = n.money;
            d.money_to = n.money_to;
            d.description = n.description;
            d.account_from = n.account_from;
            d.account_to = n.account_to;
            d.budget_id = n.budget_id;
            d.subscription_id = n.subscription_id;
            d.planned_for = n.planned_for;
            d.tags = n.tags;
            Ok(())
        })
    }
    /// `complete(at)` (**FT5**: `at` not in the future).
    pub fn try_complete(self, clock: &dyn Clock, at: DateTime) -> DomainResult<FinanceTransaction<Completed>> {
        self.to(clock, |d| {
            d.completed_at = Some(at);
            Ok(())
        })
    }
    /// Planned → Cancelled.
    pub fn try_cancel(self, clock: &dyn Clock) -> DomainResult<FinanceTransaction<Cancelled>> {
        let now = clock.now();
        self.to(clock, |d| {
            d.cancelled_at = Some(now);
            Ok(())
        })
    }
}

impl FinanceTransaction<Completed> {
    /// Logs something already done.
    pub fn try_new_completed(clock: &dyn Clock, n: NewTransaction, completed_at: DateTime) -> DomainResult<Self> {
        let d = n.build(clock, FinanceTransactionStatus::Completed, Some(completed_at));
        d.validate(clock.now())?;
        Ok(Self::wrap(d))
    }
    /// **FT7**: a new Completed transaction with the same type, accounts and money, whose
    /// balance effect is the negation of this one's.
    pub fn try_reverse(
        &self,
        clock: &dyn Clock,
        description: NonEmptyString,
    ) -> DomainResult<FinanceTransaction<Completed>> {
        if self.data.reverses.is_some() {
            return Err(DomainError::rule("FT7", "a reversal cannot itself be reversed"));
        }
        let o = &self.data;
        let now = clock.now_civil();
        let d = FinanceTransactionData {
            meta: Meta::new(clock),
            description,
            status: FinanceTransactionStatus::Completed,
            reverses: Some(Ref::new(o.meta.id)),
            planned_for: now,
            completed_at: Some(now),
            cancelled_at: None,
            tz: TzName::from_tz(&clock.tz()),
            budget_id: o.budget_id,
            subscription_id: None,
            tags: o.tags.clone(),
            series: None, // a reversal is never a series instance
            ..o.clone()
        };
        check_reversal(&d, o)?;
        d.validate(clock.now())?;
        Ok(FinanceTransaction::wrap(d))
    }
    /// **FT9**: once Completed only the description and tags change.
    pub fn try_update_description(self, clock: &dyn Clock, description: NonEmptyString) -> DomainResult<Self> {
        self.to(clock, |d| {
            d.description = description;
            Ok(())
        })
    }
}

impl FinanceTransaction<Cancelled> {
    /// Cancelled → Planned.
    pub fn try_reinstate(self, clock: &dyn Clock) -> DomainResult<FinanceTransaction<Planned>> {
        self.to(clock, |d| {
            d.cancelled_at = None;
            Ok(())
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
/// A transaction loaded from storage, with its typestate recovered from `status`.
pub enum AnyTransaction {
    /// Status Planned.
    Planned(FinanceTransaction<Planned>),
    /// Status Completed.
    Completed(FinanceTransaction<Completed>),
    /// Status Cancelled.
    Cancelled(FinanceTransaction<Cancelled>),
}

impl AnyTransaction {
    /// Wraps stored data after checking **FT4** (status timestamps).
    pub fn from_data(d: FinanceTransactionData) -> DomainResult<Self> {
        if d.completed_at.is_some() != (d.status == FinanceTransactionStatus::Completed)
            || d.cancelled_at.is_some() != (d.status == FinanceTransactionStatus::Cancelled)
        {
            return Err(DomainError::rule("FT4", "status timestamps don't match status"));
        }
        Ok(match d.status {
            FinanceTransactionStatus::Planned => Self::Planned(FinanceTransaction::wrap(d)),
            FinanceTransactionStatus::Completed => Self::Completed(FinanceTransaction::wrap(d)),
            FinanceTransactionStatus::Cancelled => Self::Cancelled(FinanceTransaction::wrap(d)),
        })
    }
    /// The underlying record, whatever the state.
    pub fn data(&self) -> &FinanceTransactionData {
        match self {
            Self::Planned(t) => t.data(),
            Self::Completed(t) => t.data(),
            Self::Cancelled(t) => t.data(),
        }
    }
    /// Expects a Planned transaction, or returns `WrongState` naming `action`.
    pub fn into_planned(self, action: &'static str) -> DomainResult<FinanceTransaction<Planned>> {
        match self {
            Self::Planned(t) => Ok(t),
            o => Err(DomainError::wrong_state(o.data().status, action)),
        }
    }
    /// Expects a Completed transaction, or returns `WrongState` naming `action`.
    pub fn into_completed(self, action: &'static str) -> DomainResult<FinanceTransaction<Completed>> {
        match self {
            Self::Completed(t) => Ok(t),
            o => Err(DomainError::wrong_state(o.data().status, action)),
        }
    }
    /// Expects a Cancelled transaction, or returns `WrongState` naming `action`.
    pub fn into_cancelled(self, action: &'static str) -> DomainResult<FinanceTransaction<Cancelled>> {
        match self {
            Self::Cancelled(t) => Ok(t),
            o => Err(DomainError::wrong_state(o.data().status, action)),
        }
    }
}

/// Sums the balance of `account` (in `currency`) from Completed transactions.
pub fn balance<'a>(
    account: Id,
    currency: CurrencyCode,
    txs: impl IntoIterator<Item = &'a FinanceTransactionData>,
) -> Money {
    let mut total = Decimal::ZERO;
    for t in txs {
        if t.status == FinanceTransactionStatus::Completed && t.meta.is_live() {
            for (acc, m) in t.effects() {
                if acc == account && m.currency() == currency {
                    total += m.amount();
                }
            }
        }
    }
    Money::new(total, currency).expect("sum of valid amounts keeps the currency scale")
}

// ───────────────────────────── Budget ─────────────────────────────

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
/// A spending budget for a date range. Expenses link to it with `budget_id`.
pub struct FinanceBudget {
    /// Record header.
    pub meta: Meta,
    /// Name.
    pub title: NonEmptyString,
    /// Description.
    pub description: NonEmptyString,
    /// Amount available, positive (**FB1**); its currency is fixed once transactions link to it (**FB5**, store).
    pub money: Money,
    /// First day (inclusive); not after `end` (**FB1**).
    pub start: Date,
    /// Last day (inclusive).
    pub end: Date,
    /// Whether unspent money carries into the next budget.
    pub rollover_unused: bool,
    /// The budget unspent money rolls into; requires `rollover_unused` and a later start and same currency (**FB2**); no cycles (**FB3**).
    pub rolls_into: Option<Ref<FinanceBudget>>,
    /// Tags (no duplicates, **TG2**).
    pub tags: Vec<Ref<Tag>>,
    /// Set on instances generated by a recurring series.
    pub series: Option<crate::recurrence::SeriesLink>,
}
record!(FinanceBudget, "FinanceBudget");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Where a budget is relative to today.
pub enum BudgetPhase {
    /// `today < start`.
    Upcoming,
    /// `start <= today <= end`.
    Active,
    /// `end < today`; can't be edited any more (**FB6**).
    Ended,
}

impl FinanceBudget {
    /// A new budget; checks **FB1**.
    pub fn try_new(
        clock: &dyn Clock,
        title: NonEmptyString,
        description: NonEmptyString,
        money: Money,
        start: Date,
        end: Date,
        rollover_unused: bool,
    ) -> DomainResult<Self> {
        let v = Self {
            meta: Meta::new(clock),
            title,
            description,
            money,
            start,
            end,
            rollover_unused,
            rolls_into: None,
            tags: vec![],
            series: None,
        };
        v.validate(clock.now())?;
        Ok(v)
    }
    /// **FB1**, **FB2** (rollover flag part), TG2.
    pub fn validate(&self, now: Timestamp) -> DomainResult<()> {
        let mut c = Checks::new();
        c.extend(self.meta.validate(now));
        c.require(self.start <= self.end, "FB1", || "start must be <= end".into());
        c.require(self.money.is_positive(), "FB1", || "budget amount must be > 0".into());
        c.require(self.rolls_into.is_none() || self.rollover_unused, "FB2", || {
            "rolls_into needs rollover_unused".into()
        });
        c.require(self.rolls_into.is_none_or(|r| r.id != self.meta.id), "FB3", || {
            "a budget cannot roll into itself".into()
        });
        c.extend(check_no_duplicate_refs("TG2", &self.tags));
        c.finish()
    }
    /// Upcoming / active / ended relative to the clock's today.
    pub fn phase(&self, clock: &dyn Clock) -> BudgetPhase {
        let today = clock.today();
        if today < self.start {
            BudgetPhase::Upcoming
        } else if today > self.end {
            BudgetPhase::Ended
        } else {
            BudgetPhase::Active
        }
    }
    /// Guard: not Ended. (**FB4**/**FB5** are checked by the store.)
    pub fn try_update(
        self,
        clock: &dyn Clock,
        title: NonEmptyString,
        description: NonEmptyString,
        money: Money,
        start: Date,
        end: Date,
    ) -> DomainResult<Self> {
        if self.phase(clock) == BudgetPhase::Ended {
            return Err(DomainError::rule("FB6", "an ended budget cannot be changed"));
        }
        edit(self, clock, Self::validate, |v| {
            v.title = title;
            v.description = description;
            v.money = money;
            v.start = start;
            v.end = end;
            Ok(())
        })
    }
    /// Sets the rollover flag and target (**FB2**; the target's dates/currency and **FB3** are checked by the store).
    pub fn try_set_rollover(
        self,
        clock: &dyn Clock,
        rollover_unused: bool,
        rolls_into: Option<Ref<FinanceBudget>>,
    ) -> DomainResult<Self> {
        edit(self, clock, Self::validate, |v| {
            v.rollover_unused = rollover_unused;
            v.rolls_into = rolls_into;
            Ok(())
        })
    }
    /// Replaces the tags (**TG2**).
    pub fn set_tags(self, clock: &dyn Clock, x: Vec<Ref<Tag>>) -> DomainResult<Self> {
        edit(self, clock, Self::validate, |v| {
            v.tags = x;
            Ok(())
        })
    }
    /// Contains `d` within the budget period?
    pub fn covers(&self, d: Date) -> bool {
        self.start <= d && d <= self.end
    }
    /// **FB2** for `next`: starts after this one ends and uses the same currency.
    pub fn check_rolls_into(&self, next: &FinanceBudget) -> DomainResult<()> {
        let mut c = Checks::new();
        c.require(self.rollover_unused, "FB2", || "rolls_into needs rollover_unused".into());
        c.require(next.start > self.end, "FB2", || "the next budget must start after this one ends".into());
        c.require(next.money.currency() == self.money.currency(), "FB2", || "currencies must match".into());
        c.finish()
    }
}

// ───────────────────────────── Subscription ─────────────────────────────

str_enum! {
    /// Stored status of a subscription.
    pub enum SubscriptionStatus {
        /// Free trial (needs `trial_end_date`, **SU1**).
        Trial,
        /// Paying.
        Active,
        /// Temporarily stopped (`paused_at` set).
        Paused,
        /// Ended (`cancelled_at` set); can be reactivated.
        Cancelled,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
/// The stored record of a recurring payment.
pub struct SubscriptionData {
    /// Record header.
    pub meta: Meta,
    /// The account it is paid from; same currency as `money` (**SU3**, store); Active on create (**SU5**).
    pub account_id: Ref<FinanceAccount>,
    /// Budget the payments count against.
    pub budget_id: Option<Ref<FinanceBudget>>,
    /// Trial, Active, Paused or Cancelled.
    pub status: SubscriptionStatus,
    /// Name.
    pub title: NonEmptyString,
    /// Description.
    pub description: NonEmptyString,
    /// Amount per billing (> 0, **SU3**).
    pub money: Money,
    /// First day of the subscription.
    pub started_on: Date,
    /// End of the free trial; required while in Trial, not before `started_on` (**SU1**).
    pub trial_end_date: Option<Date>,
    /// Next charge; not before `started_on` (**SU4**); moves forward with each payment.
    pub next_billing_date: Date,
    /// Renews automatically.
    pub auto_renew: bool,
    /// Set exactly when Paused (**SU2**).
    pub paused_at: Option<Timestamp>,
    /// Set exactly when Cancelled (**SU2**).
    pub cancelled_at: Option<Timestamp>,
    /// People (support contacts).
    pub contacts: Vec<Ref<Contact>>,
    /// Linked resources.
    pub resources: Vec<Ref<Resource>>,
    /// Tags.
    pub tags: Vec<Ref<Tag>>,
}
record!(SubscriptionData, "Subscription");

impl SubscriptionData {
    /// `[ALWAYS]` single-record rules: SU1, SU2, SU3 (amount part), SU4.
    pub fn validate(&self, now: Timestamp) -> DomainResult<()> {
        use SubscriptionStatus as S;
        let mut c = Checks::new();
        c.extend(self.meta.validate(now));
        c.require(self.status != S::Trial || self.trial_end_date.is_some(), "SU1", || {
            "a trial needs an end date".into()
        });
        c.require(self.trial_end_date.is_none_or(|t| t >= self.started_on), "SU1", || {
            "trial ends before it starts".into()
        });
        c.require(self.paused_at.is_some() == (self.status == S::Paused), "SU2", || "paused_at matches Paused".into());
        c.require(self.cancelled_at.is_some() == (self.status == S::Cancelled), "SU2", || {
            "cancelled_at matches Cancelled".into()
        });
        c.require(self.money.is_positive(), "SU3", || "amount must be > 0".into());
        c.require(self.next_billing_date >= self.started_on, "SU4", || "next billing date before start".into());
        c.extend(check_no_duplicate_refs("TG2", &self.contacts));
        c.extend(check_no_duplicate_refs("TG2", &self.resources));
        c.extend(check_no_duplicate_refs("TG2", &self.tags));
        c.finish()
    }
}

/// Typestate marker trait for [`Subscription`] (markers live in [`sub`]).
pub trait SubState {
    /// The stored status this marker stands for.
    const STATUS: SubscriptionStatus;
}
/// Trial, Active, Paused.
pub trait NotCancelled: SubState {}
macro_rules! sub_state {
    ($n:ident, $nc:literal) => {
        #[doc = concat!("Typestate marker: a subscription whose status is `", stringify!($n), "`.")]
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub struct $n;
        impl SubState for $n {
            const STATUS: SubscriptionStatus = SubscriptionStatus::$n;
        }
    };
}
/// Typestate markers for [`Subscription`], in their own module because `Active` and `Cancelled` would clash with other names in this module.
pub mod sub {
    use super::*;
    sub_state!(Trial, true);
    sub_state!(Active, true);
    sub_state!(Paused, true);
    sub_state!(Cancelled, false);
    impl NotCancelled for Trial {}
    impl NotCancelled for Active {}
    impl NotCancelled for Paused {}
}

#[derive(Debug, Clone, PartialEq)]
/// A subscription in state `S` (a marker from [`sub`]).
pub struct Subscription<S: SubState> {
    data: SubscriptionData,
    _s: PhantomData<S>,
}

#[derive(Debug, Clone)]
/// Input for [`Subscription::try_new`] / [`Subscription::try_new_active`].
pub struct NewSubscription {
    /// Paying account.
    pub account_id: Ref<FinanceAccount>,
    /// Budget.
    pub budget_id: Option<Ref<FinanceBudget>>,
    /// Name.
    pub title: NonEmptyString,
    /// Description.
    pub description: NonEmptyString,
    /// Amount per billing.
    pub money: Money,
    /// Start date.
    pub started_on: Date,
    /// Trial end (required for a Trial subscription).
    pub trial_end_date: Option<Date>,
    /// First billing date.
    pub next_billing_date: Date,
    /// Renews automatically.
    pub auto_renew: bool,
}

impl NewSubscription {
    /// Turns the draft into a stored record with the given status (not validated here).
    fn build(self, clock: &dyn Clock, status: SubscriptionStatus) -> SubscriptionData {
        SubscriptionData {
            meta: Meta::new(clock),
            account_id: self.account_id,
            budget_id: self.budget_id,
            status,
            title: self.title,
            description: self.description,
            money: self.money,
            started_on: self.started_on,
            trial_end_date: self.trial_end_date,
            next_billing_date: self.next_billing_date,
            auto_renew: self.auto_renew,
            paused_at: None,
            cancelled_at: None,
            contacts: vec![],
            resources: vec![],
            tags: vec![],
        }
    }
}

impl<S: SubState> Subscription<S> {
    /// Wraps a record whose status already matches `S` (no checks; callers guarantee it).
    fn wrap(data: SubscriptionData) -> Self {
        Self { data, _s: PhantomData }
    }
    /// The underlying record.
    pub fn data(&self) -> &SubscriptionData {
        &self.data
    }
    /// Unwraps the record (for saving).
    pub fn into_data(self) -> SubscriptionData {
        self.data
    }
    /// Applies `f`, sets the status to `T`, bumps `updated_at` and re-validates (**L3**, **L9**).
    fn to<T: SubState>(
        self,
        clock: &dyn Clock,
        f: impl FnOnce(&mut SubscriptionData) -> DomainResult<()>,
    ) -> DomainResult<Subscription<T>> {
        self.data.meta.ensure_active()?;
        let mut d = self.data;
        f(&mut d)?;
        d.status = T::STATUS;
        d.meta.touch(clock);
        d.validate(clock.now())?;
        Ok(Subscription::wrap(d))
    }
    /// Replaces the contacts (**TG2**).
    pub fn set_contacts(self, clock: &dyn Clock, x: Vec<Ref<Contact>>) -> DomainResult<Self> {
        self.to(clock, |d| {
            d.contacts = x;
            Ok(())
        })
    }
    /// Replaces the resources (**TG2**).
    pub fn set_resources(self, clock: &dyn Clock, x: Vec<Ref<Resource>>) -> DomainResult<Self> {
        self.to(clock, |d| {
            d.resources = x;
            Ok(())
        })
    }
    /// Replaces the tags (**TG2**).
    pub fn set_tags(self, clock: &dyn Clock, x: Vec<Ref<Tag>>) -> DomainResult<Self> {
        self.to(clock, |d| {
            d.tags = x;
            Ok(())
        })
    }
}

/// **SU6**: a new next billing date must be today or later.
fn next_date_not_past(clock: &dyn Clock, next: Date) -> DomainResult<()> {
    if next < clock.today() {
        Err(DomainError::rule("SU6", "the next billing date must be today or later"))
    } else {
        Ok(())
    }
}

impl Subscription<sub::Trial> {
    /// A new subscription in Trial (needs `trial_end_date`, **SU1**).
    pub fn try_new(clock: &dyn Clock, n: NewSubscription) -> DomainResult<Self> {
        let d = n.build(clock, SubscriptionStatus::Trial);
        d.validate(clock.now())?;
        Ok(Self::wrap(d))
    }
    /// `convert()`: Trial → Active.
    pub fn try_convert(self, clock: &dyn Clock) -> DomainResult<Subscription<sub::Active>> {
        self.to(clock, |_| Ok(()))
    }
}

impl Subscription<sub::Active> {
    /// A subscription without a trial.
    pub fn try_new_active(clock: &dyn Clock, n: NewSubscription) -> DomainResult<Self> {
        let d = n.build(clock, SubscriptionStatus::Active);
        d.validate(clock.now())?;
        Ok(Self::wrap(d))
    }
    /// Creates a Completed Expense for this subscription and moves `next_billing_date`
    /// forward (it must be after the current one).
    pub fn try_record_payment(
        self,
        clock: &dyn Clock,
        paid_on: DateTime,
        next_billing_date: Date,
    ) -> DomainResult<(Self, FinanceTransaction<Completed>)> {
        if next_billing_date <= self.data.next_billing_date {
            return Err(DomainError::rule("SU4", "the next billing date must move forward"));
        }
        let mut n = NewTransaction::expense(self.data.money, self.data.title.clone(), self.data.account_id.id, paid_on);
        n.subscription_id = Some(Ref::new(self.data.meta.id));
        n.budget_id = self.data.budget_id;
        let tx = FinanceTransaction::try_new_completed(clock, n, paid_on)?;
        let s = self.to(clock, |d| {
            d.next_billing_date = next_billing_date;
            Ok(())
        })?;
        Ok((s, tx))
    }
    /// Active → Paused.
    pub fn try_pause(self, clock: &dyn Clock) -> DomainResult<Subscription<sub::Paused>> {
        let now = clock.now();
        self.to(clock, |d| {
            d.paused_at = Some(now);
            Ok(())
        })
    }
}

impl Subscription<sub::Paused> {
    /// Paused → Active with a new next billing date, today or later (**SU6**).
    pub fn try_resume(self, clock: &dyn Clock, next: Date) -> DomainResult<Subscription<sub::Active>> {
        next_date_not_past(clock, next)?;
        self.to(clock, |d| {
            d.paused_at = None;
            d.next_billing_date = next;
            Ok(())
        })
    }
}

impl Subscription<sub::Cancelled> {
    /// Account must be Active (checked by the store, **SU5**).
    pub fn try_reactivate(self, clock: &dyn Clock, next: Date) -> DomainResult<Subscription<sub::Active>> {
        next_date_not_past(clock, next)?;
        self.to(clock, |d| {
            d.cancelled_at = None;
            d.next_billing_date = next;
            Ok(())
        })
    }
}

impl<S: NotCancelled> Subscription<S> {
    /// Changes title, description, amount, budget and auto-renew.
    pub fn try_update(
        self,
        clock: &dyn Clock,
        title: NonEmptyString,
        description: NonEmptyString,
        money: Money,
        budget_id: Option<Ref<FinanceBudget>>,
        auto_renew: bool,
    ) -> DomainResult<Self> {
        self.to(clock, |d| {
            d.title = title;
            d.description = description;
            d.money = money;
            d.budget_id = budget_id;
            d.auto_renew = auto_renew;
            Ok(())
        })
    }
    /// **SU3** currency vs the new account is checked by the store.
    pub fn try_change_account(self, clock: &dyn Clock, account: Ref<FinanceAccount>) -> DomainResult<Self> {
        self.to(clock, |d| {
            d.account_id = account;
            Ok(())
        })
    }
    /// Corrects the start, the trial's end and the next charge (**SU1**, **SU4**).
    pub fn try_set_dates(
        self,
        clock: &dyn Clock,
        started_on: Date,
        trial_end_date: Option<Date>,
        next_billing_date: Date,
    ) -> DomainResult<Self> {
        self.to(clock, |d| {
            d.started_on = started_on;
            d.trial_end_date = trial_end_date;
            d.next_billing_date = next_billing_date;
            Ok(())
        })
    }
    /// → Cancelled (from Trial, Active or Paused).
    pub fn try_cancel(self, clock: &dyn Clock) -> DomainResult<Subscription<sub::Cancelled>> {
        let now = clock.now();
        self.to(clock, |d| {
            d.cancelled_at = Some(now);
            d.paused_at = None;
            Ok(())
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
/// A subscription loaded from storage, with its typestate recovered from `status`.
pub enum AnySubscription {
    /// Status Trial.
    Trial(Subscription<sub::Trial>),
    /// Status Active.
    Active(Subscription<sub::Active>),
    /// Status Paused.
    Paused(Subscription<sub::Paused>),
    /// Status Cancelled.
    Cancelled(Subscription<sub::Cancelled>),
}

impl AnySubscription {
    /// Wraps stored data after checking **SU2** (status timestamps).
    pub fn from_data(d: SubscriptionData) -> DomainResult<Self> {
        if d.paused_at.is_some() != (d.status == SubscriptionStatus::Paused)
            || d.cancelled_at.is_some() != (d.status == SubscriptionStatus::Cancelled)
        {
            return Err(DomainError::rule("SU2", "status timestamps don't match status"));
        }
        Ok(match d.status {
            SubscriptionStatus::Trial => Self::Trial(Subscription::wrap(d)),
            SubscriptionStatus::Active => Self::Active(Subscription::wrap(d)),
            SubscriptionStatus::Paused => Self::Paused(Subscription::wrap(d)),
            SubscriptionStatus::Cancelled => Self::Cancelled(Subscription::wrap(d)),
        })
    }
    /// The underlying record, whatever the state.
    pub fn data(&self) -> &SubscriptionData {
        match self {
            Self::Trial(s) => s.data(),
            Self::Active(s) => s.data(),
            Self::Paused(s) => s.data(),
            Self::Cancelled(s) => s.data(),
        }
    }
}
