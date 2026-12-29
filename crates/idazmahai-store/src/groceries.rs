//! Repository of food that is bought ready-made.

use std::collections::HashSet;
use std::str::FromStr;

use idazmahai_core::nutrition::{Grocery, Purchase};
use idazmahai_core::primitives::Tag;
use idazmahai_core::types::NonEmptyString;
use idazmahai_core::{Id, Ref};
use rust_decimal::Decimal;
use sqlx::SqliteConnection;

use crate::error::StoreResult;
use crate::repo::{MetaRow, Repo, meta_cols, parse};
use crate::store::WriteTx;

const T: &str = "groceries";

join_table!(
    ins_tags,
    del_tags,
    sel_tags,
    "INSERT INTO grocery_tags (owner_id, target_id, position) VALUES (?, ?, ?)",
    "DELETE FROM grocery_tags WHERE owner_id = ?",
    r#"SELECT target_id as "t: uuid::Uuid" FROM grocery_tags WHERE owner_id = ? ORDER BY position"#
);

/// Writes the purchases and tags of a grocery that has none stored.
async fn write_children(conn: &mut SqliteConnection, v: &Grocery) -> StoreResult<()> {
    let id = v.meta.id.0;
    for (pos, p) in v.purchases.iter().enumerate() {
        let pos = pos as i64;
        let (bought, expires) = (p.bought_on.to_string(), p.expires_on.map(|d| d.to_string()));
        let (used_up, quantity) = (p.used_up_on.map(|d| d.to_string()), p.quantity.to_string());
        let (unit, servings) = (p.unit.as_ref().map(|u| u.as_str()), i64::from(p.servings));
        sqlx::query!(
            "INSERT INTO grocery_purchases (grocery_id, position, bought_on, expires_on, used_up_on, quantity, unit, servings)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
            id, pos, bought, expires, used_up, quantity, unit, servings
        )
        .execute(&mut *conn)
        .await?;
    }
    ins_tags(conn, v.meta.id, &tags(v)).await
}

fn tags(v: &Grocery) -> Vec<Id> {
    v.tags.iter().map(|r| r.id).collect()
}

impl Repo for Grocery {
    const TABLE: &'static str = T;
    const TYPED_API: Option<&'static str> = Some("create_grocery / save_grocery");

    async fn insert(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, c, u, a, t) = meta_cols(&v.meta);
        let (title, quantity) = (v.title.as_str(), v.quantity.to_string());
        let (unit, servings) = (v.unit.as_ref().map(|u| u.as_str()), i64::from(v.servings));
        sqlx::query!(
            "INSERT INTO groceries (id, created_at, updated_at, archived_at, trashed_at, title, quantity, unit, servings)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            id, c, u, a, t, title, quantity, unit, servings
        )
        .execute(tx.conn())
        .await?;
        write_children(tx.conn(), v).await
    }

    async fn update(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, _, u, a, t) = meta_cols(&v.meta);
        let (title, quantity) = (v.title.as_str(), v.quantity.to_string());
        let (unit, servings) = (v.unit.as_ref().map(|u| u.as_str()), i64::from(v.servings));
        sqlx::query!(
            "UPDATE groceries SET updated_at = ?, archived_at = ?, trashed_at = ?, title = ?, quantity = ?, unit = ?,
               servings = ? WHERE id = ?",
            u,
            a,
            t,
            title,
            quantity,
            unit,
            servings,
            id
        )
        .execute(tx.conn())
        .await?;
        let conn = tx.conn();
        sqlx::query!("DELETE FROM grocery_purchases WHERE grocery_id = ?", id).execute(&mut *conn).await?;
        del_tags(conn, v.meta.id).await?;
        write_children(conn, v).await
    }

    async fn get(conn: &mut SqliteConnection, id: Id) -> StoreResult<Option<Self>> {
        let Some(r) = sqlx::query!(
            r#"SELECT id as "id: uuid::Uuid", created_at, updated_at, archived_at, trashed_at, title, quantity, unit,
                 servings FROM groceries WHERE id = ?"#,
            id.0
        )
        .fetch_optional(&mut *conn)
        .await?
        else {
            return Ok(None);
        };
        let rows = sqlx::query!(
            "SELECT bought_on, expires_on, used_up_on, quantity, unit, servings FROM grocery_purchases
             WHERE grocery_id = ? ORDER BY position",
            id.0
        )
        .fetch_all(&mut *conn)
        .await?;
        let mut purchases = vec![];
        for p in rows {
            purchases.push(Purchase {
                bought_on: parse(T, p.bought_on.parse())?,
                expires_on: p.expires_on.map(|d| parse(T, d.parse())).transpose()?,
                used_up_on: p.used_up_on.map(|d| parse(T, d.parse())).transpose()?,
                quantity: parse(T, Decimal::from_str(&p.quantity))?,
                unit: p.unit.map(|u| parse(T, NonEmptyString::parse(u))).transpose()?,
                servings: parse(T, u8::try_from(p.servings))?,
            });
        }
        Ok(Some(Grocery {
            meta: MetaRow {
                id: r.id,
                created_at: r.created_at,
                updated_at: r.updated_at,
                archived_at: r.archived_at,
                trashed_at: r.trashed_at,
            }
            .into_meta(),
            title: parse(T, NonEmptyString::parse(r.title))?,
            quantity: parse(T, Decimal::from_str(&r.quantity))?,
            unit: r.unit.map(|u| parse(T, NonEmptyString::parse(u))).transpose()?,
            servings: parse(T, u8::try_from(r.servings))?,
            purchases,
            tags: sel_tags(conn, id).await?.into_iter().map(Ref::new).collect(),
        }))
    }
}

impl<'s> WriteTx<'s> {
    /// **L4** for tags added by this change.
    async fn grocery_refs(&mut self, before: Option<&Grocery>, v: &Grocery) -> StoreResult<()> {
        let had: HashSet<Id> = before.map(tags).unwrap_or_default().into_iter().collect();
        for id in tags(v).into_iter().filter(|i| !had.contains(i)) {
            self.ensure_ref_active::<Tag>("L4", id).await?;
        }
        Ok(())
    }
    /// Saves a new grocery (**L4** on tags) and logs `create`.
    pub async fn create_grocery(&mut self, v: &Grocery) -> StoreResult<()> {
        self.grocery_refs(None, v).await?;
        self.create_raw(v).await
    }
    /// Saves an edited grocery (**L4** on newly added tags) and logs `action`.
    pub async fn save_grocery(&mut self, action: &str, b: &Grocery, a: &Grocery) -> StoreResult<()> {
        self.grocery_refs(Some(b), a).await?;
        self.save_raw(action, b, a).await
    }
}
