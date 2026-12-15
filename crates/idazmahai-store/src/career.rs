//! Career repositories and chain operations (design/02-db-schema.md §4.5).
//!
//! The store owns the cross-record rules: **JP3** (a prospect is Applied exactly while it has a
//! Live application), **JA1** (unique index), **JA6**/**JPo1** (RESTRICT FK + unique index).

use std::collections::HashSet;

use idazmahai_core::career::*;
use idazmahai_core::primitives::{Contact, Location, Resource, Tag};
use idazmahai_core::rules::DomainError;
use idazmahai_core::tasks::TzName;
use idazmahai_core::time::{fmt_datetime, parse_datetime};
use idazmahai_core::types::{Markdown, Money, NonEmptyString, parse_currency};
use idazmahai_core::{Id, Record, Ref};
use rust_decimal::Decimal;
use sqlx::SqliteConnection;

use crate::error::{StoreError, StoreResult};
use crate::repo::{MetaRow, Repo, meta_cols, parse};
use crate::store::WriteTx;

join_table!(
    ins_p_contacts,
    del_p_contacts,
    sel_p_contacts,
    "INSERT INTO job_prospect_contacts (owner_id, target_id, position) VALUES (?, ?, ?)",
    "DELETE FROM job_prospect_contacts WHERE owner_id = ?",
    r#"SELECT target_id as "t: uuid::Uuid" FROM job_prospect_contacts WHERE owner_id = ? ORDER BY position"#
);
join_table!(
    ins_p_res,
    del_p_res,
    sel_p_res,
    "INSERT INTO job_prospect_resources (owner_id, target_id, position) VALUES (?, ?, ?)",
    "DELETE FROM job_prospect_resources WHERE owner_id = ?",
    r#"SELECT target_id as "t: uuid::Uuid" FROM job_prospect_resources WHERE owner_id = ? ORDER BY position"#
);
join_table!(
    ins_p_tags,
    del_p_tags,
    sel_p_tags,
    "INSERT INTO job_prospect_tags (owner_id, target_id, position) VALUES (?, ?, ?)",
    "DELETE FROM job_prospect_tags WHERE owner_id = ?",
    r#"SELECT target_id as "t: uuid::Uuid" FROM job_prospect_tags WHERE owner_id = ? ORDER BY position"#
);
join_table!(
    ins_a_tags,
    del_a_tags,
    sel_a_tags,
    "INSERT INTO job_application_tags (owner_id, target_id, position) VALUES (?, ?, ?)",
    "DELETE FROM job_application_tags WHERE owner_id = ?",
    r#"SELECT target_id as "t: uuid::Uuid" FROM job_application_tags WHERE owner_id = ? ORDER BY position"#
);
join_table!(
    ins_j_contacts,
    del_j_contacts,
    sel_j_contacts,
    "INSERT INTO job_position_contacts (owner_id, target_id, position) VALUES (?, ?, ?)",
    "DELETE FROM job_position_contacts WHERE owner_id = ?",
    r#"SELECT target_id as "t: uuid::Uuid" FROM job_position_contacts WHERE owner_id = ? ORDER BY position"#
);
join_table!(
    ins_j_res,
    del_j_res,
    sel_j_res,
    "INSERT INTO job_position_resources (owner_id, target_id, position) VALUES (?, ?, ?)",
    "DELETE FROM job_position_resources WHERE owner_id = ?",
    r#"SELECT target_id as "t: uuid::Uuid" FROM job_position_resources WHERE owner_id = ? ORDER BY position"#
);
join_table!(
    ins_j_tags,
    del_j_tags,
    sel_j_tags,
    "INSERT INTO job_position_tags (owner_id, target_id, position) VALUES (?, ?, ?)",
    "DELETE FROM job_position_tags WHERE owner_id = ?",
    r#"SELECT target_id as "t: uuid::Uuid" FROM job_position_tags WHERE owner_id = ? ORDER BY position"#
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
/// Parses a stored decimal string.
fn dec(t: &'static str, s: &str) -> StoreResult<Decimal> {
    parse(t, s.parse::<Decimal>().map_err(|e| DomainError::invalid("decimal", e.to_string())))
}
/// Rebuilds a `Money` from its amount and currency columns.
fn money(t: &'static str, amount: &str, cur: &str) -> StoreResult<Money> {
    parse(t, Money::new(dec(t, amount)?, parse(t, parse_currency(cur))?))
}

// ───────────── JobProspect ─────────────

/// The record's columns, ready to bind.
struct CompCols {
    min: Option<String>,
    max: Option<String>,
    cur: Option<String>,
    period: Option<&'static str>,
}
/// Flattens an optional compensation into nullable columns.
fn comp_cols(c: &Option<Compensation>) -> CompCols {
    match c {
        None => CompCols { min: None, max: None, cur: None, period: None },
        Some(c) => CompCols {
            min: Some(c.range.min().amount().to_string()),
            max: Some(c.range.max().amount().to_string()),
            cur: Some(c.range.min().currency().code().to_string()),
            period: Some(c.period.as_str()),
        },
    }
}

/// Replaces the status-log and join rows of a prospect.
async fn write_prospect_children(conn: &mut SqliteConnection, v: &JobProspectData) -> StoreResult<()> {
    let id = v.meta.id;
    sqlx::query!("DELETE FROM job_prospect_status_log WHERE prospect_id = ?", id.0).execute(&mut *conn).await?;
    for (i, e) in v.status_log.iter().enumerate() {
        let (seq, st, on) = (i as i64, e.status.as_str(), fmt_datetime(e.on));
        sqlx::query!(
            r#"INSERT INTO job_prospect_status_log (prospect_id, seq, status, "on") VALUES (?, ?, ?, ?)"#,
            id.0,
            seq,
            st,
            on
        )
        .execute(&mut *conn)
        .await?;
    }
    del_p_contacts(conn, id).await?;
    del_p_res(conn, id).await?;
    del_p_tags(conn, id).await?;
    ins_p_contacts(conn, id, &ids(&v.contacts)).await?;
    ins_p_res(conn, id, &ids(&v.resources)).await?;
    ins_p_tags(conn, id, &ids(&v.tags)).await
}

impl Repo for JobProspectData {
    const TABLE: &'static str = "job_prospects";
    const TYPED_API: Option<&'static str> = Some("create_prospect / save_prospect / apply_to_job");
    async fn insert(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, c, u, a, t) = meta_cols(&v.meta);
        let (role, company, desc, status) =
            (v.role_title.as_str(), v.company_name.as_str(), v.description.as_str(), v.status.as_str());
        let (apply_by, avail) = (v.apply_by.map(fmt_datetime), v.available_from.map(fmt_datetime));
        let cc = comp_cols(&v.estimated_compensation);
        let (mode, loc, tz) = (v.work_mode.as_str(), v.location.map(|l| l.id.0), v.tz.as_str());
        sqlx::query!(
            "INSERT INTO job_prospects (id, created_at, updated_at, archived_at, trashed_at, role_title, company_name, description,
               status, apply_by, available_from, comp_min, comp_max, comp_currency, comp_period, work_mode, location_id, tz)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            id, c, u, a, t, role, company, desc, status, apply_by, avail, cc.min, cc.max, cc.cur, cc.period, mode, loc, tz
        )
        .execute(tx.conn())
        .await?;
        write_prospect_children(tx.conn(), v).await
    }
    async fn update(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, _, u, a, t) = meta_cols(&v.meta);
        let (role, company, desc, status) =
            (v.role_title.as_str(), v.company_name.as_str(), v.description.as_str(), v.status.as_str());
        let (apply_by, avail) = (v.apply_by.map(fmt_datetime), v.available_from.map(fmt_datetime));
        let cc = comp_cols(&v.estimated_compensation);
        let (mode, loc, tz) = (v.work_mode.as_str(), v.location.map(|l| l.id.0), v.tz.as_str());
        sqlx::query!(
            "UPDATE job_prospects SET updated_at = ?, archived_at = ?, trashed_at = ?, role_title = ?, company_name = ?,
               description = ?, status = ?, apply_by = ?, available_from = ?, comp_min = ?, comp_max = ?, comp_currency = ?,
               comp_period = ?, work_mode = ?, location_id = ?, tz = ? WHERE id = ?",
            u, a, t, role, company, desc, status, apply_by, avail, cc.min, cc.max, cc.cur, cc.period, mode, loc, tz, id
        )
        .execute(tx.conn())
        .await?;
        write_prospect_children(tx.conn(), v).await
    }
    async fn get(conn: &mut SqliteConnection, id: Id) -> StoreResult<Option<Self>> {
        const T: &str = "job_prospects";
        let Some(r) = sqlx::query!(
            r#"SELECT id as "id: uuid::Uuid", created_at, updated_at, archived_at, trashed_at, role_title, company_name, description,
                 status, apply_by, available_from, comp_min, comp_max, comp_currency, comp_period, work_mode,
                 location_id as "location_id: uuid::Uuid", tz FROM job_prospects WHERE id = ?"#,
            id.0
        )
        .fetch_optional(&mut *conn)
        .await?
        else {
            return Ok(None);
        };
        let dt = |s: String| parse(T, parse_datetime(&s));
        let log = sqlx::query!(
            r#"SELECT status, "on" as on_ FROM job_prospect_status_log WHERE prospect_id = ? ORDER BY seq"#,
            id.0
        )
        .fetch_all(&mut *conn)
        .await?
        .into_iter()
        .map(|e| Ok(StatusEntry { status: parse(T, JobProspectStatus::parse(&e.status))?, on: dt(e.on_)? }))
        .collect::<StoreResult<Vec<_>>>()?;
        let comp = match (r.comp_min, r.comp_max, r.comp_currency, r.comp_period) {
            (Some(mn), Some(mx), Some(cur), Some(p)) => Some(parse(
                T,
                Compensation::new(
                    money(T, &mn, &cur)?,
                    money(T, &mx, &cur)?,
                    parse(T, JobCompensationType::parse(&p))?,
                ),
            )?),
            _ => None,
        };
        Ok(Some(JobProspectData {
            meta: meta(r.id, r.created_at, r.updated_at, r.archived_at, r.trashed_at),
            role_title: parse(T, NonEmptyString::parse(r.role_title))?,
            company_name: parse(T, NonEmptyString::parse(r.company_name))?,
            description: parse(T, NonEmptyString::parse(r.description))?,
            status: parse(T, JobProspectStatus::parse(&r.status))?,
            status_log: log,
            apply_by: r.apply_by.map(dt).transpose()?,
            estimated_compensation: comp,
            work_mode: parse(T, WorkMode::parse(&r.work_mode))?,
            available_from: r.available_from.map(dt).transpose()?,
            location: r.location_id.map(|u| Ref::new(Id(u))),
            tz: parse(T, TzName::parse(&r.tz))?,
            contacts: refs(sel_p_contacts(conn, id).await?),
            resources: refs(sel_p_res(conn, id).await?),
            tags: refs(sel_p_tags(conn, id).await?),
        }))
    }
}

// ───────────── JobApplication ─────────────

/// Replaces the status-log and join rows of an application.
async fn write_application_children(conn: &mut SqliteConnection, v: &JobApplicationData) -> StoreResult<()> {
    let id = v.meta.id;
    sqlx::query!("DELETE FROM job_application_status_log WHERE application_id = ?", id.0).execute(&mut *conn).await?;
    for (i, e) in v.status_log.iter().enumerate() {
        let (seq, st, on) = (i as i64, e.status.as_str(), fmt_datetime(e.on));
        sqlx::query!(
            r#"INSERT INTO job_application_status_log (application_id, seq, status, "on") VALUES (?, ?, ?, ?)"#,
            id.0,
            seq,
            st,
            on
        )
        .execute(&mut *conn)
        .await?;
    }
    del_a_tags(conn, id).await?;
    ins_a_tags(conn, id, &ids(&v.tags)).await
}

impl Repo for JobApplicationData {
    const TABLE: &'static str = "job_applications";
    const TYPED_API: Option<&'static str> = Some("apply_to_job / save_application");
    async fn insert(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, c, u, a, t) = meta_cols(&v.meta);
        let (pid, st, form) = (v.job_prospect_id.id.0, v.application_status.as_str(), v.application_form.as_str());
        let (at, fb, resp, tz) = (
            fmt_datetime(v.applied_at),
            v.last_feedback_date.map(|d| d.to_string()),
            v.response_required_by.map(fmt_datetime),
            v.tz.as_str(),
        );
        sqlx::query!(
            "INSERT INTO job_applications (id, created_at, updated_at, archived_at, trashed_at, job_prospect_id, application_status,
               application_form, applied_at, last_feedback_date, response_required_by, tz) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            id, c, u, a, t, pid, st, form, at, fb, resp, tz
        )
        .execute(tx.conn())
        .await?;
        write_application_children(tx.conn(), v).await
    }
    async fn update(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, _, u, a, t) = meta_cols(&v.meta);
        let (st, form) = (v.application_status.as_str(), v.application_form.as_str());
        let (fb, resp) = (v.last_feedback_date.map(|d| d.to_string()), v.response_required_by.map(fmt_datetime));
        sqlx::query!(
            "UPDATE job_applications SET updated_at = ?, archived_at = ?, trashed_at = ?, application_status = ?, application_form = ?,
               last_feedback_date = ?, response_required_by = ? WHERE id = ?",
            u, a, t, st, form, fb, resp, id
        )
        .execute(tx.conn())
        .await?;
        write_application_children(tx.conn(), v).await
    }
    async fn get(conn: &mut SqliteConnection, id: Id) -> StoreResult<Option<Self>> {
        const T: &str = "job_applications";
        let Some(r) = sqlx::query!(
            r#"SELECT id as "id: uuid::Uuid", created_at, updated_at, archived_at, trashed_at,
                 job_prospect_id as "pid: uuid::Uuid", application_status, application_form, applied_at, last_feedback_date,
                 response_required_by, tz FROM job_applications WHERE id = ?"#,
            id.0
        )
        .fetch_optional(&mut *conn)
        .await?
        else {
            return Ok(None);
        };
        let dt = |s: String| parse(T, parse_datetime(&s));
        let log = sqlx::query!(
            r#"SELECT status, "on" as on_ FROM job_application_status_log WHERE application_id = ? ORDER BY seq"#,
            id.0
        )
        .fetch_all(&mut *conn)
        .await?
        .into_iter()
        .map(|e| Ok(StatusEntry { status: parse(T, JobApplicationStatus::parse(&e.status))?, on: dt(e.on_)? }))
        .collect::<StoreResult<Vec<_>>>()?;
        Ok(Some(JobApplicationData {
            meta: meta(r.id, r.created_at, r.updated_at, r.archived_at, r.trashed_at),
            job_prospect_id: Ref::new(Id(r.pid)),
            application_status: parse(T, JobApplicationStatus::parse(&r.application_status))?,
            status_log: log,
            application_form: parse(T, Markdown::parse(r.application_form))?,
            applied_at: dt(r.applied_at)?,
            last_feedback_date: r
                .last_feedback_date
                .map(|d| parse(T, d.parse().map_err(|e: jiff::Error| DomainError::invalid("date", e.to_string()))))
                .transpose()?,
            response_required_by: r.response_required_by.map(dt).transpose()?,
            tz: parse(T, TzName::parse(&r.tz))?,
            tags: refs(sel_a_tags(conn, id).await?),
        }))
    }
}

// ───────────── JobPosition ─────────────

impl Repo for JobPosition {
    const TABLE: &'static str = "job_positions";
    const TYPED_API: Option<&'static str> = Some("accept / save_position");
    async fn insert(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, c, u, a, t) = meta_cols(&v.meta);
        let (app, title, start, end) =
            (v.job_application_id.id.0, v.title.as_str(), v.start.to_string(), v.end.map(|d| d.to_string()));
        let (amt, cur, per, hrs) = (
            v.compensation.amount().to_string(),
            v.compensation.currency().code(),
            v.pay_period.as_str(),
            v.weekly_hours.to_string(),
        );
        let (mode, loc) = (v.work_mode.as_str(), v.location.map(|l| l.id.0));
        sqlx::query!(
            r#"INSERT INTO job_positions (id, created_at, updated_at, archived_at, trashed_at, job_application_id, title, start, "end",
                 compensation, currency, pay_period, weekly_hours, work_mode, location_id) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"#,
            id, c, u, a, t, app, title, start, end, amt, cur, per, hrs, mode, loc
        )
        .execute(tx.conn())
        .await?;
        let conn = tx.conn();
        ins_j_contacts(conn, v.meta.id, &ids(&v.contacts)).await?;
        ins_j_res(conn, v.meta.id, &ids(&v.resources)).await?;
        ins_j_tags(conn, v.meta.id, &ids(&v.tags)).await
    }
    async fn update(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, _, u, a, t) = meta_cols(&v.meta);
        let (title, start, end) = (v.title.as_str(), v.start.to_string(), v.end.map(|d| d.to_string()));
        let (amt, cur, per, hrs) = (
            v.compensation.amount().to_string(),
            v.compensation.currency().code(),
            v.pay_period.as_str(),
            v.weekly_hours.to_string(),
        );
        let (mode, loc) = (v.work_mode.as_str(), v.location.map(|l| l.id.0));
        sqlx::query!(
            r#"UPDATE job_positions SET updated_at = ?, archived_at = ?, trashed_at = ?, title = ?, start = ?, "end" = ?, compensation = ?,
                 currency = ?, pay_period = ?, weekly_hours = ?, work_mode = ?, location_id = ? WHERE id = ?"#,
            u, a, t, title, start, end, amt, cur, per, hrs, mode, loc, id
        )
        .execute(tx.conn())
        .await?;
        let conn = tx.conn();
        del_j_contacts(conn, v.meta.id).await?;
        del_j_res(conn, v.meta.id).await?;
        del_j_tags(conn, v.meta.id).await?;
        ins_j_contacts(conn, v.meta.id, &ids(&v.contacts)).await?;
        ins_j_res(conn, v.meta.id, &ids(&v.resources)).await?;
        ins_j_tags(conn, v.meta.id, &ids(&v.tags)).await
    }
    async fn get(conn: &mut SqliteConnection, id: Id) -> StoreResult<Option<Self>> {
        const T: &str = "job_positions";
        let Some(r) = sqlx::query!(
            r#"SELECT id as "id: uuid::Uuid", created_at, updated_at, archived_at, trashed_at, job_application_id as "app: uuid::Uuid",
                 title, start, "end" as end_, compensation, currency, pay_period, weekly_hours, work_mode,
                 location_id as "location_id: uuid::Uuid" FROM job_positions WHERE id = ?"#,
            id.0
        )
        .fetch_optional(&mut *conn)
        .await?
        else {
            return Ok(None);
        };
        let date =
            |s: String| parse(T, s.parse().map_err(|e: jiff::Error| DomainError::invalid("date", e.to_string())));
        Ok(Some(JobPosition {
            meta: meta(r.id, r.created_at, r.updated_at, r.archived_at, r.trashed_at),
            job_application_id: Ref::new(Id(r.app)),
            title: parse(T, NonEmptyString::parse(r.title))?,
            start: date(r.start)?,
            end: r.end_.map(date).transpose()?,
            compensation: money(T, &r.compensation, &r.currency)?,
            pay_period: parse(T, JobCompensationType::parse(&r.pay_period))?,
            weekly_hours: dec(T, &r.weekly_hours)?,
            work_mode: parse(T, WorkMode::parse(&r.work_mode))?,
            location: r.location_id.map(|u| Ref::new(Id(u))),
            contacts: refs(sel_j_contacts(conn, id).await?),
            resources: refs(sel_j_res(conn, id).await?),
            tags: refs(sel_j_tags(conn, id).await?),
        }))
    }
}

/// Company of a position, through application → prospect.
pub async fn position_company(conn: &mut SqliteConnection, position: Id) -> StoreResult<Option<String>> {
    Ok(sqlx::query_scalar!(
        "SELECT p.company_name FROM job_positions j JOIN job_applications a ON a.id = j.job_application_id
           JOIN job_prospects p ON p.id = a.job_prospect_id WHERE j.id = ?",
        position.0
    )
    .fetch_optional(&mut *conn)
    .await?)
}

/// Newly added ids (for **L4**).
fn added<X>(before: &[Ref<X>], after: &[Ref<X>]) -> Vec<Id> {
    let had: HashSet<Id> = ids(before).into_iter().collect();
    ids(after).into_iter().filter(|i| !had.contains(i)).collect()
}

/// `NotFound` for `T` with `id`.
fn not_found<T: Record>(id: Id) -> StoreError {
    StoreError::NotFound { record_type: T::RECORD_TYPE, id }
}

impl<'s> WriteTx<'s> {
    /// **L4** for the given location, contacts, resources and tags.
    async fn career_refs(
        &mut self,
        location: Option<Id>,
        contacts: Vec<Id>,
        resources: Vec<Id>,
        tags: Vec<Id>,
    ) -> StoreResult<()> {
        if let Some(l) = location {
            self.ensure_ref_active::<Location>("L4", l).await?;
        }
        for id in contacts {
            self.ensure_ref_active::<Contact>("L4", id).await?;
        }
        for id in resources {
            self.ensure_ref_active::<Resource>("L4", id).await?;
        }
        for id in tags {
            self.ensure_ref_active::<Tag>("L4", id).await?;
        }
        Ok(())
    }

    /// Loads a prospect with its typestate. `NotFound` if missing.
    pub async fn load_prospect(&mut self, id: Id) -> StoreResult<AnyJobProspect> {
        let d = JobProspectData::get(self.conn(), id).await?.ok_or_else(|| not_found::<JobProspectData>(id))?;
        Ok(AnyJobProspect::from_data(d)?)
    }
    /// Loads an application with its typestate. `NotFound` if missing.
    pub async fn load_application(&mut self, id: Id) -> StoreResult<AnyJobApplication> {
        let d = JobApplicationData::get(self.conn(), id).await?.ok_or_else(|| not_found::<JobApplicationData>(id))?;
        Ok(AnyJobApplication::from_data(d)?)
    }

    /// Saves a new prospect (**L4** on location, contacts, resources, tags) and logs `create`.
    pub async fn create_prospect(&mut self, p: &JobProspect<Researching>) -> StoreResult<()> {
        let d = p.data();
        self.career_refs(d.location.map(|l| l.id), ids(&d.contacts), ids(&d.resources), ids(&d.tags)).await?;
        self.create_raw(d).await
    }

    /// Edits and status moves that don't involve an application. **JP3**: Applied is only
    /// reached through [`WriteTx::apply_to_job`].
    pub async fn save_prospect(&mut self, action: &str, b: &JobProspectData, a: &JobProspectData) -> StoreResult<()> {
        if (a.status == JobProspectStatus::Applied) != (b.status == JobProspectStatus::Applied) {
            return Err(
                DomainError::rule("JP3", "a prospect is Applied exactly while it has a live application").into()
            );
        }
        let loc = a.location.filter(|l| b.location != Some(*l)).map(|l| l.id);
        self.career_refs(
            loc,
            added(&b.contacts, &a.contacts),
            added(&b.resources, &a.resources),
            added(&b.tags, &a.tags),
        )
        .await?;
        self.save_raw(action, b, a).await
    }

    /// `apply()`: saves the Applied prospect and creates the application (**JP3**, **JA1**, **JA2**).
    pub async fn apply_to_job(
        &mut self,
        before: &JobProspect<ReadyToApply>,
        after: &JobProspect<AppliedProspect>,
        app: &JobApplication<Applied>,
    ) -> StoreResult<()> {
        let (b, a, ap) = (before.data(), after.data(), app.data());
        if ap.job_prospect_id.id != b.meta.id || a.meta.id != b.meta.id {
            return Err(DomainError::rule("JP3", "application and prospect don't match").into());
        }
        self.career_refs(None, vec![], vec![], ids(&ap.tags)).await?;
        self.save_raw("apply", b, a).await?;
        self.create_raw(ap).await
    }

    /// Saves an edited or moved application (**L4** on newly added tags) and logs `action`.
    pub async fn save_application(
        &mut self,
        action: &str,
        b: &JobApplicationData,
        a: &JobApplicationData,
    ) -> StoreResult<()> {
        self.career_refs(None, vec![], vec![], added(&b.tags, &a.tags)).await?;
        self.save_raw(action, b, a).await
    }

    /// `accept()`: saves the Accepted application and creates the position (**JPo1**, **JPo2**).
    pub async fn accept(
        &mut self,
        before: &JobApplication<Offer>,
        after: &JobApplication<Accepted>,
        position: &JobPosition,
    ) -> StoreResult<()> {
        if position.job_application_id.id != after.data().meta.id {
            return Err(DomainError::rule("JPo1", "the position must come from this application").into());
        }
        if after.data().accepted_on().is_none_or(|d| position.start < d) {
            return Err(DomainError::rule("JPo2", "a job can't start before the offer was accepted").into());
        }
        let p = position;
        self.career_refs(p.location.map(|l| l.id), ids(&p.contacts), ids(&p.resources), ids(&p.tags)).await?;
        self.save_raw("accept", before.data(), after.data()).await?;
        self.create_raw(p).await
    }

    /// Saves an edited position. **JPo2**: `start` is fixed at acceptance. **L4** on newly added refs.
    pub async fn save_position(&mut self, action: &str, b: &JobPosition, a: &JobPosition) -> StoreResult<()> {
        if a.start != b.start {
            return Err(DomainError::rule("JPo2", "the start date is fixed at acceptance").into());
        }
        let loc = a.location.filter(|l| b.location != Some(*l)).map(|l| l.id);
        self.career_refs(
            loc,
            added(&b.contacts, &a.contacts),
            added(&b.resources, &a.resources),
            added(&b.tags, &a.tags),
        )
        .await?;
        self.save_raw(action, b, a).await
    }

    /// **JP3** (automatic): when the last Live application of an Applied prospect goes, it becomes ReadyToApply.
    async fn sync_prospect(&mut self, prospect: Id) -> StoreResult<()> {
        let live: i64 = sqlx::query_scalar!(
            "SELECT count(*) FROM job_applications WHERE job_prospect_id = ? AND trashed_at IS NULL",
            prospect.0
        )
        .fetch_one(self.conn())
        .await?;
        if live == 0
            && let AnyJobProspect::Applied(p) = self.load_prospect(prospect).await?
        {
            let reopened = p.clone().try_reopen(self.clock())?;
            self.save_raw("reopen", p.data(), reopened.data()).await?;
        }
        Ok(())
    }

    /// Trash an application (**JA6**: blocked by a Live position via L5), then sync the prospect (**JP3**).
    pub async fn trash_application(&mut self, id: Id) -> StoreResult<()> {
        let a: JobApplicationData = self.trash(id).await?;
        self.sync_prospect(a.job_prospect_id.id).await
    }

    /// Purge an application (**JA6**: blocked by any position via L7), then sync the prospect (**JP3**).
    pub async fn purge_application(&mut self, id: Id) -> StoreResult<()> {
        let a = JobApplicationData::get(self.conn(), id).await?.ok_or_else(|| not_found::<JobApplicationData>(id))?;
        self.purge::<JobApplicationData>(id).await?;
        self.sync_prospect(a.job_prospect_id.id).await
    }

    /// Restore an application: its prospect must be ReadyToApply and becomes Applied again (**JP3**, **JA1**).
    pub async fn restore_application(&mut self, id: Id) -> StoreResult<()> {
        let a = JobApplicationData::get(self.conn(), id).await?.ok_or_else(|| not_found::<JobApplicationData>(id))?;
        let p = match self.load_prospect(a.job_prospect_id.id).await? {
            AnyJobProspect::ReadyToApply(p) => Some(p),
            AnyJobProspect::Applied(_) => None,
            _ => return Err(DomainError::rule("JP3", "move the prospect back to ReadyToApply first").into()),
        };
        let _: JobApplicationData = self.restore(id).await?;
        if let Some(p) = p {
            let applied = p.clone().try_mark_applied_again(self.clock())?;
            self.save_raw("applied_again", p.data(), applied.data()).await?;
        }
        Ok(())
    }
}
