//! The rules the domain enforces, their ids, and domain errors.
//!
//! Every rule has a stable id (`T4`, `FT2`, `SE3`, …) and an entry in [`RULES`] saying what it
//! requires. Code that enforces a rule names its id in a comment and in the error it returns, so
//! the UI can mark the field and tests can assert on it ([`DomainError::has_rule`]). Every rule
//! has at least one test named `rule_<id>_…` (lower case, `-` written `_`);
//! `cargo xtask rule-coverage --strict` fails when a rule has no test or a test names an id
//! that is not in [`RULES`].

use serde::{Deserialize, Serialize};
use std::fmt;

/// A rule id, e.g. `RuleId("T4")`; see [`RULES`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RuleId(pub &'static str);

impl fmt::Display for RuleId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

/// One violated rule, with a human-readable message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Violation {
    /// The rule that was broken.
    pub rule: RuleId,
    /// The field the violation is about, when it concerns one field (lets the UI highlight it).
    pub field: Option<&'static str>,
    /// Human-readable explanation, shown to the user after the rule ID.
    pub message: String,
}

impl Violation {
    /// A violation of `rule` that is not tied to one field.
    pub fn new(rule: &'static str, message: impl Into<String>) -> Self {
        Self { rule: RuleId(rule), field: None, message: message.into() }
    }
    /// A violation of `rule` about `field`.
    pub fn on(rule: &'static str, field: &'static str, message: impl Into<String>) -> Self {
        Self { rule: RuleId(rule), field: Some(field), message: message.into() }
    }
}

impl fmt::Display for Violation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.rule, self.message)
    }
}

/// Errors returned by domain methods.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DomainError {
    /// One or more rules failed.
    #[error("{}", display_violations(.0))]
    Violations(Vec<Violation>),
    /// The action is not allowed from the record's current state (typestate or status).
    #[error("cannot {action} from state {from}")]
    WrongState {
        /// The current state, in its `Debug` form.
        from: String,
        /// The attempted action (`start`, `cancel`, …).
        action: &'static str,
    },
    /// An input value (from the UI or a corrupt DB row) could not be parsed into a verified type.
    #[error("invalid {kind}: {message}")]
    Invalid {
        /// What was being parsed (`email`, `currency`, …).
        kind: &'static str,
        /// Why it was rejected.
        message: String,
    },
}

/// Joins violations as `RULE: message; RULE: message`.
fn display_violations(v: &[Violation]) -> String {
    v.iter().map(ToString::to_string).collect::<Vec<_>>().join("; ")
}

impl DomainError {
    /// Shorthand for a single [`Violation`] of `rule`.
    pub fn rule(rule: &'static str, message: impl Into<String>) -> Self {
        Self::Violations(vec![Violation::new(rule, message)])
    }
    /// Shorthand for [`DomainError::Invalid`].
    pub fn invalid(kind: &'static str, message: impl Into<String>) -> Self {
        Self::Invalid { kind, message: message.into() }
    }
    /// Shorthand for [`DomainError::WrongState`]; `from` is formatted with `Debug`.
    pub fn wrong_state(from: impl fmt::Debug, action: &'static str) -> Self {
        Self::WrongState { from: format!("{from:?}"), action }
    }
    /// Rule IDs contained in this error (empty for non-rule errors).
    pub fn rule_ids(&self) -> Vec<&'static str> {
        match self {
            Self::Violations(v) => v.iter().map(|v| v.rule.0).collect(),
            _ => vec![],
        }
    }
    /// True if this error contains a violation of `rule`.
    pub fn has_rule(&self, rule: &str) -> bool {
        self.rule_ids().contains(&rule)
    }
}

/// Result alias used by every domain method.
pub type DomainResult<T> = Result<T, DomainError>;

/// Collects violations and turns them into a result.
#[derive(Debug, Default)]
pub struct Checks(Vec<Violation>);

impl Checks {
    /// An empty collector.
    pub fn new() -> Self {
        Self::default()
    }
    /// Records `rule` as violated when `ok` is false.
    pub fn require(&mut self, ok: bool, rule: &'static str, message: impl FnOnce() -> String) -> &mut Self {
        if !ok {
            self.0.push(Violation::new(rule, message()));
        }
        self
    }
    /// Records a violation unconditionally.
    pub fn push(&mut self, v: Violation) -> &mut Self {
        self.0.push(v);
        self
    }
    /// Merges the violations from another check. Non-rule errors in `other` are ignored.
    pub fn extend(&mut self, other: DomainResult<()>) -> &mut Self {
        if let Err(DomainError::Violations(v)) = other {
            self.0.extend(v);
        }
        self
    }
    /// `Ok(())` when nothing was recorded, otherwise all violations at once (so the UI can show every problem, not just the first).
    pub fn finish(self) -> DomainResult<()> {
        if self.0.is_empty() { Ok(()) } else { Err(DomainError::Violations(self.0)) }
    }
}

/// When a rule is checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Check {
    /// Holds for every stored record, after every change.
    Always,
    /// Checked when the record is created.
    OnCreate,
    /// Checked before a method runs; the method is refused when it fails.
    Guard,
    /// Enforced by the method or process that the rule describes.
    Behaviour,
}

/// One rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rule {
    /// Its id.
    pub id: &'static str,
    /// The record or area it belongs to.
    pub area: &'static str,
    /// When it is checked.
    pub check: Check,
    /// What it says.
    pub text: &'static str,
}

/// Every rule, in the order of the areas they belong to.
pub const RULES: &[Rule] = &[
    Rule {
        id: "MO1",
        area: "Money",
        check: Check::Always,
        text: "`amount.scale() <= currency.minor_units()` (2 for USD, 0 for JPY)",
    },
    Rule {
        id: "R1",
        area: "Range",
        check: Check::Always,
        text: "`min <= max`; a fixed value such as an exact salary is allowed",
    },
    Rule { id: "L1", area: "Lifecycle", check: Check::Always, text: "`created_at <= updated_at <= now`" },
    Rule {
        id: "L2",
        area: "Lifecycle",
        check: Check::Always,
        text: "`trashed_at` and `archived_at`, when Some, are each `>= created_at` and `<= now`",
    },
    Rule {
        id: "L3",
        area: "Lifecycle",
        check: Check::Guard,
        text: "Every method that changes data, other than the lifecycle transitions, requires the record to be Active.",
    },
    Rule {
        id: "L4",
        area: "Lifecycle",
        check: Check::Guard,
        text: "A new reference may only point to an Active record. Existing references to a record that is later archived or trashed are kept and shown as \"(archived)\" or \"(trashed)\".",
    },
    Rule {
        id: "L5",
        area: "Lifecycle",
        check: Check::Behaviour,
        text: "`trash()` is rejected if any Live record holds a required `Ref` (non-`Option`, non-`Vec`) to it. Optional and `Vec` references do not block trashing.",
    },
    Rule {
        id: "L6",
        area: "Lifecycle",
        check: Check::Behaviour,
        text: "`restore()` is rejected if the record's own required `Ref`s point to purged records.",
    },
    Rule {
        id: "L7",
        area: "Lifecycle",
        check: Check::Behaviour,
        text: "`purge()` is rejected if any record (Live or Trashed) holds a required `Ref` to it. Otherwise, in the same DB transaction, optional refs to it are set to `None` and it is removed from every `Vec<Ref<_>>`. A module's own purge rules take precedence.",
    },
    Rule {
        id: "L8",
        area: "Lifecycle",
        check: Check::Always,
        text: "Uniqueness constraints are checked across Live and Trashed records, so a restore never conflicts.",
    },
    Rule {
        id: "L9",
        area: "Lifecycle",
        check: Check::Behaviour,
        text: "Every successful change sets `updated_at = now`.",
    },
    Rule {
        id: "LO1",
        area: "Location",
        check: Check::Always,
        text: "`(normalize(address), unit.map(normalize))` is UNIQUE. This covers the original cases: same address without and with a unit, and same address with different units, are distinct.",
    },
    Rule {
        id: "LO2",
        area: "Location",
        check: Check::Always,
        text: "`name.to_lowercase()` is UNIQUE. (Resolves the rule-3 ambiguity: names are always distinct, so the picker never shows two identical entries.)",
    },
    Rule { id: "TG1", area: "Tag", check: Check::Always, text: "`name.to_lowercase()` is UNIQUE." },
    Rule { id: "TG2", area: "Tag", check: Check::Always, text: "No duplicate IDs inside any `tags` vec." },
    Rule {
        id: "C1",
        area: "Contact",
        check: Check::Always,
        text: "`phone_availability.is_none() || phone_no.is_some()`: hours need a number, a number doesn't need hours.",
    },
    Rule { id: "C2", area: "Contact", check: Check::Always, text: "`name.to_lowercase()` is UNIQUE" },
    Rule { id: "C3", area: "Contact", check: Check::Always, text: "`email` is UNIQUE when `Some`" },
    Rule { id: "C4", area: "Contact", check: Check::Always, text: "`phone_no` is UNIQUE when `Some`" },
    Rule {
        id: "RS1",
        area: "Resource",
        check: Check::Always,
        text: "`normalize(link)` is UNIQUE (lowercase host, no fragment, no trailing `/`)",
    },
    Rule { id: "RS2", area: "Resource", check: Check::OnCreate, text: "`expiry.map_or(true, |e| e > today)`" },
    Rule {
        id: "RS3",
        area: "Resource",
        check: Check::Behaviour,
        text: "`[ON_EDIT expiry]` the new `expiry` must be `> today`",
    },
    Rule {
        id: "T1",
        area: "Tasks",
        check: Check::Always,
        text: "The timestamps match the status: Todo has none of `started_at`, `completed_at`, `cancelled_at`, `waiting_on`; InProgress has only `started_at`; Waiting has `started_at` and `waiting_on`; Done has `started_at` and `completed_at`; Cancelled has `cancelled_at` (and `started_at` if it was started).",
    },
    Rule {
        id: "T2",
        area: "Tasks",
        check: Check::Always,
        text: "`started_at <= completed_at` and `started_at <= cancelled_at` when both are Some. Every action timestamp is `<= now`.",
    },
    Rule { id: "T3", area: "Tasks", check: Check::OnCreate, text: "`review_date.map_or(true, |r| r >= today)`" },
    Rule {
        id: "T4",
        area: "Tasks",
        check: Check::Always,
        text: "`review_date.map_or(true, |r| r <= due_date.date())`",
    },
    Rule {
        id: "T5",
        area: "Tasks",
        check: Check::OnCreate,
        text: "`due_at() > meta.created_at`; `original_due_date == due_date`",
    },
    Rule { id: "T6", area: "Tasks", check: Check::Always, text: "`original_due_date` never changes after creation." },
    Rule {
        id: "T7",
        area: "Tasks",
        check: Check::Always,
        text: "`depends_on` has no duplicates, does not contain `self.id`, and the dependency graph has no cycles.",
    },
    Rule {
        id: "T8",
        area: "Tasks",
        check: Check::Always,
        text: "`reopened_from == Some(t) ⇒ t.status ∈ {Done, Cancelled}`; each task is reopened at most once (the new task can itself be reopened later, which forms a chain).",
    },
    Rule {
        id: "T10",
        area: "Tasks",
        check: Check::Always,
        text: "`assignment_id == Some(a) ⇒ course_id == Some(a.course_id)`",
    },
    Rule { id: "T11", area: "Tasks", check: Check::Always, text: "`available_from.map_or(true, |a| a < due_date)`" },
    Rule {
        id: "T12",
        area: "Tasks",
        check: Check::Behaviour,
        text: "`[GUARD start()]` `available_from.map_or(true, |a| instant(a, tz) <= now)`. Starting before the available date is rejected.",
    },
    Rule {
        id: "T13",
        area: "Tasks",
        check: Check::Behaviour,
        text: "`[GUARD start()]` every `depends_on` task is Done or Cancelled.",
    },
    Rule {
        id: "T14",
        area: "Tasks",
        check: Check::Always,
        text: "`estimate.map_or(true, |e| e > 0)` (a positive span).",
    },
    Rule {
        id: "T9",
        area: "Tasks",
        check: Check::Behaviour,
        text: "`[ON_CREATE via reopen]` the new `due_date` must be in the future (`due_at() > now`); T3 applies to the new `review_date`.",
    },
    Rule {
        id: "Q1",
        area: "Tasks",
        check: Check::Guard,
        text: "`settings.app_started_at <= q.window.min` and `q.window.max <= now`",
    },
    Rule { id: "E1", area: "Events", check: Check::Always, text: "`start < end`" },
    Rule {
        id: "E2", area: "Events", check: Check::Always, text: "`attended ⇒ end_at() <= now && status == Planned`"
    },
    Rule { id: "E3", area: "Events", check: Check::Always, text: "`cancelled_at.is_some() ⇔ status == Cancelled`" },
    Rule { id: "E4", area: "Events", check: Check::OnCreate, text: "`status == Planned && attended == false`" },
    Rule {
        id: "E5",
        area: "Events",
        check: Check::Behaviour,
        text: "`[GUARD cancel(), reinstate()]` only while `now < end_at()`.",
    },
    Rule {
        id: "E6",
        area: "Events",
        check: Check::Behaviour,
        text: "`[GUARD cancel(), reschedule()]` the event is not attended.",
    },
    Rule { id: "FI1", area: "FinanceInstitute", check: Check::Always, text: "`title.to_lowercase()` is UNIQUE" },
    Rule {
        id: "FA1",
        area: "FinanceAccount",
        check: Check::Always,
        text: "`(account_type == Cash) ⇔ institute_id.is_none()`",
    },
    Rule { id: "FA2", area: "FinanceAccount", check: Check::OnCreate, text: "the institute, if any, is Active (L4)" },
    Rule {
        id: "FA3",
        area: "FinanceAccount",
        check: Check::Always,
        text: "each `opening_transaction_ids` entry is Completed, touches this account (`account_from` or `account_to`), and has `money.currency == currency`",
    },
    Rule {
        id: "FA4",
        area: "FinanceAccount",
        check: Check::Always,
        text: "no Completed transaction touching this account has an earlier `completed_at` than the earliest opening transaction. (The opening transactions really are the first balance.)",
    },
    Rule {
        id: "FA5",
        area: "FinanceAccount",
        check: Check::Always,
        text: "`opening_transaction_ids` has no duplicates. It is empty only while the account has no Completed transactions.",
    },
    Rule {
        id: "FA6",
        area: "FinanceAccount",
        check: Check::Behaviour,
        text: "`[ON_EDIT currency]` allowed only while no transaction touches the account",
    },
    Rule { id: "FA7", area: "FinanceAccount", check: Check::Always, text: "`(title, institute_id)` is UNIQUE" },
    Rule {
        id: "FA8",
        area: "FinanceAccount",
        check: Check::Behaviour,
        text: "`[GUARD mark_reviewed()]` the next review date is after today.",
    },
    Rule {
        id: "FT1",
        area: "FinanceTransaction",
        check: Check::Always,
        text: "`money.amount > 0`, and `money_to.amount > 0` when Some",
    },
    Rule { id: "FT2", area: "FinanceTransaction", check: Check::Always, text: "account presence by type:" },
    Rule { id: "FT3", area: "FinanceTransaction", check: Check::Always, text: "currencies:" },
    Rule {
        id: "FT4",
        area: "FinanceTransaction",
        check: Check::Always,
        text: "`completed_at.is_some() ⇔ Completed`; `cancelled_at.is_some() ⇔ Cancelled`",
    },
    Rule { id: "FT5", area: "FinanceTransaction", check: Check::Always, text: "`instant(completed_at, tz) <= now`" },
    Rule { id: "FT6", area: "FinanceTransaction", check: Check::OnCreate, text: "the accounts are Active (L4)" },
    Rule {
        id: "FT7",
        area: "FinanceTransaction",
        check: Check::Always,
        text: "reversal rules when `reverses == Some(t)`:",
    },
    Rule {
        id: "FT8",
        area: "FinanceTransaction",
        check: Check::Always,
        text: "`budget_id.is_some() ⇒ type == Expense`, `budget.money.currency == money.currency`, and the transaction date (`completed_at` or `planned_for`) is within the budget's period",
    },
    Rule {
        id: "FT9",
        area: "FinanceTransaction",
        check: Check::Always,
        text: "once Completed, only `description` and `tags` can change; corrections are made by reversal",
    },
    Rule {
        id: "FT10",
        area: "FinanceTransaction",
        check: Check::Behaviour,
        text: "trash/purge of a Completed transaction is rejected while it is referenced by a reversal or by any account's `opening_transaction_ids`. Planned and Cancelled transactions can be trashed or purged freely.",
    },
    Rule { id: "FB1", area: "FinanceBudget", check: Check::Always, text: "`start <= end`, `money.amount > 0`" },
    Rule {
        id: "FB2",
        area: "FinanceBudget",
        check: Check::Always,
        text: "`rolls_into == Some(b) ⇒ rollover_unused && b.start > self.end && b.money.currency == money.currency`",
    },
    Rule {
        id: "FB3",
        area: "FinanceBudget",
        check: Check::Always,
        text: "the rollover chain has no cycles; each budget is rolled into by at most one budget",
    },
    Rule {
        id: "FB4",
        area: "FinanceBudget",
        check: Check::Behaviour,
        text: "`[ON_EDIT start/end]` all linked transactions stay inside the new period",
    },
    Rule {
        id: "FB5",
        area: "FinanceBudget",
        check: Check::Behaviour,
        text: "`[ON_EDIT money.currency]` allowed only while no transaction is linked",
    },
    Rule {
        id: "FB6",
        area: "FinanceBudget",
        check: Check::Behaviour,
        text: "`[GUARD try_update()]` an Ended budget cannot be changed.",
    },
    Rule {
        id: "SU1",
        area: "Subscription",
        check: Check::Always,
        text: "`status == Trial ⇒ trial_end_date.is_some()`; `trial_end_date >= started_on`",
    },
    Rule {
        id: "SU2",
        area: "Subscription",
        check: Check::Always,
        text: "`paused_at.is_some() ⇔ Paused`; `cancelled_at.is_some() ⇔ Cancelled`",
    },
    Rule {
        id: "SU3",
        area: "Subscription",
        check: Check::Always,
        text: "`money.currency == account.currency`, and `money.amount > 0`",
    },
    Rule { id: "SU4", area: "Subscription", check: Check::Always, text: "`next_billing_date >= started_on`" },
    Rule { id: "SU5", area: "Subscription", check: Check::OnCreate, text: "the account is Active (L4)" },
    Rule {
        id: "SU6",
        area: "Subscription",
        check: Check::Behaviour,
        text: "`[GUARD resume(), reactivate()]` the new next billing date is today or later.",
    },
    Rule {
        id: "JP1",
        area: "JobProspect",
        check: Check::Always,
        text: "`work_mode ∈ {OnSite, Hybrid} ⇒ location.is_some()`",
    },
    Rule { id: "JP2", area: "JobProspect", check: Check::Always, text: "`range.min.currency == range.max.currency`" },
    Rule {
        id: "JP3",
        area: "JobProspect",
        check: Check::Always,
        text: "`status == Applied ⇔` a Live JobApplication exists for this prospect",
    },
    Rule {
        id: "JP5",
        area: "JobProspect",
        check: Check::Always,
        text: "`available_from` and `apply_by` both Some ⇒ `available_from < apply_by`",
    },
    Rule {
        id: "JP6",
        area: "JobProspect",
        check: Check::Behaviour,
        text: "`[GUARD apply()]` `available_from.map_or(true, |a| a <= applied_at)`, and `applied_at` resolves to `<= now`. Applying before the available date is rejected.",
    },
    Rule {
        id: "JP4",
        area: "JobProspect",
        check: Check::Always,
        text: "`status_log` is non-empty, starts with `Researching`, is sorted by `on` (all `<= now`), ends with the current `status`, and contains `ReadyToApply` before any `Applied` (no skipping)",
    },
    Rule {
        id: "JA1",
        area: "JobApplication",
        check: Check::Always,
        text: "at most one non-terminal Live application per prospect",
    },
    Rule {
        id: "JA2",
        area: "JobApplication",
        check: Check::OnCreate,
        text: "the prospect is `ReadyToApply`, and `applied_at >=` the prospect's `ReadyToApply` entry in its `status_log`",
    },
    Rule {
        id: "JA3",
        area: "JobApplication",
        check: Check::Always,
        text: "`status_log` starts with `Applied` at `applied_at`, is sorted by `on` (all `<= now`), ends with the current status, and walks the stages in order with no skips: `Applied → Screening → Interviewing → Offer`. A terminal entry is always last:",
    },
    Rule {
        id: "JA4",
        area: "JobApplication",
        check: Check::Always,
        text: "`last_feedback_date.map_or(true, |d| applied_at.date() <= d && d <= today)`",
    },
    Rule {
        id: "JA5",
        area: "JobApplication",
        check: Check::Always,
        text: "`response_required_by.is_some() ⇒ status ∈ {Interviewing, Offer}`",
    },
    Rule {
        id: "JA7",
        area: "JobApplication",
        check: Check::Always,
        text: "`application_form` is a non-empty Markdown document. Suggested layout: one `## Question` heading per question, followed by the answer. It is free text and can be edited at any time, even after the application reaches a terminal state, because it is a personal record and not part of the status history.",
    },
    Rule {
        id: "JA6",
        area: "JobApplication",
        check: Check::Behaviour,
        text: "`trash()`/`purge()` are rejected while a JobPosition references this application (L5/L7)",
    },
    Rule {
        id: "JPo1",
        area: "JobPosition",
        check: Check::Always,
        text: "the application's status is `Accepted`; exactly one position per Accepted application",
    },
    Rule {
        id: "JPo2",
        area: "JobPosition",
        check: Check::Always,
        text: "`start >=` the date of the application's `Accepted` entry; `end.map_or(true, |e| start < e)`",
    },
    Rule {
        id: "JPo3",
        area: "JobPosition",
        check: Check::Always,
        text: "`0 < weekly_hours <= 168`, `compensation.amount > 0`",
    },
    Rule {
        id: "JPo4",
        area: "JobPosition",
        check: Check::Always,
        text: "`work_mode ∈ {OnSite, Hybrid} ⇒ location.is_some()`",
    },
    Rule {
        id: "IN1",
        area: "Nutrition",
        check: Check::Always,
        text: "`quantity.map_or(true, |q| q > 0)`; `unit.is_some() ⇒ quantity.is_some()`",
    },
    Rule {
        id: "RE1",
        area: "Nutrition",
        check: Check::Always,
        text: "`servings >= 1`; `ingredients` and `instructions` are non-empty",
    },
    Rule { id: "RE2", area: "Nutrition", check: Check::Always, text: "`title.to_lowercase()` is UNIQUE" },
    Rule {
        id: "RE3",
        area: "Nutrition",
        check: Check::Always,
        text: "no two ingredients have the same `name.to_lowercase()`",
    },
    Rule {
        id: "RE4",
        area: "Nutrition",
        check: Check::Behaviour,
        text: "`[GUARD log_cooked()]` the cooked time is not in the future; servings ≥ 1.",
    },
    Rule {
        id: "GR1",
        area: "Nutrition",
        check: Check::Always,
        text: "a grocery and each of its purchases: `quantity > 0`; `servings >= 1`",
    },
    Rule { id: "GR2", area: "Nutrition", check: Check::Always, text: "`title.to_lowercase()` is UNIQUE" },
    Rule {
        id: "GR3",
        area: "Nutrition",
        check: Check::Always,
        text: "each purchase: `expires_on.map_or(true, |e| e >= bought_on)`; `used_up_on.map_or(true, |u| u >= bought_on)`",
    },
    Rule { id: "WI1", area: "Wikis", check: Check::Always, text: "`title.to_lowercase()` is UNIQUE" },
    Rule {
        id: "CL1",
        area: "Checklists",
        check: Check::Always,
        text: "`steps` is non-empty; `duration_to_next_step` is positive and is `None` on the last step",
    },
    Rule { id: "CL2", area: "Checklists", check: Check::Always, text: "`title.to_lowercase()` is UNIQUE" },
    Rule { id: "CR1", area: "Checklists", check: Check::Always, text: "`checked_at.len() == steps.len()`" },
    Rule {
        id: "CR2",
        area: "Checklists",
        check: Check::Always,
        text: "sequential: `checked_at[i].is_some() ⇒ checked_at[i-1].is_some()`, and the timestamps never decrease",
    },
    Rule {
        id: "CR3",
        area: "Checklists",
        check: Check::Always,
        text: "`Completed ⇔` every step is checked and `completed_at.is_some()`; `abandoned_at.is_some() ⇔ Abandoned`",
    },
    Rule { id: "AS1", area: "Inventory", check: Check::Always, text: "`title.to_lowercase()` is UNIQUE" },
    Rule {
        id: "DO1",
        area: "Inventory",
        check: Check::Always,
        text: "`received <= today`; `expires.map_or(true, |e| e > received)`",
    },
    Rule {
        id: "DO2",
        area: "Inventory",
        check: Check::Behaviour,
        text: "Derived: `Valid` / `Expired` (`expires <= today`)",
    },
    Rule {
        id: "LI1",
        area: "Inventory",
        check: Check::Always,
        text: "`due_date.map_or(true, |d| d > checked_out_at)`; `returned_at.map_or(true, |r| r >= checked_out_at)`; times resolve to `<= now`",
    },
    Rule {
        id: "LI2",
        area: "Inventory",
        check: Check::Always,
        text: "`direction == LentOut && asset_id == Some(a) ⇒` there is no other Out LentItem for `a`",
    },
    Rule {
        id: "LI3",
        area: "Inventory",
        check: Check::Behaviour,
        text: "Derived: `overdue() = Out && due_date < now`",
    },
    Rule {
        id: "US1",
        area: "UserProfile",
        check: Check::Always,
        text: "`app_started_at` is immutable and `<= meta.created_at`",
    },
    Rule {
        id: "US2",
        area: "UserProfile",
        check: Check::Always,
        text: "override periods don't overlap, and each sets at least one field",
    },
    Rule { id: "US3", area: "UserProfile", check: Check::Behaviour, text: "UserSettings cannot be trashed or purged." },
    Rule { id: "CO1", area: "Course", check: Check::Always, text: "`start <= end`" },
    Rule { id: "CO2", area: "Course", check: Check::Always, text: "`(lower(code), lower(term))` is UNIQUE" },
    Rule {
        id: "CO4",
        area: "Course",
        check: Check::Always,
        text: "instructors are stored only as `Contact` records, never as free text. The instructor picker fuzzy-searches Contacts or creates one. Instructors stay in Contacts after the course ends or is trashed.",
    },
    Rule {
        id: "CO3",
        area: "Course",
        check: Check::Behaviour,
        text: "`[ON_EDIT start/end]` every session still falls within the new dates",
    },
    Rule {
        id: "CS1",
        area: "CourseSession",
        check: Check::Always,
        text: "`start < end`, and `course.start <= start.date()` and `end.date() <= course.end`",
    },
    Rule {
        id: "CS2",
        area: "CourseSession",
        check: Check::Always,
        text: "`attended ⇒ end_at() <= now && status == Scheduled`",
    },
    Rule {
        id: "CS3",
        area: "CourseSession",
        check: Check::Always,
        text: "`cancelled_at.is_some() ⇔ Cancelled`; `Cancelled ⇒ !attended`",
    },
    Rule {
        id: "AG1",
        area: "Assignment",
        check: Check::Always,
        text: "`opens_at < due`; `original_due` never changes after creation",
    },
    Rule {
        id: "AG2",
        area: "Assignment",
        check: Check::Always,
        text: "`submitted_at.is_some() ⇔ Submitted`; `excused_at.is_some() ⇔ Excused`",
    },
    Rule {
        id: "AG3",
        area: "Assignment",
        check: Check::Always,
        text: "`submitted_at >= instant(opens_at, tz)` and `<= now`",
    },
    Rule {
        id: "AG4",
        area: "Assignment",
        check: Check::Always,
        text: "`grade.is_some() ⇒ Submitted`; `0 <= grade` (values above 100 allowed for extra credit); `0 <= weight <= 100`",
    },
    Rule {
        id: "AG5",
        area: "Assignment",
        check: Check::Always,
        text: "the sum of `weight` across a course's Live assignments is `<= 100`",
    },
    Rule {
        id: "CRQ1",
        area: "CourseRequirement",
        check: Check::Always,
        text: "`acquired_at.is_some() ⇔ Acquired`; `asset_id.is_some() ⇒ Acquired`",
    },
    Rule { id: "IG1", area: "Integration", check: Check::Always, text: "`name.to_lowercase()` is UNIQUE" },
    Rule {
        id: "IG2",
        area: "Integration",
        check: Check::Always,
        text: "`auth != None ⇒` the integration has at least one Live, non-revoked Credential before it can be enabled",
    },
    Rule {
        id: "IG3",
        area: "Integration",
        check: Check::Behaviour,
        text: "`[GUARD any call]` `enabled`, a usable credential exists (when `auth != None`), and the local rate limiter allows it",
    },
    Rule { id: "CD1", area: "Credential", check: Check::Always, text: "`revoked_at.is_some() ⇔ Revoked`" },
    Rule {
        id: "CD2",
        area: "Credential",
        check: Check::Always,
        text: "`kind` is compatible with the integration's `auth` (e.g. `AwsKeys` only with `AwsSigV4`; `ApiKey` with `ApiKeyHeader` or `ApiKeyQuery`)",
    },
    Rule {
        id: "CD3",
        area: "Credential",
        check: Check::Always,
        text: "at most one Active credential per integration is the default; the others are kept for rotation. Revoking the default promotes the newest other Active one; with none left, an integration that needs auth is disabled (IG2).",
    },
    Rule {
        id: "CD4",
        area: "Credential",
        check: Check::Always,
        text: "the change log records credential actions (create, rotate, revoke, test) with the fingerprint only, never the secret",
    },
    Rule {
        id: "CD5",
        area: "Credential",
        check: Check::Behaviour,
        text: "purging a credential overwrites its ciphertext before deleting the row (`secure_delete` pragma on the credentials table)",
    },
    Rule {
        id: "AC1",
        area: "ApiCall",
        check: Check::Behaviour,
        text: "append-only, like the change log; synced to DuckDB. Triggers reject UPDATE and DELETE; only the retention job (AC3) deletes, behind a guard flag. `api_calls` is not written to the change log; a credential's `last_used_at` is logged at most once a day.",
    },
    Rule {
        id: "AC2",
        area: "ApiCall",
        check: Check::Behaviour,
        text: "Request and response bodies are not stored, only the call's metadata (job, method, path template, status, latency, sizes, rate limit, error), so no personal data or secrets end up in the log.",
    },
    Rule {
        id: "AC3",
        area: "ApiCall",
        check: Check::Behaviour,
        text: "Retention: raw rows are kept 90 days (configurable). Daily rollups per integration, job and endpoint (calls, errors, bytes, records_changed, p50/p95 latency) are kept forever.",
    },
    Rule {
        id: "F1-1",
        area: "Formula 1",
        check: Check::Behaviour,
        text: "`(season, round)` is UNIQUE; sessions are sorted by `start`, and the Race is the last session",
    },
    Rule {
        id: "F1-2",
        area: "Formula 1",
        check: Check::Behaviour,
        text: "results are fetched once a session is over and then read from the DB: other sessions 10 minutes after they end; the race finish order every minute from 1 to 10 minutes after the race, and its classification 6 and 9 hours after it",
    },
    Rule { id: "M1", area: "Soccer", check: Check::Behaviour, text: "`home_team_id != away_team_id`" },
    Rule {
        id: "M2",
        area: "Soccer",
        check: Check::Behaviour,
        text: "`score.is_some() ⇔ status ∈ {Live, HalfTime, FullTime, Abandoned}`; `minute.is_some() ⇒ status ∈ {Live, HalfTime}`",
    },
    Rule {
        id: "M3",
        area: "Soccer",
        check: Check::Behaviour,
        text: "`lineups.is_some() ⇒` each side has 11 starters (warning only, as data can be partial)",
    },
    Rule {
        id: "M4",
        area: "Soccer",
        check: Check::Behaviour,
        text: "`tracked_by` is non-empty; a match no list tracks any more is dropped at the next sync",
    },
    Rule {
        id: "TL1",
        area: "Soccer",
        check: Check::Always,
        text: "the lists are built in: one per kind (Favourite, England, Germany, Spain, Italy, France, Europe, National); Favourite holds one team",
    },
    Rule {
        id: "TL2",
        area: "Soccer",
        check: Check::Always,
        text: "Friendlies count only for the favourite. A match is a friendly when its competition kind is `Friendly`.",
    },
    Rule {
        id: "TL3",
        area: "Soccer",
        check: Check::Always,
        text: "the country lists and Favourite hold clubs, National holds national teams, Europe holds no teams of its own (it is the union of the club lists)",
    },
    Rule { id: "TL4", area: "Soccer", check: Check::Always, text: "no team is twice on a list" },
    Rule {
        id: "TL5",
        area: "Soccer",
        check: Check::Behaviour,
        text: "a match several lists track is stored once, with every list in `tracked_by`, and shown under the first (Favourite > England > Germany > Spain > Italy > France > Europe > National)",
    },
    Rule {
        id: "TL6",
        area: "Soccer",
        check: Check::Behaviour,
        text: "a Champions League match (the final included) between two clubs on the club lists is tracked by Europe",
    },
    Rule {
        id: "TL7",
        area: "Soccer",
        check: Check::Behaviour,
        text: "the lists start with built-in teams, matched to the provider by name and alias; names the provider doesn't know are kept as missing and tried again on the next sync. Teams can't be added or removed.",
    },
    Rule {
        id: "TL8",
        area: "Soccer",
        check: Check::Behaviour,
        text: "besides the favourite's matches, a match is tracked only when both teams are listed: clubs in a league match or a domestic cup final (by the country lists of its teams), national teams in an official tournament or qualifier",
    },
    Rule {
        id: "MD1",
        area: "Soccer",
        check: Check::Behaviour,
        text: "only the favourite's finished matches get details (events, statistics, lineups, injuries), fetched 30 minutes after full time and again after 2 and 6 hours while the statistics are missing; other matches keep their score only. Stored details are read offline.",
    },
    Rule {
        id: "FE1",
        area: "Films",
        check: Check::Always,
        text: "`imdb_id` matches `^tt\\d{7,}$` and is UNIQUE among FilmEntries (one entry per film)",
    },
    Rule {
        id: "FE2",
        area: "Films",
        check: Check::Always,
        text: "`status == Watched ⇔ !viewings.is_empty()`; viewings are sorted, with `on <= today`",
    },
    Rule { id: "FE3", area: "Films", check: Check::Always, text: "ratings are `1..=10`" },
    Rule {
        id: "FE4",
        area: "Films",
        check: Check::Always,
        text: "a series entry's watched episodes are sorted and unique, with season `1..=999` and episode `1..=9999`",
    },
    Rule {
        id: "W1",
        area: "Weather",
        check: Check::Behaviour,
        text: "`(weather_location_id, hour)` is UNIQUE; the newest `issued_at` wins on refresh, but values for past hours are frozen at the last forecast before the hour. That gives a usable history without a paid historical API.",
    },
    Rule {
        id: "W2",
        area: "Weather",
        check: Check::Behaviour,
        text: "exactly one primary WeatherLocation; `location.coordinates.is_some()`",
    },
    Rule {
        id: "W3",
        area: "Weather",
        check: Check::Behaviour,
        text: "spells don't overlap per location; `starts_at < ends_at`",
    },
    Rule {
        id: "AU1",
        area: "AuthConfig",
        check: Check::Always,
        text: "exactly one AuthConfig; it cannot be archived, trashed or purged.",
    },
    Rule {
        id: "AU2",
        area: "AuthConfig",
        check: Check::Behaviour,
        text: "`[GUARD unlock]` password verified with Argon2id; if `totp.is_some()`, a valid code for the current step ±1 (or an unused recovery code) is also required. A code whose step `<= last_used_step` is rejected.",
    },
    Rule {
        id: "AU3",
        area: "AuthConfig",
        check: Check::Always,
        text: "after 5 consecutive failures `locked_until = now + 30 s`, doubling per further failure, up to 15 min. Success resets `failed_attempts`.",
    },
    Rule {
        id: "AU4",
        area: "AuthConfig",
        check: Check::Behaviour,
        text: "Changing the password re-wraps the data key with the new KEK; secrets are not re-encrypted.",
    },
    Rule {
        id: "AU5",
        area: "AuthConfig",
        check: Check::Behaviour,
        text: "Enabling TOTP requires entering one valid code from the authenticator app before it is saved (proves the QR was scanned). Disabling requires password + a code.",
    },
    Rule {
        id: "AU6",
        area: "AuthConfig",
        check: Check::Behaviour,
        text: "Using a recovery code marks it used; the UI warns when ≤ 3 remain.",
    },
    Rule {
        id: "AU7",
        area: "AuthConfig",
        check: Check::Behaviour,
        text: "`[GUARD reset_password]` A forgotten password can be reset two ways, and neither loses a secret: (1) an unused recovery code (only exists with 2FA on; marked used, AU6), or (2) the recovery key. Each recovery code and the recovery key hold their own copy of the data key, wrapped under `Argon2id(recovery secret, salt)`. Reset attempts count toward the AU3 lockout. A recovery code may also stand in for the authenticator code when changing the password.",
    },
    Rule {
        id: "AU8",
        area: "AuthConfig",
        check: Check::Always,
        text: "The account always has a recovery key: 24 BIP-39 words (256 bits) created at setup and shown once. It works with or without 2FA and is not used up. Replacing it (`regenerate_recovery_key`) needs the password plus, with 2FA on, an authenticator or recovery code; the old key stops working. New recovery codes can only be generated while logged in, with an authenticator code (not a recovery code).",
    },
    Rule {
        id: "SE1",
        area: "Recurrence",
        check: Check::Always,
        text: "`anchor` matches `pattern`; `Until(d) ⇒ d >= anchor.date()`; `Count(n) ⇒ n >= 1`; `every_n_* >= 1`",
    },
    Rule { id: "SE2", area: "Recurrence", check: Check::Always, text: "`mode == Completion ⇒ target == Task`" },
    Rule {
        id: "SE3",
        area: "Recurrence",
        check: Check::Always,
        text: "`(series_id, occurrence)` is UNIQUE across all instances, Live and Trashed",
    },
    Rule {
        id: "SE4",
        area: "Recurrence",
        check: Check::Always,
        text: "`skipped` holds only dates that match the pattern, with no duplicates. A date may be skipped ahead of generation (`skip_occurrence`, only for dates `> generated_until`); an already-generated occurrence is removed by trashing or purging its instance instead, and purging records its date here.",
    },
    Rule {
        id: "SE5",
        area: "Recurrence",
        check: Check::Always,
        text: "`template` and `offsets` produce an instance that satisfies every `[ON_CREATE]` and `[ALWAYS]` rule of the target. This is checked when the series is created and on every `edit_future`.",
    },
    Rule {
        id: "SE6",
        area: "Recurrence",
        check: Check::Always,
        text: "CourseSession and Assignment series end on or before `course.end`, and start on or after `course.start`",
    },
    Rule {
        id: "SE7",
        area: "Recurrence",
        check: Check::Always,
        text: "Transaction and Budget series: currency, accounts and type are fixed in the template",
    },
    Rule {
        id: "SE8",
        area: "Recurrence",
        check: Check::Always,
        text: "`Count(n)` counts generated and skipped occurrences, so skipping one never adds an extra at the end",
    },
    Rule {
        id: "G1",
        area: "Recurrence",
        check: Check::Behaviour,
        text: "Only dates after `generated_until` are generated, then `generated_until` moves forward. Dates in `skipped` are never generated.",
    },
    Rule {
        id: "G2",
        area: "Recurrence",
        check: Check::Behaviour,
        text: "`generate()` runs on app start and after series changes. It is idempotent: running it twice creates nothing new. The app is assumed to be opened at least once every 24 hours, so start-up is the only scheduled run; with the default 3-month horizon, instances are created long before their date. An instance generated after its due date (app closed longer than the horizon, or a past date unskipped) is still created, skipping only the `[ON_CREATE]` T3/T5 checks, and shows as overdue.",
    },
    Rule {
        id: "G3",
        area: "Recurrence",
        check: Check::Behaviour,
        text: "Completion mode: exactly one open instance at a time. Completing or cancelling it generates the next one, at `completed_at.date() + pattern`.",
    },
    Rule {
        id: "G4",
        area: "Recurrence",
        check: Check::Behaviour,
        text: "Each generated instance is logged as `generate` in the change log, with `series_id` and `occurrence`.",
    },
    Rule {
        id: "CH1",
        area: "Change log",
        check: Check::Always,
        text: "append-only: rows are never updated. Rows are deleted only by CH3.",
    },
    Rule { id: "CH2", area: "Change log", check: Check::Always, text: "`seq` and `at` never decrease." },
    Rule {
        id: "CH3",
        area: "Change log",
        check: Check::Behaviour,
        text: "`purge()` deletes the record's change-log rows in the same transaction. Delete means gone from the database entirely, including history and analytics after the next sync.",
    },
    Rule {
        id: "CH4",
        area: "Change log",
        check: Check::Behaviour,
        text: "`trash()` and `archive()` are ordinary log entries. Trashed and archived records stay in analytics, and queries filter them per query.",
    },
];

/// The rule with this id.
pub fn rule(id: &str) -> Option<&'static Rule> {
    RULES.iter().find(|r| r.id == id)
}

#[cfg(test)]
mod catalogue_tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_well_formed() {
        let mut seen = std::collections::BTreeSet::new();
        for r in RULES {
            assert!(seen.insert(r.id), "duplicate {}", r.id);
            let letters = r.id.chars().take_while(char::is_ascii_uppercase).count();
            assert!(letters > 0 && letters < r.id.len(), "{}", r.id);
            assert!(!r.text.is_empty(), "{}", r.id);
        }
        assert_eq!(rule("T4").map(|r| r.area), Some("Tasks"));
    }
}
