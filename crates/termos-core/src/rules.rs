//! Rule IDs and domain errors.
//!
//! Every constraint in `design/00-core-spec.md` has an ID (`T4`, `FT2`, …). Errors carry
//! the ID so the UI can show it and tests can assert on it (`design/04-testing.md`).

use serde::{Deserialize, Serialize};
use std::fmt;

/// A rule ID from the core spec, e.g. `RuleId("T4")`.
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
    pub rule: RuleId,
    pub field: Option<&'static str>,
    pub message: String,
}

impl Violation {
    pub fn new(rule: &'static str, message: impl Into<String>) -> Self {
        Self { rule: RuleId(rule), field: None, message: message.into() }
    }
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
    /// The action is not allowed from the record's current state.
    #[error("cannot {action} from state {from}")]
    WrongState { from: String, action: &'static str },
    /// An input value could not be parsed into a verified type.
    #[error("invalid {kind}: {message}")]
    Invalid { kind: &'static str, message: String },
}

fn display_violations(v: &[Violation]) -> String {
    v.iter().map(ToString::to_string).collect::<Vec<_>>().join("; ")
}

impl DomainError {
    pub fn rule(rule: &'static str, message: impl Into<String>) -> Self {
        Self::Violations(vec![Violation::new(rule, message)])
    }
    pub fn invalid(kind: &'static str, message: impl Into<String>) -> Self {
        Self::Invalid { kind, message: message.into() }
    }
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

pub type DomainResult<T> = Result<T, DomainError>;

/// Collects violations and turns them into a result.
#[derive(Debug, Default)]
pub struct Checks(Vec<Violation>);

impl Checks {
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
    pub fn push(&mut self, v: Violation) -> &mut Self {
        self.0.push(v);
        self
    }
    pub fn extend(&mut self, other: DomainResult<()>) -> &mut Self {
        if let Err(DomainError::Violations(v)) = other {
            self.0.extend(v);
        }
        self
    }
    pub fn finish(self) -> DomainResult<()> {
        if self.0.is_empty() { Ok(()) } else { Err(DomainError::Violations(self.0)) }
    }
}
