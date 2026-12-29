//! Integrations, credentials, the API usage log and fetch jobs.
//!
//! Credentials are stored encrypted; their change-log rows carry the fingerprint only (**CD4**).
//! `api_calls` is append-only (**AC1**) and is not part of the change log.

use idazmahai_core::auth::{EncryptedSecret, Redacted};
use idazmahai_core::integrations::*;
use idazmahai_core::rules::DomainError;
use idazmahai_core::settings::Module;
use idazmahai_core::time::{Timestamp, from_micros, to_micros};
use idazmahai_core::types::{Markdown, NonEmptyString};
use idazmahai_core::{Id, Record, Ref};
use sqlx::SqliteConnection;

use crate::error::{StoreError, StoreResult};
use crate::repo::{MetaRow, Repo, meta_cols, parse};
use crate::store::WriteTx;

fn json<V: serde::Serialize>(v: &V) -> String {
    serde_json::to_string(v).expect("serialisable")
}
fn from_json<V: serde::de::DeserializeOwned>(table: &'static str, s: &str) -> StoreResult<V> {
    serde_json::from_str(s).map_err(|e| StoreError::Corrupt { table, message: e.to_string() })
}
fn meta(id: uuid::Uuid, c: i64, u: i64, a: Option<i64>, t: Option<i64>) -> idazmahai_core::Meta {
    MetaRow { id, created_at: c, updated_at: u, archived_at: a, trashed_at: t }.into_meta()
}
fn not_found<T: Record>(id: Id) -> StoreError {
    StoreError::NotFound { record_type: T::RECORD_TYPE, id }
}

// ───────────── Integration ─────────────

impl Repo for Integration {
    const TABLE: &'static str = "integrations";
    const TYPED_API: Option<&'static str> = Some("create_integration / save_integration");
    async fn insert(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, c, u, a, t) = meta_cols(&v.meta);
        let (provider, name, url, auth) = (v.provider.as_str(), v.name.as_str(), v.base_url.as_str(), json(&v.auth));
        let (quota, notes) = (v.quota.as_ref().map(json), v.notes.as_ref().map(|n| n.as_str()));
        sqlx::query!(
            "INSERT INTO integrations (id, created_at, updated_at, archived_at, trashed_at, provider, name, base_url, auth, enabled, quota, notes)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            id, c, u, a, t, provider, name, url, auth, v.enabled, quota, notes
        )
        .execute(tx.conn())
        .await?;
        Ok(())
    }
    async fn update(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, _, u, a, t) = meta_cols(&v.meta);
        let (name, url, auth) = (v.name.as_str(), v.base_url.as_str(), json(&v.auth));
        let (quota, notes) = (v.quota.as_ref().map(json), v.notes.as_ref().map(|n| n.as_str()));
        sqlx::query!(
            "UPDATE integrations SET updated_at = ?, archived_at = ?, trashed_at = ?, name = ?, base_url = ?, auth = ?, enabled = ?,
               quota = ?, notes = ? WHERE id = ?",
            u, a, t, name, url, auth, v.enabled, quota, notes, id
        )
        .execute(tx.conn())
        .await?;
        Ok(())
    }
    async fn get(conn: &mut SqliteConnection, id: Id) -> StoreResult<Option<Self>> {
        const T: &str = "integrations";
        let Some(r) = sqlx::query!(
            r#"SELECT id as "id: uuid::Uuid", created_at, updated_at, archived_at, trashed_at, provider, name, base_url, auth,
                 enabled as "enabled: bool", quota, notes FROM integrations WHERE id = ?"#,
            id.0
        )
        .fetch_optional(&mut *conn)
        .await?
        else {
            return Ok(None);
        };
        Ok(Some(Integration {
            meta: meta(r.id, r.created_at, r.updated_at, r.archived_at, r.trashed_at),
            provider: parse(T, Provider::parse(&r.provider))?,
            name: parse(T, NonEmptyString::parse(r.name))?,
            base_url: parse(
                T,
                r.base_url.parse().map_err(|e: url::ParseError| DomainError::invalid("base_url", e.to_string())),
            )?,
            auth: from_json(T, &r.auth)?,
            enabled: r.enabled,
            quota: r.quota.map(|q| from_json(T, &q)).transpose()?,
            notes: r.notes.map(|n| parse(T, Markdown::parse(n))).transpose()?,
        }))
    }
}

// ───────────── Credential ─────────────

impl Repo for CredentialData {
    const TABLE: &'static str = "credentials";
    const TYPED_API: Option<&'static str> = Some("create_credential / save_credential");
    async fn insert(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, c, u, a, t) = meta_cols(&v.meta);
        let s = &v.secret.0;
        let (integ, label, kind) = (v.integration_id.id.0, v.label.as_str(), json(&v.kind));
        let (ct, nonce, ver) = (s.ciphertext.clone(), s.nonce.to_vec(), i64::from(s.key_version));
        let (fp, status) = (v.fingerprint.as_str(), v.status.as_str());
        let (exp, rot, rev, used, ver_at) = (
            v.expires_at.map(to_micros),
            v.rotated_at.map(to_micros),
            v.revoked_at.map(to_micros),
            v.last_used_at.map(to_micros),
            v.last_verified_at.map(to_micros),
        );
        sqlx::query!(
            "INSERT INTO credentials (id, created_at, updated_at, archived_at, trashed_at, integration_id, label, kind, secret_ciphertext,
               secret_nonce, secret_key_version, fingerprint, status, is_default, expires_at, rotated_at, revoked_at, last_used_at,
               last_verified_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            id, c, u, a, t, integ, label, kind, ct, nonce, ver, fp, status, v.is_default, exp, rot, rev, used, ver_at
        )
        .execute(tx.conn())
        .await?;
        Ok(())
    }
    async fn update(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, _, u, a, t) = meta_cols(&v.meta);
        let s = &v.secret.0;
        let (label, kind) = (v.label.as_str(), json(&v.kind));
        let (ct, nonce, ver) = (s.ciphertext.clone(), s.nonce.to_vec(), i64::from(s.key_version));
        let (fp, status) = (v.fingerprint.as_str(), v.status.as_str());
        let (exp, rot, rev, used, ver_at) = (
            v.expires_at.map(to_micros),
            v.rotated_at.map(to_micros),
            v.revoked_at.map(to_micros),
            v.last_used_at.map(to_micros),
            v.last_verified_at.map(to_micros),
        );
        sqlx::query!(
            "UPDATE credentials SET updated_at = ?, archived_at = ?, trashed_at = ?, label = ?, kind = ?, secret_ciphertext = ?,
               secret_nonce = ?, secret_key_version = ?, fingerprint = ?, status = ?, is_default = ?, expires_at = ?, rotated_at = ?,
               revoked_at = ?, last_used_at = ?, last_verified_at = ? WHERE id = ?",
            u, a, t, label, kind, ct, nonce, ver, fp, status, v.is_default, exp, rot, rev, used, ver_at, id
        )
        .execute(tx.conn())
        .await?;
        Ok(())
    }
    async fn get(conn: &mut SqliteConnection, id: Id) -> StoreResult<Option<Self>> {
        const T: &str = "credentials";
        let Some(r) = sqlx::query!(
            r#"SELECT id as "id: uuid::Uuid", created_at, updated_at, archived_at, trashed_at, integration_id as "integ: uuid::Uuid",
                 label, kind, secret_ciphertext, secret_nonce, secret_key_version, fingerprint, status, is_default as "is_default: bool",
                 expires_at, rotated_at, revoked_at, last_used_at, last_verified_at FROM credentials WHERE id = ?"#,
            id.0
        )
        .fetch_optional(&mut *conn)
        .await?
        else {
            return Ok(None);
        };
        let bad = |f: &'static str, e: String| StoreError::Corrupt { table: T, message: format!("{f}: {e}") };
        Ok(Some(CredentialData {
            meta: meta(r.id, r.created_at, r.updated_at, r.archived_at, r.trashed_at),
            integration_id: Ref::new(Id(r.integ)),
            label: parse(T, NonEmptyString::parse(r.label))?,
            kind: from_json(T, &r.kind)?,
            secret: Redacted(EncryptedSecret {
                ciphertext: r.secret_ciphertext,
                nonce: <[u8; 24]>::try_from(r.secret_nonce.as_slice()).map_err(|e| bad("nonce", e.to_string()))?,
                key_version: u16::try_from(r.secret_key_version).map_err(|e| bad("key_version", e.to_string()))?,
            }),
            fingerprint: parse(T, NonEmptyString::parse(r.fingerprint))?,
            status: parse(T, CredentialStatus::parse(&r.status))?,
            is_default: r.is_default,
            expires_at: r.expires_at.map(from_micros),
            rotated_at: r.rotated_at.map(from_micros),
            revoked_at: r.revoked_at.map(from_micros),
            last_used_at: r.last_used_at.map(from_micros),
            last_verified_at: r.last_verified_at.map(from_micros),
        }))
    }
}

// ───────────── FetchJob ─────────────

impl Repo for FetchJob {
    const TABLE: &'static str = "fetch_jobs";
    const TYPED_API: Option<&'static str> = Some("create_fetch_job / record_job_run");
    async fn insert(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, c, u, a, t) = meta_cols(&v.meta);
        let (name, integ, module, trig) = (v.name.as_str(), v.integration_id.id.0, v.module.as_str(), json(&v.trigger));
        let (next, last, outcome, fails) = (
            v.next_run_at.map(to_micros),
            v.last_run_at.map(to_micros),
            v.last_outcome.as_ref().map(|o| o.as_str()),
            i64::from(v.consecutive_failures),
        );
        sqlx::query!(
            r#"INSERT INTO fetch_jobs (id, created_at, updated_at, archived_at, trashed_at, name, integration_id, module, "trigger", enabled,
                 next_run_at, last_run_at, last_outcome, consecutive_failures) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"#,
            id, c, u, a, t, name, integ, module, trig, v.enabled, next, last, outcome, fails
        )
        .execute(tx.conn())
        .await?;
        Ok(())
    }
    async fn update(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, _, u, a, t) = meta_cols(&v.meta);
        let (name, module, trig) = (v.name.as_str(), v.module.as_str(), json(&v.trigger));
        let (next, last, outcome, fails) = (
            v.next_run_at.map(to_micros),
            v.last_run_at.map(to_micros),
            v.last_outcome.as_ref().map(|o| o.as_str()),
            i64::from(v.consecutive_failures),
        );
        sqlx::query!(
            r#"UPDATE fetch_jobs SET updated_at = ?, archived_at = ?, trashed_at = ?, name = ?, module = ?, "trigger" = ?, enabled = ?,
                 next_run_at = ?, last_run_at = ?, last_outcome = ?, consecutive_failures = ? WHERE id = ?"#,
            u, a, t, name, module, trig, v.enabled, next, last, outcome, fails, id
        )
        .execute(tx.conn())
        .await?;
        Ok(())
    }
    async fn get(conn: &mut SqliteConnection, id: Id) -> StoreResult<Option<Self>> {
        const T: &str = "fetch_jobs";
        let Some(r) = sqlx::query!(
            r#"SELECT id as "id: uuid::Uuid", created_at, updated_at, archived_at, trashed_at, name, integration_id as "integ: uuid::Uuid",
                 module, "trigger" as trig, enabled as "enabled: bool", next_run_at, last_run_at, last_outcome, consecutive_failures
               FROM fetch_jobs WHERE id = ?"#,
            id.0
        )
        .fetch_optional(&mut *conn)
        .await?
        else {
            return Ok(None);
        };
        Ok(Some(FetchJob {
            meta: meta(r.id, r.created_at, r.updated_at, r.archived_at, r.trashed_at),
            name: parse(T, NonEmptyString::parse(r.name))?,
            integration_id: Ref::new(Id(r.integ)),
            module: parse(T, Module::parse(&r.module))?,
            trigger: from_json(T, &r.trig)?,
            enabled: r.enabled,
            next_run_at: r.next_run_at.map(from_micros),
            last_run_at: r.last_run_at.map(from_micros),
            last_outcome: r.last_outcome.map(|o| parse(T, NonEmptyString::parse(o))).transpose()?,
            consecutive_failures: u16::try_from(r.consecutive_failures).unwrap_or(u16::MAX),
        }))
    }
}

/// Usable credential for calls: the default Active one, not expired.
pub async fn default_credential(
    conn: &mut SqliteConnection,
    integration: Id,
    now: Timestamp,
) -> StoreResult<Option<CredentialData>> {
    let id = sqlx::query_scalar!(
        r#"SELECT id as "id: uuid::Uuid" FROM credentials WHERE integration_id = ? AND is_default = 1 AND status = 'Active'
             AND trashed_at IS NULL"#,
        integration.0
    )
    .fetch_optional(&mut *conn)
    .await?;
    let Some(id) = id else { return Ok(None) };
    let c = CredentialData::get(conn, Id(id)).await?;
    Ok(c.filter(|c| c.effective_status(now) == CredentialStatus::Active))
}

/// Calls made to `integration` since `since` (for `Quota::per_day`).
pub async fn calls_since(conn: &mut SqliteConnection, integration: Id, since: Timestamp) -> StoreResult<i64> {
    let s = to_micros(since);
    Ok(sqlx::query_scalar!("SELECT count(*) FROM api_calls WHERE integration_id = ? AND at >= ?", integration.0, s)
        .fetch_one(&mut *conn)
        .await?)
}

/// Jobs due at `now`, oldest first.
pub async fn due_jobs(conn: &mut SqliteConnection, now: Timestamp) -> StoreResult<Vec<FetchJob>> {
    let n = to_micros(now);
    let ids = sqlx::query_scalar!(
        r#"SELECT id as "id: uuid::Uuid" FROM fetch_jobs WHERE enabled = 1 AND trashed_at IS NULL AND archived_at IS NULL
             AND next_run_at IS NOT NULL AND next_run_at <= ? ORDER BY next_run_at"#,
        n
    )
    .fetch_all(&mut *conn)
    .await?;
    let mut out = vec![];
    for id in ids {
        out.extend(FetchJob::get(conn, Id(id)).await?);
    }
    Ok(out)
}

impl<'s> WriteTx<'s> {
    async fn integration(&mut self, id: Id) -> StoreResult<Integration> {
        Integration::get(self.conn(), id).await?.ok_or_else(|| not_found::<Integration>(id))
    }

    /// Adds an integration (always disabled at first, **IG2**).
    pub async fn create_integration(&mut self, v: &Integration) -> StoreResult<()> {
        if v.enabled {
            return Err(DomainError::rule("IG2", "create disabled, add a credential, then enable").into());
        }
        self.create_raw(v).await
    }

    /// Edits an integration; enabling goes through `enable_integration` (**IG2**).
    pub async fn save_integration(&mut self, action: &str, b: &Integration, a: &Integration) -> StoreResult<()> {
        if a.enabled && !b.enabled {
            return Err(DomainError::rule("IG2", "use enable_integration").into());
        }
        self.save_raw(action, b, a).await
    }

    /// **IG2**: enables only with a usable credential (when the integration needs one).
    pub async fn enable_integration(&mut self, id: Id) -> StoreResult<Integration> {
        let b = self.integration(id).await?;
        let now = self.clock().now();
        let has = default_credential(self.conn(), id, now).await?.is_some();
        let a = b.clone().try_enable(self.clock(), has)?;
        self.save_raw("enable", &b, &a).await?;
        Ok(a)
    }

    /// Disables an integration.
    pub async fn disable_integration(&mut self, id: Id) -> StoreResult<Integration> {
        let b = self.integration(id).await?;
        let a = b.clone().try_disable(self.clock())?;
        self.save_raw("disable", &b, &a).await?;
        Ok(a)
    }

    /// Adds a credential (**CD2**). The first Active one becomes the default (**CD3**).
    pub async fn create_credential(&mut self, c: &Credential<ActiveCredential>) -> StoreResult<CredentialData> {
        let integ = self.integration(c.data().integration_id.id).await?;
        self.ensure_ref_active::<Integration>("L4", integ.meta.id).await?;
        c.data().check_fits(&integ)?;
        let now = self.clock().now();
        let mut d = c.data().clone();
        if default_credential(self.conn(), integ.meta.id, now).await?.is_none()
            && !self.has_default(integ.meta.id).await?
        {
            d.is_default = true;
        }
        self.create_raw(&d).await?;
        Ok(d)
    }

    async fn has_default(&mut self, integration: Id) -> StoreResult<bool> {
        let n: i64 = sqlx::query_scalar!(
            "SELECT count(*) FROM credentials WHERE integration_id = ? AND is_default = 1 AND status = 'Active' AND trashed_at IS NULL",
            integration.0
        )
        .fetch_one(self.conn())
        .await?;
        Ok(n > 0)
    }

    /// Rotate / verify / edits. The change log gets the fingerprint, never the secret (**CD4**).
    pub async fn save_credential(&mut self, action: &str, b: &CredentialData, a: &CredentialData) -> StoreResult<()> {
        self.save_raw(action, b, a).await
    }

    /// Makes `id` the default credential of its integration (**CD3**).
    pub async fn set_default_credential(&mut self, id: Id) -> StoreResult<()> {
        let AnyCredential::Active(c) = self.load_credential(id).await? else {
            return Err(DomainError::rule("CD3", "only an active credential can be the default").into());
        };
        let cur = sqlx::query_scalar!(
            r#"SELECT id as "id: uuid::Uuid" FROM credentials WHERE integration_id = ? AND is_default = 1 AND trashed_at IS NULL AND id != ?"#,
            c.data().integration_id.id.0,
            id.0
        )
        .fetch_optional(self.conn())
        .await?;
        if let Some(cur) = cur
            && let AnyCredential::Active(old) = self.load_credential(Id(cur)).await?
        {
            let off = old.clone().try_set_default(self.clock(), false)?;
            self.save_raw("unset_default", old.data(), off.data()).await?;
        }
        let on = c.clone().try_set_default(self.clock(), true)?;
        self.save_raw("set_default", c.data(), on.data()).await
    }

    /// `revoke()`. The next Active credential becomes the default; with none left, the
    /// integration is disabled (**IG2**).
    pub async fn revoke_credential(&mut self, id: Id) -> StoreResult<()> {
        let AnyCredential::Active(c) = self.load_credential(id).await? else {
            return Err(DomainError::wrong_state("Revoked", "revoke").into());
        };
        let was_default = c.data().is_default;
        let integ = c.data().integration_id.id;
        let r = c.clone().try_revoke(self.clock())?;
        self.save_raw("revoke", c.data(), r.data()).await?;
        if was_default {
            let next = sqlx::query_scalar!(
                r#"SELECT id as "id: uuid::Uuid" FROM credentials WHERE integration_id = ? AND status = 'Active' AND trashed_at IS NULL
                   ORDER BY created_at DESC LIMIT 1"#,
                integ.0
            )
            .fetch_optional(self.conn())
            .await?;
            match next {
                Some(n) => self.set_default_credential(Id(n)).await?,
                None => {
                    let i = self.integration(integ).await?;
                    if i.enabled && i.auth != AuthScheme::None {
                        self.disable_integration(integ).await?;
                    }
                }
            }
        }
        Ok(())
    }

    /// Loads a credential in its state.
    pub async fn load_credential(&mut self, id: Id) -> StoreResult<AnyCredential> {
        let d = CredentialData::get(self.conn(), id).await?.ok_or_else(|| not_found::<CredentialData>(id))?;
        Ok(AnyCredential::from_data(d))
    }

    /// The UI's reveal-and-copy action is logged as `revealed` (fingerprint only).
    pub async fn log_reveal(&mut self, id: Id) -> StoreResult<()> {
        let d = CredentialData::get(self.conn(), id).await?.ok_or_else(|| not_found::<CredentialData>(id))?;
        #[derive(serde::Serialize)]
        struct Revealed<'a> {
            fingerprint: &'a str,
        }
        self.log(
            CredentialData::RECORD_TYPE,
            id,
            "revealed",
            None::<&Revealed>,
            Some(&Revealed { fingerprint: d.fingerprint.as_str() }),
        )
        .await
    }

    /// Appends one usage row (**AC1**, **AC2**) and notes the credential's last use (logged at
    /// most once a day, so the change log isn't flooded).
    pub async fn record_api_call(&mut self, c: &ApiCall) -> StoreResult<()> {
        c.validate()?;
        let (at, integ, cred) = (to_micros(c.at), c.integration_id.id.0, c.credential_id.map(|r| r.id.0));
        let (job, method, ep) = (c.job.as_str(), c.method.as_str(), c.endpoint.as_str());
        let (status, lat, bytes, changed) = (
            c.status.map(i64::from),
            i64::from(c.latency_ms),
            i64::from(c.response_bytes),
            i64::from(c.records_changed),
        );
        let (rem, err) = (c.rate_remaining.map(i64::from), c.error.as_ref().map(|e| e.as_str()));
        sqlx::query!(
            "INSERT INTO api_calls (id, at, integration_id, credential_id, job, method, endpoint, status, latency_ms, response_bytes,
               records_changed, rate_remaining, error) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            c.id.0, at, integ, cred, job, method, ep, status, lat, bytes, changed, rem, err
        )
        .execute(self.conn())
        .await?;
        if let Some(cr) = c.credential_id
            && let AnyCredential::Active(cred) = self.load_credential(cr.id).await?
        {
            let tz = self.clock().tz();
            let same_day = cred
                .data()
                .last_used_at
                .is_some_and(|l| l.to_zoned(tz.clone()).date() == c.at.to_zoned(tz.clone()).date());
            if !same_day {
                let used = cred.clone().try_mark_used(self.clock())?;
                self.save_raw("used", cred.data(), used.data()).await?;
            }
        }
        Ok(())
    }

    /// **AC3**: rolls rows older than `before` into `api_call_daily`, then deletes them.
    pub async fn prune_api_calls(&mut self, before: Timestamp) -> StoreResult<u64> {
        let b = to_micros(before);
        let tz = self.clock().tz();
        let rows = sqlx::query!(
            r#"SELECT at, integration_id as "integ: uuid::Uuid", job, endpoint, status, latency_ms, response_bytes, records_changed
               FROM api_calls WHERE at < ?"#,
            b
        )
        .fetch_all(self.conn())
        .await?;
        type Key = (String, uuid::Uuid, String, String);
        let mut groups: std::collections::BTreeMap<Key, (i64, i64, i64, i64, Vec<i64>)> = Default::default();
        for r in rows {
            let day = from_micros(r.at).to_zoned(tz.clone()).date().to_string();
            let g = groups.entry((day, r.integ, r.job, r.endpoint)).or_default();
            g.0 += 1;
            g.1 += i64::from(r.status.is_none_or(|s| s >= 400));
            g.2 += r.response_bytes;
            g.3 += r.records_changed;
            g.4.push(r.latency_ms);
        }
        for ((day, integ, job, ep), (calls, errors, bytes, changed, mut lat)) in groups {
            lat.sort_unstable();
            let pct = |p: usize| lat[((lat.len() * p).div_ceil(100)).saturating_sub(1).min(lat.len() - 1)];
            let (p50, p95) = (pct(50), pct(95));
            sqlx::query!(
                "INSERT INTO api_call_daily (day, integration_id, job, endpoint, calls, errors, bytes, records_changed, p50_ms, p95_ms)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                 ON CONFLICT (day, integration_id, job, endpoint) DO UPDATE SET calls = calls + excluded.calls,
                   errors = errors + excluded.errors, bytes = bytes + excluded.bytes,
                   records_changed = records_changed + excluded.records_changed,
                   p50_ms = max(p50_ms, excluded.p50_ms), p95_ms = max(p95_ms, excluded.p95_ms)",
                day, integ, job, ep, calls, errors, bytes, changed, p50, p95
            )
            .execute(self.conn())
            .await?;
        }
        sqlx::query!("UPDATE _api_retention_guard SET active = 1").execute(self.conn()).await?;
        let n = sqlx::query!("DELETE FROM api_calls WHERE at < ?", b).execute(self.conn()).await?.rows_affected();
        sqlx::query!("UPDATE _api_retention_guard SET active = 0").execute(self.conn()).await?;
        Ok(n)
    }

    /// Adds a fetch job (L4 on the integration).
    pub async fn create_fetch_job(&mut self, j: &FetchJob) -> StoreResult<()> {
        self.ensure_ref_active::<Integration>("L4", j.integration_id.id).await?;
        self.create_raw(j).await
    }

    /// Changes when a job runs (the app's built-in schedule changed); the next run is due at once.
    pub async fn set_job_trigger(&mut self, id: Id, trigger: JobTrigger) -> StoreResult<FetchJob> {
        let b = FetchJob::get(self.conn(), id).await?.ok_or_else(|| not_found::<FetchJob>(id))?;
        let mut a = b.clone();
        a.trigger = trigger;
        a.next_run_at = Some(self.clock().now());
        a.validate(self.clock())?;
        self.save_raw("set_trigger", &b, &a).await?;
        Ok(a)
    }

    /// Records a run and schedules the next (with backoff after failures).
    pub async fn record_job_run(
        &mut self,
        id: Id,
        ok: bool,
        outcome: NonEmptyString,
        anchors: &[Timestamp],
    ) -> StoreResult<FetchJob> {
        let b = FetchJob::get(self.conn(), id).await?.ok_or_else(|| not_found::<FetchJob>(id))?;
        let mut a = b.clone();
        a.record_run(self.clock(), ok, outcome, anchors);
        self.save_raw("run", &b, &a).await?;
        Ok(a)
    }
}
