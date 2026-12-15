//! Task repository and task operations (design/02-db-schema.md §4.2).
//!
//! Cross-record rules enforced here: **L4** (new refs only to Active records),
//! **T7** (no dependency cycles across tasks), **T13** (start needs finished
//! dependencies — via [`TaskLookup`](idazmahai_core::tasks::TaskLookup)), **T8** (one reopen per task — unique index).

use std::collections::{HashMap, HashSet};

use idazmahai_core::primitives::{Location, Resource, Tag};
use idazmahai_core::tasks::{AnyTask, Task, TaskData, TaskStatus, Todo, TzName, check_no_cycle};
use idazmahai_core::time::{SpanVal, fmt_datetime, from_micros, parse_datetime, to_micros};
use idazmahai_core::types::NonEmptyString;
use idazmahai_core::{DomainError, Id, Record, Ref};
use sqlx::SqliteConnection;

use crate::error::StoreResult;
use crate::repo::{MetaRow, Repo, meta_cols, parse};
use crate::store::WriteTx;

const T: &str = "tasks";

join_table!(
    ins_deps,
    del_deps,
    sel_deps,
    "INSERT INTO task_depends_on (owner_id, target_id, position) VALUES (?, ?, ?)",
    "DELETE FROM task_depends_on WHERE owner_id = ?",
    r#"SELECT target_id as "t: uuid::Uuid" FROM task_depends_on WHERE owner_id = ? ORDER BY position"#
);
join_table!(
    ins_tags,
    del_tags,
    sel_tags,
    "INSERT INTO task_tags (owner_id, target_id, position) VALUES (?, ?, ?)",
    "DELETE FROM task_tags WHERE owner_id = ?",
    r#"SELECT target_id as "t: uuid::Uuid" FROM task_tags WHERE owner_id = ? ORDER BY position"#
);
join_table!(
    ins_res,
    del_res,
    sel_res,
    "INSERT INTO task_resources (owner_id, target_id, position) VALUES (?, ?, ?)",
    "DELETE FROM task_resources WHERE owner_id = ?",
    r#"SELECT target_id as "t: uuid::Uuid" FROM task_resources WHERE owner_id = ? ORDER BY position"#
);
join_table!(
    ins_locs,
    del_locs,
    sel_locs,
    "INSERT INTO task_locations (owner_id, target_id, position) VALUES (?, ?, ?)",
    "DELETE FROM task_locations WHERE owner_id = ?",
    r#"SELECT target_id as "t: uuid::Uuid" FROM task_locations WHERE owner_id = ? ORDER BY position"#
);

/// The ids of a list of refs.
fn ids<X>(v: &[Ref<X>]) -> Vec<Id> {
    v.iter().map(|r| r.id).collect()
}
/// Ids back into typed refs.
fn refs<X>(v: Vec<Id>) -> Vec<Ref<X>> {
    v.into_iter().map(Ref::new).collect()
}

/// The record's columns, ready to bind.
struct Cols {
    title: String,
    description: Option<String>,
    status: &'static str,
    review_date: Option<String>,
    due_date: String,
    original_due_date: String,
    estimate: Option<String>,
    last_reviewed_at: Option<i64>,
    tz: String,
    waiting_on: Option<String>,
    reopened_from: Option<uuid::Uuid>,
    available_from: Option<String>,
    started_at: Option<i64>,
    completed_at: Option<i64>,
    cancelled_at: Option<i64>,
}

/// Encodes the record into its column values.
fn cols(v: &TaskData) -> Cols {
    Cols {
        title: v.title.to_string(),
        description: v.description.as_ref().map(ToString::to_string),
        status: v.status.as_str(),
        review_date: v.review_date.map(|d| d.to_string()),
        due_date: fmt_datetime(v.due_date),
        original_due_date: fmt_datetime(v.original_due_date),
        estimate: v.estimate.map(|e| e.0.to_string()),
        last_reviewed_at: v.last_reviewed_at.map(to_micros),
        tz: v.tz.as_str().to_string(),
        waiting_on: v.waiting_on.as_ref().map(ToString::to_string),
        reopened_from: v.reopened_from.map(|r| r.id.0),
        available_from: v.available_from.map(fmt_datetime),
        started_at: v.started_at.map(to_micros),
        completed_at: v.completed_at.map(to_micros),
        cancelled_at: v.cancelled_at.map(to_micros),
    }
}

/// Rewrites the join/child rows of the record.
async fn write_joins(conn: &mut SqliteConnection, v: &TaskData) -> StoreResult<()> {
    let id = v.meta.id;
    ins_deps(conn, id, &ids(&v.depends_on)).await?;
    ins_tags(conn, id, &ids(&v.tags)).await?;
    ins_res(conn, id, &ids(&v.resources)).await?;
    ins_locs(conn, id, &ids(&v.locations)).await?;
    // Course links (added with the College module; trigger T10 checks the pair).
    let (course, assignment) = (v.course_id.map(|r| r.id.0), v.assignment_id.map(|r| r.id.0));
    sqlx::query!("UPDATE tasks SET course_id = ?, assignment_id = ? WHERE id = ?", course, assignment, id.0)
        .execute(&mut *conn)
        .await?;
    let (sid, occ, det) = crate::recurrence::link_cols(&v.series);
    sqlx::query!(
        "UPDATE tasks SET series_id = ?, series_occurrence = ?, series_detached = ? WHERE id = ?",
        sid,
        occ,
        det,
        id.0
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

impl Repo for TaskData {
    const TABLE: &'static str = T;
    const TYPED_API: Option<&'static str> = Some("create_task / save_task");

    async fn insert(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, c, u, a, t) = meta_cols(&v.meta);
        let x = cols(v);
        sqlx::query!(
            "INSERT INTO tasks (id, created_at, updated_at, archived_at, trashed_at, title, description, status, review_date,
               due_date, original_due_date, estimate, last_reviewed_at, tz, waiting_on, reopened_from, available_from,
               started_at, completed_at, cancelled_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            id,
            c,
            u,
            a,
            t,
            x.title,
            x.description,
            x.status,
            x.review_date,
            x.due_date,
            x.original_due_date,
            x.estimate,
            x.last_reviewed_at,
            x.tz,
            x.waiting_on,
            x.reopened_from,
            x.available_from,
            x.started_at,
            x.completed_at,
            x.cancelled_at
        )
        .execute(tx.conn())
        .await?;
        write_joins(tx.conn(), v).await
    }

    async fn update(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, _, u, a, t) = meta_cols(&v.meta);
        let x = cols(v);
        sqlx::query!(
            "UPDATE tasks SET updated_at = ?, archived_at = ?, trashed_at = ?, title = ?, description = ?, status = ?,
               review_date = ?, due_date = ?, original_due_date = ?, estimate = ?, last_reviewed_at = ?, tz = ?,
               waiting_on = ?, reopened_from = ?, available_from = ?, started_at = ?, completed_at = ?, cancelled_at = ?
             WHERE id = ?",
            u,
            a,
            t,
            x.title,
            x.description,
            x.status,
            x.review_date,
            x.due_date,
            x.original_due_date,
            x.estimate,
            x.last_reviewed_at,
            x.tz,
            x.waiting_on,
            x.reopened_from,
            x.available_from,
            x.started_at,
            x.completed_at,
            x.cancelled_at,
            id
        )
        .execute(tx.conn())
        .await?;
        let conn = tx.conn();
        let owner = v.meta.id;
        del_deps(conn, owner).await?;
        del_tags(conn, owner).await?;
        del_res(conn, owner).await?;
        del_locs(conn, owner).await?;
        write_joins(conn, v).await
    }

    async fn get(conn: &mut SqliteConnection, id: Id) -> StoreResult<Option<Self>> {
        let r = sqlx::query!(
            r#"SELECT id as "id: uuid::Uuid", created_at, updated_at, archived_at, trashed_at, title, description, status,
                 review_date, due_date, original_due_date, estimate, last_reviewed_at, tz, waiting_on,
                 reopened_from as "reopened_from: uuid::Uuid", available_from, started_at, completed_at, cancelled_at
               FROM tasks WHERE id = ?"#,
            id.0
        )
        .fetch_optional(&mut *conn)
        .await?;
        let Some(r) = r else { return Ok(None) };
        let dt = |s: String| parse(T, parse_datetime(&s));
        let link = sqlx::query!(
            r#"SELECT course_id as "c: uuid::Uuid", assignment_id as "a: uuid::Uuid", series_id as "s: uuid::Uuid",
                 series_occurrence, series_detached as "d: bool" FROM tasks WHERE id = ?"#,
            id.0
        )
        .fetch_one(&mut *conn)
        .await?;
        let d = TaskData {
            course_id: link.c.map(|u| Ref::new(Id(u))),
            assignment_id: link.a.map(|u| Ref::new(Id(u))),
            series: crate::recurrence::link_from(T, link.s, link.series_occurrence, link.d)?,
            meta: MetaRow {
                id: r.id,
                created_at: r.created_at,
                updated_at: r.updated_at,
                archived_at: r.archived_at,
                trashed_at: r.trashed_at,
            }
            .into_meta(),
            title: parse(T, NonEmptyString::parse(r.title))?,
            description: r.description.map(|x| parse(T, NonEmptyString::parse(x))).transpose()?,
            status: parse(T, TaskStatus::parse(&r.status))?,
            review_date: r.review_date.map(|x| parse(T, x.parse())).transpose()?,
            due_date: dt(r.due_date)?,
            original_due_date: dt(r.original_due_date)?,
            estimate: r.estimate.map(|x| parse(T, x.parse::<jiff::Span>()).map(SpanVal)).transpose()?,
            last_reviewed_at: r.last_reviewed_at.map(from_micros),
            tz: parse(T, TzName::parse(&r.tz))?,
            waiting_on: r.waiting_on.map(|x| parse(T, NonEmptyString::parse(x))).transpose()?,
            reopened_from: r.reopened_from.map(|u| Ref::new(Id(u))),
            available_from: r.available_from.map(dt).transpose()?,
            depends_on: refs(sel_deps(conn, id).await?),
            tags: refs(sel_tags(conn, id).await?),
            resources: refs(sel_res(conn, id).await?),
            locations: refs(sel_locs(conn, id).await?),
            started_at: r.started_at.map(from_micros),
            completed_at: r.completed_at.map(from_micros),
            cancelled_at: r.cancelled_at.map(from_micros),
        };
        Ok(Some(d))
    }
}

impl<'s> WriteTx<'s> {
    /// Loads a task with its typestate.
    pub async fn load_task(&mut self, id: Id) -> StoreResult<AnyTask> {
        let d = TaskData::get(self.conn(), id).await?.ok_or(crate::StoreError::NotFound { record_type: "Task", id })?;
        Ok(AnyTask::from_data(d)?)
    }

    /// All dependency edges (for **T7**).
    pub async fn task_graph(&mut self) -> StoreResult<HashMap<Id, Vec<Id>>> {
        let rows = sqlx::query!(
            r#"SELECT owner_id as "o: uuid::Uuid", target_id as "t: uuid::Uuid" FROM task_depends_on ORDER BY owner_id, position"#
        )
        .fetch_all(self.conn())
        .await?;
        let mut g: HashMap<Id, Vec<Id>> = HashMap::new();
        for r in rows {
            g.entry(Id(r.o)).or_default().push(Id(r.t));
        }
        Ok(g)
    }

    /// Status of each of `ids` (missing ids are absent from the map).
    pub async fn task_statuses(&mut self, ids: &[Id]) -> StoreResult<HashMap<Id, TaskStatus>> {
        let mut out = HashMap::new();
        for id in ids {
            if let Some(s) =
                sqlx::query_scalar!("SELECT status FROM tasks WHERE id = ?", id.0).fetch_optional(self.conn()).await?
            {
                out.insert(*id, parse(T, TaskStatus::parse(&s))?);
            }
        }
        Ok(out)
    }

    /// **L4** for every reference in `after` that `before` didn't already hold.
    async fn check_task_refs(&mut self, before: Option<&TaskData>, after: &TaskData) -> StoreResult<()> {
        let had =
            |f: fn(&TaskData) -> Vec<Id>| -> HashSet<Id> { before.map(f).unwrap_or_default().into_iter().collect() };
        let new = |f: fn(&TaskData) -> Vec<Id>, had: HashSet<Id>| -> Vec<Id> {
            f(after).into_iter().filter(|i| !had.contains(i)).collect()
        };
        let f_deps: fn(&TaskData) -> Vec<Id> = |d| ids(&d.depends_on);
        let f_tags: fn(&TaskData) -> Vec<Id> = |d| ids(&d.tags);
        let f_res: fn(&TaskData) -> Vec<Id> = |d| ids(&d.resources);
        let f_locs: fn(&TaskData) -> Vec<Id> = |d| ids(&d.locations);
        let f_reo: fn(&TaskData) -> Vec<Id> = |d| d.reopened_from.map(|r| vec![r.id]).unwrap_or_default();
        for id in new(f_deps, had(f_deps)) {
            self.ensure_ref_active::<TaskData>("L4", id).await?;
        }
        for id in new(f_tags, had(f_tags)) {
            self.ensure_ref_active::<Tag>("L4", id).await?;
        }
        for id in new(f_res, had(f_res)) {
            self.ensure_ref_active::<Resource>("L4", id).await?;
        }
        for id in new(f_locs, had(f_locs)) {
            self.ensure_ref_active::<Location>("L4", id).await?;
        }
        // T10 + L4 for course links.
        if let Some(c) = after.course_id.filter(|c| before.is_none_or(|b| b.course_id != Some(*c))) {
            self.ensure_ref_active::<idazmahai_core::college::Course>("L4", c.id).await?;
        }
        if let Some(a) = after.assignment_id {
            if before.is_none_or(|b| b.assignment_id != Some(a)) {
                self.ensure_ref_active::<idazmahai_core::college::AssignmentData>("L4", a.id).await?;
            }
            let course =
                sqlx::query_scalar!(r#"SELECT course_id as "c: uuid::Uuid" FROM assignments WHERE id = ?"#, a.id.0)
                    .fetch_optional(self.conn())
                    .await?;
            if course != after.course_id.map(|c| c.id.0) {
                return Err(idazmahai_core::rules::DomainError::rule(
                    "T10",
                    "the task's course must be the assignment's course",
                )
                .into());
            }
        }
        for id in new(f_reo, had(f_reo)) {
            // T8: the reopened task must be terminal (also guaranteed by the typestate API).
            let st = self.task_statuses(&[id]).await?;
            if !st.get(&id).is_some_and(|s| s.is_terminal()) {
                return Err(DomainError::rule("T8", "can only reopen a Done or Cancelled task").into());
            }
        }
        Ok(())
    }

    /// Saves a new Todo task (**L4**, **T7**) and logs `create` (or `reopen` / `duplicate`).
    pub async fn create_task(&mut self, t: &Task<Todo>) -> StoreResult<()> {
        let d = t.data();
        self.check_task_refs(None, d).await?;
        if !d.depends_on.is_empty() {
            let g = self.task_graph().await?;
            check_no_cycle(d.meta.id, &d.depends_on, &g)?;
        }
        TaskData::insert(self, d).await?;
        let action = if d.reopened_from.is_some() { "reopen_as_new" } else { self.create_action };
        self.log(TaskData::RECORD_TYPE, d.meta.id, action, None::<&TaskData>, Some(d)).await
    }

    /// Saves an edited or transitioned task, logging `action` with the changed fields.
    pub async fn save_task(&mut self, action: &str, before: &TaskData, after: &TaskData) -> StoreResult<()> {
        // An instance edited on its own leaves future bulk edits alone (recurrence `detach`).
        let mut owned;
        let after = match after.series {
            Some(l) if !l.detached && crate::recurrence::task_edited(before, after) => {
                owned = after.clone();
                owned.series = Some(idazmahai_core::recurrence::SeriesLink { detached: true, ..l });
                &owned
            }
            _ => after,
        };
        self.check_task_refs(Some(before), after).await?;
        if before.depends_on != after.depends_on {
            let mut g = self.task_graph().await?;
            g.remove(&after.meta.id);
            check_no_cycle(after.meta.id, &after.depends_on, &g)?;
        }
        self.save_raw(action, before, after).await?;
        // G3: completion-mode series generate the next instance when this one finishes.
        if crate::recurrence::finished(before, after) {
            self.on_task_finished(after).await?;
        }
        Ok(())
    }

    /// `start()` with the **T12**/**T13** guards evaluated against stored dependencies.
    pub async fn start_task(&mut self, id: Id) -> StoreResult<AnyTask> {
        let any = self.load_task(id).await?;
        let before = any.data().clone();
        let deps = self.task_statuses(&ids(&before.depends_on)).await?;
        let clock = self.store.clock.clone();
        let t = any.into_todo("start")?.try_start(&*clock, &deps)?;
        self.save_task("start", &before, t.data()).await?;
        Ok(AnyTask::InProgress(t))
    }
}
