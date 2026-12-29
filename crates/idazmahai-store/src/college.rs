//! College repositories.
//!
//! Store-enforced: CO2 (unique index), CO3 (sessions inside course dates on edit), CS1 against the
//! course, AG5 (weights per course ≤ 100), L5 for course children, T10 (see `tasks.rs` + trigger).

use std::collections::HashSet;

use idazmahai_core::college::*;
use idazmahai_core::inventory::Asset;
use idazmahai_core::primitives::{Contact, Location, Resource, Tag};
use idazmahai_core::recurrence::{Series, SeriesTarget};
use idazmahai_core::rules::DomainError;
use idazmahai_core::tasks::TzName;
use idazmahai_core::time::{Date, fmt_datetime, from_micros, parse_datetime, to_micros};
use idazmahai_core::types::{Markdown, NonEmptyString, Percent};
use idazmahai_core::{Id, Record, Ref};
use rust_decimal::Decimal;
use sqlx::SqliteConnection;

use crate::error::{StoreError, StoreResult};
use crate::repo::{MetaRow, Repo, meta_cols, parse};
use crate::store::WriteTx;

join_table!(
    ins_c_inst,
    del_c_inst,
    sel_c_inst,
    "INSERT INTO course_instructors (owner_id, target_id, position) VALUES (?, ?, ?)",
    "DELETE FROM course_instructors WHERE owner_id = ?",
    r#"SELECT target_id as "t: uuid::Uuid" FROM course_instructors WHERE owner_id = ? ORDER BY position"#
);
join_table!(
    ins_c_res,
    del_c_res,
    sel_c_res,
    "INSERT INTO course_resources (owner_id, target_id, position) VALUES (?, ?, ?)",
    "DELETE FROM course_resources WHERE owner_id = ?",
    r#"SELECT target_id as "t: uuid::Uuid" FROM course_resources WHERE owner_id = ? ORDER BY position"#
);
join_table!(
    ins_c_tags,
    del_c_tags,
    sel_c_tags,
    "INSERT INTO course_tags (owner_id, target_id, position) VALUES (?, ?, ?)",
    "DELETE FROM course_tags WHERE owner_id = ?",
    r#"SELECT target_id as "t: uuid::Uuid" FROM course_tags WHERE owner_id = ? ORDER BY position"#
);
join_table!(
    ins_s_res,
    del_s_res,
    sel_s_res,
    "INSERT INTO course_session_resources (owner_id, target_id, position) VALUES (?, ?, ?)",
    "DELETE FROM course_session_resources WHERE owner_id = ?",
    r#"SELECT target_id as "t: uuid::Uuid" FROM course_session_resources WHERE owner_id = ? ORDER BY position"#
);
join_table!(
    ins_a_res,
    del_a_res,
    sel_a_res,
    "INSERT INTO assignment_resources (owner_id, target_id, position) VALUES (?, ?, ?)",
    "DELETE FROM assignment_resources WHERE owner_id = ?",
    r#"SELECT target_id as "t: uuid::Uuid" FROM assignment_resources WHERE owner_id = ? ORDER BY position"#
);
join_table!(
    ins_a_tags,
    del_a_tags,
    sel_a_tags,
    "INSERT INTO assignment_tags (owner_id, target_id, position) VALUES (?, ?, ?)",
    "DELETE FROM assignment_tags WHERE owner_id = ?",
    r#"SELECT target_id as "t: uuid::Uuid" FROM assignment_tags WHERE owner_id = ? ORDER BY position"#
);
join_table!(
    ins_r_res,
    del_r_res,
    sel_r_res,
    "INSERT INTO course_requirement_resources (owner_id, target_id, position) VALUES (?, ?, ?)",
    "DELETE FROM course_requirement_resources WHERE owner_id = ?",
    r#"SELECT target_id as "t: uuid::Uuid" FROM course_requirement_resources WHERE owner_id = ? ORDER BY position"#
);

/// The ids of a list of refs.
fn ids<X>(v: &[Ref<X>]) -> Vec<Id> {
    v.iter().map(|r| r.id).collect()
}
/// Ids back into typed refs.
fn refs<X>(v: Vec<Id>) -> Vec<Ref<X>> {
    v.into_iter().map(Ref::new).collect()
}
fn meta(id: uuid::Uuid, c: i64, u: i64, a: Option<i64>, t: Option<i64>) -> idazmahai_core::Meta {
    MetaRow { id, created_at: c, updated_at: u, archived_at: a, trashed_at: t }.into_meta()
}
/// Parses a stored `YYYY-MM-DD` date.
fn date(t: &'static str, s: String) -> StoreResult<idazmahai_core::time::Date> {
    parse(t, s.parse().map_err(|e: jiff::Error| DomainError::invalid("date", e.to_string())))
}
/// Parses optional stored Markdown.
fn md(t: &'static str, s: Option<String>) -> StoreResult<Option<Markdown>> {
    s.map(|s| parse(t, Markdown::parse(s))).transpose()
}
/// Parses an optional stored percentage.
fn pct(t: &'static str, s: Option<String>) -> StoreResult<Option<Percent>> {
    s.map(|s| parse(t, Percent::parse(&s))).transpose()
}

// ───────────── Course ─────────────

/// Replaces the instructor/resource/tag join rows of a course.
async fn course_joins(conn: &mut SqliteConnection, v: &Course) -> StoreResult<()> {
    let id = v.meta.id;
    del_c_inst(conn, id).await?;
    del_c_res(conn, id).await?;
    del_c_tags(conn, id).await?;
    ins_c_inst(conn, id, &ids(&v.instructors)).await?;
    ins_c_res(conn, id, &ids(&v.resources)).await?;
    ins_c_tags(conn, id, &ids(&v.tags)).await
}

impl Repo for Course {
    const TABLE: &'static str = "courses";
    const TYPED_API: Option<&'static str> = Some("create_course / save_course");
    async fn insert(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, c, u, a, t) = meta_cols(&v.meta);
        let (code, title, term, start, end) =
            (v.code.as_str(), v.title.as_str(), v.term.as_str(), v.start.to_string(), v.end.to_string());
        let (syl, loc) = (v.syllabus.as_ref().map(|m| m.as_str()), v.location.map(|l| l.id.0));
        sqlx::query!(
            r#"INSERT INTO courses (id, created_at, updated_at, archived_at, trashed_at, code, title, term, start, "end", syllabus, location_id)
               VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"#,
            id, c, u, a, t, code, title, term, start, end, syl, loc
        )
        .execute(tx.conn())
        .await?;
        course_joins(tx.conn(), v).await
    }
    async fn update(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, _, u, a, t) = meta_cols(&v.meta);
        let (code, title, term, start, end) =
            (v.code.as_str(), v.title.as_str(), v.term.as_str(), v.start.to_string(), v.end.to_string());
        let (syl, loc) = (v.syllabus.as_ref().map(|m| m.as_str()), v.location.map(|l| l.id.0));
        sqlx::query!(
            r#"UPDATE courses SET updated_at = ?, archived_at = ?, trashed_at = ?, code = ?, title = ?, term = ?, start = ?, "end" = ?,
                 syllabus = ?, location_id = ? WHERE id = ?"#,
            u, a, t, code, title, term, start, end, syl, loc, id
        )
        .execute(tx.conn())
        .await?;
        course_joins(tx.conn(), v).await
    }
    async fn get(conn: &mut SqliteConnection, id: Id) -> StoreResult<Option<Self>> {
        const T: &str = "courses";
        let Some(r) = sqlx::query!(
            r#"SELECT id as "id: uuid::Uuid", created_at, updated_at, archived_at, trashed_at, code, title, term, start, "end" as end_,
                 syllabus, location_id as "location_id: uuid::Uuid" FROM courses WHERE id = ?"#,
            id.0
        )
        .fetch_optional(&mut *conn)
        .await?
        else {
            return Ok(None);
        };
        Ok(Some(Course {
            meta: meta(r.id, r.created_at, r.updated_at, r.archived_at, r.trashed_at),
            code: parse(T, NonEmptyString::parse(r.code))?,
            title: parse(T, NonEmptyString::parse(r.title))?,
            term: parse(T, NonEmptyString::parse(r.term))?,
            start: date(T, r.start)?,
            end: date(T, r.end_)?,
            syllabus: md(T, r.syllabus)?,
            instructors: refs(sel_c_inst(conn, id).await?),
            location: r.location_id.map(|u| Ref::new(Id(u))),
            resources: refs(sel_c_res(conn, id).await?),
            tags: refs(sel_c_tags(conn, id).await?),
        }))
    }
}

// ───────────── CourseSession ─────────────

impl Repo for CourseSessionData {
    const TABLE: &'static str = "course_sessions";
    const TYPED_API: Option<&'static str> = Some("create_session / save_session");
    async fn insert(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, c, u, a, t) = meta_cols(&v.meta);
        let (course, kind, title, status) =
            (v.course_id.id.0, v.kind.as_str(), v.title.as_ref().map(|x| x.as_str()), v.status.as_str());
        let (start, end, tz, att) = (fmt_datetime(v.start), fmt_datetime(v.end), v.tz.as_str(), v.attended);
        let (loc, notes, canc) =
            (v.location.map(|l| l.id.0), v.notes.as_ref().map(|m| m.as_str()), v.cancelled_at.map(to_micros));
        sqlx::query!(
            r#"INSERT INTO course_sessions (id, created_at, updated_at, archived_at, trashed_at, course_id, kind, title, status, start, "end",
                 tz, attended, location_id, notes, cancelled_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"#,
            id, c, u, a, t, course, kind, title, status, start, end, tz, att, loc, notes, canc
        )
        .execute(tx.conn())
        .await?;
        ins_s_res(tx.conn(), v.meta.id, &ids(&v.resources)).await?;
        crate::recurrence::write_session_link(tx.conn(), v.meta.id, &v.series).await
    }
    async fn update(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, _, u, a, t) = meta_cols(&v.meta);
        let (kind, title, status) = (v.kind.as_str(), v.title.as_ref().map(|x| x.as_str()), v.status.as_str());
        let (start, end, tz, att) = (fmt_datetime(v.start), fmt_datetime(v.end), v.tz.as_str(), v.attended);
        let (loc, notes, canc) =
            (v.location.map(|l| l.id.0), v.notes.as_ref().map(|m| m.as_str()), v.cancelled_at.map(to_micros));
        sqlx::query!(
            r#"UPDATE course_sessions SET updated_at = ?, archived_at = ?, trashed_at = ?, kind = ?, title = ?, status = ?, start = ?,
                 "end" = ?, tz = ?, attended = ?, location_id = ?, notes = ?, cancelled_at = ? WHERE id = ?"#,
            u, a, t, kind, title, status, start, end, tz, att, loc, notes, canc, id
        )
        .execute(tx.conn())
        .await?;
        del_s_res(tx.conn(), v.meta.id).await?;
        ins_s_res(tx.conn(), v.meta.id, &ids(&v.resources)).await?;
        crate::recurrence::write_session_link(tx.conn(), v.meta.id, &v.series).await
    }
    async fn get(conn: &mut SqliteConnection, id: Id) -> StoreResult<Option<Self>> {
        const T: &str = "course_sessions";
        let Some(r) = sqlx::query!(
            r#"SELECT id as "id: uuid::Uuid", created_at, updated_at, archived_at, trashed_at, course_id as "course: uuid::Uuid", kind,
                 title, status, start, "end" as end_, tz, attended as "attended: bool", location_id as "location_id: uuid::Uuid", notes,
                 cancelled_at FROM course_sessions WHERE id = ?"#,
            id.0
        )
        .fetch_optional(&mut *conn)
        .await?
        else {
            return Ok(None);
        };
        Ok(Some(CourseSessionData {
            meta: meta(r.id, r.created_at, r.updated_at, r.archived_at, r.trashed_at),
            course_id: Ref::new(Id(r.course)),
            kind: parse(T, SessionKind::parse(&r.kind))?,
            title: r.title.map(|x| parse(T, NonEmptyString::parse(x))).transpose()?,
            status: parse(T, SessionStatus::parse(&r.status))?,
            start: parse(T, parse_datetime(&r.start))?,
            end: parse(T, parse_datetime(&r.end_))?,
            tz: parse(T, TzName::parse(&r.tz))?,
            attended: r.attended,
            location: r.location_id.map(|u| Ref::new(Id(u))),
            notes: md(T, r.notes)?,
            resources: refs(sel_s_res(conn, id).await?),
            cancelled_at: r.cancelled_at.map(from_micros),
            series: crate::recurrence::read_session_link(conn, "course_sessions", id).await?,
        }))
    }
}

// ───────────── Assignment ─────────────

impl Repo for AssignmentData {
    const TABLE: &'static str = "assignments";
    const TYPED_API: Option<&'static str> = Some("create_assignment / save_assignment");
    async fn insert(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, c, u, a, t) = meta_cols(&v.meta);
        let (course, title, instr, status) =
            (v.course_id.id.0, v.title.as_str(), v.instructions.as_ref().map(|m| m.as_str()), v.status.as_str());
        let (opens, due, orig, tz) =
            (fmt_datetime(v.opens_at), fmt_datetime(v.due), fmt_datetime(v.original_due), v.tz.as_str());
        let (w, sub, exc, g) = (
            v.weight.map(|p| p.value().to_string()),
            v.submitted_at.map(to_micros),
            v.excused_at.map(to_micros),
            v.grade.map(|p| p.value().to_string()),
        );
        sqlx::query!(
            "INSERT INTO assignments (id, created_at, updated_at, archived_at, trashed_at, course_id, title, instructions, status, opens_at,
               due, original_due, tz, weight, submitted_at, excused_at, grade) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            id, c, u, a, t, course, title, instr, status, opens, due, orig, tz, w, sub, exc, g
        )
        .execute(tx.conn())
        .await?;
        ins_a_res(tx.conn(), v.meta.id, &ids(&v.resources)).await?;
        ins_a_tags(tx.conn(), v.meta.id, &ids(&v.tags)).await?;
        crate::recurrence::write_assignment_link(tx.conn(), v.meta.id, &v.series).await
    }
    async fn update(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, _, u, a, t) = meta_cols(&v.meta);
        let (title, instr, status) = (v.title.as_str(), v.instructions.as_ref().map(|m| m.as_str()), v.status.as_str());
        let (opens, due, orig, tz) =
            (fmt_datetime(v.opens_at), fmt_datetime(v.due), fmt_datetime(v.original_due), v.tz.as_str());
        let (w, sub, exc, g) = (
            v.weight.map(|p| p.value().to_string()),
            v.submitted_at.map(to_micros),
            v.excused_at.map(to_micros),
            v.grade.map(|p| p.value().to_string()),
        );
        sqlx::query!(
            "UPDATE assignments SET updated_at = ?, archived_at = ?, trashed_at = ?, title = ?, instructions = ?, status = ?, opens_at = ?,
               due = ?, original_due = ?, tz = ?, weight = ?, submitted_at = ?, excused_at = ?, grade = ? WHERE id = ?",
            u, a, t, title, instr, status, opens, due, orig, tz, w, sub, exc, g, id
        )
        .execute(tx.conn())
        .await?;
        del_a_res(tx.conn(), v.meta.id).await?;
        del_a_tags(tx.conn(), v.meta.id).await?;
        ins_a_res(tx.conn(), v.meta.id, &ids(&v.resources)).await?;
        ins_a_tags(tx.conn(), v.meta.id, &ids(&v.tags)).await?;
        crate::recurrence::write_assignment_link(tx.conn(), v.meta.id, &v.series).await
    }
    async fn get(conn: &mut SqliteConnection, id: Id) -> StoreResult<Option<Self>> {
        const T: &str = "assignments";
        let Some(r) = sqlx::query!(
            r#"SELECT id as "id: uuid::Uuid", created_at, updated_at, archived_at, trashed_at, course_id as "course: uuid::Uuid", title,
                 instructions, status, opens_at, due, original_due, tz, weight, submitted_at, excused_at, grade
               FROM assignments WHERE id = ?"#,
            id.0
        )
        .fetch_optional(&mut *conn)
        .await?
        else {
            return Ok(None);
        };
        let dt = |s: String| parse(T, parse_datetime(&s));
        Ok(Some(AssignmentData {
            meta: meta(r.id, r.created_at, r.updated_at, r.archived_at, r.trashed_at),
            course_id: Ref::new(Id(r.course)),
            title: parse(T, NonEmptyString::parse(r.title))?,
            instructions: md(T, r.instructions)?,
            status: parse(T, AssignmentStatus::parse(&r.status))?,
            opens_at: dt(r.opens_at)?,
            due: dt(r.due)?,
            original_due: dt(r.original_due)?,
            tz: parse(T, TzName::parse(&r.tz))?,
            weight: pct(T, r.weight)?,
            submitted_at: r.submitted_at.map(from_micros),
            excused_at: r.excused_at.map(from_micros),
            grade: pct(T, r.grade)?,
            resources: refs(sel_a_res(conn, id).await?),
            tags: refs(sel_a_tags(conn, id).await?),
            series: crate::recurrence::read_assignment_link(conn, "assignments", id).await?,
        }))
    }
}

// ───────────── CourseRequirement ─────────────

impl Repo for CourseRequirementData {
    const TABLE: &'static str = "course_requirements";
    const TYPED_API: Option<&'static str> = Some("create_requirement / save_requirement");
    async fn insert(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, c, u, a, t) = meta_cols(&v.meta);
        let (course, kind, title, det) =
            (v.course_id.id.0, v.kind.as_str(), v.title.as_str(), v.details.as_ref().map(|d| d.as_str()));
        let (req, status, acq, asset) =
            (v.required, v.status.as_str(), v.acquired_at.map(to_micros), v.asset_id.map(|x| x.id.0));
        sqlx::query!(
            "INSERT INTO course_requirements (id, created_at, updated_at, archived_at, trashed_at, course_id, kind, title, details, required,
               status, acquired_at, asset_id) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            id, c, u, a, t, course, kind, title, det, req, status, acq, asset
        )
        .execute(tx.conn())
        .await?;
        ins_r_res(tx.conn(), v.meta.id, &ids(&v.resources)).await
    }
    async fn update(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, _, u, a, t) = meta_cols(&v.meta);
        let (kind, title, det) = (v.kind.as_str(), v.title.as_str(), v.details.as_ref().map(|d| d.as_str()));
        let (req, status, acq, asset) =
            (v.required, v.status.as_str(), v.acquired_at.map(to_micros), v.asset_id.map(|x| x.id.0));
        sqlx::query!(
            "UPDATE course_requirements SET updated_at = ?, archived_at = ?, trashed_at = ?, kind = ?, title = ?, details = ?, required = ?,
               status = ?, acquired_at = ?, asset_id = ? WHERE id = ?",
            u, a, t, kind, title, det, req, status, acq, asset, id
        )
        .execute(tx.conn())
        .await?;
        del_r_res(tx.conn(), v.meta.id).await?;
        ins_r_res(tx.conn(), v.meta.id, &ids(&v.resources)).await
    }
    async fn get(conn: &mut SqliteConnection, id: Id) -> StoreResult<Option<Self>> {
        const T: &str = "course_requirements";
        let Some(r) = sqlx::query!(
            r#"SELECT id as "id: uuid::Uuid", created_at, updated_at, archived_at, trashed_at, course_id as "course: uuid::Uuid", kind,
                 title, details, required as "required: bool", status, acquired_at, asset_id as "asset: uuid::Uuid"
               FROM course_requirements WHERE id = ?"#,
            id.0
        )
        .fetch_optional(&mut *conn)
        .await?
        else {
            return Ok(None);
        };
        Ok(Some(CourseRequirementData {
            meta: meta(r.id, r.created_at, r.updated_at, r.archived_at, r.trashed_at),
            course_id: Ref::new(Id(r.course)),
            kind: parse(T, RequirementKind::parse(&r.kind))?,
            title: parse(T, NonEmptyString::parse(r.title))?,
            details: r.details.map(|d| parse(T, NonEmptyString::parse(d))).transpose()?,
            required: r.required,
            status: parse(T, RequirementStatus::parse(&r.status))?,
            acquired_at: r.acquired_at.map(from_micros),
            asset_id: r.asset.map(|u| Ref::new(Id(u))),
            resources: refs(sel_r_res(conn, id).await?),
        }))
    }
}

// ───────────── operations ─────────────

/// Refs in `after` that `before` didn't hold (only those need the **L4** check).
fn added<X>(before: Option<&[Ref<X>]>, after: &[Ref<X>]) -> Vec<Id> {
    let had: HashSet<Id> = before.map(ids).unwrap_or_default().into_iter().collect();
    ids(after).into_iter().filter(|i| !had.contains(i)).collect()
}

/// `NotFound` for `T` with `id`.
fn not_found<T: Record>(id: Id) -> StoreError {
    StoreError::NotFound { record_type: T::RECORD_TYPE, id }
}

impl<'s> WriteTx<'s> {
    /// **L4** for each id in `ids`.
    async fn refs_active<T: Repo>(&mut self, ids: Vec<Id>) -> StoreResult<()> {
        for id in ids {
            self.ensure_ref_active::<T>("L4", id).await?;
        }
        Ok(())
    }

    /// Loads a course or `NotFound`.
    async fn course(&mut self, id: Id) -> StoreResult<Course> {
        Course::get(self.conn(), id).await?.ok_or_else(|| not_found::<Course>(id))
    }

    /// Saves a new course (**L4** on instructors, location, resources, tags) and logs `create`.
    pub async fn create_course(&mut self, v: &Course) -> StoreResult<()> {
        self.refs_active::<Contact>(ids(&v.instructors)).await?;
        self.refs_active::<Location>(v.location.map(|l| vec![l.id]).unwrap_or_default()).await?;
        self.refs_active::<Resource>(ids(&v.resources)).await?;
        self.refs_active::<Tag>(ids(&v.tags)).await?;
        self.create_raw(v).await
    }

    /// **CO3**: if the dates change, every Live session must still fit.
    pub async fn save_course(&mut self, action: &str, b: &Course, a: &Course) -> StoreResult<()> {
        if (b.start, b.end) != (a.start, a.end) {
            let (s, e) = (a.start.to_string(), a.end.to_string());
            let outside: i64 = sqlx::query_scalar!(
                r#"SELECT count(*) FROM course_sessions WHERE course_id = ? AND trashed_at IS NULL
                     AND (substr(start, 1, 10) < ? OR substr("end", 1, 10) > ?)"#,
                a.meta.id.0,
                s,
                e
            )
            .fetch_one(self.conn())
            .await?;
            if outside > 0 {
                return Err(DomainError::rule("CO3", format!("{outside} session(s) fall outside the new dates")).into());
            }
        }
        self.refs_active::<Contact>(added(Some(&b.instructors), &a.instructors)).await?;
        self.refs_active::<Location>(
            a.location.filter(|l| b.location != Some(*l)).map(|l| vec![l.id]).unwrap_or_default(),
        )
        .await?;
        self.refs_active::<Resource>(added(Some(&b.resources), &a.resources)).await?;
        self.refs_active::<Tag>(added(Some(&b.tags), &a.tags)).await?;
        self.save_raw(action, b, a).await
    }

    /// The Active series that make a course's sessions or assignments and weren't stopped, oldest
    /// first.
    pub async fn course_series(&mut self, course: Id, target: SeriesTarget) -> StoreResult<Vec<Series>> {
        let target = target.as_str();
        let ids = sqlx::query_scalar!(
            r#"SELECT id as "id: uuid::Uuid" FROM series WHERE parent_id = ? AND target = ? AND trashed_at IS NULL
                 AND archived_at IS NULL AND stopped_at IS NULL ORDER BY created_at, id"#,
            course.0,
            target
        )
        .fetch_all(self.conn())
        .await?;
        let mut out = vec![];
        for id in ids {
            out.extend(Series::get(self.conn(), Id(id)).await?);
        }
        Ok(out)
    }

    /// Before the dates of a course change: trashes the untouched sessions of its series that would
    /// fall outside them, which **CO3** would refuse.
    pub async fn clear_sessions_outside(&mut self, course: Id, start: Date, end: Date) -> StoreResult<()> {
        let (s, e, now) = (start.to_string(), end.to_string(), fmt_datetime(self.clock().now_civil()));
        let ids = sqlx::query_scalar!(
            r#"SELECT id as "id: uuid::Uuid" FROM course_sessions WHERE course_id = ? AND trashed_at IS NULL
                 AND archived_at IS NULL AND series_id IS NOT NULL AND series_detached = 0 AND status = 'Scheduled'
                 AND attended = 0 AND start > ? AND (substr(start, 1, 10) < ? OR substr("end", 1, 10) > ?)"#,
            course.0,
            now,
            s,
            e
        )
        .fetch_all(self.conn())
        .await?;
        for id in ids {
            let _: CourseSessionData = self.trash(Id(id)).await?;
        }
        Ok(())
    }

    /// `trash_with_children()`: sessions, assignments and requirements, with the series that make
    /// them, then the course (avoids L5).
    pub async fn trash_course_with_children(&mut self, id: Id) -> StoreResult<()> {
        let series = sqlx::query_scalar!(
            r#"SELECT id as "id: uuid::Uuid" FROM series WHERE parent_id = ? AND trashed_at IS NULL"#,
            id.0
        )
        .fetch_all(self.conn())
        .await?;
        for s in series {
            let _: Series = self.trash(Id(s)).await?;
        }
        for (table, kind) in [("course_sessions", 0), ("assignments", 1), ("course_requirements", 2)] {
            let q = format!("SELECT id FROM {table} WHERE course_id = ? AND trashed_at IS NULL");
            let rows: Vec<uuid::Uuid> =
                sqlx::query_scalar(sqlx::AssertSqlSafe(q.as_str())).bind(id.0).fetch_all(self.conn()).await?;
            for child in rows {
                match kind {
                    0 => drop(self.trash::<CourseSessionData>(Id(child)).await?),
                    1 => drop(self.trash::<AssignmentData>(Id(child)).await?),
                    _ => drop(self.trash::<CourseRequirementData>(Id(child)).await?),
                }
            }
        }
        let _: Course = self.trash(id).await?;
        Ok(())
    }

    /// Restores a course with the sessions, assignments, requirements and series that were trashed
    /// together with it.
    pub async fn restore_course(&mut self, id: Id) -> StoreResult<()> {
        const TOGETHER: i64 = 10_000_000;
        let at = self.load::<Course>(id).await?.meta.trashed_at.map(to_micros);
        let _: Course = self.restore(id).await?;
        let Some(at) = at else { return Ok(()) };
        for (table, col) in [
            ("course_sessions", "course_id"),
            ("assignments", "course_id"),
            ("course_requirements", "course_id"),
            ("series", "parent_id"),
        ] {
            let q = format!("SELECT id FROM {table} WHERE {col} = ? AND trashed_at BETWEEN ? AND ?");
            let rows: Vec<uuid::Uuid> = sqlx::query_scalar(sqlx::AssertSqlSafe(q.as_str()))
                .bind(id.0)
                .bind(at - TOGETHER)
                .bind(at)
                .fetch_all(self.conn())
                .await?;
            for child in rows.into_iter().map(Id) {
                match table {
                    "course_sessions" => drop(self.restore::<CourseSessionData>(child).await?),
                    "assignments" => self.restore_assignment(child).await?,
                    "course_requirements" => drop(self.restore::<CourseRequirementData>(child).await?),
                    _ => drop(self.restore::<Series>(child).await?),
                }
            }
        }
        Ok(())
    }

    /// Saves a new session: its course must be Active (**L4**) and contain the session dates (**CS1**).
    pub async fn create_session(&mut self, s: &CourseSession<Scheduled>) -> StoreResult<()> {
        let d = s.data();
        self.ensure_ref_active::<Course>("L4", d.course_id.id).await?;
        let course = self.course(d.course_id.id).await?;
        d.check_in_course(&course)?;
        self.refs_active::<Location>(d.location.map(|l| vec![l.id]).unwrap_or_default()).await?;
        self.refs_active::<Resource>(ids(&d.resources)).await?;
        self.create_raw(d).await
    }

    /// Saves an edited session; re-checks **CS1** against the course when the times change, **L4** on new refs.
    pub async fn save_session(
        &mut self,
        action: &str,
        b: &CourseSessionData,
        a: &CourseSessionData,
    ) -> StoreResult<()> {
        let edited = crate::recurrence::detach_if_edited(
            b,
            a,
            a.series,
            &["kind", "title", "start", "end", "location", "resources"],
            |x, l| x.series = Some(l),
        );
        let a = edited.as_ref().unwrap_or(a);
        if (b.start, b.end) != (a.start, a.end) {
            let course = self.course(a.course_id.id).await?;
            a.check_in_course(&course)?;
        }
        self.refs_active::<Location>(
            a.location.filter(|l| b.location != Some(*l)).map(|l| vec![l.id]).unwrap_or_default(),
        )
        .await?;
        self.refs_active::<Resource>(added(Some(&b.resources), &a.resources)).await?;
        self.save_raw(action, b, a).await
    }

    /// Loads a session with its typestate. `NotFound` if missing.
    pub async fn load_session(&mut self, id: Id) -> StoreResult<AnyCourseSession> {
        let d = CourseSessionData::get(self.conn(), id).await?.ok_or_else(|| not_found::<CourseSessionData>(id))?;
        Ok(AnyCourseSession::from_data(d)?)
    }

    /// **AG5**: weights of the course's Live assignments (with `v` in place of its old version) total ≤ 100.
    pub(crate) async fn check_weights(&mut self, v: &AssignmentData) -> StoreResult<()> {
        let others = sqlx::query_scalar!(
            "SELECT weight FROM assignments WHERE course_id = ? AND id != ? AND trashed_at IS NULL AND weight IS NOT NULL",
            v.course_id.id.0,
            v.meta.id.0
        )
        .fetch_all(self.conn())
        .await?;
        let mut total = v.weight.map(|w| w.value()).unwrap_or_default();
        for w in others.into_iter().flatten() {
            total +=
                parse("assignments", w.parse::<Decimal>().map_err(|e| DomainError::invalid("weight", e.to_string())))?;
        }
        if total > Decimal::from(100) {
            return Err(
                DomainError::rule("AG5", format!("assignment weights for this course would total {total}%")).into()
            );
        }
        Ok(())
    }

    /// Saves a new assignment: course Active (**L4**), weights of the course ≤ 100 % (**AG5**).
    pub async fn create_assignment(&mut self, v: &Assignment<Pending>) -> StoreResult<()> {
        let d = v.data();
        self.ensure_ref_active::<Course>("L4", d.course_id.id).await?;
        self.check_weights(d).await?;
        self.refs_active::<Resource>(ids(&d.resources)).await?;
        self.refs_active::<Tag>(ids(&d.tags)).await?;
        self.create_raw(d).await
    }

    /// Saves an edited assignment; re-checks **AG5** when the weight changes, **L4** on new refs. `original_due` is protected by a DB trigger (**AG1**).
    pub async fn save_assignment(&mut self, action: &str, b: &AssignmentData, a: &AssignmentData) -> StoreResult<()> {
        let edited = crate::recurrence::detach_if_edited(
            b,
            a,
            a.series,
            &["title", "instructions", "opens_at", "due", "weight", "resources", "tags"],
            |x, l| x.series = Some(l),
        );
        let a = edited.as_ref().unwrap_or(a);
        if b.weight != a.weight {
            self.check_weights(a).await?;
        }
        self.refs_active::<Resource>(added(Some(&b.resources), &a.resources)).await?;
        self.refs_active::<Tag>(added(Some(&b.tags), &a.tags)).await?;
        self.save_raw(action, b, a).await
    }

    /// Restoring a weighted assignment re-checks **AG5**.
    pub async fn restore_assignment(&mut self, id: Id) -> StoreResult<()> {
        let a = AssignmentData::get(self.conn(), id).await?.ok_or_else(|| not_found::<AssignmentData>(id))?;
        self.check_weights(&a).await?;
        let _: AssignmentData = self.restore(id).await?;
        Ok(())
    }

    /// Loads an assignment with its typestate. `NotFound` if missing.
    pub async fn load_assignment(&mut self, id: Id) -> StoreResult<AnyAssignment> {
        let d = AssignmentData::get(self.conn(), id).await?.ok_or_else(|| not_found::<AssignmentData>(id))?;
        Ok(AnyAssignment::from_data(d)?)
    }

    /// Saves a new requirement (course Active, **L4**).
    pub async fn create_requirement(&mut self, v: &CourseRequirement<Needed>) -> StoreResult<()> {
        let d = v.data();
        self.ensure_ref_active::<Course>("L4", d.course_id.id).await?;
        self.refs_active::<Resource>(ids(&d.resources)).await?;
        self.create_raw(d).await
    }

    /// Saves an edited requirement (**L4** on a newly linked asset and new resources).
    pub async fn save_requirement(
        &mut self,
        action: &str,
        b: &CourseRequirementData,
        a: &CourseRequirementData,
    ) -> StoreResult<()> {
        self.refs_active::<Asset>(
            a.asset_id.filter(|x| b.asset_id != Some(*x)).map(|x| vec![x.id]).unwrap_or_default(),
        )
        .await?;
        self.refs_active::<Resource>(added(Some(&b.resources), &a.resources)).await?;
        self.save_raw(action, b, a).await
    }
}
