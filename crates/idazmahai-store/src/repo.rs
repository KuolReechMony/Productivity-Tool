//! Repository trait and shared row helpers.

use std::future::Future;

use idazmahai_core::time::{from_micros, to_micros};
use idazmahai_core::{Id, Meta, Record};
use serde::Serialize;
use sqlx::SqliteConnection;

use crate::error::{StoreError, StoreResult};
use crate::store::WriteTx;

/// SQL for one record type. Implementations use compile-time checked `sqlx::query!`.
pub trait Repo: Record + Serialize + Clone + Send + Sync + Sized {
    /// Table name (must match the migrations).
    const TABLE: &'static str;
    /// The typed `WriteTx` methods that also run this record's cross-record rules (L4, T7, FA4,
    /// AG5, …). When set, the generic [`WriteTx::create`] / [`WriteTx::save`] refuse the type, so
    /// those rules can't be skipped by accident (P-03).
    const TYPED_API: Option<&'static str> = None;
    /// Inserts the row (and its child/join rows).
    fn insert(tx: &mut WriteTx<'_>, v: &Self) -> impl Future<Output = StoreResult<()>> + Send;
    /// Updates every column of the row (and replaces child/join rows).
    fn update(tx: &mut WriteTx<'_>, v: &Self) -> impl Future<Output = StoreResult<()>> + Send;
    /// Loads one record (any lifecycle state).
    fn get(conn: &mut SqliteConnection, id: Id) -> impl Future<Output = StoreResult<Option<Self>>> + Send;
}

/// Columns of the record header, as stored.
pub(crate) struct MetaRow {
    pub id: uuid::Uuid,
    pub created_at: i64,
    pub updated_at: i64,
    pub archived_at: Option<i64>,
    pub trashed_at: Option<i64>,
}

impl MetaRow {
    pub fn into_meta(self) -> Meta {
        Meta {
            id: Id(self.id),
            created_at: from_micros(self.created_at),
            updated_at: from_micros(self.updated_at),
            archived_at: self.archived_at.map(from_micros),
            trashed_at: self.trashed_at.map(from_micros),
        }
    }
}

/// Header columns for binding: `(id, created_at, updated_at, archived_at, trashed_at)`.
pub(crate) fn meta_cols(m: &Meta) -> (uuid::Uuid, i64, i64, Option<i64>, Option<i64>) {
    (
        m.id.0,
        to_micros(m.created_at),
        to_micros(m.updated_at),
        m.archived_at.map(to_micros),
        m.trashed_at.map(to_micros),
    )
}

/// Parses a stored value with a domain parser, reporting corrupt rows clearly.
pub(crate) fn parse<T, E: std::fmt::Display>(table: &'static str, r: Result<T, E>) -> StoreResult<T> {
    r.map_err(|e| StoreError::corrupt(table, e))
}
