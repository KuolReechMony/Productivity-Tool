//! Repositories for Location, Tag, Contact, Resource (design/02-db-schema.md §4.1).

use std::str::FromStr;

use idazmahai_core::Id;
use idazmahai_core::primitives::{Contact, LatLon, Location, Resource, Tag};
use idazmahai_core::types::{Availability, Email, NonEmptyString, PhoneNumber};
use rust_decimal::Decimal;
use sqlx::SqliteConnection;

use crate::error::StoreResult;
use crate::repo::{MetaRow, Repo, meta_cols, parse};
use crate::store::WriteTx;

/// Parses a stored non-empty string.
fn nes(table: &'static str, s: String) -> StoreResult<NonEmptyString> {
    parse(table, NonEmptyString::parse(s))
}
/// Parses an optional stored non-empty string.
fn opt_nes(table: &'static str, s: Option<String>) -> StoreResult<Option<NonEmptyString>> {
    s.map(|s| nes(table, s)).transpose()
}

// ───────────── Location ─────────────

impl Repo for Location {
    const TABLE: &'static str = "locations";

    async fn insert(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, c, u, a, t) = meta_cols(&v.meta);
        let (name, address, unit) = (v.name.as_str(), v.address.as_str(), v.unit.as_ref().map(|x| x.as_str()));
        let (an, un) = (v.address_norm(), v.unit_norm());
        let (lat, lon) = latlon_cols(v.coordinates);
        sqlx::query!(
            "INSERT INTO locations (id, created_at, updated_at, archived_at, trashed_at, name, address, address_norm, unit, unit_norm, lat, lon)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            id, c, u, a, t, name, address, an, unit, un, lat, lon
        )
        .execute(tx.conn())
        .await?;
        Ok(())
    }

    async fn update(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, _, u, a, t) = meta_cols(&v.meta);
        let (name, address, unit) = (v.name.as_str(), v.address.as_str(), v.unit.as_ref().map(|x| x.as_str()));
        let (an, un) = (v.address_norm(), v.unit_norm());
        let (lat, lon) = latlon_cols(v.coordinates);
        sqlx::query!(
            "UPDATE locations SET updated_at = ?, archived_at = ?, trashed_at = ?, name = ?, address = ?, address_norm = ?,
             unit = ?, unit_norm = ?, lat = ?, lon = ? WHERE id = ?",
            u, a, t, name, address, an, unit, un, lat, lon, id
        )
        .execute(tx.conn())
        .await?;
        Ok(())
    }

    async fn get(conn: &mut SqliteConnection, id: Id) -> StoreResult<Option<Self>> {
        let r = sqlx::query!(
            r#"SELECT id as "id: uuid::Uuid", created_at, updated_at, archived_at, trashed_at, name, address, unit, lat, lon
               FROM locations WHERE id = ?"#,
            id.0
        )
        .fetch_optional(conn)
        .await?;
        let Some(r) = r else { return Ok(None) };
        let coordinates = match (r.lat, r.lon) {
            (Some(la), Some(lo)) => Some(parse(
                "locations",
                LatLon::new(parse("locations", Decimal::from_str(&la))?, parse("locations", Decimal::from_str(&lo))?),
            )?),
            _ => None,
        };
        Ok(Some(Location {
            meta: MetaRow {
                id: r.id,
                created_at: r.created_at,
                updated_at: r.updated_at,
                archived_at: r.archived_at,
                trashed_at: r.trashed_at,
            }
            .into_meta(),
            name: nes("locations", r.name)?,
            address: nes("locations", r.address)?,
            unit: opt_nes("locations", r.unit)?,
            coordinates,
        }))
    }
}

/// Coordinates as decimal-text columns.
fn latlon_cols(c: Option<LatLon>) -> (Option<String>, Option<String>) {
    c.map_or((None, None), |c| (Some(c.lat().to_string()), Some(c.lon().to_string())))
}

// ───────────── Tag ─────────────

impl Repo for Tag {
    const TABLE: &'static str = "tags";

    async fn insert(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, c, u, a, t) = meta_cols(&v.meta);
        let name = v.name.as_str();
        sqlx::query!(
            "INSERT INTO tags (id, created_at, updated_at, archived_at, trashed_at, name) VALUES (?, ?, ?, ?, ?, ?)",
            id,
            c,
            u,
            a,
            t,
            name
        )
        .execute(tx.conn())
        .await?;
        Ok(())
    }

    async fn update(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, _, u, a, t) = meta_cols(&v.meta);
        let name = v.name.as_str();
        sqlx::query!(
            "UPDATE tags SET updated_at = ?, archived_at = ?, trashed_at = ?, name = ? WHERE id = ?",
            u,
            a,
            t,
            name,
            id
        )
        .execute(tx.conn())
        .await?;
        Ok(())
    }

    async fn get(conn: &mut SqliteConnection, id: Id) -> StoreResult<Option<Self>> {
        let r = sqlx::query!(
            r#"SELECT id as "id: uuid::Uuid", created_at, updated_at, archived_at, trashed_at, name FROM tags WHERE id = ?"#,
            id.0
        )
        .fetch_optional(conn)
        .await?;
        let Some(r) = r else { return Ok(None) };
        Ok(Some(Tag {
            meta: MetaRow {
                id: r.id,
                created_at: r.created_at,
                updated_at: r.updated_at,
                archived_at: r.archived_at,
                trashed_at: r.trashed_at,
            }
            .into_meta(),
            name: nes("tags", r.name)?,
        }))
    }
}

// ───────────── Contact ─────────────

impl Repo for Contact {
    const TABLE: &'static str = "contacts";

    async fn insert(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, c, u, a, t) = meta_cols(&v.meta);
        let name = v.name.as_str();
        let email = v.email.as_ref().map(|e| e.as_str());
        let phone = v.phone_no().map(|p| p.as_str());
        let avail = v.phone_availability().map(|p| p.as_str());
        sqlx::query!(
            "INSERT INTO contacts (id, created_at, updated_at, archived_at, trashed_at, name, email, phone_no, phone_availability)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            id, c, u, a, t, name, email, phone, avail
        )
        .execute(tx.conn())
        .await?;
        Ok(())
    }

    async fn update(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, _, u, a, t) = meta_cols(&v.meta);
        let name = v.name.as_str();
        let email = v.email.as_ref().map(|e| e.as_str());
        let phone = v.phone_no().map(|p| p.as_str());
        let avail = v.phone_availability().map(|p| p.as_str());
        sqlx::query!(
            "UPDATE contacts SET updated_at = ?, archived_at = ?, trashed_at = ?, name = ?, email = ?, phone_no = ?,
             phone_availability = ? WHERE id = ?",
            u,
            a,
            t,
            name,
            email,
            phone,
            avail,
            id
        )
        .execute(tx.conn())
        .await?;
        Ok(())
    }

    async fn get(conn: &mut SqliteConnection, id: Id) -> StoreResult<Option<Self>> {
        let r = sqlx::query!(
            r#"SELECT id as "id: uuid::Uuid", created_at, updated_at, archived_at, trashed_at, name, email, phone_no, phone_availability
               FROM contacts WHERE id = ?"#,
            id.0
        )
        .fetch_optional(conn)
        .await?;
        let Some(r) = r else { return Ok(None) };
        let t = "contacts";
        Ok(Some(parse(
            t,
            Contact::from_parts(
                MetaRow {
                    id: r.id,
                    created_at: r.created_at,
                    updated_at: r.updated_at,
                    archived_at: r.archived_at,
                    trashed_at: r.trashed_at,
                }
                .into_meta(),
                nes(t, r.name)?,
                r.email.map(|e| parse(t, Email::parse(e))).transpose()?,
                r.phone_no.map(|p| parse(t, PhoneNumber::parse(p))).transpose()?,
                r.phone_availability.map(|p| parse(t, Availability::parse(p))).transpose()?,
            ),
        )?))
    }
}

// ───────────── Resource ─────────────

impl Repo for Resource {
    const TABLE: &'static str = "resources";

    async fn insert(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, c, u, a, t) = meta_cols(&v.meta);
        let (title, link, norm) = (v.title.as_str(), v.link.as_str(), v.link_norm());
        let expiry = v.expiry.map(|d| d.to_string());
        sqlx::query!(
            "INSERT INTO resources (id, created_at, updated_at, archived_at, trashed_at, title, link, link_norm, expiry)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            id, c, u, a, t, title, link, norm, expiry
        )
        .execute(tx.conn())
        .await?;
        Ok(())
    }

    async fn update(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, _, u, a, t) = meta_cols(&v.meta);
        let (title, link, norm) = (v.title.as_str(), v.link.as_str(), v.link_norm());
        let expiry = v.expiry.map(|d| d.to_string());
        sqlx::query!(
            "UPDATE resources SET updated_at = ?, archived_at = ?, trashed_at = ?, title = ?, link = ?, link_norm = ?, expiry = ?
             WHERE id = ?",
            u, a, t, title, link, norm, expiry, id
        )
        .execute(tx.conn())
        .await?;
        Ok(())
    }

    async fn get(conn: &mut SqliteConnection, id: Id) -> StoreResult<Option<Self>> {
        let r = sqlx::query!(
            r#"SELECT id as "id: uuid::Uuid", created_at, updated_at, archived_at, trashed_at, title, link, expiry
               FROM resources WHERE id = ?"#,
            id.0
        )
        .fetch_optional(conn)
        .await?;
        let Some(r) = r else { return Ok(None) };
        let t = "resources";
        Ok(Some(Resource {
            meta: MetaRow {
                id: r.id,
                created_at: r.created_at,
                updated_at: r.updated_at,
                archived_at: r.archived_at,
                trashed_at: r.trashed_at,
            }
            .into_meta(),
            title: nes(t, r.title)?,
            link: parse(t, url::Url::parse(&r.link))?,
            expiry: r.expiry.map(|e| parse(t, e.parse())).transpose()?,
        }))
    }
}
