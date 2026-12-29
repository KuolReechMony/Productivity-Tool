//! User settings and UI state.

use idazmahai_core::Id;
use idazmahai_core::rules::DomainError;
use idazmahai_core::settings::{SettingsOverride, UserSettings};
use idazmahai_core::tasks::TzName;
use idazmahai_core::time::{from_micros, to_micros};
use idazmahai_core::types::{Availability, Range};
use serde::Serialize;
use serde::de::DeserializeOwned;
use sqlx::SqliteConnection;

use crate::error::{StoreError, StoreResult};
use crate::repo::{MetaRow, Repo, meta_cols, parse};
use crate::store::WriteTx;

impl Repo for UserSettings {
    const TABLE: &'static str = "user_settings";
    const TYPED_API: Option<&'static str> = Some("bootstrap / save_settings");
    async fn insert(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, c, u, a, t) = meta_cols(&v.meta);
        let (started, tz, hours) = (to_micros(v.app_started_at), v.home_tz.as_str(), v.active_hours.as_str());
        sqlx::query!(
            "INSERT INTO user_settings (id, created_at, updated_at, archived_at, trashed_at, app_started_at, home_tz, active_hours)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
            id, c, u, a, t, started, tz, hours
        )
        .execute(tx.conn())
        .await?;
        insert_overrides(tx.conn(), v).await
    }
    async fn update(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, _, u, a, t) = meta_cols(&v.meta);
        let (started, tz, hours) = (to_micros(v.app_started_at), v.home_tz.as_str(), v.active_hours.as_str());
        sqlx::query!(
            "UPDATE user_settings SET updated_at = ?, archived_at = ?, trashed_at = ?, app_started_at = ?, home_tz = ?,
               active_hours = ? WHERE id = ?",
            u,
            a,
            t,
            started,
            tz,
            hours,
            id
        )
        .execute(tx.conn())
        .await?;
        sqlx::query!("DELETE FROM settings_overrides WHERE settings_id = ?", id).execute(tx.conn()).await?;
        insert_overrides(tx.conn(), v).await
    }
    async fn get(conn: &mut SqliteConnection, id: Id) -> StoreResult<Option<Self>> {
        const T: &str = "user_settings";
        let Some(r) = sqlx::query!(
            r#"SELECT id as "id: uuid::Uuid", created_at, updated_at, archived_at, trashed_at, app_started_at, home_tz,
                 active_hours FROM user_settings WHERE id = ?"#,
            id.0
        )
        .fetch_optional(&mut *conn)
        .await?
        else {
            return Ok(None);
        };
        let rows = sqlx::query!(
            "SELECT period_start, period_end, home_tz, active_hours FROM settings_overrides WHERE settings_id = ?
             ORDER BY period_start",
            id.0
        )
        .fetch_all(&mut *conn)
        .await?;
        let mut overrides = Vec::with_capacity(rows.len());
        for o in rows {
            overrides.push(SettingsOverride {
                period: parse(T, Range::new(from_micros(o.period_start), from_micros(o.period_end)))?,
                home_tz: o.home_tz.map(|z| parse(T, TzName::parse(&z))).transpose()?,
                active_hours: o.active_hours.map(|h| parse(T, Availability::parse(h))).transpose()?,
            });
        }
        Ok(Some(UserSettings {
            meta: MetaRow {
                id: r.id,
                created_at: r.created_at,
                updated_at: r.updated_at,
                archived_at: r.archived_at,
                trashed_at: r.trashed_at,
            }
            .into_meta(),
            app_started_at: from_micros(r.app_started_at),
            home_tz: parse(T, TzName::parse(&r.home_tz))?,
            active_hours: parse(T, Availability::parse(r.active_hours))?,
            overrides,
        }))
    }
}

/// Replaces the settings-override rows.
async fn insert_overrides(conn: &mut SqliteConnection, v: &UserSettings) -> StoreResult<()> {
    for o in &v.overrides {
        let (s, e) = (to_micros(*o.period.min()), to_micros(*o.period.max()));
        let (tz, hours) = (o.home_tz.as_ref().map(|z| z.as_str()), o.active_hours.as_ref().map(|h| h.as_str()));
        sqlx::query!(
            "INSERT INTO settings_overrides (settings_id, period_start, period_end, home_tz, active_hours) VALUES (?, ?, ?, ?, ?)",
            v.meta.id.0,
            s,
            e,
            tz,
            hours
        )
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

/// Reads the singleton settings, if first run has happened.
pub async fn load_settings(conn: &mut SqliteConnection) -> StoreResult<Option<UserSettings>> {
    let id =
        sqlx::query_scalar!(r#"SELECT id as "id: uuid::Uuid" FROM user_settings"#).fetch_optional(&mut *conn).await?;
    match id {
        Some(id) => UserSettings::get(conn, Id(id)).await,
        None => Ok(None),
    }
}

/// Reads the remembered UI state. Not logged.
pub async fn ui_state<T: DeserializeOwned>(conn: &mut SqliteConnection) -> StoreResult<Option<T>> {
    let s = sqlx::query_scalar!("SELECT state FROM ui_state WHERE singleton = 1").fetch_optional(&mut *conn).await?;
    s.map(|s| serde_json::from_str(&s).map_err(|e| StoreError::Corrupt { table: "ui_state", message: e.to_string() }))
        .transpose()
}

impl<'s> WriteTx<'s> {
    /// First run: creates the settings. Later runs return what exists.
    pub async fn bootstrap(&mut self, home_tz: TzName, active_hours: Availability) -> StoreResult<UserSettings> {
        if let Some(s) = load_settings(self.conn()).await? {
            return Ok(s);
        }
        let s = UserSettings::first_run(self.clock(), home_tz, active_hours)?;
        self.create_raw(&s).await?;
        Ok(s)
    }

    /// Saves edited settings and logs `action`. (The singleton can't be archived, trashed or purged: **US3**, a CHECK plus a trigger.)
    pub async fn save_settings(
        &mut self,
        action: &str,
        before: &UserSettings,
        after: &UserSettings,
    ) -> StoreResult<()> {
        self.save_raw(action, before, after).await
    }

    /// Stores the UI state. **Not** written to the change log.
    pub async fn set_ui_state<T: Serialize>(&mut self, state: &T) -> StoreResult<()> {
        let json = serde_json::to_string(state).map_err(|e| DomainError::invalid("ui_state", e.to_string()))?;
        let now = to_micros(self.clock().now());
        sqlx::query!(
            "INSERT INTO ui_state (singleton, state, updated_at) VALUES (1, ?, ?)
             ON CONFLICT (singleton) DO UPDATE SET state = excluded.state, updated_at = excluded.updated_at",
            json,
            now
        )
        .execute(self.conn())
        .await?;
        Ok(())
    }
}
