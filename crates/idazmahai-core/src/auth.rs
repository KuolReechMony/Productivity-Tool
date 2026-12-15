//! Account & authentication record (core spec §13.1). Crypto lives in `idazmahai-vault`;
//! this module holds the stored record and the rules that need no crypto (AU1, AU3, AU2 step reuse, AU6).
//!
//! Ways in: password (+ authenticator code or recovery code when 2FA is on). Ways back in after a
//! forgotten password (**AU7**): an unused recovery code, or the recovery key.
//!
//! Every field derived from a secret (password hash, salts, wrapped keys, TOTP secret, recovery
//! hashes) is wrapped in [`Redacted`]: it prints as `<redacted>` and serialises to a constant, so it
//! can never reach a log line or the change log.

use std::fmt;

use serde::{Serialize, Serializer};

use crate::impl_record;
use crate::meta::Meta;
use crate::rules::{Checks, DomainError, DomainResult};
use crate::time::{Clock, SpanVal, Timestamp};
use crate::types::NonEmptyString;

/// Holds secret-derived bytes. Never printed or serialised.
#[derive(Clone, PartialEq, Eq)]
pub struct Redacted<T>(pub T);

impl<T> fmt::Debug for Redacted<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}
impl<T> Serialize for Redacted<T> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str("<redacted>")
    }
}

/// A value encrypted with XChaCha20-Poly1305 (spec §11.2).
#[derive(Clone, PartialEq, Eq)]
pub struct EncryptedSecret {
    /// The encrypted bytes (with the Poly1305 tag).
    pub ciphertext: Vec<u8>,
    /// Random 192-bit nonce; never reused with the same key.
    pub nonce: [u8; 24],
    /// Which data key encrypted it (for a KEK-wrapped data key: the data key's own version).
    pub key_version: u16,
}
impl fmt::Debug for EncryptedSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "EncryptedSecret(v{}, <redacted>)", self.key_version)
    }
}

/// A copy of the data key wrapped under a recovery secret (**AU7**), so a forgotten password can
/// be reset without losing any encrypted secret. `hash` is an Argon2id PHC string of the recovery
/// secret: it identifies the matching code and carries the cost used to derive the wrapping key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KeyEscrow {
    /// Argon2id PHC string of the recovery secret.
    pub hash: Redacted<String>,
    /// Salt for deriving the wrapping key from the recovery secret.
    pub salt: Redacted<[u8; 16]>,
    /// The data key, encrypted with the key derived from the recovery secret.
    pub wrapped: Redacted<EncryptedSecret>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
/// One single-use recovery code (**AU6**).
pub struct RecoveryCode {
    /// The data-key escrow for this code (also lets it reset a forgotten password, **AU7**).
    pub escrow: KeyEscrow,
    /// When the code was used; a used code is never accepted again.
    pub used_at: Option<Timestamp>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
/// Two-factor (TOTP, RFC 6238) settings, present while 2FA is enabled.
pub struct TotpConfig {
    /// The TOTP shared secret, encrypted with the data key.
    pub secret: Redacted<EncryptedSecret>,
    /// Code length (normally 6).
    pub digits: u8,
    /// Time step in seconds (normally 30).
    pub period_secs: u8,
    /// The recovery codes issued with this enrolment.
    pub recovery_codes: Vec<RecoveryCode>,
    /// When 2FA was turned on.
    pub enabled_at: Timestamp,
    /// Highest TOTP time step accepted so far; codes at or below it are rejected (**AU2**).
    pub last_used_step: Option<u64>,
}

impl TotpConfig {
    /// **AU2**: a code whose step `<= last_used_step` is rejected (no reuse of a seen code).
    pub fn check_step_unused(&self, step: u64) -> DomainResult<()> {
        if self.last_used_step.is_some_and(|l| step <= l) {
            return Err(DomainError::rule("AU2", "this code was already used"));
        }
        Ok(())
    }
    /// Unused recovery codes.
    pub fn remaining_recovery_codes(&self) -> usize {
        self.recovery_codes.iter().filter(|c| c.used_at.is_none()).count()
    }
    /// **AU6**: the UI warns when 3 or fewer codes remain.
    pub fn recovery_codes_low(&self) -> bool {
        self.remaining_recovery_codes() <= 3
    }
}

/// Number of consecutive failures before the first lockout (**AU3**).
pub const LOCKOUT_AFTER: u16 = 5;
/// First lockout length (**AU3**); doubles with each further failure.
const LOCKOUT_FIRST_SECS: i64 = 30;
/// Longest lockout (**AU3**).
const LOCKOUT_MAX_SECS: i64 = 15 * 60;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
/// The singleton account record (core spec §13.1). Holds no plaintext secret: only hashes, salts and wrapped keys, all [`Redacted`]. It implements `Serialize` (for the change log) but not `Deserialize`, because redacted fields serialise to a constant; the store reads it column by column.
pub struct AuthConfig {
    /// Record header.
    pub meta: Meta,
    /// Login name.
    pub username: NonEmptyString,
    /// Argon2id PHC string; its parameters are also used to derive the KEK.
    pub password_hash: Redacted<String>,
    /// Salt for deriving the KEK from the password.
    pub kek_salt: Redacted<[u8; 16]>,
    /// The data key, wrapped (encrypted) with the KEK.
    pub wrapped_data_key: Redacted<EncryptedSecret>,
    /// 2FA settings; `None` while 2FA is off.
    pub totp: Option<TotpConfig>,
    /// Consecutive failed login attempts (**AU3**).
    pub failed_attempts: u16,
    /// No login attempt is accepted before this instant (**AU3**).
    pub locked_until: Option<Timestamp>,
    /// When the password was last set.
    pub password_changed_at: Timestamp,
    /// Idle time after which the app locks; `None` = never.
    pub auto_lock_after: Option<SpanVal>,
    /// **AU8**: the 24-word recovery key's escrow of the data key.
    pub recovery_key: KeyEscrow,
    /// When the current recovery key was created.
    pub recovery_key_created_at: Timestamp,
}
impl_record!(AuthConfig, "AuthConfig");

impl AuthConfig {
    /// **AU1** (part): the record can't be archived or trashed. The store enforces "exactly one".
    pub fn validate(&self, clock: &dyn Clock) -> DomainResult<()> {
        let mut c = Checks::new();
        c.extend(self.meta.validate(clock.now()));
        c.require(self.meta.is_active(), "AU1", || "the account can't be archived or trashed".into());
        c.require(self.password_hash.0.starts_with("$argon2id$"), "AU2", || "password hash must be Argon2id".into());
        c.finish()
    }

    /// **AU3**: rejects any attempt while locked out.
    pub fn ensure_not_locked(&self, now: Timestamp) -> DomainResult<()> {
        match self.locked_until {
            Some(t) if t > now => Err(DomainError::rule("AU3", format!("locked until {t}"))),
            _ => Ok(()),
        }
    }

    /// **AU3**: after 5 consecutive failures lock for 30 s, doubling per further failure, up to 15 min.
    pub fn record_failure(&mut self, clock: &dyn Clock) {
        self.failed_attempts = self.failed_attempts.saturating_add(1);
        if self.failed_attempts >= LOCKOUT_AFTER {
            let extra = u32::from(self.failed_attempts - LOCKOUT_AFTER).min(16);
            let secs = (LOCKOUT_FIRST_SECS << extra).min(LOCKOUT_MAX_SECS);
            self.locked_until = Some(clock.now() + crate::time::SignedDuration::from_secs(secs));
        }
        self.meta.touch(clock);
    }

    /// **AU3**: success resets the counter.
    pub fn record_success(&mut self, clock: &dyn Clock) {
        if self.failed_attempts != 0 || self.locked_until.is_some() {
            self.failed_attempts = 0;
            self.locked_until = None;
            self.meta.touch(clock);
        }
    }

    /// Sets or clears the auto-lock delay.
    pub fn set_auto_lock(&mut self, clock: &dyn Clock, after: Option<SpanVal>) -> DomainResult<()> {
        self.meta.ensure_active()?;
        self.auto_lock_after = after;
        self.meta.touch(clock);
        self.validate(clock)
    }
}
