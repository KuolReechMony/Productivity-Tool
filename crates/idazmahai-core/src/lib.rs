//! Idazmahai domain model.
//!
//! The records, their rules and their transitions. This crate does no I/O and never reads the
//! system clock (all time comes from [`time::Clock`]). Every rule is listed in
//! [`rules::RULES`] and identified by its id in errors ([`rules::DomainError`]).

#![warn(missing_docs)]

pub mod analytics;
pub mod auth;
pub mod career;
pub mod checklists;
pub mod college;
pub mod enums;
pub mod events;
pub mod feeds;
pub mod finance;
pub mod ids;
pub mod integrations;
pub mod inventory;
pub mod meta;
pub mod nutrition;
pub mod primitives;
pub mod recurrence;
pub mod rules;
pub mod settings;
pub mod tasks;
pub mod time;
pub mod types;
pub mod wikis;

pub use ids::{Id, Ref};
pub use meta::{LifecycleState, Meta, Record};
pub use rules::{DomainError, DomainResult, RuleId, Violation};
pub use time::Clock;
