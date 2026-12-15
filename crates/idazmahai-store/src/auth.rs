//! Account & authentication storage (design/02-db-schema.md §4.10).
//!
//! The record's secret-derived fields are [`Redacted`], so the change-log row written by
//! `save`/`create` never contains a hash, salt, ciphertext or secret.

use idazmahai_core::Id;
use idazmahai_core::auth::{AuthConfig, EncryptedSecret, KeyEscrow, RecoveryCode, Redacted, TotpConfig};
use idazmahai_core::rules::DomainError;
use idazmahai_core::time::{SpanVal, from_micros, to_micros};
use idazmahai_core::types::NonEmptyString;
use sqlx::SqliteConnection;

use crate::error::StoreResult;
use crate::repo::{MetaRow, Repo, meta_cols, parse};
use crate::store::WriteTx;

const T: &str = "auth_config";

/// An `Invalid` error for a column that failed to parse.
fn bad(field: &'static str, e: impl ToString) -> DomainError {
    DomainError::invalid(field, e.to_string())
}

/// ISO 8601 text of an optional span.
fn span_text(s: &Option<SpanVal>) -> Option<String> {
    s.map(|s| s.0.to_string())
}

/// Columns of the optional TOTP config, flattened.
struct TotpCols {
    ct: Option<Vec<u8>>,
    nonce: Option<Vec<u8>>,
    ver: Option<i64>,
    digits: Option<i64>,
    period: Option<i64>,
    enabled: Option<i64>,
    last: Option<i64>,
}

/// Flattens the optional TOTP config into nullable columns.
fn totp_cols(t: &Option<TotpConfig>) -> TotpCols {
    match t {
        None => TotpCols { ct: None, nonce: None, ver: None, digits: None, period: None, enabled: None, last: None },
        Some(t) => TotpCols {
            ct: Some(t.secret.0.ciphertext.clone()),
            nonce: Some(t.secret.0.nonce.to_vec()),
            ver: Some(i64::from(t.secret.0.key_version)),
            digits: Some(i64::from(t.digits)),
            period: Some(i64::from(t.period_secs)),
            enabled: Some(to_micros(t.enabled_at)),
            last: t.last_used_step.map(|s| s as i64),
        },
    }
}

/// The record's columns, ready to bind.
struct EscrowCols {
    hash: String,
    salt: Vec<u8>,
    ct: Vec<u8>,
    nonce: Vec<u8>,
    ver: i64,
}
/// Flattens a key escrow into its columns.
fn escrow_cols(e: &KeyEscrow) -> EscrowCols {
    EscrowCols {
        hash: e.hash.0.clone(),
        salt: e.salt.0.to_vec(),
        ct: e.wrapped.0.ciphertext.clone(),
        nonce: e.wrapped.0.nonce.to_vec(),
        ver: i64::from(e.wrapped.0.key_version),
    }
}
/// A `Corrupt` error for this table.
fn corrupt(m: &str) -> crate::error::StoreError {
    crate::error::StoreError::Corrupt { table: T, message: m.into() }
}
/// Rebuilds a key escrow from its columns; all must be present.
fn escrow_from(
    hash: Option<String>,
    salt: Option<Vec<u8>>,
    ct: Option<Vec<u8>>,
    nonce: Option<Vec<u8>>,
    ver: Option<i64>,
) -> StoreResult<KeyEscrow> {
    let (Some(hash), Some(salt), Some(ct), Some(nonce), Some(ver)) = (hash, salt, ct, nonce, ver) else {
        return Err(corrupt("recovery escrow missing"));
    };
    Ok(KeyEscrow {
        hash: Redacted(hash),
        salt: Redacted(parse(T, <[u8; 16]>::try_from(salt.as_slice()).map_err(|e| bad("salt", e)))?),
        wrapped: Redacted(EncryptedSecret {
            ciphertext: ct,
            nonce: parse(T, <[u8; 24]>::try_from(nonce.as_slice()).map_err(|e| bad("nonce", e)))?,
            key_version: parse(T, u16::try_from(ver).map_err(|e| bad("key_version", e)))?,
        }),
    })
}

/// Replaces the recovery-code rows of the account.
async fn insert_codes(conn: &mut SqliteConnection, a: &AuthConfig) -> StoreResult<()> {
    sqlx::query!("DELETE FROM recovery_codes WHERE auth_id = ?", a.meta.id.0).execute(&mut *conn).await?;
    for (i, c) in a.totp.iter().flat_map(|t| t.recovery_codes.iter()).enumerate() {
        let (pos, used) = (i as i64, c.used_at.map(to_micros));
        let e = escrow_cols(&c.escrow);
        sqlx::query!(
            "INSERT INTO recovery_codes (auth_id, position, hash, used_at, salt, key_ciphertext, key_nonce, key_version)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
            a.meta.id.0,
            pos,
            e.hash,
            used,
            e.salt,
            e.ct,
            e.nonce,
            e.ver
        )
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

impl Repo for AuthConfig {
    const TABLE: &'static str = "auth_config";
    const TYPED_API: Option<&'static str> = Some("create_auth / save_auth");

    async fn insert(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, c, u, a, t) = meta_cols(&v.meta);
        let (user, hash, salt) = (v.username.as_str(), v.password_hash.0.as_str(), v.kek_salt.0.to_vec());
        let dk = &v.wrapped_data_key.0;
        let (dk_ct, dk_nonce, dk_ver) = (dk.ciphertext.clone(), dk.nonce.to_vec(), i64::from(dk.key_version));
        let tc = totp_cols(&v.totp);
        let (rk, rk_at) = (escrow_cols(&v.recovery_key), to_micros(v.recovery_key_created_at));
        let (fails, locked, changed, auto) = (
            i64::from(v.failed_attempts),
            v.locked_until.map(to_micros),
            to_micros(v.password_changed_at),
            span_text(&v.auto_lock_after),
        );
        sqlx::query!(
            "INSERT INTO auth_config (id, created_at, updated_at, archived_at, trashed_at, username, password_hash, kek_salt,
               data_key_ciphertext, data_key_nonce, data_key_version, totp_secret_ciphertext, totp_secret_nonce, totp_key_version,
               totp_digits, totp_period_secs, totp_enabled_at, totp_last_used_step, failed_attempts, locked_until,
               password_changed_at, auto_lock_after, recovery_key_hash, recovery_key_salt, recovery_key_ciphertext,
               recovery_key_nonce, recovery_key_version, recovery_key_created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            id, c, u, a, t, user, hash, salt, dk_ct, dk_nonce, dk_ver, tc.ct, tc.nonce, tc.ver, tc.digits, tc.period, tc.enabled,
            tc.last, fails, locked, changed, auto, rk.hash, rk.salt, rk.ct, rk.nonce, rk.ver, rk_at
        )
        .execute(tx.conn())
        .await?;
        insert_codes(tx.conn(), v).await
    }

    async fn update(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, _, u, a, t) = meta_cols(&v.meta);
        let (user, hash, salt) = (v.username.as_str(), v.password_hash.0.as_str(), v.kek_salt.0.to_vec());
        let dk = &v.wrapped_data_key.0;
        let (dk_ct, dk_nonce, dk_ver) = (dk.ciphertext.clone(), dk.nonce.to_vec(), i64::from(dk.key_version));
        let tc = totp_cols(&v.totp);
        let (rk, rk_at) = (escrow_cols(&v.recovery_key), to_micros(v.recovery_key_created_at));
        let (fails, locked, changed, auto) = (
            i64::from(v.failed_attempts),
            v.locked_until.map(to_micros),
            to_micros(v.password_changed_at),
            span_text(&v.auto_lock_after),
        );
        sqlx::query!(
            "UPDATE auth_config SET updated_at = ?, archived_at = ?, trashed_at = ?, username = ?, password_hash = ?, kek_salt = ?,
               data_key_ciphertext = ?, data_key_nonce = ?, data_key_version = ?, totp_secret_ciphertext = ?, totp_secret_nonce = ?,
               totp_key_version = ?, totp_digits = ?, totp_period_secs = ?, totp_enabled_at = ?, totp_last_used_step = ?,
               failed_attempts = ?, locked_until = ?, password_changed_at = ?, auto_lock_after = ?,
               recovery_key_hash = ?, recovery_key_salt = ?, recovery_key_ciphertext = ?, recovery_key_nonce = ?,
               recovery_key_version = ?, recovery_key_created_at = ? WHERE id = ?",
            u, a, t, user, hash, salt, dk_ct, dk_nonce, dk_ver, tc.ct, tc.nonce, tc.ver, tc.digits, tc.period, tc.enabled, tc.last,
            fails, locked, changed, auto, rk.hash, rk.salt, rk.ct, rk.nonce, rk.ver, rk_at, id
        )
        .execute(tx.conn())
        .await?;
        insert_codes(tx.conn(), v).await
    }

    async fn get(conn: &mut SqliteConnection, id: Id) -> StoreResult<Option<Self>> {
        let Some(r) = sqlx::query!(
            r#"SELECT id as "id: uuid::Uuid", created_at, updated_at, archived_at, trashed_at, username, password_hash, kek_salt,
                 data_key_ciphertext, data_key_nonce, data_key_version, totp_secret_ciphertext, totp_secret_nonce, totp_key_version,
                 totp_digits, totp_period_secs, totp_enabled_at, totp_last_used_step, failed_attempts, locked_until,
                 password_changed_at, auto_lock_after, recovery_key_hash, recovery_key_salt, recovery_key_ciphertext,
                 recovery_key_nonce, recovery_key_version, recovery_key_created_at FROM auth_config WHERE id = ?"#,
            id.0
        )
        .fetch_optional(&mut *conn)
        .await?
        else {
            return Ok(None);
        };
        let nonce = |v: Vec<u8>| parse(T, <[u8; 24]>::try_from(v.as_slice()).map_err(|e| bad("nonce", e)));
        let u16_ = |f: &'static str, v: i64| parse(T, u16::try_from(v).map_err(|e| bad(f, e)));
        let u8_ = |f: &'static str, v: i64| parse(T, u8::try_from(v).map_err(|e| bad(f, e)));
        let totp = match (
            r.totp_secret_ciphertext,
            r.totp_secret_nonce,
            r.totp_key_version,
            r.totp_digits,
            r.totp_period_secs,
            r.totp_enabled_at,
        ) {
            (Some(ct), Some(n), Some(ver), Some(d), Some(p), Some(at)) => {
                let codes = sqlx::query!(
                    "SELECT hash, used_at, salt, key_ciphertext, key_nonce, key_version FROM recovery_codes
                     WHERE auth_id = ? ORDER BY position",
                    id.0
                )
                .fetch_all(&mut *conn)
                .await?
                .into_iter()
                .map(|c| {
                    Ok(RecoveryCode {
                        escrow: escrow_from(Some(c.hash), c.salt, c.key_ciphertext, c.key_nonce, c.key_version)?,
                        used_at: c.used_at.map(from_micros),
                    })
                })
                .collect::<StoreResult<Vec<_>>>()?;
                Some(TotpConfig {
                    secret: Redacted(EncryptedSecret {
                        ciphertext: ct,
                        nonce: nonce(n)?,
                        key_version: u16_("totp_key_version", ver)?,
                    }),
                    digits: u8_("totp_digits", d)?,
                    period_secs: u8_("totp_period_secs", p)?,
                    recovery_codes: codes,
                    enabled_at: from_micros(at),
                    last_used_step: r.totp_last_used_step.map(|s| s as u64),
                })
            }
            _ => None,
        };
        Ok(Some(AuthConfig {
            meta: MetaRow {
                id: r.id,
                created_at: r.created_at,
                updated_at: r.updated_at,
                archived_at: r.archived_at,
                trashed_at: r.trashed_at,
            }
            .into_meta(),
            username: parse(T, NonEmptyString::parse(r.username))?,
            password_hash: Redacted(r.password_hash),
            kek_salt: Redacted(parse(T, <[u8; 16]>::try_from(r.kek_salt.as_slice()).map_err(|e| bad("kek_salt", e)))?),
            wrapped_data_key: Redacted(EncryptedSecret {
                ciphertext: r.data_key_ciphertext,
                nonce: nonce(r.data_key_nonce)?,
                key_version: u16_("data_key_version", r.data_key_version)?,
            }),
            totp,
            failed_attempts: u16_("failed_attempts", r.failed_attempts)?,
            locked_until: r.locked_until.map(from_micros),
            password_changed_at: from_micros(r.password_changed_at),
            auto_lock_after: r
                .auto_lock_after
                .map(|s| {
                    parse(
                        T,
                        s.parse::<idazmahai_core::time::Span>().map(SpanVal).map_err(|e| bad("auto_lock_after", e)),
                    )
                })
                .transpose()?,
            recovery_key: escrow_from(
                r.recovery_key_hash,
                r.recovery_key_salt,
                r.recovery_key_ciphertext,
                r.recovery_key_nonce,
                r.recovery_key_version,
            )?,
            recovery_key_created_at: from_micros(r.recovery_key_created_at.ok_or_else(|| corrupt("no recovery key"))?),
        }))
    }
}

/// The account, if first-run setup has happened (**AU1**: at most one row).
pub async fn load_auth(conn: &mut SqliteConnection) -> StoreResult<Option<AuthConfig>> {
    let id =
        sqlx::query_scalar!(r#"SELECT id as "id: uuid::Uuid" FROM auth_config"#).fetch_optional(&mut *conn).await?;
    match id {
        Some(id) => AuthConfig::get(conn, Id(id)).await,
        None => Ok(None),
    }
}

impl<'s> WriteTx<'s> {
    /// First-run setup. **AU1**: a second account is rejected by the singleton index.
    pub async fn create_auth(&mut self, a: &AuthConfig) -> StoreResult<()> {
        self.create_raw(a).await
    }
    /// Saves after `unlock`/`change_password`/TOTP changes — also after a failed attempt (AU3 counter).
    pub async fn save_auth(&mut self, action: &str, before: &AuthConfig, after: &AuthConfig) -> StoreResult<()> {
        self.save_raw(action, before, after).await
    }
}
