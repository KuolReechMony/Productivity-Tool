//! First-run setup, unlock and password recovery, with the guarantee the vault API can't give on
//! its own (P-01): every attempt saves the account record before returning, **success or
//! failure**, so the lockout counter (**AU3**), used TOTP steps (**AU2**) and used recovery codes
//! (**AU6**) are never lost.

use anyhow::{Context, Result, bail};
use idazmahai_core::Clock;
use idazmahai_core::auth::AuthConfig;
use idazmahai_core::rules::DomainResult;
use idazmahai_core::tasks::TzName;
use idazmahai_core::types::{Availability, NonEmptyString};
use idazmahai_store::Store;
use idazmahai_store::auth::load_auth;
use idazmahai_vault::{DataKey, TotpEnrollment, Vault};
use secrecy::SecretString;

/// Default active hours written at first run (editable later).
pub const DEFAULT_ACTIVE_HOURS: &str = "Mo-Fr 09:00-17:00";

/// Login and setup against one store.
pub struct Account<'a> {
    store: &'a Store,
    vault: Vault,
}

impl<'a> Account<'a> {
    /// Uses `vault` for hashing (production: [`Vault::new`]).
    pub fn new(store: &'a Store, vault: Vault) -> Self {
        Self { store, vault }
    }

    /// The stored account, if setup has happened.
    pub async fn load(&self) -> Result<Option<AuthConfig>> {
        let mut r = self.store.read().await?;
        Ok(load_auth(&mut r).await?)
    }

    /// First run: creates the account, the user settings and the default modes in one
    /// transaction. Returns the 24-word recovery key (show it once) and the data key.
    pub async fn setup(&self, username: &str, password: &SecretString) -> Result<(SecretString, DataKey)> {
        if self.load().await?.is_some() {
            bail!("the account already exists");
        }
        let clock = self.store.clock();
        let name = NonEmptyString::parse(username.trim()).context("the username can't be empty")?;
        let (auth, key, phrase) = self.vault.setup(clock, name, password)?;
        let mut tx = self.store.write().await?;
        tx.create_auth(&auth).await?;
        let tz = TzName::from_tz(&clock.tz());
        tx.bootstrap(tz, Availability::parse(DEFAULT_ACTIVE_HOURS)?).await?;
        tx.commit().await?;
        Ok((phrase, key))
    }

    /// Runs one vault operation on the stored record and **always** saves the result.
    async fn attempt<T>(
        &self,
        action: &str,
        f: impl FnOnce(&Vault, &mut AuthConfig, &dyn Clock) -> DomainResult<T>,
    ) -> Result<DomainResult<T>> {
        let mut tx = self.store.write().await?;
        let before = load_auth(tx.conn()).await?.context("no account yet: run setup first")?;
        let mut after = before.clone();
        let result = f(&self.vault, &mut after, self.store.clock());
        if after != before {
            let action = if result.is_ok() { action.to_string() } else { format!("{action}_failed") };
            tx.save_auth(&action, &before, &after).await?;
        }
        tx.commit().await?;
        Ok(result)
    }

    /// `unlock` (**AU2**, **AU3**). The outer `Result` is a storage error; the inner one is the
    /// login outcome (wrong password, locked out, …).
    pub async fn unlock(&self, password: &SecretString, code: Option<&str>) -> Result<DomainResult<DataKey>> {
        self.attempt("unlock", |v, a, c| v.unlock(a, c, password, code)).await
    }

    /// Forgotten password, with an unused recovery code (**AU7**).
    pub async fn reset_with_recovery_code(&self, code: &str, new: &SecretString) -> Result<DomainResult<DataKey>> {
        self.attempt("reset_password", |v, a, c| v.reset_password_with_recovery_code(a, c, code, new)).await
    }

    /// Forgotten password, with the 24-word recovery key (**AU7**).
    pub async fn reset_with_recovery_key(
        &self,
        phrase: &SecretString,
        new: &SecretString,
    ) -> Result<DomainResult<DataKey>> {
        self.attempt("reset_password", |v, a, c| v.reset_password_with_recovery_key(a, c, phrase, new)).await
    }

    /// Changes the password (**AU4**).
    pub async fn change_password(
        &self,
        old: &SecretString,
        new: &SecretString,
        code: Option<&str>,
    ) -> Result<DomainResult<()>> {
        self.attempt("change_password", |v, a, c| v.change_password(a, c, old, new, code)).await
    }

    /// Starts two-factor enrolment: a new secret, as an `otpauth://` URI (for the QR code) and
    /// base32. Nothing is stored until [`Account::confirm_totp`] succeeds (**AU5**).
    pub async fn begin_totp(&self, key: &DataKey) -> Result<DomainResult<TotpEnrollment>> {
        let auth = self.load().await?.context("no account yet")?;
        Ok(self.vault.begin_totp_enrollment(&auth, key))
    }

    /// Finishes enrolment with one code from the authenticator; returns the recovery codes
    /// (shown once).
    pub async fn confirm_totp(
        &self,
        key: &DataKey,
        enrollment: TotpEnrollment,
        code: &str,
    ) -> Result<DomainResult<Vec<SecretString>>> {
        self.attempt("enable_totp", |v, a, c| v.confirm_totp(a, c, key, enrollment, code)).await
    }

    /// Turns two-factor off (password and a current code).
    pub async fn disable_totp(&self, password: &SecretString, code: &str) -> Result<DomainResult<()>> {
        self.attempt("disable_totp", |v, a, c| v.disable_totp(a, c, password, code)).await
    }

    /// New recovery codes; needs a logged-in session (the data key) and an authenticator code.
    pub async fn new_recovery_codes(&self, key: &DataKey, code: &str) -> Result<DomainResult<Vec<SecretString>>> {
        self.attempt("regenerate_recovery_codes", |v, a, c| v.regenerate_recovery_codes(a, c, key, code)).await
    }

    /// A new 24-word recovery key (the old one stops working).
    pub async fn new_recovery_key(
        &self,
        password: &SecretString,
        code: Option<&str>,
    ) -> Result<DomainResult<SecretString>> {
        self.attempt("regenerate_recovery_key", |v, a, c| v.regenerate_recovery_key(a, c, password, code)).await
    }

    /// Whether two-factor is on (the login screen then asks for a code).
    pub async fn needs_code(&self) -> Result<bool> {
        Ok(self.load().await?.is_some_and(|a| a.totp.is_some()))
    }
}
