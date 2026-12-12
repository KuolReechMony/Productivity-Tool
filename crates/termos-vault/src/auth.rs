//! Login, password change and two-factor (core spec §13.1, rules AU2–AU6).

use secrecy::{ExposeSecret, SecretBox, SecretString};
use termos_core::auth::{AuthConfig, RecoveryCode, Redacted, TotpConfig};
use termos_core::meta::Meta;
use termos_core::rules::{DomainError, DomainResult};
use termos_core::time::Clock;
use termos_core::types::NonEmptyString;
use totp_rs::{Algorithm, TOTP};
use zeroize::Zeroizing;

use crate::{
    DataKey, KdfParams, ct_eq, decrypt, encrypt, hash_secret, random, unwrap_data_key, verify_secret, wrap_data_key,
};

const ISSUER: &str = "TermOS";
const TOTP_DIGITS: u8 = 6;
const TOTP_PERIOD: u8 = 30;
const RECOVERY_CODES: usize = 10;
const RECOVERY_ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";

/// A TOTP secret shown once as a QR code / base32 string, before it is confirmed (**AU5**).
pub struct TotpEnrollment {
    secret: SecretBox<Vec<u8>>,
    /// `otpauth://` URI for the QR code. Contains the secret.
    pub uri: SecretString,
    /// The secret in base32, for typing into an authenticator app.
    pub base32: SecretString,
}

impl std::fmt::Debug for TotpEnrollment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TotpEnrollment(<redacted>)")
    }
}

fn totp(secret: &[u8], digits: u8, period: u8, account: &str) -> DomainResult<TOTP> {
    TOTP::new(
        Algorithm::SHA1,
        usize::from(digits),
        0,
        u64::from(period),
        secret.to_vec(),
        Some(ISSUER.into()),
        account.replace(':', "_"),
    )
    .map_err(|e| DomainError::invalid("totp", e.to_string()))
}

/// The step (time / period) whose code matches, within ±1 step (**AU2**).
fn match_step(t: &TOTP, period: u8, code: &str, now_secs: u64) -> Option<u64> {
    let p = u64::from(period);
    let cur = now_secs / p;
    [cur.saturating_sub(1), cur, cur + 1]
        .into_iter()
        .find(|s| ct_eq(t.generate(s * p).as_bytes(), code.trim().as_bytes()))
}

fn now_secs(clock: &dyn Clock) -> u64 {
    u64::try_from(clock.now().as_second()).unwrap_or(0)
}

fn looks_like_recovery(code: &str) -> bool {
    code.trim().contains('-')
}

fn wrong() -> DomainError {
    DomainError::rule("AU2", "wrong password or code")
}

/// Runs the auth flows with a given Argon2id cost.
#[derive(Debug, Clone, Copy)]
pub struct Vault {
    params: KdfParams,
}

impl Default for Vault {
    fn default() -> Self {
        Self { params: KdfParams::RECOMMENDED }
    }
}

impl Vault {
    pub fn new() -> Self {
        Self::default()
    }
    /// Custom cost. Production code uses [`Vault::new`]; tests use [`KdfParams::INSECURE_FOR_TESTS`].
    pub fn with_params(params: KdfParams) -> Self {
        Self { params }
    }

    /// First run: hashes the password and creates and wraps a new data key.
    pub fn setup(
        &self,
        clock: &dyn Clock,
        username: NonEmptyString,
        password: &SecretString,
    ) -> DomainResult<(AuthConfig, DataKey)> {
        let pw = password.expose_secret().as_bytes();
        if pw.is_empty() {
            return Err(DomainError::invalid("password", "must not be empty"));
        }
        let phc = hash_secret(self.params, pw);
        let salt: [u8; 16] = random();
        let key = DataKey::generate(1);
        let wrapped = wrap_data_key(&phc, pw, &salt, &key)?;
        let meta = Meta::new(clock);
        let a = AuthConfig {
            password_changed_at: meta.created_at,
            meta,
            username,
            password_hash: Redacted(phc),
            kek_salt: Redacted(salt),
            wrapped_data_key: Redacted(wrapped),
            totp: None,
            failed_attempts: 0,
            locked_until: None,
            auto_lock_after: None,
        };
        a.validate(clock)?;
        Ok((a, key))
    }

    /// `unlock` (**AU2**, **AU3**). `auth` is updated either way (failure counter, used step,
    /// used recovery code) and must be saved by the caller even when this returns an error.
    pub fn unlock(
        &self,
        auth: &mut AuthConfig,
        clock: &dyn Clock,
        password: &SecretString,
        code: Option<&str>,
    ) -> DomainResult<DataKey> {
        self.attempt(auth, clock, |v, a| v.check_login(a, clock, password, code, true))
    }

    /// **AU4**: re-wraps the data key under a KEK from the new password; secrets are untouched.
    pub fn change_password(
        &self,
        auth: &mut AuthConfig,
        clock: &dyn Clock,
        old: &SecretString,
        new: &SecretString,
        code: Option<&str>,
    ) -> DomainResult<()> {
        // QUESTION(Q-007): recovery codes can't authorise a password change.
        let key = self.attempt(auth, clock, |v, a| v.check_login(a, clock, old, code, false))?;
        let pw = new.expose_secret().as_bytes();
        if pw.is_empty() {
            return Err(DomainError::invalid("password", "must not be empty"));
        }
        let phc = hash_secret(self.params, pw);
        let salt: [u8; 16] = random();
        auth.wrapped_data_key = Redacted(wrap_data_key(&phc, pw, &salt, &key)?);
        auth.password_hash = Redacted(phc);
        auth.kek_salt = Redacted(salt);
        auth.password_changed_at = clock.now();
        auth.meta.touch(clock);
        auth.validate(clock)
    }

    /// Creates a new TOTP secret to show as a QR code. Nothing is stored until [`Vault::confirm_totp`].
    pub fn begin_totp_enrollment(&self, auth: &AuthConfig, _key: &DataKey) -> DomainResult<TotpEnrollment> {
        if auth.totp.is_some() {
            return Err(DomainError::wrong_state("TotpEnabled", "begin_totp_enrollment"));
        }
        let secret: [u8; 20] = random();
        let t = totp(&secret, TOTP_DIGITS, TOTP_PERIOD, auth.username.as_str())?;
        Ok(TotpEnrollment {
            uri: SecretString::from(t.get_url()),
            base32: SecretString::from(t.get_secret_base32()),
            secret: SecretBox::new(Box::new(secret.to_vec())),
        })
    }

    /// **AU5**: saves TOTP only after one valid code; returns the recovery codes (shown once).
    pub fn confirm_totp(
        &self,
        auth: &mut AuthConfig,
        clock: &dyn Clock,
        key: &DataKey,
        enrollment: TotpEnrollment,
        code: &str,
    ) -> DomainResult<Vec<SecretString>> {
        auth.meta.ensure_active()?;
        let secret = enrollment.secret.expose_secret();
        let t = totp(secret, TOTP_DIGITS, TOTP_PERIOD, auth.username.as_str())?;
        let step = match_step(&t, TOTP_PERIOD, code, now_secs(clock))
            .ok_or_else(|| DomainError::rule("AU5", "the code doesn't match; scan the QR code again"))?;
        let (codes, hashes) = self.new_recovery_codes();
        auth.totp = Some(TotpConfig {
            secret: Redacted(encrypt(key, secret)),
            digits: TOTP_DIGITS,
            period_secs: TOTP_PERIOD,
            recovery_codes: hashes,
            enabled_at: clock.now(),
            last_used_step: Some(step),
        });
        auth.meta.touch(clock);
        auth.validate(clock)?;
        Ok(codes)
    }

    /// **AU5**: disabling needs the password and a code.
    pub fn disable_totp(
        &self,
        auth: &mut AuthConfig,
        clock: &dyn Clock,
        password: &SecretString,
        code: &str,
    ) -> DomainResult<()> {
        if auth.totp.is_none() {
            return Err(DomainError::wrong_state("TotpDisabled", "disable_totp"));
        }
        self.attempt(auth, clock, |v, a| v.check_login(a, clock, password, Some(code), true))?;
        auth.totp = None;
        auth.meta.touch(clock);
        auth.validate(clock)
    }

    /// New recovery codes; needs a current authenticator code (not a recovery code). QUESTION(Q-007)
    pub fn regenerate_recovery_codes(
        &self,
        auth: &mut AuthConfig,
        clock: &dyn Clock,
        key: &DataKey,
        code: &str,
    ) -> DomainResult<Vec<SecretString>> {
        self.attempt(auth, clock, |v, a| {
            let t =
                a.totp.as_mut().ok_or_else(|| DomainError::wrong_state("TotpDisabled", "regenerate_recovery_codes"))?;
            v.check_code(t, clock, key, code, false)
        })?;
        let (codes, hashes) = self.new_recovery_codes();
        if let Some(t) = auth.totp.as_mut() {
            t.recovery_codes = hashes;
        }
        auth.meta.touch(clock);
        auth.validate(clock)?;
        Ok(codes)
    }

    /// **AU3** bookkeeping around one credential check.
    fn attempt<T>(
        &self,
        auth: &mut AuthConfig,
        clock: &dyn Clock,
        f: impl FnOnce(&Self, &mut AuthConfig) -> DomainResult<T>,
    ) -> DomainResult<T> {
        auth.meta.ensure_active()?;
        auth.ensure_not_locked(clock.now())?;
        match f(self, auth) {
            Ok(v) => {
                auth.record_success(clock);
                Ok(v)
            }
            Err(e) => {
                auth.record_failure(clock);
                Err(e)
            }
        }
    }

    /// **AU2**: password, then (if enabled) a TOTP code or an unused recovery code.
    fn check_login(
        &self,
        auth: &mut AuthConfig,
        clock: &dyn Clock,
        password: &SecretString,
        code: Option<&str>,
        allow_recovery: bool,
    ) -> DomainResult<DataKey> {
        let pw = password.expose_secret().as_bytes();
        if !verify_secret(&auth.password_hash.0, pw) {
            return Err(wrong());
        }
        let key = unwrap_data_key(&auth.password_hash.0, pw, &auth.kek_salt.0, &auth.wrapped_data_key.0)?;
        if let Some(t) = auth.totp.as_mut() {
            let code = code.ok_or_else(|| DomainError::rule("AU2", "a two-factor code is required"))?;
            self.check_code(t, clock, &key, code, allow_recovery)?;
            auth.meta.touch(clock);
        }
        Ok(key)
    }

    fn check_code(
        &self,
        t: &mut TotpConfig,
        clock: &dyn Clock,
        key: &DataKey,
        code: &str,
        allow_recovery: bool,
    ) -> DomainResult<()> {
        if looks_like_recovery(code) {
            if !allow_recovery {
                return Err(DomainError::rule("AU2", "use a code from your authenticator app"));
            }
            // AU6: single use.
            let normalized = code.trim().to_lowercase();
            let hit = t
                .recovery_codes
                .iter_mut()
                .find(|c| c.used_at.is_none() && verify_secret(&c.hash.0, normalized.as_bytes()));
            return match hit {
                Some(c) => {
                    c.used_at = Some(clock.now());
                    Ok(())
                }
                None => Err(wrong()),
            };
        }
        let secret = decrypt(key, &t.secret.0)?;
        let totp = totp(&secret, t.digits, t.period_secs, "x")?;
        let step = match_step(&totp, t.period_secs, code, now_secs(clock)).ok_or_else(wrong)?;
        t.check_step_unused(step)?;
        t.last_used_step = Some(step);
        Ok(())
    }

    fn new_recovery_codes(&self) -> (Vec<SecretString>, Vec<RecoveryCode>) {
        (0..RECOVERY_CODES)
            .map(|_| {
                let raw: [u8; 10] = random();
                let mut s = Zeroizing::new(String::with_capacity(11));
                for (i, b) in raw.iter().enumerate() {
                    if i == 5 {
                        s.push('-');
                    }
                    s.push(RECOVERY_ALPHABET[usize::from(b & 31)] as char);
                }
                let hash = hash_secret(self.params, s.as_bytes());
                (SecretString::from(s.to_string()), RecoveryCode { hash: Redacted(hash), used_at: None })
            })
            .unzip()
    }
}
