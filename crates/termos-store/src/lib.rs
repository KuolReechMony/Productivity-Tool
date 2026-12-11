//! TermOS primary store (SQLite via sqlx).
//!
//! Implements `design/02-db-schema.md`. Queries use compile-time checked `sqlx::query!`
//! macros; `build.rs` builds a scratch database from `migrations/` and points
//! `DATABASE_URL` at it, so the macros always check against the current schema.

pub mod error;
pub mod lifecycle;
pub mod primitives;
pub mod repo;
pub mod store;
pub mod tasks;

pub use error::{StoreError, StoreResult};
pub use repo::Repo;
pub use store::{Store, WriteTx};
