//! Inventory repositories (design/02-db-schema.md §4.8).

use std::collections::HashSet;

use idazmahai_core::inventory::{AnyLentItem, Asset, Document, LendDirection, LentItemData};
use idazmahai_core::primitives::{Contact, Location, Resource, Tag};
use idazmahai_core::tasks::TzName;
use idazmahai_core::time::{fmt_datetime, parse_datetime};
use idazmahai_core::types::NonEmptyString;
use idazmahai_core::{Id, Ref};
use sqlx::SqliteConnection;

use crate::error::StoreResult;
use crate::repo::{MetaRow, Repo, meta_cols, parse};
use crate::store::WriteTx;

join_table!(
    ins_a_res,
    del_a_res,
    sel_a_res,
    "INSERT INTO asset_resources (owner_id, target_id, position) VALUES (?, ?, ?)",
    "DELETE FROM asset_resources WHERE owner_id = ?",
    r#"SELECT target_id as "t: uuid::Uuid" FROM asset_resources WHERE owner_id = ? ORDER BY position"#
);
join_table!(
    ins_a_tags,
    del_a_tags,
    sel_a_tags,
    "INSERT INTO asset_tags (owner_id, target_id, position) VALUES (?, ?, ?)",
    "DELETE FROM asset_tags WHERE owner_id = ?",
    r#"SELECT target_id as "t: uuid::Uuid" FROM asset_tags WHERE owner_id = ? ORDER BY position"#
);
join_table!(
    ins_d_res,
    del_d_res,
    sel_d_res,
    "INSERT INTO document_resources (owner_id, target_id, position) VALUES (?, ?, ?)",
    "DELETE FROM document_resources WHERE owner_id = ?",
    r#"SELECT target_id as "t: uuid::Uuid" FROM document_resources WHERE owner_id = ? ORDER BY position"#
);
join_table!(
    ins_d_tags,
    del_d_tags,
    sel_d_tags,
    "INSERT INTO document_tags (owner_id, target_id, position) VALUES (?, ?, ?)",
    "DELETE FROM document_tags WHERE owner_id = ?",
    r#"SELECT target_id as "t: uuid::Uuid" FROM document_tags WHERE owner_id = ? ORDER BY position"#
);
join_table!(
    ins_l_res,
    del_l_res,
    sel_l_res,
    "INSERT INTO lent_item_resources (owner_id, target_id, position) VALUES (?, ?, ?)",
    "DELETE FROM lent_item_resources WHERE owner_id = ?",
    r#"SELECT target_id as "t: uuid::Uuid" FROM lent_item_resources WHERE owner_id = ? ORDER BY position"#
);
join_table!(
    ins_l_tags,
    del_l_tags,
    sel_l_tags,
    "INSERT INTO lent_item_tags (owner_id, target_id, position) VALUES (?, ?, ?)",
    "DELETE FROM lent_item_tags WHERE owner_id = ?",
    r#"SELECT target_id as "t: uuid::Uuid" FROM lent_item_tags WHERE owner_id = ? ORDER BY position"#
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

impl Repo for Asset {
    const TABLE: &'static str = "assets";
    const TYPED_API: Option<&'static str> = Some("create_asset / save_asset");
    async fn insert(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, c, u, a, t) = meta_cols(&v.meta);
        let (title, desc, loc) = (v.title.as_str(), v.description.as_str(), v.location.map(|l| l.id.0));
        sqlx::query!(
            "INSERT INTO assets (id, created_at, updated_at, archived_at, trashed_at, title, description, location_id)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
            id,
            c,
            u,
            a,
            t,
            title,
            desc,
            loc
        )
        .execute(tx.conn())
        .await?;
        ins_a_res(tx.conn(), v.meta.id, &ids(&v.resources)).await?;
        ins_a_tags(tx.conn(), v.meta.id, &ids(&v.tags)).await
    }
    async fn update(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, _, u, a, t) = meta_cols(&v.meta);
        let (title, desc, loc) = (v.title.as_str(), v.description.as_str(), v.location.map(|l| l.id.0));
        sqlx::query!(
            "UPDATE assets SET updated_at = ?, archived_at = ?, trashed_at = ?, title = ?, description = ?, location_id = ? WHERE id = ?",
            u, a, t, title, desc, loc, id
        )
        .execute(tx.conn())
        .await?;
        del_a_res(tx.conn(), v.meta.id).await?;
        del_a_tags(tx.conn(), v.meta.id).await?;
        ins_a_res(tx.conn(), v.meta.id, &ids(&v.resources)).await?;
        ins_a_tags(tx.conn(), v.meta.id, &ids(&v.tags)).await
    }
    async fn get(conn: &mut SqliteConnection, id: Id) -> StoreResult<Option<Self>> {
        const T: &str = "assets";
        let Some(r) = sqlx::query!(
            r#"SELECT id as "id: uuid::Uuid", created_at, updated_at, archived_at, trashed_at, title, description,
                 location_id as "location_id: uuid::Uuid" FROM assets WHERE id = ?"#,
            id.0
        )
        .fetch_optional(&mut *conn)
        .await?
        else {
            return Ok(None);
        };
        Ok(Some(Asset {
            meta: meta(r.id, r.created_at, r.updated_at, r.archived_at, r.trashed_at),
            title: parse(T, NonEmptyString::parse(r.title))?,
            description: parse(T, NonEmptyString::parse(r.description))?,
            location: r.location_id.map(|u| Ref::new(Id(u))),
            resources: refs(sel_a_res(conn, id).await?),
            tags: refs(sel_a_tags(conn, id).await?),
        }))
    }
}

impl Repo for Document {
    const TABLE: &'static str = "documents";
    const TYPED_API: Option<&'static str> = Some("create_document / save_document");
    async fn insert(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, c, u, a, t) = meta_cols(&v.meta);
        let (title, rec, exp, asset) =
            (v.title.as_str(), v.received.to_string(), v.expires.map(|d| d.to_string()), v.asset_id.map(|x| x.id.0));
        sqlx::query!(
            "INSERT INTO documents (id, created_at, updated_at, archived_at, trashed_at, title, received, expires, asset_id)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            id, c, u, a, t, title, rec, exp, asset
        )
        .execute(tx.conn())
        .await?;
        ins_d_res(tx.conn(), v.meta.id, &ids(&v.resources)).await?;
        ins_d_tags(tx.conn(), v.meta.id, &ids(&v.tags)).await
    }
    async fn update(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, _, u, a, t) = meta_cols(&v.meta);
        let (title, rec, exp, asset) =
            (v.title.as_str(), v.received.to_string(), v.expires.map(|d| d.to_string()), v.asset_id.map(|x| x.id.0));
        sqlx::query!(
            "UPDATE documents SET updated_at = ?, archived_at = ?, trashed_at = ?, title = ?, received = ?, expires = ?, asset_id = ?
             WHERE id = ?",
            u, a, t, title, rec, exp, asset, id
        )
        .execute(tx.conn())
        .await?;
        del_d_res(tx.conn(), v.meta.id).await?;
        del_d_tags(tx.conn(), v.meta.id).await?;
        ins_d_res(tx.conn(), v.meta.id, &ids(&v.resources)).await?;
        ins_d_tags(tx.conn(), v.meta.id, &ids(&v.tags)).await
    }
    async fn get(conn: &mut SqliteConnection, id: Id) -> StoreResult<Option<Self>> {
        const T: &str = "documents";
        let Some(r) = sqlx::query!(
            r#"SELECT id as "id: uuid::Uuid", created_at, updated_at, archived_at, trashed_at, title, received, expires,
                 asset_id as "asset_id: uuid::Uuid" FROM documents WHERE id = ?"#,
            id.0
        )
        .fetch_optional(&mut *conn)
        .await?
        else {
            return Ok(None);
        };
        Ok(Some(Document {
            meta: meta(r.id, r.created_at, r.updated_at, r.archived_at, r.trashed_at),
            title: parse(T, NonEmptyString::parse(r.title))?,
            received: parse(T, r.received.parse())?,
            expires: r.expires.map(|x| parse(T, x.parse())).transpose()?,
            asset_id: r.asset_id.map(|u| Ref::new(Id(u))),
            resources: refs(sel_d_res(conn, id).await?),
            tags: refs(sel_d_tags(conn, id).await?),
        }))
    }
}

impl Repo for LentItemData {
    const TABLE: &'static str = "lent_items";
    const TYPED_API: Option<&'static str> = Some("create_lent_item / save_lent_item");
    async fn insert(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, c, u, a, t) = meta_cols(&v.meta);
        let (title, desc, dir) = (v.title.as_str(), v.description.as_str(), v.direction.as_str());
        let (contact, asset) = (v.contact.id.0, v.asset_id.map(|x| x.id.0));
        let (co, due, ret, tz) = (
            fmt_datetime(v.checked_out_at),
            v.due_date.map(fmt_datetime),
            v.returned_at.map(fmt_datetime),
            v.tz.as_str(),
        );
        sqlx::query!(
            "INSERT INTO lent_items (id, created_at, updated_at, archived_at, trashed_at, title, description, direction, contact_id,
               asset_id, checked_out_at, due_date, returned_at, tz) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            id, c, u, a, t, title, desc, dir, contact, asset, co, due, ret, tz
        )
        .execute(tx.conn())
        .await?;
        ins_l_res(tx.conn(), v.meta.id, &ids(&v.resources)).await?;
        ins_l_tags(tx.conn(), v.meta.id, &ids(&v.tags)).await
    }
    async fn update(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, _, u, a, t) = meta_cols(&v.meta);
        let (title, desc, dir) = (v.title.as_str(), v.description.as_str(), v.direction.as_str());
        let (contact, asset) = (v.contact.id.0, v.asset_id.map(|x| x.id.0));
        let (co, due, ret, tz) = (
            fmt_datetime(v.checked_out_at),
            v.due_date.map(fmt_datetime),
            v.returned_at.map(fmt_datetime),
            v.tz.as_str(),
        );
        sqlx::query!(
            "UPDATE lent_items SET updated_at = ?, archived_at = ?, trashed_at = ?, title = ?, description = ?, direction = ?,
               contact_id = ?, asset_id = ?, checked_out_at = ?, due_date = ?, returned_at = ?, tz = ? WHERE id = ?",
            u, a, t, title, desc, dir, contact, asset, co, due, ret, tz, id
        )
        .execute(tx.conn())
        .await?;
        del_l_res(tx.conn(), v.meta.id).await?;
        del_l_tags(tx.conn(), v.meta.id).await?;
        ins_l_res(tx.conn(), v.meta.id, &ids(&v.resources)).await?;
        ins_l_tags(tx.conn(), v.meta.id, &ids(&v.tags)).await
    }
    async fn get(conn: &mut SqliteConnection, id: Id) -> StoreResult<Option<Self>> {
        const T: &str = "lent_items";
        let Some(r) = sqlx::query!(
            r#"SELECT id as "id: uuid::Uuid", created_at, updated_at, archived_at, trashed_at, title, description, direction,
                 contact_id as "contact_id: uuid::Uuid", asset_id as "asset_id: uuid::Uuid", checked_out_at, due_date,
                 returned_at, tz FROM lent_items WHERE id = ?"#,
            id.0
        )
        .fetch_optional(&mut *conn)
        .await?
        else {
            return Ok(None);
        };
        let dt = |s: String| parse(T, parse_datetime(&s));
        Ok(Some(LentItemData {
            meta: meta(r.id, r.created_at, r.updated_at, r.archived_at, r.trashed_at),
            title: parse(T, NonEmptyString::parse(r.title))?,
            description: parse(T, NonEmptyString::parse(r.description))?,
            direction: parse(T, LendDirection::parse(&r.direction))?,
            contact: Ref::new(Id(r.contact_id)),
            asset_id: r.asset_id.map(|u| Ref::new(Id(u))),
            checked_out_at: dt(r.checked_out_at)?,
            due_date: r.due_date.map(dt).transpose()?,
            returned_at: r.returned_at.map(dt).transpose()?,
            tz: parse(T, TzName::parse(&r.tz))?,
            resources: refs(sel_l_res(conn, id).await?),
            tags: refs(sel_l_tags(conn, id).await?),
        }))
    }
}

/// Newly added ids (for **L4**).
fn added<X>(before: Option<&[Ref<X>]>, after: &[Ref<X>]) -> Vec<Id> {
    let had: HashSet<Id> = before.map(ids).unwrap_or_default().into_iter().collect();
    ids(after).into_iter().filter(|i| !had.contains(i)).collect()
}

impl<'s> WriteTx<'s> {
    /// **L4** for tags and resources.
    async fn inv_refs(&mut self, tags: Vec<Id>, resources: Vec<Id>) -> StoreResult<()> {
        for id in tags {
            self.ensure_ref_active::<Tag>("L4", id).await?;
        }
        for id in resources {
            self.ensure_ref_active::<Resource>("L4", id).await?;
        }
        Ok(())
    }

    /// Saves a new asset (**L4** on location, tags, resources) and logs `create`.
    pub async fn create_asset(&mut self, v: &Asset) -> StoreResult<()> {
        if let Some(l) = v.location {
            self.ensure_ref_active::<Location>("L4", l.id).await?;
        }
        self.inv_refs(ids(&v.tags), ids(&v.resources)).await?;
        self.create_raw(v).await
    }
    /// Saves an edited asset (**L4** on newly added refs) and logs `action`.
    pub async fn save_asset(&mut self, action: &str, b: &Asset, a: &Asset) -> StoreResult<()> {
        if let Some(l) = a.location.filter(|l| b.location != Some(*l)) {
            self.ensure_ref_active::<Location>("L4", l.id).await?;
        }
        self.inv_refs(added(Some(&b.tags), &a.tags), added(Some(&b.resources), &a.resources)).await?;
        self.save_raw(action, b, a).await
    }

    /// Saves a new document (**L4** on asset, tags, resources) and logs `create`.
    pub async fn create_document(&mut self, v: &Document) -> StoreResult<()> {
        if let Some(x) = v.asset_id {
            self.ensure_ref_active::<Asset>("L4", x.id).await?;
        }
        self.inv_refs(ids(&v.tags), ids(&v.resources)).await?;
        self.create_raw(v).await
    }
    /// Saves an edited document (**L4** on newly added refs) and logs `action`.
    pub async fn save_document(&mut self, action: &str, b: &Document, a: &Document) -> StoreResult<()> {
        if let Some(x) = a.asset_id.filter(|x| b.asset_id != Some(*x)) {
            self.ensure_ref_active::<Asset>("L4", x.id).await?;
        }
        self.inv_refs(added(Some(&b.tags), &a.tags), added(Some(&b.resources), &a.resources)).await?;
        self.save_raw(action, b, a).await
    }

    /// L4 on contact/asset; **LI2** via the unique index.
    pub async fn create_lent_item(&mut self, v: &LentItemData) -> StoreResult<()> {
        self.ensure_ref_active::<Contact>("L4", v.contact.id).await?;
        if let Some(x) = v.asset_id {
            self.ensure_ref_active::<Asset>("L4", x.id).await?;
        }
        self.inv_refs(ids(&v.tags), ids(&v.resources)).await?;
        self.create_raw(v).await
    }
    /// Saves an edited or returned/un-returned item. **L4** on a changed contact and new refs; **LI2** via the unique index.
    pub async fn save_lent_item(&mut self, action: &str, b: &LentItemData, a: &LentItemData) -> StoreResult<()> {
        if b.contact != a.contact {
            self.ensure_ref_active::<Contact>("L4", a.contact.id).await?;
        }
        self.inv_refs(added(Some(&b.tags), &a.tags), added(Some(&b.resources), &a.resources)).await?;
        self.save_raw(action, b, a).await
    }
    /// Loads a lent item with its typestate. `NotFound` if missing.
    pub async fn load_lent_item(&mut self, id: Id) -> StoreResult<AnyLentItem> {
        let d = LentItemData::get(self.conn(), id)
            .await?
            .ok_or(crate::StoreError::NotFound { record_type: "LentItem", id })?;
        Ok(AnyLentItem::from_data(d)?)
    }
}
