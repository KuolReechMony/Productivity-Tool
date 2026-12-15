//! Wiki repository (design/02-db-schema.md §4.6).

use std::collections::HashSet;

use idazmahai_core::primitives::{Resource, Tag};
use idazmahai_core::types::{Markdown, NonEmptyString};
use idazmahai_core::wikis::Wiki;
use idazmahai_core::{Id, Ref};
use sqlx::SqliteConnection;

use crate::error::StoreResult;
use crate::repo::{MetaRow, Repo, meta_cols, parse};
use crate::store::WriteTx;

const T: &str = "wikis";

join_table!(
    ins_res,
    del_res,
    sel_res,
    "INSERT INTO wiki_resources (owner_id, target_id, position) VALUES (?, ?, ?)",
    "DELETE FROM wiki_resources WHERE owner_id = ?",
    r#"SELECT target_id as "t: uuid::Uuid" FROM wiki_resources WHERE owner_id = ? ORDER BY position"#
);
join_table!(
    ins_tags,
    del_tags,
    sel_tags,
    "INSERT INTO wiki_tags (owner_id, target_id, position) VALUES (?, ?, ?)",
    "DELETE FROM wiki_tags WHERE owner_id = ?",
    r#"SELECT target_id as "t: uuid::Uuid" FROM wiki_tags WHERE owner_id = ? ORDER BY position"#
);

/// The ids of a list of refs.
fn ids<X>(v: &[Ref<X>]) -> Vec<Id> {
    v.iter().map(|r| r.id).collect()
}

impl Repo for Wiki {
    const TABLE: &'static str = T;
    const TYPED_API: Option<&'static str> = Some("create_wiki / save_wiki");

    async fn insert(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, c, u, a, t) = meta_cols(&v.meta);
        let (title, notes) = (v.title.as_str(), v.notes.as_str());
        sqlx::query!(
            "INSERT INTO wikis (id, created_at, updated_at, archived_at, trashed_at, title, notes) VALUES (?, ?, ?, ?, ?, ?, ?)",
            id, c, u, a, t, title, notes
        )
        .execute(tx.conn())
        .await?;
        ins_res(tx.conn(), v.meta.id, &ids(&v.resources)).await?;
        ins_tags(tx.conn(), v.meta.id, &ids(&v.tags)).await
    }

    async fn update(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, _, u, a, t) = meta_cols(&v.meta);
        let (title, notes) = (v.title.as_str(), v.notes.as_str());
        sqlx::query!(
            "UPDATE wikis SET updated_at = ?, archived_at = ?, trashed_at = ?, title = ?, notes = ? WHERE id = ?",
            u,
            a,
            t,
            title,
            notes,
            id
        )
        .execute(tx.conn())
        .await?;
        del_res(tx.conn(), v.meta.id).await?;
        del_tags(tx.conn(), v.meta.id).await?;
        ins_res(tx.conn(), v.meta.id, &ids(&v.resources)).await?;
        ins_tags(tx.conn(), v.meta.id, &ids(&v.tags)).await
    }

    async fn get(conn: &mut SqliteConnection, id: Id) -> StoreResult<Option<Self>> {
        let Some(r) = sqlx::query!(
            r#"SELECT id as "id: uuid::Uuid", created_at, updated_at, archived_at, trashed_at, title, notes FROM wikis WHERE id = ?"#,
            id.0
        )
        .fetch_optional(&mut *conn)
        .await?
        else {
            return Ok(None);
        };
        Ok(Some(Wiki {
            meta: MetaRow {
                id: r.id,
                created_at: r.created_at,
                updated_at: r.updated_at,
                archived_at: r.archived_at,
                trashed_at: r.trashed_at,
            }
            .into_meta(),
            title: parse(T, NonEmptyString::parse(r.title))?,
            notes: parse(T, Markdown::parse(r.notes))?,
            resources: sel_res(conn, id).await?.into_iter().map(Ref::new).collect(),
            tags: sel_tags(conn, id).await?.into_iter().map(Ref::new).collect(),
        }))
    }
}

impl<'s> WriteTx<'s> {
    /// **L4** for tags and resources added by this change.
    async fn wiki_refs(&mut self, before: Option<&Wiki>, v: &Wiki) -> StoreResult<()> {
        let had: HashSet<Id> =
            before.map(|b| ids(&b.tags).into_iter().chain(ids(&b.resources)).collect()).unwrap_or_default();
        for id in ids(&v.tags).into_iter().filter(|i| !had.contains(i)) {
            self.ensure_ref_active::<Tag>("L4", id).await?;
        }
        for id in ids(&v.resources).into_iter().filter(|i| !had.contains(i)) {
            self.ensure_ref_active::<Resource>("L4", id).await?;
        }
        Ok(())
    }
    /// Saves a new wiki page (**L4** on tags, resources) and logs `create`.
    pub async fn create_wiki(&mut self, v: &Wiki) -> StoreResult<()> {
        self.wiki_refs(None, v).await?;
        self.create_raw(v).await
    }
    /// Saves an edited wiki page (**L4** on newly added refs) and logs `action`.
    pub async fn save_wiki(&mut self, action: &str, b: &Wiki, a: &Wiki) -> StoreResult<()> {
        self.wiki_refs(Some(b), a).await?;
        self.save_raw(action, b, a).await
    }
}
