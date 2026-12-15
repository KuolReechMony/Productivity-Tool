//! Generic record lifecycle: archive, unarchive, trash, restore, purge (core L1–L9).
//!
//! The rules that need other records (L4 new refs only to Active, L5 trash blocked by
//! Live required refs, L6 restore needs required parents, L7 purge blocked by any
//! required ref) are driven by a [`RefMap`] read from `PRAGMA foreign_key_list`, so they
//! cover every table without per-table code. A required ref is a FK with
//! `ON DELETE RESTRICT` (or `NO ACTION`); optional refs use `SET NULL`; `Vec<Ref>` join
//! tables use `CASCADE` (design/02-db-schema.md §3.3).
//!
//! The SQL here is built from table/column names read from the schema itself (never from
//! user input), so it uses runtime queries; everything else in the store uses
//! compile-time checked `sqlx::query!`.

use idazmahai_core::{DomainError, Id};
use sqlx::{Row, SqlitePool};

use crate::error::StoreResult;
use crate::repo::Repo;
use crate::store::WriteTx;

#[derive(Debug, Clone, PartialEq, Eq)]
/// The `ON DELETE` action of a foreign key, which encodes what kind of reference it is.
pub enum OnDelete {
    /// `RESTRICT` / `NO ACTION`: a required `Ref<T>`. Blocks trash (L5, Live holders) and purge (L7, any holder).
    Restrict,
    /// `SET NULL`: an optional `Option<Ref<T>>`; cleared on purge.
    SetNull,
    /// `CASCADE`: a row of a `Vec<Ref<T>>` join table; removed on purge.
    Cascade,
}

/// One foreign key: `src_table.src_col → target_table(id)`.
#[derive(Debug, Clone)]
pub struct Fk {
    /// Table holding the reference.
    pub src_table: String,
    /// Column holding the referenced id.
    pub src_col: String,
    /// Table referenced (its `id` column).
    pub target_table: String,
    /// What kind of reference this is.
    pub on_delete: OnDelete,
    /// The source table is a record table (has `trashed_at`), so "Live" applies to it.
    pub src_is_record: bool,
}

/// All foreign keys in the schema.
#[derive(Debug, Default)]
pub struct RefMap {
    /// Every foreign key, in schema order.
    pub fks: Vec<Fk>,
}

impl RefMap {
    /// Reads every table's foreign keys from the schema. Also registers rule-named unique indexes so column-style UNIQUE errors map back to rule IDs (see `error.rs`).
    pub async fn load(pool: &SqlitePool) -> StoreResult<Self> {
        let tables: Vec<String> = sqlx::query_scalar(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name NOT LIKE '_sqlx%'",
        )
        .fetch_all(pool)
        .await?;
        let mut fks = vec![];
        for t in &tables {
            let is_record: i64 =
                sqlx::query_scalar("SELECT count(*) FROM pragma_table_info(?) WHERE name = 'trashed_at'")
                    .bind(t)
                    .fetch_one(pool)
                    .await?;
            // Unique indexes named after rules: remember their columns so column-style
            // UNIQUE errors map back to the rule (see error.rs).
            let idx: Vec<String> =
                sqlx::query_scalar("SELECT name FROM pragma_index_list(?) WHERE \"unique\" = 1 AND origin = 'c'")
                    .bind(t)
                    .fetch_all(pool)
                    .await?;
            for i in idx {
                let cols: Vec<Option<String>> =
                    sqlx::query_scalar("SELECT name FROM pragma_index_info(?) ORDER BY seqno")
                        .bind(&i)
                        .fetch_all(pool)
                        .await?;
                if cols.iter().all(Option::is_some) {
                    let joined = cols.into_iter().flatten().map(|c| format!("{t}.{c}")).collect::<Vec<_>>().join(", ");
                    crate::error::register_unique(joined, i);
                }
            }
            let rows = sqlx::query(r#"SELECT "from", "table", on_delete FROM pragma_foreign_key_list(?)"#)
                .bind(t)
                .fetch_all(pool)
                .await?;
            for r in rows {
                let on_delete = match r.get::<String, _>(2).as_str() {
                    "SET NULL" => OnDelete::SetNull,
                    "CASCADE" => OnDelete::Cascade,
                    _ => OnDelete::Restrict,
                };
                fks.push(Fk {
                    src_table: t.clone(),
                    src_col: r.get(0),
                    target_table: r.get(1),
                    on_delete,
                    src_is_record: is_record > 0,
                });
            }
        }
        Ok(Self { fks })
    }

    /// Required (RESTRICT) refs pointing at `table`.
    pub fn required_incoming(&self, table: &str) -> impl Iterator<Item = &Fk> {
        self.fks.iter().filter(move |f| f.target_table == table && f.on_delete == OnDelete::Restrict)
    }
    /// Required (RESTRICT) refs held by `table`.
    pub fn required_outgoing(&self, table: &str) -> impl Iterator<Item = &Fk> {
        self.fks.iter().filter(move |f| f.src_table == table && f.on_delete == OnDelete::Restrict)
    }
}

/// Quotes an SQL identifier. Only ever applied to names read from the schema.
fn q(ident: &str) -> String {
    format!("\"{}\"", ident.replace('"', "\"\""))
}

impl<'s> WriteTx<'s> {
    /// Loads a record of any lifecycle state, or `NotFound`.
    pub async fn load<T: Repo>(&mut self, id: Id) -> StoreResult<T> {
        T::get(self.conn(), id).await?.ok_or(crate::StoreError::NotFound { record_type: T::RECORD_TYPE, id })
    }

    /// Load → apply a `Meta` transition from `idazmahai-core` → save with a change-log row.
    async fn apply<T: Repo>(
        &mut self,
        id: Id,
        action: &'static str,
        f: impl FnOnce(&mut idazmahai_core::Meta, &dyn idazmahai_core::Clock) -> idazmahai_core::DomainResult<()>,
    ) -> StoreResult<T> {
        let before: T = self.load(id).await?;
        let mut after = before.clone();
        f(after.meta_mut(), &*self.store.clock)?;
        self.save_raw(action, &before, &after).await?;
        Ok(after)
    }

    /// `archive()`: Active → Archived.
    pub async fn archive<T: Repo>(&mut self, id: Id) -> StoreResult<T> {
        self.apply(id, "archive", |m, c| m.archive(c)).await
    }

    /// `unarchive()`: Archived → Active.
    pub async fn unarchive<T: Repo>(&mut self, id: Id) -> StoreResult<T> {
        self.apply(id, "unarchive", |m, c| m.unarchive(c)).await
    }

    /// `trash()`: Live → Trashed. **L5**: rejected while a Live record holds a required ref to it.
    pub async fn trash<T: Repo>(&mut self, id: Id) -> StoreResult<T> {
        let blockers = self.count_required_refs(T::TABLE, id, true).await?;
        if !blockers.is_empty() {
            return Err(DomainError::rule("L5", format!("still required by live {}", blockers.join(", "))).into());
        }
        self.apply(id, "trash", |m, c| m.trash(c)).await
    }

    /// `restore()`: Trashed → Active/Archived. **L6**: its own required refs must still exist.
    pub async fn restore<T: Repo>(&mut self, id: Id) -> StoreResult<T> {
        let fks: Vec<Fk> = self.store.refs.required_outgoing(T::TABLE).cloned().collect();
        for fk in fks {
            let sql = format!(
                "SELECT count(*) FROM {t} s WHERE s.id = ? AND s.{c} IS NOT NULL AND NOT EXISTS (SELECT 1 FROM {p} WHERE id = s.{c})",
                t = q(&fk.src_table),
                c = q(&fk.src_col),
                p = q(&fk.target_table)
            );
            let missing: i64 =
                sqlx::query_scalar(sqlx::AssertSqlSafe(sql.as_str())).bind(id.0).fetch_one(self.conn()).await?;
            if missing > 0 {
                return Err(DomainError::rule("L6", format!("{} points to a purged record", fk.src_col)).into());
            }
        }
        self.apply(id, "restore", |m, c| m.restore(c)).await
    }

    /// `purge()`: deletes the row. **L7**: rejected while any record holds a required ref.
    /// Optional refs become NULL and `Vec<Ref>` entries disappear (FK actions). The record's
    /// change-log rows are deleted and a tombstone is written (**CH3**).
    pub async fn purge<T: Repo>(&mut self, id: Id) -> StoreResult<()> {
        let _: T = self.load(id).await?;
        let blockers = self.count_required_refs(T::TABLE, id, false).await?;
        if !blockers.is_empty() {
            return Err(DomainError::rule("L7", format!("still required by {}", blockers.join(", "))).into());
        }
        // A trigger (US3, MD1, …) may still reject the DELETE; the savepoint undoes the change-log
        // deletion and the guard flag so a failed purge leaves no trace.
        sqlx::query("SAVEPOINT purge").execute(self.conn()).await?;
        match self.purge_rows(T::RECORD_TYPE, T::TABLE, id).await {
            Ok(()) => {
                sqlx::query("RELEASE purge").execute(self.conn()).await?;
                Ok(())
            }
            Err(e) => {
                sqlx::query("ROLLBACK TO purge").execute(self.conn()).await?;
                sqlx::query("RELEASE purge").execute(self.conn()).await?;
                Err(e)
            }
        }
    }

    /// The deleting half of `purge`. Order matters: the `_purge_guard` flag lets the change-log delete pass the append-only trigger (**CH1**), the tombstone is written (**CH3**), the guard is reset, then the row is deleted (FKs null optional refs and drop join rows). A purged series instance's date is added to the series' `skipped` (so edits don't recreate it).
    async fn purge_rows(&mut self, rt: &str, table: &str, id: Id) -> StoreResult<()> {
        // A purged series instance: remember its date as skipped so edits don't recreate it.
        let linked = self.store.refs.fks.iter().any(|f| f.src_table == table && f.src_col == "series_id");
        let occurrence: Option<(uuid::Uuid, String)> = if linked {
            let sql =
                format!("SELECT series_id, series_occurrence FROM {} WHERE id = ? AND series_id IS NOT NULL", q(table));
            sqlx::query_as(sqlx::AssertSqlSafe(sql.as_str())).bind(id.0).fetch_optional(self.conn()).await?
        } else {
            None
        };
        let now = idazmahai_core::time::to_micros(self.clock().now());
        sqlx::query!("UPDATE _purge_guard SET active = 1").execute(self.conn()).await?;
        sqlx::query!("DELETE FROM change_log WHERE record_type = ? AND record_id = ?", rt, id.0)
            .execute(self.conn())
            .await?;
        sqlx::query!(
            "INSERT OR REPLACE INTO purged_tombstones (record_type, record_id, purged_at, synced) VALUES (?, ?, ?, 0)",
            rt,
            id.0,
            now
        )
        .execute(self.conn())
        .await?;
        sqlx::query!("UPDATE _purge_guard SET active = 0").execute(self.conn()).await?;
        // CD5: overwrite a credential's ciphertext before the row goes (secure_delete is also on).
        if table == "credentials" {
            sqlx::query!(
                "UPDATE credentials SET secret_ciphertext = zeroblob(length(secret_ciphertext)), secret_nonce = zeroblob(24) WHERE id = ?",
                id.0
            )
            .execute(self.conn())
            .await?;
        }
        sqlx::query(sqlx::AssertSqlSafe(format!("DELETE FROM {} WHERE id = ?", q(table))))
            .bind(id.0)
            .execute(self.conn())
            .await?;
        if let Some((series, occ)) = occurrence {
            self.record_purged_occurrence(Id(series), &occ).await?;
        }
        Ok(())
    }

    /// **L4**: a new reference may only point to an Active record of `T`.
    pub async fn ensure_ref_active<T: Repo>(&mut self, rule: &'static str, id: Id) -> StoreResult<()> {
        let sql =
            format!("SELECT count(*) FROM {} WHERE id = ? AND archived_at IS NULL AND trashed_at IS NULL", q(T::TABLE));
        let n: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(sql.as_str())).bind(id.0).fetch_one(self.conn()).await?;
        if n == 1 {
            Ok(())
        } else {
            Err(DomainError::rule(rule, format!("{} {id} is missing, archived or trashed", T::RECORD_TYPE)).into())
        }
    }

    /// Lists `table.column` holders of required refs to `id` (only Live holders if `live_only`).
    async fn count_required_refs(&mut self, table: &str, id: Id, live_only: bool) -> StoreResult<Vec<String>> {
        let fks: Vec<Fk> = self.store.refs.required_incoming(table).cloned().collect();
        let mut out = vec![];
        for fk in fks {
            let live = if live_only && fk.src_is_record { " AND trashed_at IS NULL" } else { "" };
            let sql = format!("SELECT count(*) FROM {} WHERE {} = ?{live}", q(&fk.src_table), q(&fk.src_col));
            let n: i64 =
                sqlx::query_scalar(sqlx::AssertSqlSafe(sql.as_str())).bind(id.0).fetch_one(self.conn()).await?;
            if n > 0 {
                out.push(format!("{}.{} ({n})", fk.src_table, fk.src_col));
            }
        }
        Ok(out)
    }
}
