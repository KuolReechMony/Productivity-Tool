//! Recipe repository (design/02-db-schema.md §4.6).

use std::collections::HashSet;
use std::str::FromStr;

use idazmahai_core::nutrition::{CookedLog, Ingredient, Recipe};
use idazmahai_core::primitives::{Resource, Tag};
use idazmahai_core::types::NonEmptyString;
use idazmahai_core::{Id, Record, Ref};
use rust_decimal::Decimal;
use sqlx::SqliteConnection;

use crate::error::StoreResult;
use crate::repo::{MetaRow, Repo, meta_cols, parse};
use crate::store::WriteTx;

const T: &str = "recipes";

join_table!(
    ins_res,
    del_res,
    sel_res,
    "INSERT INTO recipe_resources (owner_id, target_id, position) VALUES (?, ?, ?)",
    "DELETE FROM recipe_resources WHERE owner_id = ?",
    r#"SELECT target_id as "t: uuid::Uuid" FROM recipe_resources WHERE owner_id = ? ORDER BY position"#
);
join_table!(
    ins_tags,
    del_tags,
    sel_tags,
    "INSERT INTO recipe_tags (owner_id, target_id, position) VALUES (?, ?, ?)",
    "DELETE FROM recipe_tags WHERE owner_id = ?",
    r#"SELECT target_id as "t: uuid::Uuid" FROM recipe_tags WHERE owner_id = ? ORDER BY position"#
);

/// The ids of a list of refs.
fn ids<X>(v: &[Ref<X>]) -> Vec<Id> {
    v.iter().map(|r| r.id).collect()
}

/// Replaces the ingredient, instruction and join rows of a recipe.
async fn write_children(conn: &mut SqliteConnection, v: &Recipe) -> StoreResult<()> {
    let id = v.meta.id.0;
    for (pos, i) in v.ingredients.iter().enumerate() {
        let (pos, name) = (pos as i64, i.name.as_str());
        let (q, u, o) = (i.quantity.map(|q| q.to_string()), i.unit.as_ref().map(|u| u.as_str()), i.is_optional);
        sqlx::query!(
            "INSERT INTO recipe_ingredients (recipe_id, position, name, quantity, unit, is_optional) VALUES (?, ?, ?, ?, ?, ?)",
            id, pos, name, q, u, o
        )
        .execute(&mut *conn)
        .await?;
    }
    for (pos, text) in v.instructions.iter().enumerate() {
        let (pos, text) = (pos as i64, text.as_str());
        sqlx::query!("INSERT INTO recipe_instructions (recipe_id, position, text) VALUES (?, ?, ?)", id, pos, text)
            .execute(&mut *conn)
            .await?;
    }
    ins_res(conn, v.meta.id, &ids(&v.resources)).await?;
    ins_tags(conn, v.meta.id, &ids(&v.tags)).await
}

impl Repo for Recipe {
    const TABLE: &'static str = T;
    const TYPED_API: Option<&'static str> = Some("create_recipe / save_recipe");

    async fn insert(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, c, u, a, t) = meta_cols(&v.meta);
        let (title, desc) = (v.title.as_str(), v.description.as_str());
        let (prep, cook, serv) = (v.prep_time_mins as i64, v.cook_time_mins as i64, v.servings as i64);
        sqlx::query!(
            "INSERT INTO recipes (id, created_at, updated_at, archived_at, trashed_at, title, description, prep_time_mins,
               cook_time_mins, servings) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            id, c, u, a, t, title, desc, prep, cook, serv
        )
        .execute(tx.conn())
        .await?;
        write_children(tx.conn(), v).await
    }

    async fn update(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, _, u, a, t) = meta_cols(&v.meta);
        let (title, desc) = (v.title.as_str(), v.description.as_str());
        let (prep, cook, serv) = (v.prep_time_mins as i64, v.cook_time_mins as i64, v.servings as i64);
        sqlx::query!(
            "UPDATE recipes SET updated_at = ?, archived_at = ?, trashed_at = ?, title = ?, description = ?, prep_time_mins = ?,
               cook_time_mins = ?, servings = ? WHERE id = ?",
            u, a, t, title, desc, prep, cook, serv, id
        )
        .execute(tx.conn())
        .await?;
        let conn = tx.conn();
        sqlx::query!("DELETE FROM recipe_ingredients WHERE recipe_id = ?", id).execute(&mut *conn).await?;
        sqlx::query!("DELETE FROM recipe_instructions WHERE recipe_id = ?", id).execute(&mut *conn).await?;
        del_res(conn, v.meta.id).await?;
        del_tags(conn, v.meta.id).await?;
        write_children(conn, v).await
    }

    async fn get(conn: &mut SqliteConnection, id: Id) -> StoreResult<Option<Self>> {
        let Some(r) = sqlx::query!(
            r#"SELECT id as "id: uuid::Uuid", created_at, updated_at, archived_at, trashed_at, title, description,
                 prep_time_mins, cook_time_mins, servings FROM recipes WHERE id = ?"#,
            id.0
        )
        .fetch_optional(&mut *conn)
        .await?
        else {
            return Ok(None);
        };
        let ing = sqlx::query!(
            r#"SELECT name, quantity, unit, is_optional as "is_optional: bool" FROM recipe_ingredients
               WHERE recipe_id = ? ORDER BY position"#,
            id.0
        )
        .fetch_all(&mut *conn)
        .await?;
        let mut ingredients = vec![];
        for i in ing {
            ingredients.push(Ingredient {
                name: parse(T, NonEmptyString::parse(i.name))?,
                quantity: i.quantity.map(|q| parse(T, Decimal::from_str(&q))).transpose()?,
                unit: i.unit.map(|u| parse(T, NonEmptyString::parse(u))).transpose()?,
                is_optional: i.is_optional,
            });
        }
        let steps =
            sqlx::query_scalar!("SELECT text FROM recipe_instructions WHERE recipe_id = ? ORDER BY position", id.0)
                .fetch_all(&mut *conn)
                .await?;
        Ok(Some(Recipe {
            meta: MetaRow {
                id: r.id,
                created_at: r.created_at,
                updated_at: r.updated_at,
                archived_at: r.archived_at,
                trashed_at: r.trashed_at,
            }
            .into_meta(),
            title: parse(T, NonEmptyString::parse(r.title))?,
            description: parse(T, NonEmptyString::parse(r.description))?,
            prep_time_mins: parse(T, u32::try_from(r.prep_time_mins))?,
            cook_time_mins: parse(T, u32::try_from(r.cook_time_mins))?,
            servings: parse(T, u8::try_from(r.servings))?,
            ingredients,
            instructions: steps.into_iter().map(|s| parse(T, NonEmptyString::parse(s))).collect::<StoreResult<_>>()?,
            resources: sel_res(conn, id).await?.into_iter().map(Ref::new).collect(),
            tags: sel_tags(conn, id).await?.into_iter().map(Ref::new).collect(),
        }))
    }
}

impl<'s> WriteTx<'s> {
    /// **L4** for tags and resources added by this change.
    async fn recipe_refs(&mut self, before: Option<&Recipe>, v: &Recipe) -> StoreResult<()> {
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
    /// Saves a new recipe (**L4** on tags, resources) and logs `create`.
    pub async fn create_recipe(&mut self, v: &Recipe) -> StoreResult<()> {
        self.recipe_refs(None, v).await?;
        self.create_raw(v).await
    }
    /// Saves an edited recipe (**L4** on newly added refs) and logs `action`.
    pub async fn save_recipe(&mut self, action: &str, b: &Recipe, a: &Recipe) -> StoreResult<()> {
        self.recipe_refs(Some(b), a).await?;
        self.save_raw(action, b, a).await
    }
    /// A change-log-only entry (`log_cooked`) for the cooking-habit insight. The recipe
    /// must be Active (**L3**).
    pub async fn log_cooked(&mut self, recipe: Id, entry: &CookedLog) -> StoreResult<()> {
        let r = Recipe::get(self.conn(), recipe)
            .await?
            .ok_or(crate::StoreError::NotFound { record_type: "Recipe", id: recipe })?;
        r.meta.ensure_active()?;
        self.log(Recipe::RECORD_TYPE, recipe, "log_cooked", None::<&CookedLog>, Some(entry)).await
    }
}
