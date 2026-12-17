//! A synchronous facade over the async store for the UI thread. Local SQLite calls take
//! microseconds to milliseconds, so the UI simply blocks on them. Network-bound work (feed
//! sync) runs on its own thread with its own `Db` instead (`feeds::worker`).

use std::future::Future;
use std::sync::Arc;

use anyhow::Result;
use idazmahai_core::Clock;
use idazmahai_core::events::EventData;
use idazmahai_core::settings::Mode;
use idazmahai_core::tasks::TaskData;
use idazmahai_core::wikis::Wiki;
use idazmahai_core::{Id, Record};
use idazmahai_store::queries::{EventView, TaskView, TrashItem};
use idazmahai_store::{Repo, Store, StoreResult, WriteTx};

/// The open database plus the runtime that drives it.
pub struct Db {
    rt: tokio::runtime::Runtime,
    store: Store,
    path: std::path::PathBuf,
}

impl Db {
    /// Opens (creating and migrating if needed) the database at `path`.
    pub fn open(path: &std::path::Path, clock: Arc<dyn Clock>) -> Result<Self> {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
        let store = rt.block_on(Store::open(path, clock))?;
        Ok(Self { rt, store, path: path.to_path_buf() })
    }

    /// The database file.
    pub fn path(&self) -> &std::path::Path {
        &self.path
    }

    /// The store (for async code run through [`Db::block_on`]).
    pub fn store(&self) -> &Store {
        &self.store
    }

    /// The clock the store uses.
    pub fn clock(&self) -> &dyn Clock {
        self.store.clock()
    }

    /// Runs a future to completion on the store's runtime.
    pub fn block_on<F: Future>(&self, f: F) -> F::Output {
        self.rt.block_on(f)
    }

    /// Runs `f` in one write transaction and commits if it succeeds (on error the transaction
    /// is dropped, i.e. rolled back).
    pub fn write<T>(&self, f: impl AsyncFnOnce(&mut WriteTx<'_>) -> StoreResult<T>) -> StoreResult<T> {
        self.rt.block_on(async {
            let mut tx = self.store.write().await?;
            let out = f(&mut tx).await?;
            tx.commit().await?;
            Ok(out)
        })
    }

    /// Runs `f` on a read connection.
    pub fn read<T>(&self, f: impl AsyncFnOnce(&mut sqlx::SqliteConnection) -> StoreResult<T>) -> StoreResult<T> {
        self.rt.block_on(async {
            let mut c = self.store.read().await?;
            f(&mut c).await
        })
    }

    /// Runs `f` in a write transaction that is always rolled back (for the store's `load_*`
    /// helpers, which live on [`WriteTx`]).
    pub fn peek<T>(&self, f: impl AsyncFnOnce(&mut WriteTx<'_>) -> StoreResult<T>) -> StoreResult<T> {
        self.rt.block_on(async {
            let mut tx = self.store.write().await?;
            f(&mut tx).await
        })
    }

    /// Loads ids with `ids`, then each record.
    fn load_all<T: Repo>(&self, ids: Vec<Id>) -> StoreResult<Vec<T>> {
        self.rt.block_on(async {
            let mut c = self.store.read().await?;
            let mut out = Vec::with_capacity(ids.len());
            for id in ids {
                out.extend(T::get(&mut c, id).await?);
            }
            Ok(out)
        })
    }

    /// Tasks of a sub-view.
    pub fn tasks(&self, view: TaskView) -> StoreResult<Vec<TaskData>> {
        let ids = self
            .rt
            .block_on(async { idazmahai_store::queries::task_ids(&mut *self.store.read().await?, view).await })?;
        self.load_all(ids)
    }

    /// Events of a sub-view.
    pub fn events(&self, view: EventView) -> StoreResult<Vec<EventData>> {
        let now = self.clock().now_civil();
        let ids = self
            .rt
            .block_on(async { idazmahai_store::queries::event_ids(&mut *self.store.read().await?, view, now).await })?;
        self.load_all(ids)
    }

    /// Wikis by title.
    pub fn wikis(&self) -> StoreResult<Vec<Wiki>> {
        let ids =
            self.rt.block_on(async { idazmahai_store::queries::wiki_ids(&mut *self.store.read().await?).await })?;
        self.load_all(ids)
    }

    /// The trash across tasks, events and wikis.
    pub fn trash(&self) -> StoreResult<Vec<TrashItem>> {
        self.rt.block_on(async { idazmahai_store::queries::trash_items(&mut *self.store.read().await?).await })
    }

    /// Live modes in rail order, and the active one.
    pub fn modes(&self) -> StoreResult<(Vec<Mode>, Option<Mode>)> {
        self.rt.block_on(async {
            let mut c = self.store.read().await?;
            Ok((
                idazmahai_store::settings::list_modes(&mut c).await?,
                idazmahai_store::settings::active_mode(&mut c).await?,
            ))
        })
    }

    /// One record by id.
    pub fn get<T: Repo>(&self, id: Id) -> StoreResult<Option<T>> {
        self.rt.block_on(async { T::get(&mut *self.store.read().await?, id).await })
    }

    /// The last `limit` change-log actions of a record, newest first: (action, when).
    pub fn history<T: Record>(&self, id: Id, limit: i64) -> StoreResult<Vec<(String, i64)>> {
        self.rt.block_on(async {
            let mut c = self.store.read().await?;
            let rows: Vec<(String, i64)> = sqlx::query_as(
                "SELECT action, at FROM change_log WHERE record_type = ? AND record_id = ? ORDER BY seq DESC LIMIT ?",
            )
            .bind(T::RECORD_TYPE)
            .bind(id.0)
            .bind(limit)
            .fetch_all(&mut *c)
            .await?;
            Ok(rows)
        })
    }
}
