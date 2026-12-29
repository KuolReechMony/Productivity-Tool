//! Login, password change and two-factor (rules AU2–AU6).

use idazmahai_core::auth::{AuthConfig, KeyEscrow, RecoveryCode, Redacted, TotpConfig};
use idazmahai_core::meta::Meta;
use idazmahai_core::rules::{DomainError, DomainResult};
use idazmahai_core::time::Clock;
use idazmahai_core::types::NonEmptyString;
use secrecy::{ExposeSecret, SecretBox, SecretString};
use totp_rs::{Algorithm, TOTP};
use zeroize::Zeroizing;

use crate::{
    DataKey, KdfParams, ct_eq, decrypt, encrypt, hash_secret, make_escrow, open_escrow, random, unwrap_data_key,
    verify_secret, wrap_data_key,
};
use zeroize::Zeroize;

/// Issuer shown in authenticator apps.
const ISSUER: &str = "Idazmahai";
/// TOTP code length.
const TOTP_DIGITS: u8 = 6;
/// TOTP time step in seconds.
const TOTP_PERIOD: u8 = 30;
/// Recovery codes issued per enrolment (**AU6**).
const RECOVERY_CODES: usize = 10;
/// Base32 alphabet for recovery codes (no 0/1/8/9, which look like letters). 10 characters = 50 bits per code.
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

/// A TOTP (SHA-1, RFC 6238) generator for `secret`.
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

/// Unix seconds from the clock (TOTP time).
fn now_secs(clock: &dyn Clock) -> u64 {
    u64::try_from(clock.now().as_second()).unwrap_or(0)
}

/// Recovery codes are `xxxxx-xxxxx`; authenticator codes are digits only.
fn looks_like_recovery(code: &str) -> bool {
    code.trim().contains('-')
}

/// The one error for any wrong credential, so a caller can't tell which part was wrong.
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

/// The shortest password that can be chosen, in characters.
pub const MIN_PASSWORD_CHARS: usize = 8;

/// Checks a password being chosen (at setup, a change or a reset). Every method that sets a
/// password runs it; call it earlier to tell the user while they type.
pub fn check_new_password(new: &SecretString) -> DomainResult<()> {
    if new.expose_secret().chars().count() < MIN_PASSWORD_CHARS {
        return Err(DomainError::invalid("password", format!("use at least {MIN_PASSWORD_CHARS} characters")));
    }
    Ok(())
}

/// Checks a 24-word recovery key as it is typed, and returns how many words there are. Fails on a
/// word that isn't in the word list (the last one only once it is finished), on a 25th word, and
/// on 24 words that can't be a key.
pub fn check_recovery_key(phrase: &SecretString) -> DomainResult<usize> {
    let text = phrase.expose_secret();
    let words: Vec<&str> = text.split_whitespace().collect();
    let list = bip39::Language::English;
    for (i, w) in words.iter().enumerate() {
        let w = Zeroizing::new(w.to_lowercase());
        let typing = i + 1 == words.len() && words.len() < 24 && !text.ends_with(char::is_whitespace);
        let known = if typing { !list.words_by_prefix(&w).is_empty() } else { list.find_word(&w).is_some() };
        if !known {
            return Err(DomainError::invalid("recovery key", format!("word {} is not in the word list", i + 1)));
        }
    }
    match words.len() {
        24 => recovery_key_entropy(phrase)
            .map(|_| 24)
            .map_err(|_| DomainError::invalid("recovery key", "a word is wrong or out of place")),
        n if n > 24 => Err(DomainError::invalid("recovery key", "a recovery key has 24 words")),
        n => Ok(n),
    }
}

impl Vault {
    /// A vault with the production Argon2id cost ([`KdfParams::RECOMMENDED`]).
    pub fn new() -> Self {
        Self::default()
    }
    /// Custom cost. Production code uses [`Vault::new`]; tests use [`KdfParams::INSECURE_FOR_TESTS`].
    pub fn with_params(params: KdfParams) -> Self {
        Self { params }
    }

    /// First run: hashes the password, creates and wraps a new data key, and creates the recovery
    /// key (**AU8**), returned once as 24 words for the user to write down.
    pub fn setup(
        &self,
        clock: &dyn Clock,
        username: NonEmptyString,
        password: &SecretString,
    ) -> DomainResult<(AuthConfig, DataKey, SecretString)> {
        check_new_password(password)?;
        let pw = password.expose_secret().as_bytes();
        let phc = hash_secret(self.params, pw);
        let salt: [u8; 16] = random();
        let key = DataKey::generate(1);
        let wrapped = wrap_data_key(&phc, pw, &salt, &key)?;
        let (phrase, recovery_key) = self.new_recovery_key(&key)?;
        let meta = Meta::new(clock);
        let a = AuthConfig {
            recovery_key,
            recovery_key_created_at: meta.created_at,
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
        Ok((a, key, phrase))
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
        // First, so a refused new password doesn't use up a code or count as a failed login.
        check_new_password(new)?;
        // A recovery code may stand in for the authenticator code here.
        let key = self.attempt(auth, clock, |v, a| v.check_login(a, clock, old, code, true))?;
        self.set_password(auth, clock, new, &key)
    }

    /// **AU7**: forgotten password, reset with an unused recovery code. The code's escrow gives
    /// back the data key, so every secret stays readable. The code is used up (**AU6**).
    pub fn reset_password_with_recovery_code(
        &self,
        auth: &mut AuthConfig,
        clock: &dyn Clock,
        code: &str,
        new: &SecretString,
    ) -> DomainResult<DataKey> {
        // First, so a refused new password doesn't use up the code.
        check_new_password(new)?;
        let key = self.attempt(auth, clock, |_, a| {
            let normalized = Zeroizing::new(code.trim().to_lowercase());
            let t = a
                .totp
                .as_mut()
                .ok_or_else(|| DomainError::rule("AU7", "recovery codes exist only with two-factor on"))?;
            let hit = t
                .recovery_codes
                .iter_mut()
                .filter(|c| c.used_at.is_none())
                .find_map(|c| open_escrow(&c.escrow, normalized.as_bytes()).map(|k| (c, k)));
            match hit {
                Some((c, k)) => {
                    c.used_at = Some(clock.now());
                    Ok(k)
                }
                None => Err(DomainError::rule("AU7", "that recovery code isn't valid or was already used")),
            }
        })?;
        self.set_password(auth, clock, new, &key)?;
        Ok(key)
    }

    /// **AU7**: forgotten password, reset with the 24-word recovery key. Works with or without 2FA.
    pub fn reset_password_with_recovery_key(
        &self,
        auth: &mut AuthConfig,
        clock: &dyn Clock,
        phrase: &SecretString,
        new: &SecretString,
    ) -> DomainResult<DataKey> {
        check_new_password(new)?;
        let key = self.attempt(auth, clock, |_, a| {
            let entropy = recovery_key_entropy(phrase)?;
            open_escrow(&a.recovery_key, &entropy)
                .ok_or_else(|| DomainError::rule("AU7", "that recovery key doesn't match"))
        })?;
        self.set_password(auth, clock, new, &key)?;
        Ok(key)
    }

    /// **AU8**: replaces the recovery key (the old one stops working). Needs the password and,
    /// with 2FA on, an authenticator or recovery code. Returns the new 24 words once.
    pub fn regenerate_recovery_key(
        &self,
        auth: &mut AuthConfig,
        clock: &dyn Clock,
        password: &SecretString,
        code: Option<&str>,
    ) -> DomainResult<SecretString> {
        let key = self.attempt(auth, clock, |v, a| v.check_login(a, clock, password, code, true))?;
        let (phrase, escrow) = self.new_recovery_key(&key)?;
        auth.recovery_key = escrow;
        auth.recovery_key_created_at = clock.now();
        auth.meta.touch(clock);
        auth.validate(clock)?;
        Ok(phrase)
    }

    /// **AU4**: re-wraps the data key under the new password; secrets and escrows are untouched.
    fn set_password(
        &self,
        auth: &mut AuthConfig,
        clock: &dyn Clock,
        new: &SecretString,
        key: &DataKey,
    ) -> DomainResult<()> {
        check_new_password(new)?;
        let pw = new.expose_secret().as_bytes();
        let phc = hash_secret(self.params, pw);
        let salt: [u8; 16] = random();
        auth.wrapped_data_key = Redacted(wrap_data_key(&phc, pw, &salt, key)?);
        auth.password_hash = Redacted(phc);
        auth.kek_salt = Redacted(salt);
        auth.password_changed_at = clock.now();
        auth.meta.touch(clock);
        auth.validate(clock)
    }

    /// A fresh 24-word (256-bit) BIP-39 recovery key and its escrow of the data key (**AU8**).
    fn new_recovery_key(&self, key: &DataKey) -> DomainResult<(SecretString, KeyEscrow)> {
        let mut entropy: [u8; 32] = random();
        let m =
            bip39::Mnemonic::from_entropy(&entropy).map_err(|e| DomainError::invalid("recovery key", e.to_string()))?;
        let escrow = make_escrow(self.params, &entropy, key);
        entropy.zeroize();
        Ok((SecretString::from(m.to_string()), escrow?))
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
        enrollment: &TotpEnrollment,
        code: &str,
    ) -> DomainResult<Vec<SecretString>> {
        auth.meta.ensure_active()?;
        let secret = enrollment.secret.expose_secret();
        let t = totp(secret, TOTP_DIGITS, TOTP_PERIOD, auth.username.as_str())?;
        let step = match_step(&t, TOTP_PERIOD, code, now_secs(clock))
            .ok_or_else(|| DomainError::rule("AU5", "that code isn't right; check the time on your phone"))?;
        let (codes, hashes) = self.new_recovery_codes(key)?;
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

    /// New recovery codes (**AU8**): only while logged in (`key`), with an authenticator code.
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
        let (codes, hashes) = self.new_recovery_codes(key)?;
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

    /// Checks a second-factor code: a recovery code (if allowed; marked used, **AU6**) or a TOTP code within ±1 step that is newer than the last one used (**AU2**).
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
                .find(|c| c.used_at.is_none() && verify_secret(&c.escrow.hash.0, normalized.as_bytes()));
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

    /// 10 codes, each escrowing the data key (**AU6**, **AU7**).
    fn new_recovery_codes(&self, key: &DataKey) -> DomainResult<(Vec<SecretString>, Vec<RecoveryCode>)> {
        let mut codes = Vec::with_capacity(RECOVERY_CODES);
        let mut stored = Vec::with_capacity(RECOVERY_CODES);
        for _ in 0..RECOVERY_CODES {
            let raw: [u8; 10] = random();
            let mut s = Zeroizing::new(String::with_capacity(11));
            for (i, b) in raw.iter().enumerate() {
                if i == 5 {
                    s.push('-');
                }
                s.push(RECOVERY_ALPHABET[usize::from(b & 31)] as char);
            }
            stored.push(RecoveryCode { escrow: make_escrow(self.params, s.as_bytes(), key)?, used_at: None });
            codes.push(SecretString::from(s.to_string()));
        }
        Ok((codes, stored))
    }
}

/// The 32 bytes behind a 24-word recovery key (case and spacing are ignored).
fn recovery_key_entropy(phrase: &SecretString) -> DomainResult<Zeroizing<Vec<u8>>> {
    let words: Vec<&str> = phrase.expose_secret().split_whitespace().collect();
    let normalized = Zeroizing::new(words.join(" ").to_lowercase());
    let m = bip39::Mnemonic::parse_normalized(&normalized)
        .map_err(|_| DomainError::rule("AU7", "that recovery key doesn't match"))?;
    Ok(Zeroizing::new(m.to_entropy()))
}
