//! Series storage and generation (design/02-db-schema.md §4.11; core spec "Recurrence").
//!
//! Targets implemented so far: Task and Event. Instances are ordinary records carrying a
//! [`SeriesLink`]; `(series_id, occurrence)` is unique per table (**SE3**).

use serde::de::DeserializeOwned;
use sqlx::SqliteConnection;
use termos_core::events::EventData;
use termos_core::recurrence::*;
use termos_core::rules::DomainError;
use termos_core::tasks::{TaskData, TaskStatus, TzName};
use termos_core::time::{Date, SpanVal, fmt_datetime, parse_datetime};
use termos_core::{Id, Record, Ref};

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

impl Repo for Series {
    const TABLE: &'static str = T;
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
        let o = d.to_string();
        let n: i64 = match s.target {
            SeriesTarget::Task => {
                sqlx::query_scalar!(
                    "SELECT count(*) FROM tasks WHERE series_id = ? AND series_occurrence = ?",
                    s.meta.id.0,
                    o
                )
                .fetch_one(self.conn())
                .await?
            }
            SeriesTarget::Event => {
                sqlx::query_scalar!(
                    "SELECT count(*) FROM events WHERE series_id = ? AND series_occurrence = ?",
                    s.meta.id.0,
                    o
                )
                .fetch_one(self.conn())
                .await?
            }
            _ => 0,
        };
        Ok(n > 0)
    }

    /// Creates the instance for `d` and logs it as `generate` (**G4**).
    async fn create_instance(&mut self, s: &Series, d: Date) -> StoreResult<Id> {
        match s.target {
            SeriesTarget::Task => {
                let t = s.build_task(self.clock(), d)?;
                TaskData::insert(self, t.data()).await?;
                self.log(TaskData::RECORD_TYPE, t.data().meta.id, "generate", None::<&TaskData>, Some(t.data()))
                    .await?;
                Ok(t.data().meta.id)
            }
            SeriesTarget::Event => {
                let e = s.build_event(self.clock(), d)?;
                EventData::insert(self, e.data()).await?;
                self.log(EventData::RECORD_TYPE, e.data().meta.id, "generate", None::<&EventData>, Some(e.data()))
                    .await?;
                Ok(e.data().meta.id)
            }
            other => {
                Err(DomainError::invalid("series target", format!("{} series aren't supported yet", other.as_str()))
                    .into())
            }
        }
    }

    /// `Series::try_new` + store: **SE5** (template builds a valid first instance), then generates.
    pub async fn create_series(&mut self, s: &Series) -> StoreResult<Vec<Id>> {
        s.check_template(self.clock())?;
        self.create(s).await?;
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
                if s.generated_until < first && !s.skipped.contains(&first) {
                    out.push(self.create_instance(&s, first).await?);
                }
                first.max(s.generated_until)
            }
        };
        s.mark_generated(self.clock(), until);
        if s != before {
            self.save("generate", &before, &s).await?;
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
        self.save("generate", &before, &s).await?;
        Ok(Some(id))
    }

    /// `skip_occurrence(date)` for a date not generated yet.
    pub async fn skip_occurrence(&mut self, id: Id, d: Date) -> StoreResult<()> {
        let s = self.series(id).await?;
        let after = s.clone().try_skip(self.clock(), d)?;
        self.save("skip_occurrence", &s, &after).await
    }

    /// `unskip_occurrence(date)`: if the date is already behind the high-water mark, the
    /// instance is created now.
    pub async fn unskip_occurrence(&mut self, id: Id, d: Date) -> StoreResult<Option<Id>> {
        let s = self.series(id).await?;
        let after = s.clone().try_unskip(self.clock(), d)?;
        self.save("unskip_occurrence", &s, &after).await?;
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
            _ => vec![],
        };
        rows.into_iter().map(|(id, o, m)| Ok(Instance { id: Id(id), occurrence: date(T, &o)?, movable: m })).collect()
    }

    /// Trashes one instance of the series' target type.
    async fn trash_instance(&mut self, s: &Series, id: Id) -> StoreResult<()> {
        match s.target {
            SeriesTarget::Task => drop(self.trash::<TaskData>(id).await?),
            SeriesTarget::Event => drop(self.trash::<EventData>(id).await?),
            _ => {}
        }
        Ok(())
    }

    /// `stop(from)`: ends the series and trashes untouched, undetached instances on or after `from`.
    pub async fn stop_series(&mut self, id: Id, from: Date) -> StoreResult<()> {
        let s = self.series(id).await?;
        let after = s.clone().try_stop(self.clock(), from)?;
        self.save("stop", &s, &after).await?;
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
        new.check_template(self.clock()).or_else(|e| {
            // The first new occurrence may already be in the past for tasks (T5); the template
            // itself must still be valid, so only that check may fail here.
            if e.has_rule("T5") || e.has_rule("T3") { Ok(()) } else { Err(e) }
        })?;
        self.save("edit_future", &s, &old).await?;
        // The new series covers what the old one had generated from `from` onwards.
        new.generated_until = s.generated_until.max(new.generated_until);
        self.create(&new).await?;
        for i in self.instances_from(&s, from).await? {
            if !i.movable {
                continue;
            }
            if !new.pattern.matches(i.occurrence, new.anchor_date()) || new.skipped.contains(&i.occurrence) {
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

    /// Re-applies the new template/offsets to an untouched instance and links it to `new`.
    async fn move_instance(&mut self, new: &Series, id: Id, d: Date) -> StoreResult<()> {
        let link = Some(SeriesLink { series_id: Ref::new(new.meta.id), occurrence: d, detached: false });
        match new.target {
            SeriesTarget::Task => {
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
                self.save("edit_future", &before, &after).await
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
                self.save("edit_future", &before, &after).await
            }
            _ => Ok(()),
        }
    }

    /// When an instance is purged, its occurrence date is recorded as skipped in the same
    /// transaction, so later series edits don't recreate it. Called by `purge`.
    pub(crate) async fn record_purged_occurrence(&mut self, series: Id, occurrence: &str) -> StoreResult<()> {
        let Some(s) = Series::get(self.conn(), series).await? else { return Ok(()) };
        let d = date(T, occurrence)?;
        let after = s.clone().try_record_purged(self.clock(), d)?;
        if after != s {
            self.save("purge_occurrence", &s, &after).await?;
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
        self.save("detach", &before, &after).await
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
