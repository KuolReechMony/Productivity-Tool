//! Money / Finance: Transactions · Accounts · Budgets ·
//! Subscriptions · Institutes.

use std::collections::{HashMap, HashSet};

use idazmahai_core::finance::{
    AnySubscription, AnyTransaction, BudgetPhase, FinanceAccount, FinanceAccountType, FinanceBudget, FinanceInstitute,
    FinanceInstituteType, FinanceTransaction, FinanceTransactionData, FinanceTransactionStatus, FinanceTransactionType,
    NewAccount, NewSubscription, NewTransaction, NotCancelled, Subscription, SubscriptionData, SubscriptionStatus,
    balance,
};
use idazmahai_core::settings::Module;
use idazmahai_core::time::{Clock, Date};
use idazmahai_core::types::{CurrencyCode, Last4, Money, NonEmptyString, RoutingNumber, parse_currency};
use idazmahai_core::{DomainError, DomainResult, Id, Ref};
use idazmahai_store::StoreResult;

use super::common::*;
use crate::action::Action;
use crate::form::{Creates, END_OF_DAY, Field, Form, Kind, Opt, Peers, Vals, plain, save, split_camel};
use crate::limits::{At, Limits};
use crate::options::{Allowed, Choice};
use crate::save_steps;
use crate::screen::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Which {
    Transactions,
    Accounts,
    Budgets,
    Subscriptions,
    Institutes,
}

/// One Money sub-view.
pub struct FinanceView {
    which: Which,
}

/// The Money sub-views.
pub fn views() -> Vec<Box<dyn View>> {
    [Which::Transactions, Which::Accounts, Which::Budgets, Which::Subscriptions, Which::Institutes]
        .into_iter()
        .map(|w| Box::new(FinanceView { which: w }) as Box<dyn View>)
        .collect()
}

fn err(e: DomainError) -> Act {
    Act::Err(plain(&e))
}

/// Accounts by id, for names and default currencies.
struct Accounts(HashMap<Id, FinanceAccount>);

impl Accounts {
    fn load(cx: &Ctx<'_>) -> StoreResult<Self> {
        Ok(Self(all::<FinanceAccount>(cx, true)?.into_iter().map(|a| (a.meta.id, a)).collect()))
    }
    fn name(&self, r: &Option<Ref<FinanceAccount>>) -> String {
        r.as_ref().and_then(|r| self.0.get(&r.id)).map(|a| a.title.as_str().to_string()).unwrap_or_default()
    }
}

fn account_opts(cx: &Ctx<'_>) -> StoreResult<Vec<Opt>> {
    opts::<FinanceAccount>(cx, |a| format!("{} ({})", a.title.as_str(), a.currency.code()))
}
fn budget_opts(cx: &Ctx<'_>) -> StoreResult<Vec<Opt>> {
    opts::<FinanceBudget>(cx, |b| format!("{} ({} – {})", b.title.as_str(), b.start, b.end))
}
fn institute_opts(cx: &Ctx<'_>) -> StoreResult<Vec<Opt>> {
    opts::<FinanceInstitute>(cx, |i| i.title.as_str().to_string())
}

/// `4,280.15 EUR`: an amount to read, with its thousands apart.
fn amount(m: &Money) -> String {
    let n = format!("{:.2}", m.amount().abs());
    let (whole, cents) = n.split_once('.').unwrap_or((&n, "00"));
    let mut out = String::from(if m.amount().is_sign_negative() && !m.amount().is_zero() { "-" } else { "" });
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    format!("{out}.{cents} {}", m.currency().code())
}

/// `amount` with a plus in front of what comes in.
fn change(m: &Money) -> String {
    if m.is_positive() { format!("+{}", amount(m)) } else { amount(m) }
}

/// An enum's name in words: `Credit card`, and `HYSA` as it is.
fn words(name: &str) -> String {
    if name.chars().all(|c| c.is_ascii_uppercase()) { name.into() } else { split_camel(name) }
}

/// What a transaction does to the money there is, and its colour. A transfer only moves it.
fn signed(t: &FinanceTransactionData) -> (String, Tone) {
    let tone = |m: &Money, plain| match t.status {
        FinanceTransactionStatus::Cancelled => Tone::Dim,
        _ if m.is_positive() => Tone::Ok,
        _ => plain,
    };
    match (t.transaction_type, t.effects().first()) {
        (FinanceTransactionType::Income | FinanceTransactionType::Expense, Some((_, m))) => {
            (change(m), tone(m, Tone::Fg))
        }
        _ => (amount(&t.money), if t.status == FinanceTransactionStatus::Cancelled { Tone::Dim } else { Tone::Accent }),
    }
}

/// A date column: empty when there is none.
fn day_cell(d: Option<Date>) -> Cell {
    d.map_or(Cell::text(""), |d| Cell::keyed(d.to_string(), date_key(d)))
}

/// Records of other kinds that belong to this one, as an attached list.
fn linked(kind: &'static str, v: impl Iterator<Item = (Id, String, String)>) -> Detail {
    Detail::Attached(kind, v.map(|(id, title, detail)| Linked { id, title, detail }).collect())
}

/// Transactions as an attached list, newest first.
fn linked_txs<'a>(kind: &'static str, txs: impl Iterator<Item = &'a FinanceTransactionData>) -> Detail {
    let mut v: Vec<_> = txs.collect();
    v.sort_by_key(|t| std::cmp::Reverse(t.effective_date()));
    linked(
        kind,
        v.into_iter().map(|t| {
            let detail = format!("{} · {}", t.effective_date().date(), signed(t).0);
            (t.meta.id, t.description.as_str().to_string(), detail)
        }),
    )
}

/// The completed transactions that a later one took back.
fn reversed(txs: &[FinanceTransactionData]) -> HashSet<Id> {
    txs.iter().filter_map(|t| t.reverses.as_ref().map(|r| r.id)).collect()
}

fn tx_item(t: &FinanceTransactionData, reversed: bool, acc: &Accounts, n: &Names, c: &dyn Clock) -> Item {
    let (glyph, status) = match t.status {
        _ if t.reverses.is_some() => (("↺", Tone::Dim), "Reversal"),
        FinanceTransactionStatus::Planned => (("◌", Tone::Warn), "Planned"),
        FinanceTransactionStatus::Completed if reversed => (("↺", Tone::Error), "Reversed"),
        FinanceTransactionStatus::Completed => (("✓", Tone::Ok), "Completed"),
        FinanceTransactionStatus::Cancelled => (("✗", Tone::Dim), "Cancelled"),
    };
    let (amount_s, tone) = signed(t);
    let (from, to) = (acc.name(&t.account_from), acc.name(&t.account_to));
    let ty = words(t.transaction_type.as_str());
    let when = t.effective_date();
    let completed = t.completed_at.map(|d| d.date());
    let mut d = vec![Detail::Heading(t.description.as_str().into()), Detail::Gap];
    d.push(Detail::Kv("Status".into(), status.into(), glyph.1));
    d.push(kv("Type", ty.clone()));
    d.push(Detail::Kv("Amount".into(), amount_s.clone(), tone));
    let account = match t.transaction_type {
        FinanceTransactionType::Expense => from,
        FinanceTransactionType::Income => to,
        FinanceTransactionType::Transfer => format!("{from} → {to}"),
    };
    if t.transaction_type == FinanceTransactionType::Transfer {
        d.push(kv("From account", acc.name(&t.account_from)));
        d.push(kv("To account", acc.name(&t.account_to)));
        d.extend(t.money_to.as_ref().map(|m| kv("Received", amount(m))));
    } else {
        d.push(kv("Account", account.clone()));
    }
    if t.budget_id.is_some() {
        d.push(kv("Budget", n.opt(&t.budget_id)));
    }
    if t.subscription_id.is_some() {
        d.push(kv("Subscription", n.opt(&t.subscription_id)));
    }
    d.push(kv("When", dt(when)));
    if when != t.planned_for {
        d.push(kv("Planned for", dt(t.planned_for)));
    }
    if t.series.is_some() {
        d.push(kv("Repeats", "made by a recurring series"));
    }
    d.push(Detail::Kv("Created".into(), ts(c, t.meta.created_at), Tone::Dim));
    d.push(n.attached("Tags", &t.tags));
    Item {
        id: t.meta.id,
        record: "FinanceTransaction",
        glyph,
        cells: vec![
            Cell::keyed(when.date().to_string(), dt_key(when)).dim(),
            Cell::text(t.description.as_str()),
            Cell::keyed(amount_s, money_key(&t.money)).tone(tone),
            Cell::text(status).tone(glyph.1),
            Cell::text(account).dim(),
            Cell::text(n.opt(&t.budget_id)).dim(),
            Cell::text(n.list(&t.tags)).dim(),
            Cell::text(ty).dim(),
            Cell::text(n.opt(&t.subscription_id)).dim(),
            day_cell(completed).dim(),
        ],
        status: status.into(),
        title: t.description.as_str().into(),
        details: d,
        archived: t.meta.archived_at.is_some(),
    }
}

/// Label of the line that says an account has no first balance yet.
const NO_OPENING: &str = "Opening balance";

fn account_item(a: &FinanceAccount, bal: Money, n: &Names, c: &dyn Clock) -> Item {
    let review_due = a.review_date <= c.today();
    let owes = bal.amount().is_sign_negative() && !bal.amount().is_zero();
    let ty = words(a.account_type.as_str());
    let mut d = vec![
        Detail::Heading(a.title.as_str().into()),
        Detail::Text(a.description.as_str().into()),
        Detail::Big {
            value: amount(&bal),
            unit: "",
            icon: None,
            side: vec![],
            tone: if owes { Tone::Error } else { Tone::Ok },
        },
        Detail::Gap,
        kv("Type", ty.clone()),
    ];
    if a.institute_id.is_some() {
        d.push(kv("Institute", n.opt(&a.institute_id)));
    }
    if let Some(l) = &a.account_no_last4 {
        d.push(kv("Last 4 digits", l.as_str()));
    }
    if let Some(r) = &a.interest_rate {
        d.push(kv("Interest", format!("{r}%")));
    }
    d.push(Detail::Kv(
        "Next review".into(),
        format!("{} ({})", a.review_date, rel_days(c.today(), a.review_date)),
        if review_due { Tone::Error } else { Tone::Fg },
    ));
    if let Some(t) = a.last_reviewed_at {
        d.push(kv("Last reviewed", ts(c, t)));
    }
    if a.opening_transaction_ids.is_empty() {
        d.push(Detail::Kv(NO_OPENING.into(), "Not recorded yet".into(), Tone::Warn));
    }
    d.extend(ref_details(n, &a.tags, &a.resources));
    Item {
        id: a.meta.id,
        record: "FinanceAccount",
        glyph: ("$", if review_due { Tone::Error } else { Tone::Fg }),
        cells: vec![
            Cell::text(a.title.as_str()),
            Cell::keyed(amount(&bal), money_key(&bal)).tone(if owes { Tone::Error } else { Tone::Fg }),
            Cell::text(a.currency.code()).dim(),
            Cell::text(ty.clone()).dim(),
            Cell::text(n.opt(&a.institute_id)).dim(),
            day_cell(Some(a.review_date)).tone(if review_due { Tone::Error } else { Tone::Dim }),
            Cell::keyed(
                a.interest_rate.map(|r| format!("{r}%")).unwrap_or_default(),
                a.interest_rate.map_or(Key::None, |r| Key::Num(r.value().to_string().parse().unwrap_or(0.0))),
            )
            .dim(),
            Cell::text(a.account_no_last4.as_ref().map(|l| l.as_str()).unwrap_or_default()).dim(),
            Cell::text(n.list(&a.tags)).dim(),
        ],
        status: if review_due { "Review due".into() } else { ty },
        title: a.title.as_str().into(),
        details: d,
        archived: a.meta.archived_at.is_some(),
    }
}

/// How much of a budget is spent.
fn share(b: &FinanceBudget, spent: &Money) -> f32 {
    let part = spent.amount() / b.money.amount();
    part.to_string().parse().unwrap_or(0.0)
}

fn budget_item(
    b: &FinanceBudget,
    spent: Money,
    txs: &[FinanceTransactionData],
    n: &Names,
    c: &dyn Clock,
) -> StoreResult<Item> {
    let phase = b.phase(c);
    let left = Money::new(b.money.amount() - spent.amount(), b.money.currency())?;
    let over = left.amount().is_sign_negative() && !left.amount().is_zero();
    let (state, tone) = match phase {
        BudgetPhase::Active if over => ("Over", Tone::Error),
        BudgetPhase::Active => ("Active", Tone::Accent),
        BudgetPhase::Upcoming => ("Upcoming", Tone::Fg),
        BudgetPhase::Ended => ("Ended", Tone::Dim),
    };
    let left_tone = if over { Tone::Error } else { Tone::Ok };
    let rollover = match (b.rollover_unused, &b.rolls_into) {
        (false, _) => "Off".to_string(),
        (true, None) => "On".into(),
        (true, into) => format!("Into {}", n.opt(into)),
    };
    let d = vec![
        Detail::Heading(b.title.as_str().into()),
        Detail::Text(b.description.as_str().into()),
        Detail::Gap,
        kv("Phase", state),
        kv("Spent", amount(&spent)),
        Detail::Kv("Left".into(), amount(&left), left_tone),
        kv("Amount", amount(&b.money)),
        kv("Period", format!("{} – {}", b.start, b.end)),
        kv("Rollover", rollover.clone()),
        linked_txs("Transactions", txs.iter().filter(|t| t.budget_id.as_ref().is_some_and(|x| x.id == b.meta.id))),
        n.attached("Tags", &b.tags),
    ];
    Ok(Item {
        id: b.meta.id,
        record: "FinanceBudget",
        glyph: ("▦", tone),
        cells: vec![
            Cell::text(b.title.as_str()),
            Cell::keyed(amount(&b.money), money_key(&b.money)).dim(),
            Cell::keyed(amount(&spent), money_key(&spent))
                .tone(if over { Tone::Error } else { Tone::Fg })
                .share(share(b, &spent)),
            Cell::keyed(amount(&left), money_key(&left)).tone(left_tone),
            Cell::keyed(format!("{} – {}", b.start.strftime("%m-%d"), b.end.strftime("%m-%d")), date_key(b.start))
                .dim(),
            Cell::text(state).tone(tone),
            Cell::text(rollover).dim(),
            Cell::text(n.list(&b.tags)).dim(),
        ],
        status: state.into(),
        title: b.title.as_str().into(),
        details: d,
        archived: b.meta.archived_at.is_some(),
    })
}

fn sub_item(
    s: &SubscriptionData,
    txs: &[FinanceTransactionData],
    gone: &HashSet<Id>,
    acc: &Accounts,
    n: &Names,
    c: &dyn Clock,
) -> StoreResult<Item> {
    use SubscriptionStatus as S;
    let (glyph, tone) = match s.status {
        S::Trial => ("◌", Tone::Warn),
        S::Active => ("↻", Tone::Ok),
        S::Paused => ("‖", Tone::Dim),
        S::Cancelled => ("✗", Tone::Dim),
    };
    // Nothing is billed while it is paused or cancelled.
    let bills = matches!(s.status, S::Trial | S::Active);
    let bill_tone = match s.status {
        S::Active if s.next_billing_date <= c.today() => Tone::Error,
        S::Trial => Tone::Warn,
        _ => Tone::Fg,
    };
    let is_payment = |t: &&FinanceTransactionData| {
        t.subscription_id.as_ref().is_some_and(|x| x.id == s.meta.id)
            && t.status == FinanceTransactionStatus::Completed
            && !gone.contains(&t.meta.id)
    };
    // Moving to an account in another currency leaves older payments in the old one.
    let mut paid: Vec<Money> = vec![];
    for t in txs.iter().filter(is_payment) {
        match paid.iter_mut().find(|m| m.currency() == t.money.currency()) {
            Some(m) => *m = Money::new(m.amount() + t.money.amount(), m.currency())?,
            None => paid.push(t.money),
        }
    }
    let total = if paid.is_empty() {
        amount(&Money::new(Default::default(), s.money.currency())?)
    } else {
        paid.iter().map(amount).collect::<Vec<_>>().join(" + ")
    };
    let renew = if s.auto_renew { "On" } else { "Off" };
    let mut d = vec![
        Detail::Heading(s.title.as_str().into()),
        Detail::Text(s.description.as_str().into()),
        Detail::Kv("Status".into(), words(s.status.as_str()), tone),
        kv("Amount", amount(&s.money)),
        Detail::Big { value: total, unit: "", icon: None, side: vec!["paid so far".into()], tone: Tone::Fg },
        Detail::Gap,
        kv("Account", acc.name(&Some(s.account_id))),
    ];
    if s.budget_id.is_some() {
        d.push(kv("Budget", n.opt(&s.budget_id)));
    }
    d.push(kv("Started on", s.started_on.to_string()));
    if let Some(t) = s.trial_end_date {
        d.push(kv(if t < c.today() { "Trial ended" } else { "Trial ends" }, t.to_string()));
    }
    if bills {
        let when = format!("{} ({})", s.next_billing_date, rel_days(c.today(), s.next_billing_date));
        d.push(Detail::Kv("Next billing".into(), when, bill_tone));
    }
    d.push(kv("Auto-renew", renew));
    d.push(linked_txs("Payments", txs.iter().filter(is_payment)));
    d.push(n.attached("Contacts", &s.contacts));
    d.extend(ref_details(n, &s.tags, &s.resources));
    Ok(Item {
        id: s.meta.id,
        record: "Subscription",
        glyph: (glyph, tone),
        cells: vec![
            Cell::text(s.title.as_str()),
            Cell::keyed(amount(&s.money), money_key(&s.money)),
            if bills {
                day_cell(Some(s.next_billing_date)).tone(bill_tone)
            } else {
                Cell::keyed("—", Key::None).dim()
            },
            Cell::text(words(s.status.as_str())).tone(tone),
            Cell::text(acc.name(&Some(s.account_id))).dim(),
            Cell::text(n.opt(&s.budget_id)).dim(),
            day_cell(s.trial_end_date).dim(),
            Cell::text(renew).dim(),
            day_cell(Some(s.started_on)).dim(),
        ],
        status: words(s.status.as_str()),
        title: s.title.as_str().into(),
        details: d,
        archived: s.meta.archived_at.is_some(),
    })
}

/// `held`: the institute's accounts, each with its balance.
fn institute_item(i: &FinanceInstitute, n: &Names, held: &[(&FinanceAccount, Money)]) -> StoreResult<Item> {
    let ty = words(i.institute_type.as_str());
    let mut totals: Vec<Money> = vec![];
    for (_, b) in held {
        match totals.iter_mut().find(|m| m.currency() == b.currency()) {
            Some(m) => *m = Money::new(m.amount() + b.amount(), m.currency())?,
            None => totals.push(*b),
        }
    }
    let mut d = vec![Detail::Heading(i.title.as_str().into())];
    // One line for each currency: they can't be added up.
    d.extend(totals.iter().enumerate().map(|(k, m)| Detail::Big {
        value: amount(m),
        unit: "",
        icon: None,
        side: if k == 0 { vec!["held in all accounts".into()] } else { vec![] },
        tone: if m.amount().is_sign_negative() && !m.amount().is_zero() { Tone::Error } else { Tone::Ok },
    }));
    d.push(Detail::Gap);
    d.push(kv("Type", ty.clone()));
    if let Some(r) = &i.routing_no {
        d.push(kv("Routing number", r.as_str()));
    }
    d.push(linked("Accounts", held.iter().map(|(a, b)| (a.meta.id, a.title.as_str().to_string(), amount(b)))));
    d.push(n.attached("Locations", &i.locations));
    d.extend(ref_details(n, &i.tags, &i.resources));
    Ok(Item {
        id: i.meta.id,
        record: "FinanceInstitute",
        glyph: ("⌂", Tone::Fg),
        cells: vec![
            Cell::text(i.title.as_str()),
            Cell::text(ty.clone()).dim(),
            Cell::keyed(held.len().to_string(), Key::Num(held.len() as f64)),
            Cell::text(i.routing_no.as_ref().map(|r| r.as_str()).unwrap_or_default()).dim(),
            Cell::text(n.list(&i.locations)).dim(),
            Cell::text(n.list(&i.tags)).dim(),
        ],
        status: ty,
        title: i.title.as_str().into(),
        details: d,
        archived: i.meta.archived_at.is_some(),
    })
}

/// How an account got to its balance, for the block under its saved values.
#[derive(Debug, Clone, PartialEq)]
pub struct AccountFigures {
    /// The balance at the end of each of the last months, the current one last: the month's
    /// short name, the amount as a number (to draw it) and as text.
    pub months: Vec<(String, f64, String)>,
    /// The latest completed transactions: what, when, and what each did to the balance.
    pub latest: Vec<(String, String, String, Tone)>,
}

/// The figures of account `id`; `None` if there is no such account.
pub fn account_figures(cx: &Ctx<'_>, id: Id) -> StoreResult<Option<AccountFigures>> {
    const MONTHS: i64 = 4;
    const LATEST: usize = 5;
    let Some(a) = get::<FinanceAccount>(cx, id)? else { return Ok(None) };
    let mut txs: Vec<FinanceTransactionData> = all(cx, true)?;
    txs.retain(|t| t.status == FinanceTransactionStatus::Completed && t.effects().iter().any(|(x, _)| *x == id));
    txs.sort_by_key(|t| std::cmp::Reverse((t.effective_date(), t.meta.created_at)));
    let this_month = cx.clock.today().first_of_month();
    let months = (0..MONTHS)
        .rev()
        .filter_map(|back| this_month.checked_sub(jiff::Span::new().months(back)).ok())
        .map(|m| {
            let end = balance(id, a.currency, txs.iter().filter(|t| t.effective_date().date() <= m.last_of_month()));
            let n = end.amount().to_string().parse().unwrap_or(0.0);
            (m.strftime("%b").to_string(), n, amount(&end))
        })
        .collect();
    let latest = txs
        .iter()
        .take(LATEST)
        .filter_map(|t| {
            let (_, m) = t.effects().into_iter().find(|(x, _)| *x == id)?;
            let tone = if m.is_positive() { Tone::Ok } else { Tone::Fg };
            Some((t.description.as_str().to_string(), t.effective_date().date().to_string(), change(&m), tone))
        })
        .collect();
    Ok(Some(AccountFigures { months, latest }))
}

fn names(cx: &Ctx<'_>) -> StoreResult<Names> {
    let mut n = Names::load(cx)?;
    for b in all::<FinanceBudget>(cx, true)? {
        n.add(b.meta.id, b.title.as_str());
    }
    for i in all::<FinanceInstitute>(cx, true)? {
        n.add(i.meta.id, i.title.as_str());
    }
    for s in all::<SubscriptionData>(cx, true)? {
        n.add(s.meta.id, s.title.as_str());
    }
    Ok(n)
}

impl View for FinanceView {
    fn name(&self) -> &'static str {
        match self.which {
            Which::Transactions => "Transactions",
            Which::Accounts => "Accounts",
            Which::Budgets => "Budgets",
            Which::Subscriptions => "Subscriptions",
            Which::Institutes => "Institutes",
        }
    }
    fn columns(&self) -> Vec<Col> {
        match self.which {
            Which::Transactions => vec![
                always("Date", W::Fixed(10)).about("The day it happened, or is planned for."),
                always("Description", W::Flex(14)).about("What it was for."),
                always("Amount", W::Fixed(14)).number().about("What went out or came in, in the account's currency."),
                always("Status", W::Fixed(10)).badge().about("Planned, Completed, Cancelled or Reversed."),
                on("Account", W::Fixed(18)).about("The account it is paid from or into; both for a transfer."),
                on("Budget", W::Fixed(11)).about("The budget an expense counts against."),
                on("Tags", W::Fixed(11)).about("Its tags."),
                off("Type", W::Fixed(8)).about("Income, Expense or Transfer."),
                off("Subscription", W::Fixed(14)).about("The subscription it is a payment for."),
                off("Completed on", W::Fixed(12)).about("The day it happened; empty while it is planned."),
            ],
            Which::Accounts => vec![
                always("Title", W::Flex(14)).about("The account's name."),
                always("Balance", W::Fixed(15)).number().about("Everything completed on the account, added up."),
                always("Currency", W::Fixed(8)).about("The currency it is kept in."),
                on("Type", W::Fixed(11)).about("Checking, Savings, Credit card and so on."),
                on("Institute", W::Fixed(14)).about("The bank or other institute it is at. Cash has none."),
                on("Next review", W::Fixed(11)).about("When to look it over again. Red once that day has come."),
                off("Interest", W::Fixed(8)).number().about("Its yearly interest rate."),
                off("Last 4 digits", W::Fixed(12)).about("The end of the account number, to tell accounts apart."),
                off("Tags", W::Fixed(11)).about("Its tags."),
            ],
            Which::Budgets => vec![
                always("Title", W::Flex(14)).about("The budget's name."),
                always("Amount", W::Fixed(13)).number().about("How much there is to spend."),
                always("Spent", W::Fixed(13))
                    .number()
                    .about("Its completed expenses. The bar is the share of the amount."),
                always("Left", W::Fixed(13)).number().about("What remains. Red when more was spent than there was."),
                on("Period", W::Fixed(13)).about("Its first and last day."),
                on("Phase", W::Fixed(10)).badge().about("Upcoming, Active, Over or Ended."),
                off("Rollover", W::Fixed(14)).about("Whether unspent money carries on, and into which budget."),
                off("Tags", W::Fixed(11)).about("Its tags."),
            ],
            Which::Subscriptions => vec![
                always("Title", W::Flex(14)).about("The subscription's name."),
                always("Amount", W::Fixed(13)).number().about("What each payment costs."),
                always("Next billing", W::Fixed(12)).about("The day of the next payment. Red once it is due."),
                on("Status", W::Fixed(10)).badge().about("Trial, Active, Paused or Cancelled."),
                on("Account", W::Fixed(18)).about("The account it is paid from."),
                off("Budget", W::Fixed(14)).about("The budget its payments count against."),
                off("Trial ends", W::Fixed(10)).about("The last day of the free trial."),
                off("Auto-renew", W::Fixed(10)).about("Whether it renews by itself."),
                off("Started", W::Fixed(10)).about("The day it began."),
            ],
            Which::Institutes => vec![
                always("Title", W::Flex(16)).about("The institute's name."),
                always("Type", W::Fixed(16)).about("Bank, Credit union, Lender, Crypto exchange or Other."),
                on("Accounts", W::Fixed(8)).number().about("How many of your accounts are there."),
                off("Routing number", W::Fixed(18)).about("The number that identifies it in transfers."),
                off("Locations", W::Fixed(18)).about("Its branches among your places."),
                off("Tags", W::Fixed(11)).about("Its tags."),
            ],
        }
    }
    fn load(&self, cx: &Ctx<'_>, archived: bool) -> StoreResult<Vec<Item>> {
        let c = cx.clock;
        let n = names(cx)?;
        // Archived ones too: they still count in balances, budgets and totals.
        let mut txs: Vec<FinanceTransactionData> = all(cx, true)?;
        let gone = reversed(&txs);
        match self.which {
            Which::Transactions => {
                let acc = Accounts::load(cx)?;
                txs.retain(|t| archived || t.meta.archived_at.is_none());
                txs.sort_by_key(|t| std::cmp::Reverse(t.effective_date()));
                Ok(txs.iter().map(|t| tx_item(t, gone.contains(&t.meta.id), &acc, &n, c)).collect())
            }
            Which::Accounts => {
                let mut v: Vec<FinanceAccount> = all(cx, archived)?;
                v.sort_by_key(|a| a.title.as_str().to_lowercase());
                Ok(v.iter().map(|a| account_item(a, balance(a.meta.id, a.currency, &txs), &n, c)).collect())
            }
            Which::Budgets => {
                let mut v: Vec<FinanceBudget> = all(cx, archived)?;
                let place = |b: &FinanceBudget| match b.phase(c) {
                    BudgetPhase::Active => 0,
                    BudgetPhase::Upcoming => 1,
                    BudgetPhase::Ended => 2,
                };
                v.sort_by_key(|b| (place(b), std::cmp::Reverse(b.start), b.title.as_str().to_lowercase()));
                let mut out = vec![];
                for b in &v {
                    let id = b.meta.id;
                    let spent = cx.db.peek(async |tx| tx.budget_spent(id).await)?;
                    out.push(budget_item(b, spent, &txs, &n, c)?);
                }
                Ok(out)
            }
            Which::Subscriptions => {
                let acc = Accounts::load(cx)?;
                let mut v: Vec<SubscriptionData> = all(cx, archived)?;
                let place = |s: &SubscriptionData| match s.status {
                    SubscriptionStatus::Trial | SubscriptionStatus::Active => 0,
                    SubscriptionStatus::Paused => 1,
                    SubscriptionStatus::Cancelled => 2,
                };
                v.sort_by_key(|s| (place(s), s.next_billing_date));
                v.iter().map(|s| sub_item(s, &txs, &gone, &acc, &n, c)).collect()
            }
            Which::Institutes => {
                let accounts: Vec<FinanceAccount> = all(cx, false)?;
                let mut v: Vec<FinanceInstitute> = all(cx, archived)?;
                v.sort_by_key(|i| i.title.as_str().to_lowercase());
                v.iter()
                    .map(|i| {
                        let here = |a: &&FinanceAccount| a.institute_id.as_ref().is_some_and(|r| r.id == i.meta.id);
                        let held: Vec<_> =
                            accounts.iter().filter(here).map(|a| (a, balance(a.meta.id, a.currency, &txs))).collect();
                        institute_item(i, &n, &held)
                    })
                    .collect()
            }
        }
    }
    fn actions(&self) -> Vec<(Action, &'static str)> {
        match self.which {
            Which::Transactions => vec![
                (Action::Complete, "complete"),
                (Action::Cancel, "cancel"),
                (Action::Reinstate, "reinstate"),
                (Action::Reverse, "reverse"),
            ],
            Which::Accounts => {
                vec![(Action::MarkReviewed, "reviewed"), (Action::RecordOpeningBalance, "opening balance")]
            }
            Which::Subscriptions => {
                vec![
                    (Action::RecordPayment, "record payment"),
                    (Action::ConvertTrial, "start paying"),
                    (Action::Pause, "pause"),
                    (Action::Resume, "resume"),
                    (Action::Cancel, "cancel"),
                ]
            }
            _ => vec![],
        }
    }
    fn actions_for(&self, it: Option<&Item>) -> Vec<(Action, &'static str)> {
        let Some(it) = it else { return vec![] };
        let ok = |a: Action| match (self.which, it.status.as_str(), a) {
            (Which::Transactions, "Planned", a) => matches!(a, Action::Complete | Action::Cancel),
            (Which::Transactions, "Completed", a) => a == Action::Reverse,
            (Which::Transactions, "Cancelled", a) => a == Action::Reinstate,
            (Which::Transactions, ..) => false,
            (Which::Accounts, _, Action::RecordOpeningBalance) => {
                it.details.iter().any(|d| matches!(d, Detail::Kv(k, ..) if k == NO_OPENING))
            }
            (Which::Subscriptions, "Trial", a) => matches!(a, Action::ConvertTrial | Action::Cancel),
            (Which::Subscriptions, "Active", a) => {
                matches!(a, Action::RecordPayment | Action::Pause | Action::Cancel)
            }
            (Which::Subscriptions, "Paused", a) => matches!(a, Action::Resume | Action::Cancel),
            (Which::Subscriptions, _, a) => a == Action::Resume,
            _ => true,
        };
        self.actions().into_iter().filter(|(a, _)| ok(*a)).collect()
    }
    fn empty(&self) -> &'static str {
        match self.which {
            Which::Transactions => "no transactions yet (they need an account)",
            Which::Accounts => "no accounts yet",
            Which::Budgets => "no budgets yet",
            Which::Subscriptions => "no subscriptions yet",
            Which::Institutes => "no banks or institutes yet",
        }
    }
    fn new_form(&self, cx: &Ctx<'_>) -> StoreResult<Option<Form>> {
        match self.which {
            Which::Transactions => tx_form(cx, None),
            Which::Accounts => account_form(cx, None),
            Which::Budgets => budget_form(cx, None),
            Which::Subscriptions => sub_form(cx, None),
            Which::Institutes => institute_form(cx, None),
        }
        .map(Some)
    }
    fn edit_form(&self, cx: &Ctx<'_>, it: &Item) -> StoreResult<Option<Form>> {
        let id = it.id;
        Ok(Some(match self.which {
            Which::Transactions => match get::<FinanceTransactionData>(cx, id)? {
                Some(t) => tx_form(cx, Some(AnyTransaction::from_data(t)?))?,
                None => return Ok(None),
            },
            Which::Accounts => account_form(cx, get(cx, id)?)?,
            Which::Budgets => budget_form(cx, get(cx, id)?)?,
            Which::Subscriptions => match get::<SubscriptionData>(cx, id)? {
                Some(s) => sub_form(cx, Some(AnySubscription::from_data(s)?))?,
                None => return Ok(None),
            },
            Which::Institutes => institute_form(cx, get(cx, id)?)?,
        }))
    }
    fn act(&self, cx: &Ctx<'_>, action: Action, it: Option<&Item>) -> Act {
        let Some(it) = it else { return Act::Unhandled };
        let (id, c) = (it.id, cx.clock);
        let now = dt(c.now_civil());
        match (self.which, action) {
            (Which::Transactions, Action::Complete) => Act::Ask(
                Ask::new("completed when", Kind::DateTime, "complete")
                    .button("Complete")
                    .prefill(now)
                    .limits(completed_limits(cx, id)),
            ),
            (Which::Transactions, Action::Cancel) => {
                tx_step(cx, id, "cancel", |t| Ok(t.into_planned("cancel")?.try_cancel(c)?.into_data()))
            }
            (Which::Transactions, Action::Reinstate) => {
                tx_step(cx, id, "reinstate", |t| Ok(t.into_cancelled("reinstate")?.try_reinstate(c)?.into_data()))
            }
            (Which::Transactions, Action::Reverse) => Act::Ask(
                Ask::new("reversal description", Kind::Text, "reverse")
                    .button("Reverse")
                    .prefill(format!("Reversal: {}", it.title)),
            ),
            (Which::Accounts, Action::MarkReviewed) => {
                let next = c.today().checked_add(jiff::Span::new().months(3)).unwrap_or(c.today());
                Act::Ask(
                    Ask::new("next review date", Kind::Date, "reviewed")
                        .button("Mark reviewed")
                        .prefill(next.to_string())
                        .limits(Limits::any().after(At::Today, "must be after today")),
                )
            }
            (Which::Accounts, Action::RecordOpeningBalance) => Act::Ask(
                Ask::new("opening balance", Kind::Money, "opening")
                    .button("Record")
                    .hint("What the account held, or for a credit card or loan what it owed, when you started"),
            ),
            (Which::Subscriptions, Action::RecordPayment) => match payment_form(cx, id) {
                Ok(Some(f)) => Act::Form(Box::new(f)),
                Ok(None) => Act::Err("only an active subscription can be paid".into()),
                Err(e) => Act::Err(store_msg(&e)),
            },
            (Which::Subscriptions, Action::Pause) => sub_step(cx, id, "pause", |s| match s {
                AnySubscription::Active(s) => Ok(s.try_pause(c)?.into_data()),
                o => Err(DomainError::wrong_state(o.data().status, "pause")),
            }),
            (Which::Subscriptions, Action::Resume) => Act::Ask(
                Ask::new("next billing date", Kind::Date, "resume")
                    .button("Resume")
                    .prefill(c.today().to_string())
                    .limits(Limits::any().from(At::Today, "must be today or later")),
            ),
            (Which::Subscriptions, Action::Cancel) => sub_step(cx, id, "cancel", |s| match s {
                AnySubscription::Trial(s) => Ok(s.try_cancel(c)?.into_data()),
                AnySubscription::Active(s) => Ok(s.try_cancel(c)?.into_data()),
                AnySubscription::Paused(s) => Ok(s.try_cancel(c)?.into_data()),
                o => Err(DomainError::wrong_state(o.data().status, "cancel")),
            }),
            (Which::Subscriptions, Action::ConvertTrial) => sub_step(cx, id, "convert", |s| match s {
                AnySubscription::Trial(s) => Ok(s.try_convert(c)?.into_data()),
                o => Err(DomainError::wrong_state(o.data().status, "convert")),
            }),
            _ => Act::Unhandled,
        }
    }
    fn answer(&self, cx: &Ctx<'_>, tag: &'static str, it: Option<&Item>, text: &str) -> Act {
        let Some(it) = it else { return Act::Unhandled };
        let (id, c) = (it.id, cx.clock);
        let datetime = |s: &str| crate::input::parse_datetime(s, c.now_civil(), END_OF_DAY).map_err(|e| e.to_string());
        let date = |s: &str| crate::input::parse_date(s, c.now_civil()).map_err(|e| e.to_string());
        match tag {
            "complete" => match datetime(text) {
                Ok(at) => {
                    tx_step(cx, id, "complete", |t| Ok(t.into_planned("complete")?.try_complete(c, at)?.into_data()))
                }
                Err(e) => Act::Err(e),
            },
            "reverse" => {
                let Ok(desc) = NonEmptyString::parse(text) else { return Act::Err("a description is required".into()) };
                let Ok(Some(t)) = get::<FinanceTransactionData>(cx, id) else { return Act::Unhandled };
                let rev = match AnyTransaction::from_data(t)
                    .and_then(|t| t.into_completed("reverse"))
                    .and_then(|t| t.try_reverse(c, desc))
                {
                    Ok(r) => r.into_data(),
                    Err(e) => return err(e),
                };
                Act::from(cx.db.write(async |tx| tx.create_transaction(&rev).await), "reversed")
            }
            "reviewed" => match date(text) {
                Ok(next) => {
                    let r = cx.db.write(async |tx| {
                        let a: FinanceAccount = get_tx(tx, id).await?;
                        let after = a.clone().try_mark_reviewed(c, next)?;
                        tx.save_account("mark_reviewed", &a, &after).await
                    });
                    Act::from(r, "marked reviewed")
                }
                Err(e) => Act::Err(e),
            },
            "opening" => {
                let Ok(Some(a)) = get::<FinanceAccount>(cx, id) else { return Act::Unhandled };
                let m = match Money::parse(text, Some(a.currency)) {
                    Ok(m) => m,
                    Err(e) => return err(e),
                };
                let on = c.now_civil();
                let open = match a.try_record_opening_balance(c, m, on) {
                    Ok((_, t)) => t.into_data(),
                    Err(e) => return err(e),
                };
                Act::from(cx.db.write(async |tx| tx.create_transaction(&open).await), "opening balance recorded")
            }
            "resume" => match date(text) {
                Ok(next) => sub_step(cx, id, "resume", |s| match s {
                    AnySubscription::Paused(s) => Ok(s.try_resume(c, next)?.into_data()),
                    AnySubscription::Cancelled(s) => Ok(s.try_reactivate(c, next)?.into_data()),
                    o => Err(DomainError::wrong_state(o.data().status, "resume")),
                }),
                Err(e) => Act::Err(e),
            },
            _ => Act::Unhandled,
        }
    }
}

/// A record inside a write transaction (`NotFound` if missing).
async fn get_tx<T: idazmahai_store::Repo>(tx: &mut idazmahai_store::WriteTx<'_>, id: Id) -> StoreResult<T> {
    tx.load::<T>(id).await
}

fn tx_step(
    cx: &Ctx<'_>,
    id: Id,
    action: &'static str,
    f: impl FnOnce(AnyTransaction) -> DomainResult<FinanceTransactionData>,
) -> Act {
    let r = cx.db.write(async |tx| {
        let t: FinanceTransactionData = get_tx(tx, id).await?;
        let after = f(AnyTransaction::from_data(t.clone())?)?;
        tx.save_transaction(action, &t, &after).await
    });
    Act::from(r, action.replace('_', " "))
}

fn sub_step(
    cx: &Ctx<'_>,
    id: Id,
    action: &'static str,
    f: impl FnOnce(AnySubscription) -> DomainResult<SubscriptionData>,
) -> Act {
    let r = cx.db.write(async |tx| {
        let s: SubscriptionData = get_tx(tx, id).await?;
        let after = f(AnySubscription::from_data(s.clone())?)?;
        tx.save_subscription(action, &s, &after).await
    });
    Act::from(r, action.replace('_', " "))
}

// ───────────────────────────── forms ─────────────────────────────

/// The amount in field `i`, in `default` when no currency is typed.
fn read_amount(v: &mut Vals<'_>, i: usize, default: Option<CurrencyCode>) -> Option<Money> {
    let s = v.raw(i)?;
    let m = Money::parse(s, default).ok();
    if m.is_none() {
        // Fine with any currency: that is all that is missing.
        let bare = default.is_none() && Money::parse(&format!("{s} EUR"), None).is_ok();
        let why =
            if bare { "add the currency, as in 42.50 EUR" } else { "expected an amount, as in 42.50 or 42.50 EUR" };
        v.problem(Some(i), why);
    }
    m
}

/// Says so if an amount isn't more than nothing, or isn't in the currency it has to be in.
fn check_amount(v: &mut Vals<'_>, i: usize, m: Option<Money>, needs: Option<(CurrencyCode, &str)>) {
    let Some(m) = m else { return };
    if !m.is_positive() {
        v.problem(Some(i), "amount must be more than 0");
    }
    if let Some((c, whose)) = needs
        && m.currency() != c
    {
        v.problem(Some(i), format!("currency must match the {whose} ({})", c.code()));
    }
}

/// Paying an active subscription: when, and when the next payment is due.
fn payment_form(cx: &Ctx<'_>, id: Id) -> StoreResult<Option<Form>> {
    let Some(s) = get::<SubscriptionData>(cx, id)? else { return Ok(None) };
    if s.status != SubscriptionStatus::Active {
        return Ok(None);
    }
    let budget = match &s.budget_id {
        Some(b) => get::<FinanceBudget>(cx, b.id)?,
        None => None,
    };
    let due = s.next_billing_date;
    let next = due.checked_add(jiff::Span::new().months(1)).unwrap_or(due);
    let f = Form::new(format!("Record payment — {}", s.title.as_str()), "payment", true)
        .field(Field::new("Paid when", Kind::DateTime).req().prefill(dt(cx.clock.now_civil())))
        .field(Field::new("Next billing date", Kind::Date).req().prefill(next.to_string()))
        .limit(0, move |_| {
            let l = Limits::any().not_future(At::Now);
            match &budget {
                Some(b) => in_budget(l, b),
                None => l,
            }
        })
        .limit(1, move |_| Limits::any().after(At::Day(due), format!("must be after {due}, the billing being paid")))
        .save_label("Record payment");
    Ok(Some(f.rules(&[("FT5", 0), ("SU4", 1)]).plan(cx.clock, move |v| {
        let c = v.clock;
        let (paid, next) = (v.datetime(0, END_OF_DAY), v.date(1));
        v.stop()?;
        let AnySubscription::Active(sub) = v.ok(None, AnySubscription::from_data(s.clone()))? else { return None };
        let (after, payment) = v.ok(None, sub.try_record_payment(c, paid?, next?))?;
        let before = s.clone();
        Some(save(move |tx| {
            Box::pin(async move {
                tx.save_subscription("record_payment", &before, after.data()).await?;
                tx.create_transaction(payment.data()).await?;
                Ok(Some(before.meta.id))
            })
        }))
    })))
}

/// Inside a budget's dates.
fn in_budget(l: Limits, b: &FinanceBudget) -> Limits {
    let why = format!("the budget \"{}\" covers {} to {}", b.title.as_str(), b.start, b.end);
    l.from(At::Day(b.start), why.clone()).until(At::Day(b.end), why)
}

/// When a planned transaction can have happened: up to now, and inside its budget's dates.
fn completed_limits(cx: &Ctx<'_>, id: Id) -> Limits {
    let Ok(Some(t)) = get::<FinanceTransactionData>(cx, id) else { return Limits::any().not_future(At::Now) };
    let l = Limits::any().not_future(At::NowIn(t.tz.tz()));
    match t.budget_id.and_then(|b| get::<FinanceBudget>(cx, b.id).ok().flatten()) {
        Some(b) => in_budget(l, &b),
        None => l,
    }
}

fn tx_form(cx: &Ctx<'_>, t: Option<AnyTransaction>) -> StoreResult<Form> {
    let d = t.as_ref().map(|t| t.data().clone());
    let g = |f: fn(&FinanceTransactionData) -> Option<String>| d.as_ref().and_then(f);
    let accounts = Accounts::load(cx)?;
    let cur: HashMap<Id, CurrencyCode> = accounts.0.iter().map(|(k, a)| (*k, a.currency)).collect();
    let mut f = Form::new(
        d.as_ref().map_or("New transaction".into(), |d| format!("Edit transaction — {}", d.description.as_str())),
        "transaction",
        d.is_none(),
    )
    .field(
        Field::new("Type", Kind::Choice)
            .req()
            .opts(Opt::enums(FinanceTransactionType::ALL))
            .saved(g(|d| Some(d.transaction_type.as_str().into()))),
    )
    .field(Field::new("Description", Kind::Text).req().saved(g(|d| Some(d.description.as_str().into()))))
    .field(Field::new("Amount", Kind::Money).req().saved(g(|d| Some(money_input(&d.money)))))
    .field(
        Field::new("From account", Kind::Choice)
            .opts(account_opts(cx)?)
            .saved(g(|d| d.account_from.as_ref().map(|r| r.id.to_string()))),
    )
    .field(
        Field::new("To account", Kind::Choice)
            .opts(account_opts(cx)?)
            .saved(g(|d| d.account_to.as_ref().map(|r| r.id.to_string()))),
    )
    .field(Field::new("Amount received", Kind::Money).saved(g(|d| d.money_to.as_ref().map(money_input))))
    .field(Field::new("When", Kind::DateTime).req().saved(g(|d| Some(dt(d.planned_for)))))
    .field(
        Field::new("Status", Kind::Choice)
            .req()
            .opts(vec![Opt::new("Planned", "Planned"), Opt::new("Completed", "Completed")])
            .saved(g(|d| Some(d.status.as_str().into()))),
    )
    .field(
        Field::new("Budget", Kind::Choice)
            .opts(budget_opts(cx)?)
            .saved(g(|d| d.budget_id.as_ref().map(|r| r.id.to_string()))),
    )
    .field(Field::new("Tags", Kind::Multi).opts(tag_opts(cx)?).creates(Creates::Tag).saved(g(|d| keys(&d.tags))));
    match d.as_ref().map(|d| d.status) {
        None => {
            f.fields[0] = f.fields[0].clone().prefill("Expense");
            f.fields[6] = f.fields[6].clone().prefill(dt(cx.clock.now_civil()));
            f.fields[7] = f.fields[7].clone().prefill("Completed");
        }
        Some(FinanceTransactionStatus::Planned) => f.fields[7] = f.fields[7].clone().read_only(),
        // Completed or cancelled: only the description and tags change (FT9).
        Some(_) => {
            for i in [0, 2, 3, 4, 5, 6, 7, 8] {
                f.fields[i] = f.fields[i].clone().read_only();
            }
        }
    }
    let rules = [
        ("FT1", 2),
        ("FT2", 3),
        ("FT3", 2),
        ("FT4", 5),
        ("FT5", 6),
        ("FT6", 3),
        ("FT8", 8),
        ("account_from", 3),
        ("account_to", 4),
        ("money_to", 5),
    ];
    let budgets: HashMap<Id, FinanceBudget> =
        all::<FinanceBudget>(cx, true)?.into_iter().map(|b| (b.meta.id, b)).collect();
    // Which fields there are depends on the type; the amount received only counts when the two
    // accounts keep different currencies.
    let is = |p: &Peers<'_>, t: FinanceTransactionType| p.choice(0) == Some(t.as_str());
    let shown_cur = cur.clone();
    let f = f
        .show_if(3, move |p| !is(p, FinanceTransactionType::Income))
        .show_if(4, move |p| !is(p, FinanceTransactionType::Expense))
        .show_if(5, move |p| {
            let of = |i| p.id(i).and_then(|a| shown_cur.get(&a));
            is(p, FinanceTransactionType::Transfer) && matches!((of(3), of(4)), (Some(a), Some(b)) if a != b)
        })
        .show_if(8, move |p| is(p, FinanceTransactionType::Expense));
    let default_cur = main_currency(cx)?;
    let budget_cur: HashMap<Id, CurrencyCode> = budgets.iter().map(|(k, b)| (*k, b.money.currency())).collect();
    let f = f.limit(6, move |p| {
        let mut l = Limits::any();
        if p.choice(7) == Some("Completed") {
            l = l.not_future(At::Now);
        }
        match p.id(8).filter(|_| is(p, FinanceTransactionType::Expense)).and_then(|b| budgets.get(&b)) {
            Some(b) => in_budget(l, b),
            None => l,
        }
    });
    Ok(f.rules(&rules).plan(cx.clock, move |v| {
        let c = v.clock;
        let ty = v.choice_as(0, FinanceTransactionType::parse);
        let desc = v.text(1);
        let from = v.raw(3).and_then(|_| v.id(3));
        let to = v.raw(4).and_then(|_| v.id(4));
        let from_cur = from.and_then(|i| cur.get(&i).copied());
        let to_cur = to.and_then(|i| cur.get(&i).copied());
        // The amount is in the currency of the account it leaves, or goes into if it is income.
        let own_cur = from_cur.or(to_cur);
        let amount = read_amount(v, 2, own_cur.or(default_cur));
        check_amount(v, 2, amount, own_cur.map(|c| (c, "account")));
        let money_to = read_amount(v, 5, to_cur);
        check_amount(v, 5, money_to, to_cur.map(|c| (c, "account")));
        let when = v.datetime(6, END_OF_DAY);
        let completed = v.choice(7) == Some("Completed");
        let budget = v.raw(8).and_then(|_| v.id(8));
        let tags = refs(v.ids(9));
        if let (Some(m), Some(b)) = (amount, budget.and_then(|b| budget_cur.get(&b)))
            && m.currency() != *b
        {
            v.problem(Some(8), format!("that budget is in {}, not {}", b.code(), m.currency().code()));
        }
        match ty {
            Some(FinanceTransactionType::Expense) if from.is_none() => {
                v.problem(Some(3), "choose the account it is paid from")
            }
            Some(FinanceTransactionType::Income) if to.is_none() => {
                v.problem(Some(4), "choose the account it goes into")
            }
            Some(FinanceTransactionType::Transfer) => match (from, to) {
                (None, _) => v.problem(Some(3), "choose the account it leaves"),
                (_, None) => v.problem(Some(4), "choose the account it goes into"),
                (Some(a), Some(b)) if a == b => v.problem(Some(4), "choose two different accounts"),
                _ if from_cur != to_cur && v.raw(5).is_none() => {
                    let code = to_cur.map(|c| c.code()).unwrap_or_default();
                    v.problem(Some(5), format!("enter the amount received in {code}"));
                }
                _ => {}
            },
            _ => {}
        }
        v.stop()?;
        let (ty, desc, amount, when) = (ty?, desc?, amount?, when?);
        let (from, to) = match ty {
            FinanceTransactionType::Expense => (from, None),
            FinanceTransactionType::Income => (None, to),
            FinanceTransactionType::Transfer => (from, to),
        };
        // Editing a planned payment keeps it a payment.
        let subscription_id = t.as_ref().and_then(|t| t.data().subscription_id);
        let n = NewTransaction {
            transaction_type: ty,
            money: amount,
            money_to: if ty == FinanceTransactionType::Transfer { money_to } else { None },
            description: desc.clone(),
            account_from: from.map(Ref::new),
            account_to: to.map(Ref::new),
            budget_id: budget.map(Ref::new),
            subscription_id,
            planned_for: when,
            tags: tags.clone(),
        };
        let Some(any) = &t else {
            let data = if completed {
                v.ok(None, FinanceTransaction::try_new_completed(c, n, when))?.into_data()
            } else {
                v.ok(None, FinanceTransaction::try_new(c, n))?.into_data()
            };
            let id = data.meta.id;
            return Some(save(move |tx| {
                Box::pin(async move {
                    tx.create_transaction(&data).await?;
                    Ok(Some(id))
                })
            }));
        };
        let before = any.data().clone();
        let mut out = vec![];
        match any.clone() {
            AnyTransaction::Planned(p) => {
                if [0, 1, 2, 3, 4, 5, 6, 8, 9].iter().any(|&i| v.changed(i)) {
                    let p = v.ok(None, p.try_update(c, n))?;
                    out.push(("update", p.into_data()));
                }
            }
            AnyTransaction::Completed(mut p) => {
                if v.changed(1) {
                    p = v.at(1, p.try_update_description(c, desc))?;
                    out.push(("update_description", p.data().clone()));
                }
                if v.changed(9) {
                    p = v.at(9, p.set_tags(c, tags))?;
                    out.push(("set_tags", p.data().clone()));
                }
            }
            AnyTransaction::Cancelled(mut p) => {
                if v.changed(9) {
                    p = v.at(9, p.set_tags(c, tags))?;
                    out.push(("set_tags", p.data().clone()));
                }
                if v.changed(1) {
                    v.problem(Some(1), "reinstate the transaction to change it");
                    return None;
                }
            }
        }
        Some(save_steps!(before.clone(), out, before.meta.id, save_transaction))
    }))
}

fn account_form(cx: &Ctx<'_>, a: Option<FinanceAccount>) -> StoreResult<Form> {
    let g = |f: fn(&FinanceAccount) -> Option<String>| a.as_ref().and_then(f);
    let mut f = Form::new(
        a.as_ref().map_or("New account".into(), |a| format!("Edit account — {}", a.title.as_str())),
        "account",
        a.is_none(),
    )
    .field(
        Field::new("Type", Kind::Choice)
            .req()
            .opts(FinanceAccountType::ALL.iter().map(|t| Opt::new(t.as_str(), words(t.as_str()))).collect())
            .saved(g(|a| Some(a.account_type.as_str().into()))),
    )
    .field(Field::new("Title", Kind::Text).req().saved(g(|a| Some(a.title.as_str().into()))))
    .field(Field::new("Description", Kind::Long).req().saved(g(|a| Some(a.description.as_str().into()))))
    .field(Field::new("Institute", Kind::Choice).opts(institute_opts(cx)?).saved(g(|a| key(&a.institute_id))))
    .field(
        Field::new("Last 4 digits", Kind::Text)
            .thirds(1)
            .saved(g(|a| a.account_no_last4.as_ref().map(|l| l.as_str().into()))),
    )
    .field(Field::new("Currency", Kind::Currency).req().saved(g(|a| Some(a.currency.code().into()))))
    .field(Field::new("Interest", Kind::Percent).saved(g(|a| a.interest_rate.map(|p| p.to_string()))))
    .field(Field::new("Review date", Kind::Date).req().saved(g(|a| Some(a.review_date.to_string()))))
    .field(Field::new("Tags", Kind::Multi).opts(tag_opts(cx)?).creates(Creates::Tag).saved(g(|a| keys(&a.tags))))
    .field(
        Field::new("Links", Kind::Multi)
            .opts(resource_opts(cx)?)
            .creates(Creates::Resource)
            .saved(g(|a| keys(&a.resources))),
    );
    if a.is_some() {
        f.fields[0] = f.fields[0].clone().read_only();
        f.fields[3] = f.fields[3].clone().read_only();
    } else {
        f.fields[0] = f.fields[0].clone().prefill("Checking");
        f.fields[5] = f.fields[5].clone().prefill(main_currency(cx)?.map_or("EUR", |c| c.code()));
        let review = cx.clock.today().checked_add(jiff::Span::new().months(3)).unwrap_or(cx.clock.today());
        f.fields[7] = f.fields[7].clone().prefill(review.to_string());
    }
    let f = f.show_if(3, |p| p.choice(0) != Some(FinanceAccountType::Cash.as_str()));
    Ok(f.rules(&[("FA1", 3), ("FA6", 5), ("FA8", 7)]).plan(cx.clock, move |v| {
        let c = v.clock;
        let ty = v.choice_as(0, FinanceAccountType::parse);
        let (title, desc) = (v.text(1), v.text(2));
        let inst = v.raw(3).and_then(|_| v.id(3)).map(Ref::new);
        let last4 = v
            .raw(4)
            .and_then(|s| Last4::parse(s).map_err(|_| v.problem(Some(4), "last 4 digits must be 4 numbers")).ok());
        if a.is_none() && inst.is_none() && ty.is_some_and(|t| t != FinanceAccountType::Cash) {
            v.problem(Some(3), "choose the institute it is at (only cash has none)");
        }
        let cur = v.currency(5);
        let rate = v.percent(6);
        let review = v.date(7);
        let (tags, res) = (refs(v.ids(8)), refs(v.ids(9)));
        v.stop()?;
        let (ty, title, desc, cur, review) = (ty?, title?, desc?, cur?, review?);
        let Some(a) = &a else {
            let n = NewAccount {
                institute_id: inst,
                account_type: ty,
                title,
                description: desc,
                account_no_last4: last4,
                currency: cur,
                interest_rate: rate,
                review_date: review,
            };
            let mut acc = v.ok(None, FinanceAccount::try_new(c, n))?;
            if !tags.is_empty() {
                acc = v.at(8, acc.set_tags(c, tags))?;
            }
            if !res.is_empty() {
                acc = v.at(9, acc.set_resources(c, res))?;
            }
            let id = acc.meta.id;
            return Some(save(move |tx| {
                Box::pin(async move {
                    tx.create_account(&acc).await?;
                    Ok(Some(id))
                })
            }));
        };
        let mut cur_a = a.clone();
        let mut out = vec![];
        if [1, 2, 4, 6].iter().any(|&i| v.changed(i)) {
            cur_a = v.ok(None, cur_a.try_update(c, title, desc, last4, rate))?;
            out.push(("update", cur_a.clone()));
        }
        if v.changed(5) {
            cur_a = v.at(5, cur_a.try_set_currency(c, cur))?;
            out.push(("set_currency", cur_a.clone()));
        }
        if v.changed(7) {
            cur_a = v.at(7, cur_a.try_set_review_date(c, review))?;
            out.push(("set_review_date", cur_a.clone()));
        }
        if v.changed(8) {
            cur_a = v.at(8, cur_a.set_tags(c, tags))?;
            out.push(("set_tags", cur_a.clone()));
        }
        if v.changed(9) {
            cur_a = v.at(9, cur_a.set_resources(c, res))?;
            out.push(("set_resources", cur_a.clone()));
        }
        Some(save_steps!(a.clone(), out, a.meta.id, save_account))
    }))
}

/// The module's own settings.
pub fn options() -> Vec<Choice> {
    vec![Choice::new(
        CURRENCY,
        "Default currency",
        "For new accounts, and for amounts typed without one when no account is chosen. Empty means the one most of your accounts use.",
        Allowed::Typed(Kind::Currency),
    )]
}

/// Key of the default currency in the module's settings.
const CURRENCY: &str = "currency";

/// The currency for amounts typed without one: the one chosen in the settings, or else the one
/// most accounts use.
fn main_currency(cx: &Ctx<'_>) -> StoreResult<Option<CurrencyCode>> {
    if let Some(c) = cx.options.get(Module::Finance, CURRENCY).and_then(|s| parse_currency(s).ok()) {
        return Ok(Some(c));
    }
    let mut accounts: Vec<FinanceAccount> = all(cx, false)?;
    accounts.sort_by_key(|a| a.meta.created_at);
    // Of two used as often, the one that was there first.
    let used = |c: CurrencyCode| accounts.iter().filter(|a| a.currency == c).count();
    Ok(accounts.iter().rev().map(|a| a.currency).max_by_key(|c| used(*c)))
}

fn budget_form(cx: &Ctx<'_>, b: Option<FinanceBudget>) -> StoreResult<Form> {
    let g = |f: fn(&FinanceBudget) -> Option<String>| b.as_ref().and_then(f);
    let default_cur = match &b {
        Some(b) => Some(b.money.currency()),
        None => main_currency(cx)?,
    };
    let budgets: HashMap<Id, FinanceBudget> =
        all::<FinanceBudget>(cx, true)?.into_iter().map(|b| (b.meta.id, b)).collect();
    let me = b.as_ref().map(|b| b.meta.id.to_string());
    let others = budget_opts(cx)?.into_iter().filter(|o| Some(&o.key) != me.as_ref()).collect();
    let mut f = Form::new(
        b.as_ref().map_or("New budget".into(), |b| format!("Edit budget — {}", b.title.as_str())),
        "budget",
        b.is_none(),
    )
    .field(Field::new("Title", Kind::Text).req().saved(g(|b| Some(b.title.as_str().into()))))
    .field(Field::new("Description", Kind::Long).req().saved(g(|b| Some(b.description.as_str().into()))))
    .field(Field::new("Amount", Kind::Money).req().saved(g(|b| Some(money_input(&b.money)))))
    .field(Field::new("Start", Kind::Date).req().saved(g(|b| Some(b.start.to_string()))))
    .field(Field::new("End", Kind::Date).req().saved(g(|b| Some(b.end.to_string()))))
    .range(3, 4)
    .field(
        Field::new("Roll over unused", Kind::Bool)
            .saved(g(|b| Some(if b.rollover_unused { "yes" } else { "no" }.into()))),
    )
    .field(Field::new("Rolls into", Kind::Choice).opts(others).saved(g(|b| key(&b.rolls_into))))
    .show_if(6, |p| p.choice(5) == Some("yes"))
    .field(Field::new("Tags", Kind::Multi).opts(tag_opts(cx)?).creates(Creates::Tag).saved(g(|b| keys(&b.tags))));
    if b.is_none() {
        let today = cx.clock.today();
        let first = today.first_of_month();
        f.fields[3] = f.fields[3].clone().prefill(first.to_string());
        f.fields[4] = f.fields[4].clone().prefill(today.last_of_month().to_string());
        f.fields[5] = f.fields[5].clone().prefill("no");
    }
    let f = f.limit(4, |p| match p.date(3) {
        Some(s) => Limits::any().from(At::Day(s), "must be on or after the start"),
        None => Limits::any(),
    });
    Ok(f.rules(&[("FB1", 4), ("FB2", 6), ("FB3", 6), ("FB4", 3), ("FB5", 2), ("FB6", 0)]).plan(cx.clock, move |v| {
        let c = v.clock;
        let (title, desc) = (v.text(0), v.text(1));
        let amount = read_amount(v, 2, default_cur);
        check_amount(v, 2, amount, None);
        let (start, end) = (v.date(3), v.date(4));
        let roll = v.bool(5);
        let into = v.raw(6).and_then(|_| v.id(6));
        if let Some(next) = into.and_then(|i| budgets.get(&i)) {
            if end.is_some_and(|e| next.start <= e) {
                v.problem(Some(6), "the next budget must start after this one ends");
            }
            if let Some(m) = amount
                && m.currency() != next.money.currency()
            {
                v.problem(Some(6), format!("the next budget must be in {} too", m.currency().code()));
            }
        }
        let into = into.map(Ref::new);
        let tags = refs(v.ids(7));
        v.stop()?;
        let (title, desc, amount, start, end) = (title?, desc?, amount?, start?, end?);
        if end < start {
            v.problem(Some(4), "must be on or after the start");
            return None;
        }
        let Some(b) = &b else {
            let mut n = v.ok(None, FinanceBudget::try_new(c, title, desc, amount, start, end, roll))?;
            if into.is_some() {
                n = v.at(6, n.try_set_rollover(c, roll, into))?;
            }
            if !tags.is_empty() {
                n = v.at(7, n.set_tags(c, tags))?;
            }
            let id = n.meta.id;
            return Some(save(move |tx| {
                Box::pin(async move {
                    tx.create_budget(&n).await?;
                    Ok(Some(id))
                })
            }));
        };
        let mut cur = b.clone();
        let mut out = vec![];
        if (0..=4).any(|i| v.changed(i)) {
            cur = v.ok(None, cur.try_update(c, title, desc, amount, start, end))?;
            out.push(("update", cur.clone()));
        }
        if v.changed(5) || v.changed(6) {
            cur = v.ok(Some(6), cur.try_set_rollover(c, roll, into))?;
            out.push(("set_rollover", cur.clone()));
        }
        if v.changed(7) {
            cur = v.at(7, cur.set_tags(c, tags))?;
            out.push(("set_tags", cur.clone()));
        }
        Some(save_steps!(b.clone(), out, b.meta.id, save_budget))
    }))
}

#[allow(clippy::too_many_arguments)]
fn sub_edit<S: NotCancelled>(
    mut s: Subscription<S>,
    v: &mut Vals<'_>,
    title: NonEmptyString,
    desc: NonEmptyString,
    m: Money,
    budget: Option<Ref<FinanceBudget>>,
    auto: bool,
    account: Ref<FinanceAccount>,
    dates: (Date, Option<Date>, Date),
    out: &mut Vec<(&'static str, SubscriptionData)>,
) -> Option<Subscription<S>> {
    let c = v.clock;
    if [0, 1, 2, 4, 8].iter().any(|&i| v.changed(i)) {
        s = v.ok(None, s.try_update(c, title, desc, m, budget, auto))?;
        out.push(("update", s.data().clone()));
    }
    if v.changed(3) {
        s = v.at(3, s.try_change_account(c, account))?;
        out.push(("change_account", s.data().clone()));
    }
    if [5, 6, 7].iter().any(|&i| v.changed(i)) {
        s = v.ok(None, s.try_set_dates(c, dates.0, dates.1, dates.2))?;
        out.push(("set_dates", s.data().clone()));
    }
    Some(s)
}

fn sub_form(cx: &Ctx<'_>, s: Option<AnySubscription>) -> StoreResult<Form> {
    let d = s.as_ref().map(|s| s.data().clone());
    let g = |f: fn(&SubscriptionData) -> Option<String>| d.as_ref().and_then(f);
    let accounts = Accounts::load(cx)?;
    let cur: HashMap<Id, CurrencyCode> = accounts.0.iter().map(|(k, a)| (*k, a.currency)).collect();
    let default_cur = main_currency(cx)?;
    let budget_cur: HashMap<Id, CurrencyCode> =
        all::<FinanceBudget>(cx, true)?.into_iter().map(|b| (b.meta.id, b.money.currency())).collect();
    let mut f = Form::new(
        d.as_ref().map_or("New subscription".into(), |d| format!("Edit subscription — {}", d.title.as_str())),
        "subscription",
        d.is_none(),
    )
    .field(Field::new("Title", Kind::Text).req().saved(g(|d| Some(d.title.as_str().into()))))
    .field(Field::new("Description", Kind::Long).req().saved(g(|d| Some(d.description.as_str().into()))))
    .field(Field::new("Amount", Kind::Money).req().saved(g(|d| Some(money_input(&d.money)))))
    .field(
        Field::new("Account", Kind::Choice)
            .req()
            .opts(account_opts(cx)?)
            .saved(g(|d| Some(d.account_id.id.to_string()))),
    )
    .field(Field::new("Budget", Kind::Choice).opts(budget_opts(cx)?).saved(g(|d| key(&d.budget_id))))
    .field(Field::new("Started on", Kind::Date).req().saved(g(|d| Some(d.started_on.to_string()))))
    .field(Field::new("Trial ends", Kind::Date).saved(g(|d| d.trial_end_date.map(|t| t.to_string()))))
    .field(Field::new("Next billing", Kind::Date).req().saved(g(|d| Some(d.next_billing_date.to_string()))))
    .field(Field::new("Auto-renew", Kind::Bool).saved(g(|d| Some(if d.auto_renew { "yes" } else { "no" }.into()))))
    .field(
        Field::new("Contacts", Kind::Multi)
            .opts(contact_opts(cx)?)
            .creates(Creates::Contact)
            .saved(g(|d| keys(&d.contacts))),
    )
    .field(Field::new("Tags", Kind::Multi).opts(tag_opts(cx)?).creates(Creates::Tag).saved(g(|d| keys(&d.tags))))
    .field(
        Field::new("Links", Kind::Multi)
            .opts(resource_opts(cx)?)
            .creates(Creates::Resource)
            .saved(g(|d| keys(&d.resources))),
    );
    if d.is_some() {
        if d.as_ref().is_some_and(|d| d.status == SubscriptionStatus::Cancelled) {
            for i in [0, 1, 2, 3, 4, 5, 6, 7, 8] {
                f.fields[i] = f.fields[i].clone().read_only();
            }
        }
    } else {
        let today = cx.clock.today();
        f.fields[5] = f.fields[5].clone().prefill(today.to_string());
        let next = today.checked_add(jiff::Span::new().months(1)).unwrap_or(today);
        f.fields[7] = f.fields[7].clone().prefill(next.to_string());
        f.fields[8] = f.fields[8].clone().prefill("yes");
    }
    for (i, why) in [(6, "a trial can't end before the start date"), (7, "next billing can't be before the start date")]
    {
        f = f.limit(i, move |p| match p.date(5) {
            Some(s) => Limits::any().from(At::Day(s), why),
            None => Limits::any(),
        });
    }
    Ok(f.rules(&[("SU1", 6), ("SU3", 2), ("SU4", 7), ("SU5", 3)]).plan(cx.clock, move |v| {
        let c = v.clock;
        let (title, desc) = (v.text(0), v.text(1));
        let account = v.id(3);
        let own_cur = account.and_then(|a| cur.get(&a).copied());
        let m = read_amount(v, 2, own_cur.or(default_cur));
        check_amount(v, 2, m, own_cur.map(|c| (c, "account")));
        let budget = v.raw(4).and_then(|_| v.id(4));
        if let (Some(m), Some(b)) = (m, budget.and_then(|b| budget_cur.get(&b)))
            && m.currency() != *b
        {
            v.problem(Some(4), format!("that budget is in {}, not {}", b.code(), m.currency().code()));
        }
        let budget = budget.map(Ref::new);
        let (started, trial, next) = (v.date(5), v.date(6), v.date(7));
        let auto = v.bool(8);
        if trial.is_none() && v.raw(6).is_none() && matches!(s, Some(AnySubscription::Trial(_))) {
            v.problem(Some(6), "a trial needs an end date");
        }
        let (contacts, tags, res) = (refs(v.ids(9)), refs(v.ids(10)), refs(v.ids(11)));
        v.stop()?;
        let (title, desc, m, account, started, next) = (title?, desc?, m?, Ref::new(account?), started?, next?);
        let Some(any) = &s else {
            let n = NewSubscription {
                account_id: account,
                budget_id: budget,
                title,
                description: desc,
                money: m,
                started_on: started,
                trial_end_date: trial,
                next_billing_date: next,
                auto_renew: auto,
            };
            let mut data = if trial.is_some() {
                v.ok(None, Subscription::try_new(c, n))?.into_data()
            } else {
                v.ok(None, Subscription::try_new_active(c, n))?.into_data()
            };
            data.contacts = contacts;
            data.tags = tags;
            data.resources = res;
            let id = data.meta.id;
            return Some(save(move |tx| {
                Box::pin(async move {
                    tx.create_subscription(&data).await?;
                    Ok(Some(id))
                })
            }));
        };
        let before = any.data().clone();
        let mut out = vec![];
        macro_rules! lists {
            ($s:expr) => {{
                let mut s = $s;
                if v.changed(9) {
                    s = v.at(9, s.set_contacts(c, contacts.clone()))?;
                    out.push(("set_contacts", s.data().clone()));
                }
                if v.changed(10) {
                    s = v.at(10, s.set_tags(c, tags.clone()))?;
                    out.push(("set_tags", s.data().clone()));
                }
                if v.changed(11) {
                    s = v.at(11, s.set_resources(c, res.clone()))?;
                    out.push(("set_resources", s.data().clone()));
                }
                let _ = s;
            }};
        }
        match any.clone() {
            AnySubscription::Trial(x) => {
                lists!(sub_edit(x, v, title, desc, m, budget, auto, account, (started, trial, next), &mut out)?)
            }
            AnySubscription::Active(x) => {
                lists!(sub_edit(x, v, title, desc, m, budget, auto, account, (started, trial, next), &mut out)?)
            }
            AnySubscription::Paused(x) => {
                lists!(sub_edit(x, v, title, desc, m, budget, auto, account, (started, trial, next), &mut out)?)
            }
            AnySubscription::Cancelled(x) => lists!(x),
        }
        Some(save_steps!(before.clone(), out, before.meta.id, save_subscription))
    }))
}

fn institute_form(cx: &Ctx<'_>, i: Option<FinanceInstitute>) -> StoreResult<Form> {
    let g = |f: fn(&FinanceInstitute) -> Option<String>| i.as_ref().and_then(f);
    let mut f = Form::new(
        i.as_ref().map_or("New institute".into(), |i| format!("Edit institute — {}", i.title.as_str())),
        "institute",
        i.is_none(),
    )
    .field(Field::new("Title", Kind::Text).req().saved(g(|i| Some(i.title.as_str().into()))))
    .field(
        Field::new("Type", Kind::Choice)
            .req()
            .opts(Opt::enums(FinanceInstituteType::ALL))
            .saved(g(|i| Some(i.institute_type.as_str().into()))),
    )
    .field(
        Field::new("Routing number", Kind::Text)
            .thirds(1)
            .saved(g(|i| i.routing_no.as_ref().map(|r| r.as_str().into()))),
    )
    .field(
        Field::new("Locations", Kind::Multi)
            .opts(location_opts(cx)?)
            .creates(Creates::Location)
            .saved(g(|i| keys(&i.locations))),
    )
    .field(Field::new("Tags", Kind::Multi).opts(tag_opts(cx)?).creates(Creates::Tag).saved(g(|i| keys(&i.tags))))
    .field(
        Field::new("Links", Kind::Multi)
            .opts(resource_opts(cx)?)
            .creates(Creates::Resource)
            .saved(g(|i| keys(&i.resources))),
    );
    if i.is_none() {
        f.fields[1] = f.fields[1].clone().prefill("Bank");
    }
    Ok(f.plan(cx.clock, move |v| {
        let c = v.clock;
        let title = v.text(0);
        let ty = v.choice_as(1, FinanceInstituteType::parse);
        let routing = v.raw(2).and_then(|s| RoutingNumber::parse(s).map_err(|e| v.problem(Some(2), plain(&e))).ok());
        let (locs, tags, res) = (refs(v.ids(3)), refs(v.ids(4)), refs(v.ids(5)));
        v.stop()?;
        let (title, ty) = (title?, ty?);
        let Some(i) = &i else {
            let mut n = v.ok(None, FinanceInstitute::try_new(c, title, ty, routing))?;
            if !locs.is_empty() {
                n = v.at(3, n.set_locations(c, locs))?;
            }
            if !tags.is_empty() {
                n = v.at(4, n.set_tags(c, tags))?;
            }
            if !res.is_empty() {
                n = v.at(5, n.set_resources(c, res))?;
            }
            let id = n.meta.id;
            return Some(save(move |tx| {
                Box::pin(async move {
                    tx.create_institute(&n).await?;
                    Ok(Some(id))
                })
            }));
        };
        let mut cur = i.clone();
        let mut out = vec![];
        if (0..=2).any(|k| v.changed(k)) {
            cur = v.ok(None, cur.try_update(c, title, ty, routing))?;
            out.push(("update", cur.clone()));
        }
        if v.changed(3) {
            cur = v.at(3, cur.set_locations(c, locs))?;
            out.push(("set_locations", cur.clone()));
        }
        if v.changed(4) {
            cur = v.at(4, cur.set_tags(c, tags))?;
            out.push(("set_tags", cur.clone()));
        }
        if v.changed(5) {
            cur = v.at(5, cur.set_resources(c, res))?;
            out.push(("set_resources", cur.clone()));
        }
        Some(save_steps!(i.clone(), out, i.meta.id, save_institute))
    }))
}
