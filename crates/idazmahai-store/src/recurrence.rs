//! Series storage and generation.
//!
//! Instances are ordinary records carrying a [`SeriesLink`]; `(series_id, occurrence)` is unique per table (**SE3**).

use idazmahai_core::checklists::Checklist;
use idazmahai_core::college::{AssignmentData, Course, CourseSessionData};
use idazmahai_core::events::EventData;
use idazmahai_core::finance::{FinanceBudget, FinanceTransactionData};
use idazmahai_core::recurrence::*;
use idazmahai_core::rules::DomainError;
use idazmahai_core::tasks::{TaskData, TaskStatus, TzName};
use idazmahai_core::time::{Date, SpanVal, fmt_datetime, instant, parse_datetime};
use idazmahai_core::{Id, Record, Ref};
use serde::de::DeserializeOwned;
use sqlx::SqliteConnection;

use crate::error::{StoreError, StoreResult};
use crate::repo::{MetaRow, Repo, meta_cols, parse};
use crate::store::WriteTx;

/// Table name.
const T: &str = "series";

/// The three `series_*` columns of an instance row: `(series_id, series_occurrence, series_detached)`.
pub(crate) fn link_cols(l: &Option<SeriesLink>) -> (Option<uuid::Uuid>, Option<String>, bool) {
    match l {
        Some(l) => (Some(l.series_id.id.0), Some(l.occurrence.to_string()), l.detached),
        None => (None, None, false),
    }
}

/// A purged series leaves `series_id` NULL; the instance is then standalone.
pub(crate) fn link_from(
    table: &'static str,
    id: Option<uuid::Uuid>,
    occurrence: Option<String>,
    detached: bool,
) -> StoreResult<Option<SeriesLink>> {
    match (id, occurrence) {
        (Some(id), Some(o)) => {
            Ok(Some(SeriesLink { series_id: Ref::new(Id(id)), occurrence: date(table, &o)?, detached }))
        }
        _ => Ok(None),
    }
}

/// Parses a stored `YYYY-MM-DD` date.
fn date(table: &'static str, s: &str) -> StoreResult<Date> {
    parse(table, s.parse().map_err(|e: jiff::Error| DomainError::invalid("date", e.to_string())))
}
/// JSON column encoding for template, offsets and pattern.
fn json<V: serde::Serialize>(v: &V) -> String {
    serde_json::to_string(v).expect("serialisable")
}
/// Inverse of `json`; a bad value is a corrupt row.
fn from_json<V: DeserializeOwned>(s: &str) -> StoreResult<V> {
    serde_json::from_str(s).map_err(|e| StoreError::Corrupt { table: T, message: e.to_string() })
}

/// Compile-checked read/write of the series-link columns of one instance table.
macro_rules! link_sql {
    ($write:ident, $read:ident, $upd:literal, $sel:literal) => {
        pub(crate) async fn $write(conn: &mut SqliteConnection, id: Id, l: &Option<SeriesLink>) -> StoreResult<()> {
            let (sid, occ, det) = link_cols(l);
            sqlx::query!($upd, sid, occ, det, id.0).execute(&mut *conn).await?;
            Ok(())
        }
        pub(crate) async fn $read(
            conn: &mut SqliteConnection,
            table: &'static str,
            id: Id,
        ) -> StoreResult<Option<SeriesLink>> {
            let r = sqlx::query!($sel, id.0).fetch_one(&mut *conn).await?;
            link_from(table, r.s, r.series_occurrence, r.d)
        }
    };
}
link_sql!(
    write_session_link,
    read_session_link,
    "UPDATE course_sessions SET series_id = ?, series_occurrence = ?, series_detached = ? WHERE id = ?",
    r#"SELECT series_id as "s: uuid::Uuid", series_occurrence, series_detached as "d: bool" FROM course_sessions WHERE id = ?"#
);
link_sql!(
    write_assignment_link,
    read_assignment_link,
    "UPDATE assignments SET series_id = ?, series_occurrence = ?, series_detached = ? WHERE id = ?",
    r#"SELECT series_id as "s: uuid::Uuid", series_occurrence, series_detached as "d: bool" FROM assignments WHERE id = ?"#
);
link_sql!(
    write_tx_link,
    read_tx_link,
    "UPDATE finance_transactions SET series_id = ?, series_occurrence = ?, series_detached = ? WHERE id = ?",
    r#"SELECT series_id as "s: uuid::Uuid", series_occurrence, series_detached as "d: bool" FROM finance_transactions WHERE id = ?"#
);
link_sql!(
    write_budget_link,
    read_budget_link,
    "UPDATE finance_budgets SET series_id = ?, series_occurrence = ?, series_detached = ? WHERE id = ?",
    r#"SELECT series_id as "s: uuid::Uuid", series_occurrence, series_detached as "d: bool" FROM finance_budgets WHERE id = ?"#
);

impl Repo for Series {
    const TABLE: &'static str = T;
    const TYPED_API: Option<&'static str> =
        Some("create_series / skip_occurrence / stop_series / edit_future / change_series");
    async fn insert(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, c, u, a, t) = meta_cols(&v.meta);
        let r = row(v);
        sqlx::query!(
            "INSERT INTO series (id, created_at, updated_at, archived_at, trashed_at, target, parent_id, template, offsets, pattern,
               anchor, tz, end_kind, end_until, end_count, mode, horizon, generated_until, stopped_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            id, c, u, a, t, r.target, r.parent, r.template, r.offsets, r.pattern, r.anchor, r.tz, r.end_kind, r.end_until,
            r.end_count, r.mode, r.horizon, r.generated_until, r.stopped_at
        )
        .execute(tx.conn())
        .await?;
        write_skipped(tx.conn(), v).await
    }
    async fn update(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, _, u, a, t) = meta_cols(&v.meta);
        let r = row(v);
        sqlx::query!(
            "UPDATE series SET updated_at = ?, archived_at = ?, trashed_at = ?, template = ?, offsets = ?, pattern = ?, anchor = ?,
               tz = ?, end_kind = ?, end_until = ?, end_count = ?, mode = ?, horizon = ?, generated_until = ?, stopped_at = ?
             WHERE id = ?",
            u, a, t, r.template, r.offsets, r.pattern, r.anchor, r.tz, r.end_kind, r.end_until, r.end_count, r.mode, r.horizon,
            r.generated_until, r.stopped_at, id
        )
        .execute(tx.conn())
        .await?;
        write_skipped(tx.conn(), v).await
    }
    async fn get(conn: &mut SqliteConnection, id: Id) -> StoreResult<Option<Self>> {
        let Some(r) = sqlx::query!(
            r#"SELECT id as "id: uuid::Uuid", created_at, updated_at, archived_at, trashed_at, target, parent_id as "parent: uuid::Uuid",
                 template, offsets, pattern, anchor, tz, end_kind, end_until, end_count, mode, horizon, generated_until, stopped_at
               FROM series WHERE id = ?"#,
            id.0
        )
        .fetch_optional(&mut *conn)
        .await?
        else {
            return Ok(None);
        };
        let skipped =
            sqlx::query_scalar!("SELECT occurrence FROM series_skipped WHERE series_id = ? ORDER BY occurrence", id.0)
                .fetch_all(&mut *conn)
                .await?
                .iter()
                .map(|d| date(T, d))
                .collect::<StoreResult<Vec<_>>>()?;
        let end = match (r.end_kind.as_str(), r.end_until, r.end_count) {
            ("Until", Some(d), _) => SeriesEnd::Until(date(T, &d)?),
            ("Count", _, Some(n)) => SeriesEnd::Count(
                u32::try_from(n).map_err(|e| StoreError::Corrupt { table: T, message: e.to_string() })?,
            ),
            _ => SeriesEnd::Never,
        };
        Ok(Some(Series {
            meta: MetaRow {
                id: r.id,
                created_at: r.created_at,
                updated_at: r.updated_at,
                archived_at: r.archived_at,
                trashed_at: r.trashed_at,
            }
            .into_meta(),
            target: parse(T, SeriesTarget::parse(&r.target))?,
            parent_id: r.parent.map(Id),
            template: from_json(&r.template)?,
            offsets: from_json(&r.offsets)?,
            pattern: from_json(&r.pattern)?,
            anchor: parse(T, parse_datetime(&r.anchor))?,
            tz: parse(T, TzName::parse(&r.tz))?,
            end,
            mode: parse(T, RepeatFrom::parse(&r.mode))?,
            horizon: SpanVal(parse(
                T,
                r.horizon.parse().map_err(|e: jiff::Error| DomainError::invalid("horizon", e.to_string())),
            )?),
            generated_until: date(T, &r.generated_until)?,
            skipped,
            stopped_at: r.stopped_at.map(|d| date(T, &d)).transpose()?,
        }))
    }
}

/// The `series` row as bound to the INSERT/UPDATE statements.
struct Row {
    target: &'static str,
    parent: Option<uuid::Uuid>,
    template: String,
    offsets: String,
    pattern: String,
    anchor: String,
    tz: String,
    end_kind: &'static str,
    end_until: Option<String>,
    end_count: Option<i64>,
    mode: &'static str,
    horizon: String,
    generated_until: String,
    stopped_at: Option<String>,
}
/// Encodes a [`Series`] into its row.
fn row(v: &Series) -> Row {
    let (end_kind, end_until, end_count) = match v.end {
        SeriesEnd::Never => ("Never", None, None),
        SeriesEnd::Until(d) => ("Until", Some(d.to_string()), None),
        SeriesEnd::Count(n) => ("Count", None, Some(i64::from(n))),
    };
    Row {
        target: v.target.as_str(),
        parent: v.parent_id.map(|p| p.0),
        template: json(&v.template),
        offsets: json(&v.offsets),
        pattern: json(&v.pattern),
        anchor: fmt_datetime(v.anchor),
        tz: v.tz.as_str().to_string(),
        end_kind,
        end_until,
        end_count,
        mode: v.mode.as_str(),
        horizon: v.horizon.0.to_string(),
        generated_until: v.generated_until.to_string(),
        stopped_at: v.stopped_at.map(|d| d.to_string()),
    }
}
/// Replaces the `series_skipped` child rows.
async fn write_skipped(conn: &mut SqliteConnection, v: &Series) -> StoreResult<()> {
    sqlx::query!("DELETE FROM series_skipped WHERE series_id = ?", v.meta.id.0).execute(&mut *conn).await?;
    for d in &v.skipped {
        let d = d.to_string();
        sqlx::query!("INSERT INTO series_skipped (series_id, occurrence) VALUES (?, ?)", v.meta.id.0, d)
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

/// `NotFound` for a series id.
fn not_found(id: Id) -> StoreError {
    StoreError::NotFound { record_type: Series::RECORD_TYPE, id }
}

/// Instances of a series on or after `from`: (id, occurrence, untouched-and-undetached).
struct Instance {
    id: Id,
    occurrence: Date,
    movable: bool,
}

impl<'s> WriteTx<'s> {
    /// Loads a series or `NotFound`.
    async fn series(&mut self, id: Id) -> StoreResult<Series> {
        Series::get(self.conn(), id).await?.ok_or_else(|| not_found(id))
    }

    /// Whether an instance for `d` exists in the target table, in any lifecycle state (Live or Trashed), so a trashed instance is never regenerated.
    async fn instance_exists(&mut self, s: &Series, d: Date) -> StoreResult<bool> {
        let (o, sid) = (d.to_string(), s.meta.id.0);
        let n: i64 = match s.target {
            SeriesTarget::Task | SeriesTarget::ChecklistRun => {
                sqlx::query_scalar!("SELECT count(*) FROM tasks WHERE series_id = ? AND series_occurrence = ?", sid, o)
                    .fetch_one(self.conn())
                    .await?
            }
            SeriesTarget::Event => {
                sqlx::query_scalar!("SELECT count(*) FROM events WHERE series_id = ? AND series_occurrence = ?", sid, o)
                    .fetch_one(self.conn())
                    .await?
            }
            SeriesTarget::CourseSession => {
                sqlx::query_scalar!(
                    "SELECT count(*) FROM course_sessions WHERE series_id = ? AND series_occurrence = ?",
                    sid,
                    o
                )
                .fetch_one(self.conn())
                .await?
            }
            SeriesTarget::Assignment => {
                sqlx::query_scalar!(
                    "SELECT count(*) FROM assignments WHERE series_id = ? AND series_occurrence = ?",
                    sid,
                    o
                )
                .fetch_one(self.conn())
                .await?
            }
            SeriesTarget::Transaction => {
                sqlx::query_scalar!(
                    "SELECT count(*) FROM finance_transactions WHERE series_id = ? AND series_occurrence = ?",
                    sid,
                    o
                )
                .fetch_one(self.conn())
                .await?
            }
            SeriesTarget::Budget => {
                sqlx::query_scalar!(
                    "SELECT count(*) FROM finance_budgets WHERE series_id = ? AND series_occurrence = ?",
                    sid,
                    o
                )
                .fetch_one(self.conn())
                .await?
            }
        };
        Ok(n > 0)
    }

    /// The course of a session/assignment series (**SE6**, L4).
    async fn series_course(&mut self, s: &Series) -> StoreResult<Option<Course>> {
        if !matches!(s.target, SeriesTarget::CourseSession | SeriesTarget::Assignment) {
            return Ok(None);
        }
        let id = s.parent_id.ok_or_else(|| DomainError::rule("SE6", "a course series needs its course"))?;
        self.ensure_ref_active::<Course>("L4", id).await?;
        Course::get(self.conn(), id).await
    }

    /// Creates the instance for `d` through the module's own create path (all store rules) and
    /// logs it as `generate` (**G4**).
    async fn create_instance(&mut self, s: &Series, d: Date) -> StoreResult<Id> {
        let course = self.series_course(s).await?;
        let clock = self.store.clock.clone();
        let clock = &*clock;
        self.create_action = "generate";
        let out = async {
            match s.target {
                SeriesTarget::Task => {
                    let t = s.build_task(clock, d)?;
                    self.create_task(&t).await?;
                    Ok(t.data().meta.id)
                }
                SeriesTarget::ChecklistRun => {
                    let t = s.build_checklist_task(clock, d)?;
                    self.create_task(&t).await?;
                    Ok(t.data().meta.id)
                }
                SeriesTarget::Event => {
                    let e = s.build_event(clock, d)?;
                    self.create_event(e.data()).await?;
                    Ok(e.data().meta.id)
                }
                SeriesTarget::CourseSession => {
                    let c = course.as_ref().expect("checked");
                    let x = s.build_session(clock, c, d)?;
                    self.create_session(&x).await?;
                    Ok(x.data().meta.id)
                }
                SeriesTarget::Assignment => {
                    let c = course.as_ref().expect("checked");
                    let x = s.build_assignment(clock, c, d)?;
                    self.create_assignment(&x).await?;
                    Ok(x.data().meta.id)
                }
                SeriesTarget::Transaction => {
                    let x = s.build_transaction(clock, d)?;
                    self.create_transaction(x.data()).await?;
                    Ok(x.data().meta.id)
                }
                SeriesTarget::Budget => {
                    let b = s.build_budget(clock, d)?;
                    self.create_budget(&b).await?;
                    self.link_rollover(s, &b).await?;
                    Ok(b.meta.id)
                }
            }
        }
        .await;
        self.create_action = "create";
        out
    }

    /// Budget series with `rollover_unused`: the previous period's budget rolls into the new one.
    async fn link_rollover(&mut self, s: &Series, new: &FinanceBudget) -> StoreResult<()> {
        if !new.rollover_unused {
            return Ok(());
        }
        let occ = new.series.map(|l| l.occurrence.to_string()).unwrap_or_default();
        let prev = sqlx::query_scalar!(
            r#"SELECT id as "id: uuid::Uuid" FROM finance_budgets WHERE series_id = ? AND series_occurrence < ? AND trashed_at IS NULL
               ORDER BY series_occurrence DESC LIMIT 1"#,
            s.meta.id.0,
            occ
        )
        .fetch_optional(self.conn())
        .await?;
        if let Some(prev) = prev {
            let before = FinanceBudget::get(self.conn(), Id(prev))
                .await?
                .ok_or(StoreError::NotFound { record_type: "FinanceBudget", id: Id(prev) })?;
            if before.rolls_into.is_none() && before.rollover_unused {
                let mut after = before.clone();
                after.rolls_into = Some(Ref::new(new.meta.id));
                after.meta.touch(self.clock());
                self.save_budget("rollover_link", &before, &after).await?;
            }
        }
        Ok(())
    }

    /// Checks a new series against its parent and fills target defaults:
    /// **SE5**, **SE6**; ChecklistRun: the checklist exists and the title defaults to "Run `<name>`";
    /// Assignment: **AG5** for every instance the series will create.
    async fn prepare_series(&mut self, s: &mut Series) -> StoreResult<()> {
        if s.target == SeriesTarget::ChecklistRun {
            let id = s.parent_id.ok_or_else(|| DomainError::rule("SE5", "a checklist series needs its checklist"))?;
            self.ensure_ref_active::<Checklist>("L4", id).await?;
            let cl =
                Checklist::get(self.conn(), id).await?.ok_or(StoreError::NotFound { record_type: "Checklist", id })?;
            if s.template.get("title").is_none() {
                s.template["title"] = serde_json::Value::String(format!("Run {}", cl.title.as_str()));
            }
        }
        let course = self.series_course(s).await?;
        s.check_template(self.clock(), course.as_ref())?;
        if let (SeriesTarget::Assignment, Some(c)) = (s.target, &course) {
            self.check_series_weights(s, c).await?;
        }
        Ok(())
    }

    /// **AG5** for a whole assignment series: existing weights + weight × instances ≤ 100.
    async fn check_series_weights(&mut self, s: &Series, course: &Course) -> StoreResult<()> {
        let t: AssignmentTemplate =
            serde_json::from_value(s.template.clone()).map_err(|e| DomainError::rule("SE5", e.to_string()))?;
        let Some(w) = t.weight else { return Ok(()) };
        let mut probe = s.clone();
        probe.generated_until = s.anchor_date().yesterday().map_err(|e| DomainError::invalid("date", e.to_string()))?;
        let n = probe.due_dates(course.end).len();
        let others = sqlx::query_scalar!(
            "SELECT weight FROM assignments WHERE course_id = ? AND trashed_at IS NULL AND weight IS NOT NULL",
            course.meta.id.0
        )
        .fetch_all(self.conn())
        .await?;
        let mut total = w.value() * rust_decimal::Decimal::from(n as u64);
        for x in others.into_iter().flatten() {
            total += x.parse::<rust_decimal::Decimal>().map_err(|e| DomainError::invalid("weight", e.to_string()))?;
        }
        if total > rust_decimal::Decimal::from(100) {
            return Err(DomainError::rule(
                "AG5",
                format!("{n} assignments of {}% would bring the course to {total}%", w.value()),
            )
            .into());
        }
        Ok(())
    }

    /// `Series::try_new` + store: **SE5** (template builds a valid first instance), then generates.
    pub async fn create_series(&mut self, s: &Series) -> StoreResult<Vec<Id>> {
        let mut s = s.clone();
        self.prepare_series(&mut s).await?;
        let s = &s;
        self.create_raw(s).await?;
        self.generate_series(s.meta.id).await
    }

    /// **G1**/**G2**: creates the missing instances up to today + horizon. Idempotent.
    /// Completion mode: creates the first instance only (later ones come from completion, **G3**).
    pub async fn generate_series(&mut self, id: Id) -> StoreResult<Vec<Id>> {
        let before = self.series(id).await?;
        if !before.meta.is_active() {
            return Ok(vec![]);
        }
        let mut s = before.clone();
        let mut out = vec![];
        let until = match s.mode {
            RepeatFrom::Schedule => {
                let until = s.window_end(self.clock());
                for d in s.due_dates(until) {
                    if !self.instance_exists(&s, d).await? {
                        out.push(self.create_instance(&s, d).await?);
                    }
                }
                until
            }
            RepeatFrom::Completion => {
                let first = s.anchor_date();
                if s.generated_until < first && !s.skipped.contains(&first) && !self.instance_exists(&s, first).await? {
                    out.push(self.create_instance(&s, first).await?);
                }
                first.max(s.generated_until)
            }
        };
        s.mark_generated(self.clock(), until);
        if s != before {
            self.save_raw("generate", &before, &s).await?;
        }
        Ok(out)
    }

    /// **G2**: run on app start for every Active series.
    pub async fn generate_all(&mut self) -> StoreResult<Vec<Id>> {
        let ids = sqlx::query_scalar!(
            r#"SELECT id as "id: uuid::Uuid" FROM series WHERE archived_at IS NULL AND trashed_at IS NULL"#
        )
        .fetch_all(self.conn())
        .await?;
        let mut out = vec![];
        for id in ids {
            out.extend(self.generate_series(Id(id)).await?);
        }
        Ok(out)
    }

    /// **G3**: a completion-mode task instance was finished (Done or Cancelled): create the next one.
    pub(crate) async fn on_task_finished(&mut self, t: &TaskData) -> StoreResult<Option<Id>> {
        let Some(link) = t.series else { return Ok(None) };
        let Some(before) = Series::get(self.conn(), link.series_id.id).await? else { return Ok(None) };
        if before.mode != RepeatFrom::Completion || !before.meta.is_active() {
            return Ok(None);
        }
        let at = t.completed_at.or(t.cancelled_at).unwrap_or(self.clock().now());
        let done_on = at.to_zoned(t.tz.tz()).date();
        let Some(next) = before.next_after_completion(done_on) else { return Ok(None) };
        if self.instance_exists(&before, next).await? {
            return Ok(None);
        }
        let id = self.create_instance(&before, next).await?;
        let mut s = before.clone();
        s.mark_generated(self.clock(), next);
        self.save_raw("generate", &before, &s).await?;
        Ok(Some(id))
    }

    /// `skip_occurrence(date)` for a date not generated yet.
    pub async fn skip_occurrence(&mut self, id: Id, d: Date) -> StoreResult<()> {
        let s = self.series(id).await?;
        let after = s.clone().try_skip(self.clock(), d)?;
        self.save_raw("skip_occurrence", &s, &after).await
    }

    /// `unskip_occurrence(date)`: if the date is already behind the high-water mark, the
    /// instance is created now.
    pub async fn unskip_occurrence(&mut self, id: Id, d: Date) -> StoreResult<Option<Id>> {
        let s = self.series(id).await?;
        let after = s.clone().try_unskip(self.clock(), d)?;
        self.save_raw("unskip_occurrence", &s, &after).await?;
        if d <= after.generated_until && !self.instance_exists(&after, d).await? {
            return Ok(Some(self.create_instance(&after, d).await?));
        }
        Ok(None)
    }

    /// Instances of `s` dated `>= from`, with whether `edit_future`/`stop` may change them.
    async fn instances_from(&mut self, s: &Series, from: Date) -> StoreResult<Vec<Instance>> {
        let f = from.to_string();
        let rows: Vec<(uuid::Uuid, String, bool)> = match s.target {
            SeriesTarget::Task => sqlx::query!(
                r#"SELECT id as "id: uuid::Uuid", series_occurrence as "o!", (series_detached = 0 AND trashed_at IS NULL
                     AND archived_at IS NULL AND status = 'Todo' AND started_at IS NULL) as "movable!: bool"
                   FROM tasks WHERE series_id = ? AND series_occurrence >= ?"#,
                s.meta.id.0,
                f
            )
            .fetch_all(self.conn())
            .await?
            .into_iter()
            .map(|r| (r.id, r.o, r.movable))
            .collect(),
            SeriesTarget::Event => sqlx::query!(
                r#"SELECT id as "id: uuid::Uuid", series_occurrence as "o!", (series_detached = 0 AND trashed_at IS NULL
                     AND archived_at IS NULL AND status = 'Planned' AND attended = 0) as "movable!: bool"
                   FROM events WHERE series_id = ? AND series_occurrence >= ?"#,
                s.meta.id.0,
                f
            )
            .fetch_all(self.conn())
            .await?
            .into_iter()
            .map(|r| (r.id, r.o, r.movable))
            .collect(),
            SeriesTarget::ChecklistRun => sqlx::query!(
                r#"SELECT id as "id: uuid::Uuid", series_occurrence as "o!", (series_detached = 0 AND trashed_at IS NULL
                     AND archived_at IS NULL AND status = 'Todo' AND started_at IS NULL) as "movable!: bool"
                   FROM tasks WHERE series_id = ? AND series_occurrence >= ?"#,
                s.meta.id.0,
                f
            )
            .fetch_all(self.conn())
            .await?
            .into_iter()
            .map(|r| (r.id, r.o, r.movable))
            .collect(),
            SeriesTarget::CourseSession => sqlx::query!(
                r#"SELECT id as "id: uuid::Uuid", series_occurrence as "o!", (series_detached = 0 AND trashed_at IS NULL
                     AND archived_at IS NULL AND status = 'Scheduled' AND attended = 0) as "movable!: bool"
                   FROM course_sessions WHERE series_id = ? AND series_occurrence >= ?"#,
                s.meta.id.0,
                f
            )
            .fetch_all(self.conn())
            .await?
            .into_iter()
            .map(|r| (r.id, r.o, r.movable))
            .collect(),
            SeriesTarget::Assignment => sqlx::query!(
                r#"SELECT id as "id: uuid::Uuid", series_occurrence as "o!", (series_detached = 0 AND trashed_at IS NULL
                     AND archived_at IS NULL AND status = 'Pending' AND grade IS NULL) as "movable!: bool"
                   FROM assignments WHERE series_id = ? AND series_occurrence >= ?"#,
                s.meta.id.0,
                f
            )
            .fetch_all(self.conn())
            .await?
            .into_iter()
            .map(|r| (r.id, r.o, r.movable))
            .collect(),
            SeriesTarget::Transaction => sqlx::query!(
                r#"SELECT id as "id: uuid::Uuid", series_occurrence as "o!", (series_detached = 0 AND trashed_at IS NULL
                     AND archived_at IS NULL AND status = 'Planned') as "movable!: bool"
                   FROM finance_transactions WHERE series_id = ? AND series_occurrence >= ?"#,
                s.meta.id.0,
                f
            )
            .fetch_all(self.conn())
            .await?
            .into_iter()
            .map(|r| (r.id, r.o, r.movable))
            .collect(),
            SeriesTarget::Budget => {
                let today = self.clock().today().to_string();
                sqlx::query!(
                r#"SELECT id as "id: uuid::Uuid", series_occurrence as "o!", (series_detached = 0 AND trashed_at IS NULL
                     AND archived_at IS NULL AND start > ?) as "movable!: bool"
                   FROM finance_budgets WHERE series_id = ? AND series_occurrence >= ?"#,
                today, s.meta.id.0,
                f
            )
            .fetch_all(self.conn())
            .await?
            .into_iter()
            .map(|r| (r.id, r.o, r.movable))
            .collect()
            }
        };
        rows.into_iter().map(|(id, o, m)| Ok(Instance { id: Id(id), occurrence: date(T, &o)?, movable: m })).collect()
    }

    /// Trashes one instance of the series' target type.
    async fn trash_instance(&mut self, s: &Series, id: Id) -> StoreResult<()> {
        match s.target {
            SeriesTarget::Task | SeriesTarget::ChecklistRun => drop(self.trash::<TaskData>(id).await?),
            SeriesTarget::Event => drop(self.trash::<EventData>(id).await?),
            SeriesTarget::CourseSession => drop(self.trash::<CourseSessionData>(id).await?),
            SeriesTarget::Assignment => drop(self.trash::<AssignmentData>(id).await?),
            SeriesTarget::Transaction => drop(self.trash::<FinanceTransactionData>(id).await?),
            SeriesTarget::Budget => drop(self.trash::<FinanceBudget>(id).await?),
        }
        Ok(())
    }

    /// `stop(from)`: ends the series and trashes untouched, undetached instances on or after `from`.
    pub async fn stop_series(&mut self, id: Id, from: Date) -> StoreResult<()> {
        let s = self.series(id).await?;
        let after = s.clone().try_stop(self.clock(), from)?;
        self.save_raw("stop", &s, &after).await?;
        for i in self.instances_from(&after, from).await? {
            if i.movable {
                self.trash_instance(&after, i.id).await?;
            }
        }
        Ok(())
    }

    /// Trash a series: stop it from today, then trash the record. Instances aren't restored with it.
    pub async fn trash_series(&mut self, id: Id) -> StoreResult<()> {
        let s = self.series(id).await?;
        let today = self.clock().today();
        if today > s.anchor_date() && s.stopped_at.is_none() {
            self.stop_series(id, today).await?;
        } else {
            for i in self.instances_from(&s, s.anchor_date()).await? {
                if i.movable {
                    self.trash_instance(&s, i.id).await?;
                }
            }
        }
        let _: Series = self.trash(id).await?;
        Ok(())
    }

    /// `edit_future(from)` ("this and following"): splits the series; untouched instances on or
    /// after `from` are updated in place and move to the new series when their date still
    /// matches the new pattern, or are trashed when it doesn't. Returns the new series id.
    pub async fn edit_future(
        &mut self,
        id: Id,
        from: Date,
        template: serde_json::Value,
        offsets: Offsets,
        pattern: Repeat,
    ) -> StoreResult<Id> {
        let s = self.series(id).await?;
        let (old, mut new) = s.clone().try_split(self.clock(), from, template, offsets, pattern)?;
        old.check_fixed_fields(&new.template)?;
        let course = self.series_course(&new).await?;
        new.check_template(self.clock(), course.as_ref()).or_else(|e| {
            // The first new occurrence may already be in the past for tasks (T5); the template
            // itself must still be valid, so only that check may fail here.
            if e.has_rule("T5") || e.has_rule("T3") { Ok(()) } else { Err(e) }
        })?;
        self.save_raw("edit_future", &s, &old).await?;
        // An instance that was edited on its own stays, so the new series makes no other for its date.
        for i in self.instances_from(&s, from).await? {
            let ours = new.pattern.matches(i.occurrence, new.anchor_date()) && !new.skipped.contains(&i.occurrence);
            if !i.movable && ours {
                new.skipped.push(i.occurrence);
            }
        }
        new.skipped.sort();
        // The new series covers what the old one had generated from `from` onwards.
        new.generated_until = s.generated_until.max(new.generated_until);
        self.create_raw(&new).await?;
        for i in self.instances_from(&s, from).await? {
            if !i.movable {
                continue;
            }
            // Targets other than tasks and events are replaced: the untouched instance goes and
            // the new series generates its own for that date.
            let in_place = matches!(new.target, SeriesTarget::Task | SeriesTarget::ChecklistRun | SeriesTarget::Event);
            if !in_place || !new.pattern.matches(i.occurrence, new.anchor_date()) || new.skipped.contains(&i.occurrence)
            {
                self.trash_instance(&s, i.id).await?;
                continue;
            }
            self.move_instance(&new, i.id, i.occurrence).await?;
        }
        // Dates the new pattern adds before the old high-water mark.
        let mut gap = new.clone();
        gap.generated_until = new.anchor_date().yesterday().map_err(|e| DomainError::invalid("date", e.to_string()))?;
        for d in gap.due_dates(new.generated_until) {
            if !self.instance_exists(&new, d).await? {
                self.create_instance(&new, d).await?;
            }
        }
        self.generate_series(new.meta.id).await?;
        Ok(new.meta.id)
    }

    /// Replaces a task, event, session or assignment series by `new` from `from` on ("this and
    /// following", with new times, days and dates as well), or just ends it there. Untouched
    /// instances whose date `new` still has are updated in place, so what was added to them stays;
    /// other untouched ones are trashed. An instance that was edited on its own, begun, finished,
    /// cancelled or deleted stays as it is, and `new` leaves its date out. The old series is
    /// archived when there is a new one.
    pub async fn change_series(&mut self, id: Id, from: Date, new: Option<&Series>) -> StoreResult<()> {
        let s = self.series(id).await?;
        if !matches!(
            s.target,
            SeriesTarget::Task | SeriesTarget::Event | SeriesTarget::CourseSession | SeriesTarget::Assignment
        ) {
            return Err(DomainError::invalid("series", "can't be changed this way").into());
        }
        if new.is_some_and(|n| (n.target, n.parent_id) != (s.target, s.parent_id)) {
            return Err(DomainError::rule("SE6", "a series stays with its course").into());
        }
        let mut new = new.cloned();
        let course = match &new {
            Some(n) => self.series_course(n).await?,
            None => None,
        };
        let chained = new.as_ref().is_some_and(|n| n.mode == RepeatFrom::Completion);
        let (mut reused, mut dropped, mut kept, mut linked) = (vec![], vec![], vec![], vec![]);
        for i in self.instances_from(&s, from).await? {
            let on = new.as_ref().is_some_and(|n| {
                let ends = matches!(n.end, SeriesEnd::Until(d) if i.occurrence > d);
                n.pattern.matches(i.occurrence, n.anchor_date()) && !ends
            });
            if !i.movable || self.has_begun(&s, i.id).await? {
                // The next task comes when this one is finished, so it has to know the new series.
                if chained && self.is_open_task(i.id).await? {
                    linked.push(i);
                } else {
                    kept.push(i.occurrence);
                }
            } else if on && !s.skipped.contains(&i.occurrence) && !(chained && !reused.is_empty()) {
                reused.push(i);
            } else {
                dropped.push(i.id);
            }
        }
        if let Some(n) = &mut new {
            kept.extend(s.skipped.iter().copied());
            kept.extend(n.skipped.iter().copied());
            kept.retain(|d| n.pattern.matches(*d, n.anchor_date()));
            kept.sort();
            kept.dedup();
            n.skipped = kept;
            if let Some(last) = linked.iter().map(|i| i.occurrence).max() {
                n.generated_until = n.generated_until.max(last).max(n.anchor_date());
            }
            n.validate(self.clock())?;
            n.check_template(self.clock(), course.as_ref())?;
            self.create_raw(n).await?;
        }
        for i in dropped {
            self.trash_instance(&s, i).await?;
        }
        if let Some(n) = &new {
            for i in reused {
                match &course {
                    Some(c) => self.move_course_instance(n, c, i.id, i.occurrence).await?,
                    None => self.move_instance(n, i.id, i.occurrence).await?,
                }
            }
            for i in linked {
                let before: TaskData = self.load(i.id).await?;
                let mut after = before.clone();
                let link = SeriesLink { series_id: Ref::new(n.meta.id), occurrence: i.occurrence, detached: true };
                after.series = Some(link);
                self.save_raw("edit_future", &before, &after).await?;
            }
        }
        if from > s.anchor_date() {
            let after = s.clone().try_stop(self.clock(), from)?;
            self.save_raw("stop", &s, &after).await?;
        }
        if let Some(n) = &new {
            let _: Series = self.archive(id).await?;
            self.generate_series(n.meta.id).await?;
        } else if from <= s.anchor_date() {
            let _: Series = self.trash(id).await?;
        }
        Ok(())
    }

    /// Leaves out occurrence `d`: its untouched instance goes to the trash, or is never made.
    pub async fn skip_date(&mut self, id: Id, d: Date) -> StoreResult<()> {
        let s = self.series(id).await?;
        if let Some(i) = self.instances_from(&s, d).await?.into_iter().find(|i| i.occurrence == d) {
            if !i.movable || self.has_begun(&s, i.id).await? {
                return Err(DomainError::rule("SE4", "that one was begun or changed already: cancel it instead").into());
            }
            self.trash_instance(&s, i.id).await?;
        }
        let after = s.clone().try_record_purged(self.clock(), d)?;
        self.save_raw("skip_occurrence", &s, &after).await
    }

    /// Takes [`WriteTx::skip_date`] back; an instance that is still in the trash comes back.
    pub async fn unskip_date(&mut self, id: Id, d: Date) -> StoreResult<()> {
        let s = self.series(id).await?;
        self.unskip_occurrence(id, d).await?;
        if let Some(i) = self.instances_from(&s, d).await?.into_iter().find(|i| i.occurrence == d) {
            match s.target {
                SeriesTarget::Task => {
                    if self.load::<TaskData>(i.id).await?.meta.trashed_at.is_some() {
                        let _: TaskData = self.restore(i.id).await?;
                    }
                }
                SeriesTarget::Event => {
                    if self.load::<EventData>(i.id).await?.meta.trashed_at.is_some() {
                        let _: EventData = self.restore(i.id).await?;
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Trashes a task or event series that has ended. What it made stays.
    pub async fn trash_ended_series(&mut self, id: Id) -> StoreResult<()> {
        let s = self.series(id).await?;
        let mut on = s.goes_on(self.clock().today());
        if s.mode == RepeatFrom::Completion {
            for i in self.instances_from(&s, s.anchor_date()).await? {
                on |= self.is_open_task(i.id).await?;
            }
        }
        if on && s.meta.is_active() {
            return Err(DomainError::invalid("series", "it still repeats: stop it first").into());
        }
        let _: Series = self.trash(id).await?;
        Ok(())
    }

    /// A task that isn't finished, cancelled or in the trash.
    async fn is_open_task(&mut self, id: Id) -> StoreResult<bool> {
        let t: TaskData = self.load(id).await?;
        Ok(t.meta.is_active() && t.status.is_open())
    }

    /// Whether this is an event or session that has started, or is over.
    async fn has_begun(&mut self, s: &Series, id: Id) -> StoreResult<bool> {
        let (start, tz) = match s.target {
            SeriesTarget::CourseSession => {
                let d: CourseSessionData = self.load(id).await?;
                (d.start, d.tz)
            }
            SeriesTarget::Event => {
                let d: EventData = self.load(id).await?;
                (d.start, d.tz)
            }
            _ => return Ok(false),
        };
        Ok(instant(start, &tz.tz()) <= self.clock().now())
    }

    /// Gives an untouched session or assignment what the series `new` would make for `d`.
    async fn move_course_instance(&mut self, new: &Series, course: &Course, id: Id, d: Date) -> StoreResult<()> {
        let clock = self.store.clock.clone();
        let clock = &*clock;
        if new.target == SeriesTarget::CourseSession {
            let b = CourseSessionData::get(self.conn(), id)
                .await?
                .ok_or(StoreError::NotFound { record_type: "CourseSession", id })?;
            let f = new.build_session(clock, course, d)?.into_data();
            let mut a = CourseSessionData {
                kind: f.kind,
                title: f.title,
                start: f.start,
                end: f.end,
                tz: f.tz,
                location: f.location,
                series: f.series,
                ..b.clone()
            };
            a.meta.touch(clock);
            a.validate(clock.now())?;
            return self.save_raw("edit_future", &b, &a).await;
        }
        let b = AssignmentData::get(self.conn(), id)
            .await?
            .ok_or(StoreError::NotFound { record_type: "Assignment", id })?;
        let f = new.build_assignment(clock, course, d)?.into_data();
        if f.due < b.due {
            return Err(DomainError::rule("AG1", "an extension must move the due date later").into());
        }
        let mut a = AssignmentData {
            title: f.title,
            instructions: f.instructions,
            due: f.due,
            weight: f.weight,
            tags: f.tags,
            resources: f.resources,
            series: f.series,
            ..b.clone()
        };
        a.meta.touch(clock);
        a.validate(clock.now())?;
        self.check_weights(&a).await?;
        self.save_raw("edit_future", &b, &a).await
    }

    /// Re-applies the new template/offsets to an untouched instance and links it to `new`.
    async fn move_instance(&mut self, new: &Series, id: Id, d: Date) -> StoreResult<()> {
        let link = Some(SeriesLink { series_id: Ref::new(new.meta.id), occurrence: d, detached: false });
        match new.target {
            SeriesTarget::Task | SeriesTarget::ChecklistRun => {
                let before =
                    TaskData::get(self.conn(), id).await?.ok_or(StoreError::NotFound { record_type: "Task", id })?;
                let f = new.task_fields(d)?;
                let mut after = before.clone();
                after.title = f.title;
                after.description = f.description;
                after.due_date = f.due_date;
                after.estimate = f.estimate;
                after.available_from = f.available_from;
                after.review_date = f.review_date;
                after.tags = f.tags;
                after.resources = f.resources;
                after.locations = f.locations;
                after.series = link;
                after.meta.touch(self.clock());
                after.validate(self.clock().now())?;
                self.save_raw("edit_future", &before, &after).await
            }
            SeriesTarget::Event => {
                let before =
                    EventData::get(self.conn(), id).await?.ok_or(StoreError::NotFound { record_type: "Event", id })?;
                let f = new.event_fields(d)?;
                let mut after = before.clone();
                after.title = f.title;
                after.description = f.description;
                after.start = f.start;
                after.end = f.end;
                after.location = f.location;
                after.tags = f.tags;
                after.resources = f.resources;
                after.series = link;
                after.meta.touch(self.clock());
                after.validate(self.clock().now())?;
                self.save_raw("edit_future", &before, &after).await
            }
            _ => Ok(()),
        }
    }

    /// When an instance is purged, its occurrence date is recorded as skipped in the same
    /// transaction, so later series edits don't recreate it. Called by `purge`.
    pub(crate) async fn record_purged_occurrence(&mut self, series: Id, occurrence: &str) -> StoreResult<()> {
        let Some(s) = Series::get(self.conn(), series).await? else { return Ok(()) };
        if !s.meta.is_active() {
            return Ok(());
        }
        let d = date(T, occurrence)?;
        let after = s.clone().try_record_purged(self.clock(), d)?;
        if after != s {
            self.save_raw("purge_occurrence", &s, &after).await?;
        }
        Ok(())
    }

    /// `detach()`: the instance leaves bulk edits alone from now on.
    pub async fn detach_task(&mut self, id: Id) -> StoreResult<()> {
        let before = TaskData::get(self.conn(), id).await?.ok_or(StoreError::NotFound { record_type: "Task", id })?;
        let Some(mut link) = before.series else { return Ok(()) };
        link.detached = true;
        let mut after = before.clone();
        after.series = Some(link);
        self.save_raw("detach", &before, &after).await
    }
}

/// An instance edited on its own (title, dates, …) is detached automatically.
pub(crate) fn task_edited(b: &TaskData, a: &TaskData) -> bool {
    b.title != a.title
        || b.description != a.description
        || b.due_date != a.due_date
        || b.estimate != a.estimate
        || b.available_from != a.available_from
        || b.review_date != a.review_date
        || b.tags != a.tags
        || b.resources != a.resources
        || b.locations != a.locations
}
/// Like `task_edited`, for events.
pub(crate) fn event_edited(b: &EventData, a: &EventData) -> bool {
    b.title != a.title
        || b.description != a.description
        || b.start != a.start
        || b.end != a.end
        || b.location != a.location
        || b.tags != a.tags
        || b.resources != a.resources
}
/// The task just became Done or Cancelled (triggers **G3** for completion-mode series).
pub(crate) fn finished(b: &TaskData, a: &TaskData) -> bool {
    !matches!(b.status, TaskStatus::Done | TaskStatus::Cancelled)
        && matches!(a.status, TaskStatus::Done | TaskStatus::Cancelled)
}

/// Returns `after` with its link marked detached when one of `fields` changed (an instance
/// edited on its own leaves future bulk edits alone).
pub(crate) fn detach_if_edited<T: serde::Serialize + Clone>(
    b: &T,
    a: &T,
    link: Option<SeriesLink>,
    fields: &[&str],
    set: impl FnOnce(&mut T, SeriesLink),
) -> Option<T> {
    let (bv, av) = (serde_json::to_value(b).unwrap_or_default(), serde_json::to_value(a).unwrap_or_default());
    match link {
        Some(l) if !l.detached && fields.iter().any(|f| bv.get(f) != av.get(f)) => {
            let mut x = a.clone();
            set(&mut x, SeriesLink { detached: true, ..l });
            Some(x)
        }
        _ => None,
    }
}
