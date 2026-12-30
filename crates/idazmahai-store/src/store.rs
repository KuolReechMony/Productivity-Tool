//! The store: connection pools, migrations, write transactions and the change log.
//!
//! All writes go through [`Store::write`], which returns a [`WriteTx`]. Every successful
//! domain method saved through a `WriteTx` writes one `change_log` row in the same
//! transaction, so the log can never miss or invent a change.

use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use idazmahai_core::time::to_micros;
use idazmahai_core::{Clock, Id};
use serde::Serialize;
use serde_json::{Map, Value};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use sqlx::{Sqlite, SqliteConnection, SqlitePool, Transaction};

use crate::error::{StoreError, StoreResult};
use crate::lifecycle::RefMap;

/// The embedded migrations (`crates/idazmahai-store/migrations/*.sql`), applied by [`Store::open`].
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

/// Handle to the primary database.
#[derive(Clone)]
pub struct Store {
    pub(crate) writer: SqlitePool,
    pub(crate) reader: SqlitePool,
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) session_id: Option<Id>,
    pub(crate) refs: Arc<RefMap>,
}

impl Store {
    /// Opens (creating if needed) the database at `path`, runs migrations and builds the
    /// reference map used by lifecycle rules.
    pub async fn open(path: &std::path::Path, clock: Arc<dyn Clock>) -> StoreResult<Self> {
        let base = SqliteConnectOptions::from_str(&format!("sqlite://{}", path.display()))
            .map_err(StoreError::Db)?
            .create_if_missing(true)
            .foreign_keys(true)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal)
            .busy_timeout(Duration::from_secs(5))
            .pragma("trusted_schema", "OFF")
            .pragma("secure_delete", "ON")
            .pragma("recursive_triggers", "OFF");
        // One writer connection: all writes are serialised.
        let writer = SqlitePoolOptions::new().max_connections(1).connect_with(base.clone()).await?;
        MIGRATOR.run(&writer).await?;
        let reader = SqlitePoolOptions::new().max_connections(4).connect_with(base.pragma("query_only", "ON")).await?;
        let refs = Arc::new(RefMap::load(&reader).await?);
        Ok(Self { writer, reader, clock, session_id: None, refs })
    }

    /// Starts a session row (`app_sessions`) and tags later change-log rows with it.
    pub async fn start_session(&mut self, surface: &str) -> StoreResult<Id> {
        let id = self.clock.new_id();
        let started = to_micros(self.clock.now());
        sqlx::query!("INSERT INTO app_sessions (id, started_at, surface) VALUES (?, ?, ?)", id.0, started, surface)
            .execute(&self.writer)
            .await?;
        self.session_id = Some(id);
        Ok(id)
    }

    /// A shared handle to the store's clock (for callers that outlive a borrow of the store).
    pub fn clock_arc(&self) -> Arc<dyn Clock> {
        self.clock.clone()
    }

    /// The clock all records and change-log rows are stamped with.
    pub fn clock(&self) -> &dyn Clock {
        &*self.clock
    }

    /// Begins a write transaction. Drop without [`WriteTx::commit`] to roll back.
    pub async fn write(&self) -> StoreResult<WriteTx<'_>> {
        // Takes the write lock at once. A transaction that reads first and asks for it later isn't
        // allowed to wait for another store on the same file: it fails with "database is locked".
        let tx = self.writer.begin_with("BEGIN IMMEDIATE").await?;
        Ok(WriteTx { tx, store: self, create_action: "create" })
    }

    /// Writes a consistent copy of the whole database to a new file at `to`. It runs on the writer:
    /// SQLite refuses `VACUUM INTO` on the read-only connections.
    pub async fn snapshot(&self, to: &str) -> StoreResult<()> {
        sqlx::query("VACUUM INTO ?").bind(to).execute(&self.writer).await?;
        Ok(())
    }

    /// A read-only connection.
    pub async fn read(&self) -> StoreResult<sqlx::pool::PoolConnection<Sqlite>> {
        Ok(self.reader.acquire().await?)
    }

    /// Closes the database and waits until its files are let go of. Dropping the store closes it a
    /// moment later, and until then Windows doesn't let anyone delete them.
    pub async fn close(self) {
        self.reader.close().await;
        self.writer.close().await;
    }

    /// Re-reads the foreign-key map (after a migration or in tests that add tables).
    #[doc(hidden)]
    pub async fn reload_refs(&mut self) -> StoreResult<()> {
        self.refs = Arc::new(RefMap::load(&self.writer).await?);
        Ok(())
    }

    /// The writer pool, for tests that need raw SQL (e.g. proving CHECKs reject bad rows).
    #[doc(hidden)]
    pub fn raw_writer(&self) -> &SqlitePool {
        &self.writer
    }
}

/// A write transaction. Repositories write rows; `create`/`save`/`log` add change-log rows.
pub struct WriteTx<'s> {
    pub(crate) tx: Transaction<'static, Sqlite>,
    pub(crate) store: &'s Store,
    /// Action logged by `create` (`generate` while a series creates instances, **G4**).
    pub(crate) create_action: &'static str,
}

impl<'s> WriteTx<'s> {
    /// The store's clock (for calling domain methods inside the transaction).
    pub fn clock(&self) -> &dyn Clock {
        &*self.store.clock
    }
    /// The underlying connection, for repository code and runtime queries.
    pub fn conn(&mut self) -> &mut SqliteConnection {
        &mut self.tx
    }

    /// Inserts a record and logs it. Only for types without module rules (primitives, cooked
    /// logs, …); types with a typed method (`Repo::TYPED_API`) are refused (P-03).
    pub async fn create<T: crate::repo::Repo>(&mut self, v: &T) -> StoreResult<()> {
        Self::guard::<T>()?;
        self.create_raw(v).await
    }

    /// Saves a changed record and logs the diff. Refused for types with a typed method (P-03).
    pub async fn save<T: crate::repo::Repo>(&mut self, action: &str, before: &T, after: &T) -> StoreResult<()> {
        Self::guard::<T>()?;
        self.save_raw(action, before, after).await
    }

    fn guard<T: crate::repo::Repo>() -> StoreResult<()> {
        match T::TYPED_API {
            Some(api) => Err(idazmahai_core::rules::DomainError::invalid(
                "api",
                format!("{} has module rules: use {api}", T::RECORD_TYPE),
            )
            .into()),
            None => Ok(()),
        }
    }

    pub(crate) async fn create_raw<T: crate::repo::Repo>(&mut self, v: &T) -> StoreResult<()> {
        T::insert(self, v).await?;
        let action = self.create_action;
        self.log(T::RECORD_TYPE, v.meta().id, action, None::<&T>, Some(v)).await
    }

    /// Updates a record (all columns) and logs `action` with the changed fields only.
    pub(crate) async fn save_raw<T: crate::repo::Repo>(
        &mut self,
        action: &str,
        before: &T,
        after: &T,
    ) -> StoreResult<()> {
        T::update(self, after).await?;
        self.log(T::RECORD_TYPE, after.meta().id, action, Some(before), Some(after)).await
    }

    /// Appends one change-log row. `before`/`after` are reduced to the fields that differ.
    pub async fn log<T: Serialize>(
        &mut self,
        record_type: &str,
        record_id: Id,
        action: &str,
        before: Option<&T>,
        after: Option<&T>,
    ) -> StoreResult<()> {
        let (b, a) = diff_json(before.map(to_value), after.map(to_value));
        let at = to_micros(self.clock().now());
        let tz = self.clock().tz().iana_name().unwrap_or("UTC").to_string();
        let session = self.store.session_id.map(|s| s.0);
        sqlx::query!(
            "INSERT INTO change_log (at, record_type, record_id, action, before, after, session_id, effective_tz)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
            at,
            record_type,
            record_id.0,
            action,
            b,
            a,
            session,
            tz
        )
        .execute(&mut *self.tx)
        .await?;
        Ok(())
    }

    /// Commits every row and change-log entry written through this transaction, atomically.
    pub async fn commit(self) -> StoreResult<()> {
        self.tx.commit().await?;
        Ok(())
    }
}

/// Serialises a record for the change log.
fn to_value<T: Serialize>(v: &T) -> Value {
    serde_json::to_value(v).expect("records serialise to JSON")
}

/// Flattens `meta.*` into the top level so the log shows e.g. `trashed_at` directly.
fn flatten(v: Value) -> Map<String, Value> {
    match v {
        Value::Object(mut m) => {
            if let Some(Value::Object(meta)) = m.remove("meta") {
                m.extend(meta);
            }
            m
        }
        other => Map::from_iter([("value".to_string(), other)]),
    }
}

/// Keeps only the fields that differ. For a create (no `before`) the whole record is kept.
pub(crate) fn diff_json(before: Option<Value>, after: Option<Value>) -> (Option<String>, Option<String>) {
    let enc = |m: Map<String, Value>| Some(Value::Object(m).to_string());
    match (before.map(flatten), after.map(flatten)) {
        (None, None) => (None, None),
        (None, Some(a)) => (None, enc(a)),
        (Some(b), None) => (enc(b), None),
        (Some(b), Some(a)) => {
            let keys: std::collections::BTreeSet<_> = b.keys().chain(a.keys()).cloned().collect();
            let (mut bo, mut ao) = (Map::new(), Map::new());
            for k in keys {
                let (bv, av) = (b.get(&k).cloned().unwrap_or(Value::Null), a.get(&k).cloned().unwrap_or(Value::Null));
                if bv != av {
                    bo.insert(k.clone(), bv);
                    ao.insert(k, av);
                }
            }
            (enc(bo), enc(ao))
        }
    }
}
