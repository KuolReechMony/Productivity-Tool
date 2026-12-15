//! Checklist and run repositories (design/02-db-schema.md §4.7).

use idazmahai_core::checklists::{AnyChecklistRun, Checklist, ChecklistRunData, ChecklistRunStatus, ChecklistStep};
use idazmahai_core::primitives::Tag;
use idazmahai_core::time::{SpanVal, from_micros, to_micros};
use idazmahai_core::types::NonEmptyString;
use idazmahai_core::{Id, Ref};
use sqlx::SqliteConnection;

use crate::error::StoreResult;
use crate::repo::{MetaRow, Repo, meta_cols, parse};
use crate::store::WriteTx;

join_table!(
    ins_tags,
    del_tags,
    sel_tags,
    "INSERT INTO checklist_tags (owner_id, target_id, position) VALUES (?, ?, ?)",
    "DELETE FROM checklist_tags WHERE owner_id = ?",
    r#"SELECT target_id as "t: uuid::Uuid" FROM checklist_tags WHERE owner_id = ? ORDER BY position"#
);

/// The ids of a list of refs.
fn ids<X>(v: &[Ref<X>]) -> Vec<Id> {
    v.iter().map(|r| r.id).collect()
}

/// Replaces the step rows of a checklist template.
async fn write_steps(conn: &mut SqliteConnection, v: &Checklist) -> StoreResult<()> {
    for (pos, s) in v.steps.iter().enumerate() {
        let (id, pos, title) = (v.meta.id.0, pos as i64, s.title.as_str());
        let dur = s.duration_to_next_step.map(|d| d.0.to_string());
        sqlx::query!(
            "INSERT INTO checklist_steps (checklist_id, position, title, duration_to_next_step) VALUES (?, ?, ?, ?)",
            id,
            pos,
            title,
            dur
        )
        .execute(&mut *conn)
        .await?;
    }
    ins_tags(conn, v.meta.id, &ids(&v.tags)).await
}

impl Repo for Checklist {
    const TABLE: &'static str = "checklists";
    const TYPED_API: Option<&'static str> = Some("create_checklist / save_checklist");

    async fn insert(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, c, u, a, t) = meta_cols(&v.meta);
        let title = v.title.as_str();
        sqlx::query!(
            "INSERT INTO checklists (id, created_at, updated_at, archived_at, trashed_at, title) VALUES (?, ?, ?, ?, ?, ?)",
            id, c, u, a, t, title
        )
        .execute(tx.conn())
        .await?;
        write_steps(tx.conn(), v).await
    }

    async fn update(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, _, u, a, t) = meta_cols(&v.meta);
        let title = v.title.as_str();
        sqlx::query!(
            "UPDATE checklists SET updated_at = ?, archived_at = ?, trashed_at = ?, title = ? WHERE id = ?",
            u,
            a,
            t,
            title,
            id
        )
        .execute(tx.conn())
        .await?;
        sqlx::query!("DELETE FROM checklist_steps WHERE checklist_id = ?", id).execute(tx.conn()).await?;
        del_tags(tx.conn(), v.meta.id).await?;
        write_steps(tx.conn(), v).await
    }

    async fn get(conn: &mut SqliteConnection, id: Id) -> StoreResult<Option<Self>> {
        const T: &str = "checklists";
        let Some(r) = sqlx::query!(
            r#"SELECT id as "id: uuid::Uuid", created_at, updated_at, archived_at, trashed_at, title FROM checklists WHERE id = ?"#,
            id.0
        )
        .fetch_optional(&mut *conn)
        .await?
        else {
            return Ok(None);
        };
        let rows = sqlx::query!(
            "SELECT title, duration_to_next_step FROM checklist_steps WHERE checklist_id = ? ORDER BY position",
            id.0
        )
        .fetch_all(&mut *conn)
        .await?;
        let mut steps = vec![];
        for s in rows {
            steps.push(ChecklistStep {
                title: parse(T, NonEmptyString::parse(s.title))?,
                duration_to_next_step: s
                    .duration_to_next_step
                    .map(|d| parse(T, d.parse::<jiff::Span>()).map(SpanVal))
                    .transpose()?,
            });
        }
        Ok(Some(Checklist {
            meta: MetaRow {
                id: r.id,
                created_at: r.created_at,
                updated_at: r.updated_at,
                archived_at: r.archived_at,
                trashed_at: r.trashed_at,
            }
            .into_meta(),
            title: parse(T, NonEmptyString::parse(r.title))?,
            steps,
            tags: sel_tags(conn, id).await?.into_iter().map(Ref::new).collect(),
        }))
    }
}

/// Replaces the step/check rows of a run.
async fn write_checks(conn: &mut SqliteConnection, v: &ChecklistRunData) -> StoreResult<()> {
    for (pos, t) in v.checked_at.iter().enumerate() {
        let (id, pos, t) = (v.meta.id.0, pos as i64, t.map(to_micros));
        sqlx::query!("INSERT INTO checklist_run_checks (run_id, position, checked_at) VALUES (?, ?, ?)", id, pos, t)
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

impl Repo for ChecklistRunData {
    const TABLE: &'static str = "checklist_runs";
    const TYPED_API: Option<&'static str> = Some("create_run / save_run");

    async fn insert(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, c, u, a, t) = meta_cols(&v.meta);
        let (cl, st) = (v.checklist_id.id.0, v.status.as_str());
        let snap = serde_json::to_string(&v.steps).expect("steps serialise");
        let (sa, ca, aa) = (to_micros(v.started_at), v.completed_at.map(to_micros), v.abandoned_at.map(to_micros));
        sqlx::query!(
            "INSERT INTO checklist_runs (id, created_at, updated_at, archived_at, trashed_at, checklist_id, status, steps_snapshot,
               started_at, completed_at, abandoned_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            id, c, u, a, t, cl, st, snap, sa, ca, aa
        )
        .execute(tx.conn())
        .await?;
        write_checks(tx.conn(), v).await
    }

    async fn update(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, _, u, a, t) = meta_cols(&v.meta);
        let st = v.status.as_str();
        let (ca, aa) = (v.completed_at.map(to_micros), v.abandoned_at.map(to_micros));
        sqlx::query!(
            "UPDATE checklist_runs SET updated_at = ?, archived_at = ?, trashed_at = ?, status = ?, completed_at = ?,
               abandoned_at = ? WHERE id = ?",
            u,
            a,
            t,
            st,
            ca,
            aa,
            id
        )
        .execute(tx.conn())
        .await?;
        sqlx::query!("DELETE FROM checklist_run_checks WHERE run_id = ?", id).execute(tx.conn()).await?;
        write_checks(tx.conn(), v).await
    }

    async fn get(conn: &mut SqliteConnection, id: Id) -> StoreResult<Option<Self>> {
        const T: &str = "checklist_runs";
        let Some(r) = sqlx::query!(
            r#"SELECT id as "id: uuid::Uuid", created_at, updated_at, archived_at, trashed_at, checklist_id as "checklist_id: uuid::Uuid",
                 status, steps_snapshot, started_at, completed_at, abandoned_at FROM checklist_runs WHERE id = ?"#,
            id.0
        )
        .fetch_optional(&mut *conn)
        .await?
        else {
            return Ok(None);
        };
        let checks =
            sqlx::query_scalar!("SELECT checked_at FROM checklist_run_checks WHERE run_id = ? ORDER BY position", id.0)
                .fetch_all(&mut *conn)
                .await?;
        Ok(Some(ChecklistRunData {
            meta: MetaRow {
                id: r.id,
                created_at: r.created_at,
                updated_at: r.updated_at,
                archived_at: r.archived_at,
                trashed_at: r.trashed_at,
            }
            .into_meta(),
            checklist_id: Ref::new(Id(r.checklist_id)),
            status: parse(T, ChecklistRunStatus::parse(&r.status))?,
            steps: parse(T, serde_json::from_str(&r.steps_snapshot))?,
            checked_at: checks.into_iter().map(|c| c.map(from_micros)).collect(),
            started_at: from_micros(r.started_at),
            completed_at: r.completed_at.map(from_micros),
            abandoned_at: r.abandoned_at.map(from_micros),
        }))
    }
}

impl<'s> WriteTx<'s> {
    /// Saves a new checklist template (**L4** on tags) and logs `create`.
    pub async fn create_checklist(&mut self, v: &Checklist) -> StoreResult<()> {
        for id in ids(&v.tags) {
            self.ensure_ref_active::<Tag>("L4", id).await?;
        }
        self.create_raw(v).await
    }
    /// Saves an edited template (**L4** on newly added tags) and logs `action`. Existing runs keep their own step snapshot.
    pub async fn save_checklist(&mut self, action: &str, b: &Checklist, a: &Checklist) -> StoreResult<()> {
        for id in ids(&a.tags).into_iter().filter(|i| !b.tags.iter().any(|r| r.id == *i)) {
            self.ensure_ref_active::<Tag>("L4", id).await?;
        }
        self.save_raw(action, b, a).await
    }
    /// Saves a new run; its template must be Active (**L4**).
    pub async fn create_run(&mut self, v: &ChecklistRunData) -> StoreResult<()> {
        self.ensure_ref_active::<Checklist>("L4", v.checklist_id.id).await?;
        self.create_raw(v).await
    }
    /// Saves a run after a transition (check, skip, complete, abandon).
    pub async fn save_run(&mut self, action: &str, b: &ChecklistRunData, a: &ChecklistRunData) -> StoreResult<()> {
        self.save_raw(action, b, a).await
    }

    /// Loads a run with its typestate (checks **CR1**–**CR3**). `NotFound` if missing.
    pub async fn load_run(&mut self, id: Id) -> StoreResult<AnyChecklistRun> {
        let d = ChecklistRunData::get(self.conn(), id)
            .await?
            .ok_or(crate::StoreError::NotFound { record_type: "ChecklistRun", id })?;
        Ok(AnyChecklistRun::from_data(d)?)
    }
}
