//! Event repository (design/02-db-schema.md §4.3).

use std::collections::HashSet;

use idazmahai_core::events::{AnyEvent, EventData, EventStatus};
use idazmahai_core::primitives::{Location, Resource, Tag};
use idazmahai_core::tasks::TzName;
use idazmahai_core::time::{fmt_datetime, from_micros, parse_datetime, to_micros};
use idazmahai_core::types::NonEmptyString;
use idazmahai_core::{Id, Record, Ref};
use sqlx::SqliteConnection;

use crate::error::StoreResult;
use crate::repo::{MetaRow, Repo, meta_cols, parse};
use crate::store::WriteTx;

const T: &str = "events";

join_table!(
    ins_res,
    del_res,
    sel_res,
    "INSERT INTO event_resources (owner_id, target_id, position) VALUES (?, ?, ?)",
    "DELETE FROM event_resources WHERE owner_id = ?",
    r#"SELECT target_id as "t: uuid::Uuid" FROM event_resources WHERE owner_id = ? ORDER BY position"#
);
join_table!(
    ins_tags,
    del_tags,
    sel_tags,
    "INSERT INTO event_tags (owner_id, target_id, position) VALUES (?, ?, ?)",
    "DELETE FROM event_tags WHERE owner_id = ?",
    r#"SELECT target_id as "t: uuid::Uuid" FROM event_tags WHERE owner_id = ? ORDER BY position"#
);

/// The ids of a list of refs.
fn ids<X>(v: &[Ref<X>]) -> Vec<Id> {
    v.iter().map(|r| r.id).collect()
}

/// Rewrites the join/child rows of the record.
async fn write_joins(conn: &mut SqliteConnection, v: &EventData) -> StoreResult<()> {
    ins_res(conn, v.meta.id, &ids(&v.resources)).await?;
    ins_tags(conn, v.meta.id, &ids(&v.tags)).await?;
    let (sid, occ, det) = crate::recurrence::link_cols(&v.series);
    sqlx::query!(
        "UPDATE events SET series_id = ?, series_occurrence = ?, series_detached = ? WHERE id = ?",
        sid,
        occ,
        det,
        v.meta.id.0
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

impl Repo for EventData {
    const TABLE: &'static str = T;
    const TYPED_API: Option<&'static str> = Some("create_event / save_event");

    async fn insert(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, c, u, a, t) = meta_cols(&v.meta);
        let (title, desc, status) = (v.title.as_str(), v.description.as_ref().map(|d| d.as_str()), v.status.as_str());
        let (start, end, tz) = (fmt_datetime(v.start), fmt_datetime(v.end), v.tz.as_str());
        let (att, loc, canc) = (v.attended, v.location.map(|l| l.id.0), v.cancelled_at.map(to_micros));
        sqlx::query!(
            r#"INSERT INTO events (id, created_at, updated_at, archived_at, trashed_at, title, description, status, start, "end",
                 tz, attended, location_id, cancelled_at)
               VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"#,
            id,
            c,
            u,
            a,
            t,
            title,
            desc,
            status,
            start,
            end,
            tz,
            att,
            loc,
            canc
        )
        .execute(tx.conn())
        .await?;
        write_joins(tx.conn(), v).await
    }

    async fn update(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, _, u, a, t) = meta_cols(&v.meta);
        let (title, desc, status) = (v.title.as_str(), v.description.as_ref().map(|d| d.as_str()), v.status.as_str());
        let (start, end, tz) = (fmt_datetime(v.start), fmt_datetime(v.end), v.tz.as_str());
        let (att, loc, canc) = (v.attended, v.location.map(|l| l.id.0), v.cancelled_at.map(to_micros));
        sqlx::query!(
            r#"UPDATE events SET updated_at = ?, archived_at = ?, trashed_at = ?, title = ?, description = ?, status = ?,
                 start = ?, "end" = ?, tz = ?, attended = ?, location_id = ?, cancelled_at = ? WHERE id = ?"#,
            u,
            a,
            t,
            title,
            desc,
            status,
            start,
            end,
            tz,
            att,
            loc,
            canc,
            id
        )
        .execute(tx.conn())
        .await?;
        del_res(tx.conn(), v.meta.id).await?;
        del_tags(tx.conn(), v.meta.id).await?;
        write_joins(tx.conn(), v).await
    }

    async fn get(conn: &mut SqliteConnection, id: Id) -> StoreResult<Option<Self>> {
        let r = sqlx::query!(
            r#"SELECT id as "id: uuid::Uuid", created_at, updated_at, archived_at, trashed_at, title, description, status,
                 start, "end" as end_, tz, attended as "attended: bool", location_id as "location_id: uuid::Uuid", cancelled_at
               FROM events WHERE id = ?"#,
            id.0
        )
        .fetch_optional(&mut *conn)
        .await?;
        let Some(r) = r else { return Ok(None) };
        let link = sqlx::query!(
            r#"SELECT series_id as "s: uuid::Uuid", series_occurrence, series_detached as "d: bool" FROM events WHERE id = ?"#,
            id.0
        )
        .fetch_one(&mut *conn)
        .await?;
        Ok(Some(EventData {
            series: crate::recurrence::link_from("events", link.s, link.series_occurrence, link.d)?,
            meta: MetaRow {
                id: r.id,
                created_at: r.created_at,
                updated_at: r.updated_at,
                archived_at: r.archived_at,
                trashed_at: r.trashed_at,
            }
            .into_meta(),
            title: parse(T, NonEmptyString::parse(r.title))?,
            description: r.description.map(|d| parse(T, NonEmptyString::parse(d))).transpose()?,
            status: parse(T, EventStatus::parse(&r.status))?,
            start: parse(T, parse_datetime(&r.start))?,
            end: parse(T, parse_datetime(&r.end_))?,
            tz: parse(T, TzName::parse(&r.tz))?,
            attended: r.attended,
            location: r.location_id.map(|u| Ref::new(Id(u))),
            resources: sel_res(conn, id).await?.into_iter().map(Ref::new).collect(),
            tags: sel_tags(conn, id).await?.into_iter().map(Ref::new).collect(),
            cancelled_at: r.cancelled_at.map(from_micros),
        }))
    }
}

impl<'s> WriteTx<'s> {
    /// Loads an event with its typestate (checks **E3**). `NotFound` if missing.
    pub async fn load_event(&mut self, id: Id) -> StoreResult<AnyEvent> {
        let d =
            EventData::get(self.conn(), id).await?.ok_or(crate::StoreError::NotFound { record_type: "Event", id })?;
        Ok(AnyEvent::from_data(d)?)
    }

    /// **L4** for references added by this change.
    async fn check_event_refs(&mut self, before: Option<&EventData>, after: &EventData) -> StoreResult<()> {
        let had: HashSet<Id> = before
            .map(|b| ids(&b.tags).into_iter().chain(ids(&b.resources)).chain(b.location.map(|l| l.id)).collect())
            .unwrap_or_default();
        for id in ids(&after.tags).into_iter().filter(|i| !had.contains(i)) {
            self.ensure_ref_active::<Tag>("L4", id).await?;
        }
        for id in ids(&after.resources).into_iter().filter(|i| !had.contains(i)) {
            self.ensure_ref_active::<Resource>("L4", id).await?;
        }
        if let Some(l) = after.location.filter(|l| !had.contains(&l.id)) {
            self.ensure_ref_active::<Location>("L4", l.id).await?;
        }
        Ok(())
    }

    /// Saves a new event (**L4** on location, resources, tags) and logs `create`.
    pub async fn create_event(&mut self, v: &EventData) -> StoreResult<()> {
        self.check_event_refs(None, v).await?;
        EventData::insert(self, v).await?;
        let action = self.create_action;
        self.log(EventData::RECORD_TYPE, v.meta.id, action, None::<&EventData>, Some(v)).await
    }

    /// Saves an edited or transitioned event and logs `action`. A series instance edited on its own is marked `detached`, so later "edit future" changes leave it alone.
    pub async fn save_event(&mut self, action: &str, before: &EventData, after: &EventData) -> StoreResult<()> {
        let owned;
        let after = match after.series {
            Some(l) if !l.detached && crate::recurrence::event_edited(before, after) => {
                let mut x = after.clone();
                x.series = Some(idazmahai_core::recurrence::SeriesLink { detached: true, ..l });
                owned = x;
                &owned
            }
            _ => after,
        };
        self.check_event_refs(Some(before), after).await?;
        self.save_raw(action, before, after).await
    }
}
