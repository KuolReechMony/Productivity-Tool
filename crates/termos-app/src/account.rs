//! First-run setup, unlock and password recovery, with the guarantee the vault API can't give on
//! its own (P-01): every attempt saves the account record before returning, **success or
//! failure**, so the lockout counter (**AU3**), used TOTP steps (**AU2**) and used recovery codes
//! (**AU6**) are never lost.

use anyhow::{Context, Result, bail};
use secrecy::SecretString;
use termos_core::Clock;
use termos_core::auth::AuthConfig;
use termos_core::rules::DomainResult;
use termos_core::tasks::TzName;
use termos_core::types::{Availability, NonEmptyString};
use termos_store::Store;
use termos_store::auth::load_auth;
use termos_vault::{DataKey, Vault};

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

    /// Whether two-factor is on (the login screen then asks for a code).
    pub async fn needs_code(&self) -> Result<bool> {
        Ok(self.load().await?.is_some_and(|a| a.totp.is_some()))
    }
}
