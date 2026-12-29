//! Idazmahai primary store (SQLite via sqlx).
//!
//! The SQLite schema lives in `migrations/`. Queries use compile-time checked `sqlx::query!`
//! macros; `build.rs` builds a scratch database from `migrations/` and points
//! `DATABASE_URL` at it, so the macros always check against the current schema.

#![warn(missing_docs)]

/// Generates insert/delete/select helpers for one `Vec<Ref<_>>` join table. The SQL is
/// passed as literals so `sqlx::query!` still checks it at compile time.
macro_rules! join_table {
    ($ins:ident, $del:ident, $sel:ident, $insert:literal, $delete:literal, $select:literal) => {
        pub(crate) async fn $ins(
            conn: &mut sqlx::SqliteConnection,
            owner: idazmahai_core::Id,
            ids: &[idazmahai_core::Id],
        ) -> $crate::StoreResult<()> {
            for (pos, id) in ids.iter().enumerate() {
                let pos = pos as i64;
                sqlx::query!($insert, owner.0, id.0, pos).execute(&mut *conn).await?;
            }
            Ok(())
        }
        pub(crate) async fn $del(
            conn: &mut sqlx::SqliteConnection,
            owner: idazmahai_core::Id,
        ) -> $crate::StoreResult<()> {
            sqlx::query!($delete, owner.0).execute(&mut *conn).await?;
            Ok(())
        }
        pub(crate) async fn $sel(
            conn: &mut sqlx::SqliteConnection,
            owner: idazmahai_core::Id,
        ) -> $crate::StoreResult<Vec<idazmahai_core::Id>> {
            let rows = sqlx::query_scalar!($select, owner.0).fetch_all(&mut *conn).await?;
            Ok(rows.into_iter().map(idazmahai_core::Id).collect())
        }
    };
}

pub mod auth;
pub mod career;
pub mod checklists;
pub mod college;
pub mod error;
pub mod events;
pub mod feeds;
pub mod finance;
pub mod groceries;
pub mod integrations;
pub mod inventory;
pub mod lifecycle;
pub mod nutrition;
pub mod primitives;
pub mod queries;
pub mod recurrence;
pub mod repo;
pub mod settings;
pub mod store;
pub mod tasks;
pub mod wikis;

pub use error::{StoreError, StoreResult};
pub use repo::Repo;
pub use store::{Store, WriteTx};
