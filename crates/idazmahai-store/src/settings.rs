//! User settings, modes and UI state (design/02-db-schema.md §4.10).

use idazmahai_core::rules::DomainError;
use idazmahai_core::settings::{Mode, Module, SettingsOverride, UserSettings};
use idazmahai_core::tasks::TzName;
use idazmahai_core::time::{from_micros, to_micros};
use idazmahai_core::types::{Availability, NonEmptyString, Range};
use idazmahai_core::{Id, Record};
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

impl Repo for Mode {
    const TABLE: &'static str = "modes";
    const TYPED_API: Option<&'static str> = Some("create_mode / save_mode / activate_mode");
    async fn insert(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, c, u, a, t) = meta_cols(&v.meta);
        let (name, pause, active, order) =
            (v.name.as_str(), v.pause_jobs_of_disabled, v.is_active, i64::from(v.sort_order));
        sqlx::query!(
            "INSERT INTO modes (id, created_at, updated_at, archived_at, trashed_at, name, pause_jobs_of_disabled, is_active, sort_order)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            id, c, u, a, t, name, pause, active, order
        )
        .execute(tx.conn())
        .await?;
        insert_modules(tx.conn(), v).await
    }
    async fn update(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, _, u, a, t) = meta_cols(&v.meta);
        let (name, pause, active, order) =
            (v.name.as_str(), v.pause_jobs_of_disabled, v.is_active, i64::from(v.sort_order));
        sqlx::query!(
            "UPDATE modes SET updated_at = ?, archived_at = ?, trashed_at = ?, name = ?, pause_jobs_of_disabled = ?, is_active = ?,
               sort_order = ? WHERE id = ?",
            u, a, t, name, pause, active, order, id
        )
        .execute(tx.conn())
        .await?;
        sqlx::query!("DELETE FROM mode_modules WHERE mode_id = ?", id).execute(tx.conn()).await?;
        insert_modules(tx.conn(), v).await
    }
    async fn get(conn: &mut SqliteConnection, id: Id) -> StoreResult<Option<Self>> {
        const T: &str = "modes";
        let Some(r) = sqlx::query!(
            r#"SELECT id as "id: uuid::Uuid", created_at, updated_at, archived_at, trashed_at, name,
                 pause_jobs_of_disabled as "pause: bool", is_active as "active: bool", sort_order FROM modes WHERE id = ?"#,
            id.0
        )
        .fetch_optional(&mut *conn)
        .await?
        else {
            return Ok(None);
        };
        let modules = sqlx::query_scalar!("SELECT module FROM mode_modules WHERE mode_id = ? ORDER BY position", id.0)
            .fetch_all(&mut *conn)
            .await?
            .iter()
            .map(|m| parse(T, Module::parse(m)))
            .collect::<StoreResult<Vec<_>>>()?;
        Ok(Some(Mode {
            meta: MetaRow {
                id: r.id,
                created_at: r.created_at,
                updated_at: r.updated_at,
                archived_at: r.archived_at,
                trashed_at: r.trashed_at,
            }
            .into_meta(),
            name: parse(T, NonEmptyString::parse(r.name))?,
            modules,
            pause_jobs_of_disabled: r.pause,
            is_active: r.active,
            sort_order: parse(
                T,
                u8::try_from(r.sort_order).map_err(|e| DomainError::invalid("sort_order", e.to_string())),
            )?,
        }))
    }
}

/// Replaces the module rows of a mode.
async fn insert_modules(conn: &mut SqliteConnection, v: &Mode) -> StoreResult<()> {
    for (i, m) in v.modules.iter().enumerate() {
        let (pos, name) = (i as i64, m.as_str());
        sqlx::query!("INSERT INTO mode_modules (mode_id, module, position) VALUES (?, ?, ?)", v.meta.id.0, name, pos)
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

/// All Live modes, in rail order.
pub async fn list_modes(conn: &mut SqliteConnection) -> StoreResult<Vec<Mode>> {
    let ids = sqlx::query_scalar!(
        r#"SELECT id as "id: uuid::Uuid" FROM modes WHERE trashed_at IS NULL ORDER BY sort_order, lower(name)"#
    )
    .fetch_all(&mut *conn)
    .await?;
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        out.extend(Mode::get(conn, Id(id)).await?);
    }
    Ok(out)
}

/// The mode with `is_active` (**MD1**: exactly one after first run).
pub async fn active_mode(conn: &mut SqliteConnection) -> StoreResult<Option<Mode>> {
    let id = sqlx::query_scalar!(r#"SELECT id as "id: uuid::Uuid" FROM modes WHERE is_active = 1"#)
        .fetch_optional(&mut *conn)
        .await?;
    match id {
        Some(id) => Mode::get(conn, Id(id)).await,
        None => Ok(None),
    }
}

/// Reads the remembered UI state (§13.3). Not logged.
pub async fn ui_state<T: DeserializeOwned>(conn: &mut SqliteConnection) -> StoreResult<Option<T>> {
    let s = sqlx::query_scalar!("SELECT state FROM ui_state WHERE singleton = 1").fetch_optional(&mut *conn).await?;
    s.map(|s| serde_json::from_str(&s).map_err(|e| StoreError::Corrupt { table: "ui_state", message: e.to_string() }))
        .transpose()
}

impl<'s> WriteTx<'s> {
    /// First run: creates the settings and the default modes, and activates the first one.
    /// Later runs return what exists.
    pub async fn bootstrap(&mut self, home_tz: TzName, active_hours: Availability) -> StoreResult<UserSettings> {
        if let Some(s) = load_settings(self.conn()).await? {
            return Ok(s);
        }
        let s = UserSettings::first_run(self.clock(), home_tz, active_hours)?;
        self.create_raw(&s).await?;
        let modes = Mode::defaults(self.clock());
        for m in &modes {
            self.create_raw(m).await?;
        }
        self.activate_mode(modes[0].meta.id).await?;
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

    /// Saves a new, inactive mode. **MD1**: making a mode active goes through [`WriteTx::activate_mode`].
    pub async fn create_mode(&mut self, m: &Mode) -> StoreResult<()> {
        if m.is_active {
            return Err(DomainError::rule("MD1", "use activate_mode to make a mode active").into());
        }
        self.create_raw(m).await
    }

    /// Edits name/modules/order. **MD1**: `is_active` only changes through `activate_mode`.
    pub async fn save_mode(&mut self, action: &str, before: &Mode, after: &Mode) -> StoreResult<()> {
        if before.is_active != after.is_active {
            return Err(DomainError::rule("MD1", "use activate_mode to switch modes").into());
        }
        self.save_raw(action, before, after).await
    }

    /// `Mode::activate`: deactivates the current mode and activates `id` in the same transaction (**MD1**).
    /// Both changes are change-log entries, so analytics can report time per mode.
    pub async fn activate_mode(&mut self, id: Id) -> StoreResult<Mode> {
        let target =
            Mode::get(self.conn(), id).await?.ok_or(StoreError::NotFound { record_type: Mode::RECORD_TYPE, id })?;
        target.meta.ensure_active()?;
        if target.is_active {
            return Ok(target);
        }
        if let Some(cur) = active_mode(self.conn()).await? {
            let off = cur.clone().with_active(self.clock(), false)?;
            self.save_raw("deactivate", &cur, &off).await?;
        }
        let on = target.clone().with_active(self.clock(), true)?;
        self.save_raw("activate", &target, &on).await?;
        Ok(on)
    }

    /// Stores the UI state. **Not** written to the change log (§13.3).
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
