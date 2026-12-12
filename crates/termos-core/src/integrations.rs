//! Integrations & credentials (core spec §11): external services, their encrypted credentials,
//! the API usage log and the fetch scheduler. Crypto is done by `termos-vault`; this module only
//! sees [`EncryptedSecret`]s and fingerprints.

use std::marker::PhantomData;

use serde::{Deserialize, Serialize};
use url::Url;

use crate::auth::{EncryptedSecret, Redacted};
use crate::ids::{Id, Ref};
use crate::meta::{Meta, edit_record};
use crate::rules::{Checks, DomainError, DomainResult};
use crate::settings::Module;
use crate::time::{Clock, SignedDuration, SpanVal, Time, Timestamp, Tz};
use crate::types::{Markdown, Money, NonEmptyString};
use crate::{impl_record, str_enum};

str_enum! {
    pub enum Provider {
        BigBallsData, OpenMeteo, ImdbUnofficial, GitHub, X, Cloudflare, Email, Gmail,
        GoogleCalendar, MicrosoftCalendar, CalDav, Custom
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum AuthScheme {
    None,
    ApiKeyHeader { header: NonEmptyString },
    Bearer,
    Basic,
    OAuth2,
    AwsSigV4,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Quota {
    pub per_day: Option<u32>,
    pub per_minute: Option<u32>,
    pub plan: Option<NonEmptyString>,
    pub monthly_cost: Option<Money>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Integration {
    pub meta: Meta,
    pub provider: Provider,
    pub name: NonEmptyString,
    pub base_url: Url,
    pub auth: AuthScheme,
    /// A disabled integration never makes calls. Changed through the store (**IG2**).
    pub enabled: bool,
    pub quota: Option<Quota>,
    pub notes: Option<Markdown>,
}
impl_record!(Integration, "Integration");

impl Integration {
    pub fn try_new(
        clock: &dyn Clock,
        provider: Provider,
        name: NonEmptyString,
        base_url: Url,
        auth: AuthScheme,
    ) -> DomainResult<Self> {
        let v =
            Self { meta: Meta::new(clock), provider, name, base_url, auth, enabled: false, quota: None, notes: None };
        v.validate(clock)?;
        Ok(v)
    }
    pub fn validate(&self, clock: &dyn Clock) -> DomainResult<()> {
        let mut c = Checks::new();
        c.extend(self.meta.validate(clock.now()));
        c.require(matches!(self.base_url.scheme(), "https" | "http"), "IG1", || "the base URL must be http(s)".into());
        c.finish()
    }
    fn edit(self, clock: &dyn Clock, f: impl FnOnce(&mut Self) -> DomainResult<()>) -> DomainResult<Self> {
        edit_record(self, clock, Self::validate, f)
    }
    pub fn try_update(
        self,
        clock: &dyn Clock,
        name: NonEmptyString,
        base_url: Url,
        quota: Option<Quota>,
        notes: Option<Markdown>,
    ) -> DomainResult<Self> {
        self.edit(clock, |v| {
            v.name = name;
            v.base_url = base_url;
            v.quota = quota;
            v.notes = notes;
            Ok(())
        })
    }
    /// **IG2**: an integration with auth needs a usable credential before it can be enabled.
    pub fn try_enable(self, clock: &dyn Clock, has_usable_credential: bool) -> DomainResult<Self> {
        if self.auth != AuthScheme::None && !has_usable_credential {
            return Err(DomainError::rule("IG2", "add an active credential before enabling this integration"));
        }
        self.edit(clock, |v| {
            v.enabled = true;
            Ok(())
        })
    }
    pub fn try_disable(self, clock: &dyn Clock) -> DomainResult<Self> {
        self.edit(clock, |v| {
            v.enabled = false;
            Ok(())
        })
    }
    /// **IG3**: may a call be made now?
    pub fn check_call(
        &self,
        credential: Option<&CredentialData>,
        now: Timestamp,
        limiter_allows: bool,
    ) -> DomainResult<()> {
        let mut c = Checks::new();
        c.require(self.enabled && self.meta.is_live(), "IG3", || format!("{} is disabled", self.name.as_str()));
        if self.auth != AuthScheme::None {
            let ok = credential.is_some_and(|cr| {
                cr.integration_id.id == self.meta.id
                    && cr.effective_status(now) == CredentialStatus::Active
                    && cr.meta.is_live()
            });
            c.require(ok, "IG3", || "no usable credential".into());
        }
        c.require(limiter_allows, "IG3", || "rate limit reached".into());
        c.finish()
    }
}

// ───────────────────────────── Credential ─────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostPort {
    pub host: NonEmptyString,
    pub port: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum CredentialKind {
    ApiKey,
    BearerToken,
    Basic { username: NonEmptyString },
    MailServer { imap: HostPort, smtp: HostPort, username: NonEmptyString },
    OAuth2 { client_id: NonEmptyString, scopes: Vec<NonEmptyString>, access_expires_at: Option<Timestamp> },
    AwsKeys { access_key_id: NonEmptyString, region: NonEmptyString },
}

impl CredentialKind {
    /// **CD2**.
    pub fn fits(&self, auth: &AuthScheme) -> bool {
        matches!(
            (self, auth),
            (Self::ApiKey, AuthScheme::ApiKeyHeader { .. })
                | (Self::BearerToken, AuthScheme::Bearer)
                | (Self::Basic { .. } | Self::MailServer { .. }, AuthScheme::Basic)
                | (Self::OAuth2 { .. }, AuthScheme::OAuth2)
                | (Self::AwsKeys { .. }, AuthScheme::AwsSigV4)
        )
    }
}

// Stored statuses are Active and Revoked; `Expired` is derived (`CredentialData::effective_status`).
str_enum! { pub enum CredentialStatus { Active, Expired, Revoked } }

/// A secret already encrypted by the vault, with its fingerprint (last 4 characters).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SealedSecret {
    pub secret: EncryptedSecret,
    pub fingerprint: NonEmptyString,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CredentialData {
    pub meta: Meta,
    pub integration_id: Ref<Integration>,
    pub label: NonEmptyString,
    pub kind: CredentialKind,
    /// **CD4**: serialises as a constant, so the change log never sees it.
    pub secret: Redacted<EncryptedSecret>,
    pub fingerprint: NonEmptyString,
    pub status: CredentialStatus,
    /// **CD3**: the one Active credential calls use by default.
    pub is_default: bool,
    pub expires_at: Option<Timestamp>,
    pub rotated_at: Option<Timestamp>,
    pub revoked_at: Option<Timestamp>,
    pub last_used_at: Option<Timestamp>,
    pub last_verified_at: Option<Timestamp>,
}
impl_record!(CredentialData, "Credential");

impl CredentialData {
    /// **CD1**; fingerprint at most 8 characters.
    pub fn validate(&self, now: Timestamp) -> DomainResult<()> {
        let mut c = Checks::new();
        c.extend(self.meta.validate(now));
        c.require(self.revoked_at.is_some() == (self.status == CredentialStatus::Revoked), "CD1", || {
            "revoked_at is set exactly when Revoked".into()
        });
        c.require(self.status != CredentialStatus::Expired, "CD1", || "Expired is derived, not stored".into());
        c.require(!self.is_default || self.status == CredentialStatus::Active, "CD3", || {
            "only an active credential can be the default".into()
        });
        c.require(self.fingerprint.as_str().chars().count() <= 8, "CD4", || {
            "a fingerprint is at most 8 characters".into()
        });
        c.finish()
    }
    /// **CD2** against the owning integration.
    pub fn check_fits(&self, integration: &Integration) -> DomainResult<()> {
        if integration.meta.id != self.integration_id.id {
            return Err(DomainError::invalid("integration", "credential belongs to another integration"));
        }
        if !self.kind.fits(&integration.auth) {
            return Err(DomainError::rule(
                "CD2",
                "this kind of credential doesn't match the integration's auth scheme",
            ));
        }
        Ok(())
    }
    /// Derived: Active with `expires_at <= now` shows as Expired until rotated.
    pub fn effective_status(&self, now: Timestamp) -> CredentialStatus {
        match self.status {
            CredentialStatus::Active if self.expires_at.is_some_and(|e| e <= now) => CredentialStatus::Expired,
            s => s,
        }
    }
}

pub trait CredentialState {}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActiveCredential;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RevokedCredential;
impl CredentialState for ActiveCredential {}
impl CredentialState for RevokedCredential {}

/// A credential in state `S`. A revoked credential can't be rotated:
/// ```compile_fail
/// # use termos_core::integrations::*;
/// fn f(c: Credential<RevokedCredential>, clock: &dyn termos_core::time::Clock, s: SealedSecret) {
///     let _ = c.try_rotate(clock, s);
/// }
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct Credential<S: CredentialState> {
    data: CredentialData,
    _s: PhantomData<S>,
}

impl<S: CredentialState> Credential<S> {
    fn wrap(data: CredentialData) -> Self {
        Self { data, _s: PhantomData }
    }
    pub fn data(&self) -> &CredentialData {
        &self.data
    }
    pub fn into_data(self) -> CredentialData {
        self.data
    }
    fn edit<T: CredentialState>(
        self,
        clock: &dyn Clock,
        f: impl FnOnce(&mut CredentialData),
    ) -> DomainResult<Credential<T>> {
        self.data.meta.ensure_active()?;
        let mut d = self.data;
        f(&mut d);
        d.meta.touch(clock);
        d.validate(clock.now())?;
        Ok(Credential::wrap(d))
    }
}

impl Credential<ActiveCredential> {
    pub fn try_new(
        clock: &dyn Clock,
        integration: &Integration,
        label: NonEmptyString,
        kind: CredentialKind,
        sealed: SealedSecret,
        expires_at: Option<Timestamp>,
    ) -> DomainResult<Self> {
        integration.meta.ensure_active()?;
        let d = CredentialData {
            meta: Meta::new(clock),
            integration_id: Ref::new(integration.meta.id),
            label,
            kind,
            secret: Redacted(sealed.secret),
            fingerprint: sealed.fingerprint,
            status: CredentialStatus::Active,
            is_default: false,
            expires_at,
            rotated_at: None,
            revoked_at: None,
            last_used_at: None,
            last_verified_at: None,
        };
        d.validate(clock.now())?;
        d.check_fits(integration)?;
        Ok(Self::wrap(d))
    }
    /// `rotate(new_secret)`: Active or Expired → Active.
    pub fn try_rotate(self, clock: &dyn Clock, sealed: SealedSecret) -> DomainResult<Self> {
        let now = clock.now();
        self.edit(clock, |d| {
            d.secret = Redacted(sealed.secret);
            d.fingerprint = sealed.fingerprint;
            d.rotated_at = Some(now);
            d.expires_at = None;
        })
    }
    pub fn try_set_expiry(self, clock: &dyn Clock, expires_at: Option<Timestamp>) -> DomainResult<Self> {
        self.edit(clock, |d| d.expires_at = expires_at)
    }
    /// The store makes sure only one is the default (**CD3**).
    pub fn try_set_default(self, clock: &dyn Clock, is_default: bool) -> DomainResult<Self> {
        self.edit(clock, |d| d.is_default = is_default)
    }
    pub fn try_revoke(self, clock: &dyn Clock) -> DomainResult<Credential<RevokedCredential>> {
        let now = clock.now();
        self.edit(clock, |d| {
            d.status = CredentialStatus::Revoked;
            d.revoked_at = Some(now);
            d.is_default = false;
        })
    }
    /// Result of `test()`: a successful cheap call.
    pub fn try_mark_verified(self, clock: &dyn Clock) -> DomainResult<Self> {
        let now = clock.now();
        self.edit(clock, |d| d.last_verified_at = Some(now))
    }
    pub fn try_mark_used(self, clock: &dyn Clock) -> DomainResult<Self> {
        let now = clock.now();
        self.edit(clock, |d| d.last_used_at = Some(now))
    }
    /// OAuth2 `refresh()`: new access expiry (the refresh token itself is rotated with `try_rotate`).
    pub fn try_refreshed(self, clock: &dyn Clock, access_expires_at: Timestamp) -> DomainResult<Self> {
        if !matches!(self.data.kind, CredentialKind::OAuth2 { .. }) {
            return Err(DomainError::wrong_state("not OAuth2", "refresh"));
        }
        self.edit(clock, |d| {
            if let CredentialKind::OAuth2 { access_expires_at: a, .. } = &mut d.kind {
                *a = Some(access_expires_at);
            }
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum AnyCredential {
    Active(Credential<ActiveCredential>),
    Revoked(Credential<RevokedCredential>),
}

impl AnyCredential {
    pub fn from_data(d: CredentialData) -> Self {
        match d.status {
            CredentialStatus::Revoked => Self::Revoked(Credential::wrap(d)),
            _ => Self::Active(Credential::wrap(d)),
        }
    }
    pub fn data(&self) -> &CredentialData {
        match self {
            Self::Active(c) => c.data(),
            Self::Revoked(c) => c.data(),
        }
    }
}

// ───────────────────────────── ApiCall ─────────────────────────────

/// One outgoing request (append-only, **AC1**). Bodies are never stored (**AC2**).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiCall {
    pub id: Id,
    pub at: Timestamp,
    pub integration_id: Ref<Integration>,
    pub credential_id: Option<Ref<CredentialData>>,
    pub job: NonEmptyString,
    pub method: NonEmptyString,
    /// Path template, e.g. `/v1/matches/live`: no query string, no secrets.
    pub endpoint: NonEmptyString,
    pub status: Option<u16>,
    pub latency_ms: u32,
    pub response_bytes: u32,
    pub records_changed: u32,
    pub rate_remaining: Option<u32>,
    pub error: Option<NonEmptyString>,
}

impl ApiCall {
    /// **AC2**: the endpoint is a path template only.
    pub fn validate(&self) -> DomainResult<()> {
        let e = self.endpoint.as_str();
        let mut c = Checks::new();
        c.require(e.starts_with('/') && !e.contains(['?', '#']), "AC2", || {
            "log the path template only (no query string or fragment)".into()
        });
        c.require(!e.contains("://") && !e.contains('@'), "AC2", || {
            "the endpoint must not contain a host or credentials".into()
        });
        c.finish()
    }
    pub fn is_error(&self) -> bool {
        self.status.is_none_or(|s| s >= 400)
    }
}

/// Where an externally fetched record came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceRef {
    pub integration_id: Ref<Integration>,
    pub external_id: NonEmptyString,
    pub api_call_id: Id,
    pub fetched_at: Timestamp,
}

/// Local token bucket enforcing `Quota::per_minute` (refills continuously).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TokenBucket {
    pub capacity: f64,
    pub tokens: f64,
    pub refilled_at: Timestamp,
}

impl TokenBucket {
    pub fn per_minute(n: u32, now: Timestamp) -> Self {
        Self { capacity: f64::from(n), tokens: f64::from(n), refilled_at: now }
    }
    /// Takes one token if available.
    pub fn try_take(&mut self, now: Timestamp) -> bool {
        let secs = now.duration_since(self.refilled_at).as_secs_f64().max(0.0);
        self.tokens = (self.tokens + secs * self.capacity / 60.0).min(self.capacity);
        self.refilled_at = now;
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }
}

/// Exponential backoff after errors: 1, 2, 4 … minutes, capped at 30 minutes.
pub fn backoff(consecutive_failures: u16) -> SignedDuration {
    if consecutive_failures == 0 {
        return SignedDuration::ZERO;
    }
    let mins = 1i64 << u32::from(consecutive_failures - 1).min(5);
    SignedDuration::from_mins(mins.min(30))
}

// ───────────────────────────── FetchJob ─────────────────────────────

str_enum! { pub enum JobAnchor { MatchKickoff, FilmRelease } }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum JobTrigger {
    Every {
        every: SpanVal,
    },
    Daily {
        at: Time,
    },
    /// Around anchor times (e.g. kickoffs): from `anchor + offset`, every `repeat`, until `anchor + until`.
    Relative {
        to: JobAnchor,
        offset: SpanVal,
        repeat: Option<SpanVal>,
        until: SpanVal,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FetchJob {
    pub meta: Meta,
    /// Matches `ApiCall.job`.
    pub name: NonEmptyString,
    pub integration_id: Ref<Integration>,
    /// The module the job feeds (paused with it, **MD5**).
    pub module: Module,
    pub trigger: JobTrigger,
    pub enabled: bool,
    pub next_run_at: Option<Timestamp>,
    pub last_run_at: Option<Timestamp>,
    pub last_outcome: Option<NonEmptyString>,
    pub consecutive_failures: u16,
}
impl_record!(FetchJob, "FetchJob");

impl FetchJob {
    pub fn try_new(
        clock: &dyn Clock,
        name: NonEmptyString,
        integration: &Integration,
        module: Module,
        trigger: JobTrigger,
    ) -> DomainResult<Self> {
        integration.meta.ensure_active()?;
        let mut v = Self {
            meta: Meta::new(clock),
            name,
            integration_id: Ref::new(integration.meta.id),
            module,
            trigger,
            enabled: true,
            next_run_at: None,
            last_run_at: None,
            last_outcome: None,
            consecutive_failures: 0,
        };
        v.next_run_at = v.next_after(clock.now(), &clock.tz(), &[]);
        v.validate(clock)?;
        Ok(v)
    }
    pub fn validate(&self, clock: &dyn Clock) -> DomainResult<()> {
        let mut c = Checks::new();
        c.extend(self.meta.validate(clock.now()));
        if let JobTrigger::Every { every } = &self.trigger {
            c.require(every.0.is_positive(), "IG3", || "a job interval must be positive".into());
        }
        c.finish()
    }

    /// The next run strictly after `after`. `anchors` are the anchor instants for Relative jobs.
    pub fn next_after(&self, after: Timestamp, tz: &Tz, anchors: &[Timestamp]) -> Option<Timestamp> {
        match &self.trigger {
            JobTrigger::Every { every } => after.to_zoned(tz.clone()).checked_add(every.0).ok().map(|z| z.timestamp()),
            JobTrigger::Daily { at } => {
                let z = after.to_zoned(tz.clone());
                let today = z.date().to_datetime(*at).to_zoned(tz.clone()).ok()?;
                let t = if today.timestamp() > after {
                    today
                } else {
                    today.checked_add(jiff::Span::new().days(1)).ok()?
                };
                Some(t.timestamp())
            }
            JobTrigger::Relative { offset, repeat, until, .. } => {
                let mut best: Option<Timestamp> = None;
                for a in anchors {
                    let az = a.to_zoned(tz.clone());
                    let (Ok(start), Ok(end)) = (az.checked_add(offset.0), az.checked_add(until.0)) else { continue };
                    let mut t = start;
                    loop {
                        if t.timestamp() > after && t.timestamp() <= end.timestamp() {
                            best = Some(best.map_or(t.timestamp(), |b: Timestamp| b.min(t.timestamp())));
                            break;
                        }
                        match repeat {
                            Some(r) if t.timestamp() <= end.timestamp() => match t.checked_add(r.0) {
                                Ok(n) => t = n,
                                Err(_) => break,
                            },
                            _ => break,
                        }
                    }
                }
                best
            }
        }
    }

    /// Due now? On start, an overdue job runs once (no catch-up storm).
    pub fn is_due(&self, now: Timestamp) -> bool {
        self.enabled && self.meta.is_live() && self.next_run_at.is_some_and(|t| t <= now)
    }

    /// Records a run; failures back off exponentially (1 → 2 → 4 … 30 min).
    pub fn record_run(&mut self, clock: &dyn Clock, ok: bool, outcome: NonEmptyString, anchors: &[Timestamp]) {
        let now = clock.now();
        self.last_run_at = Some(now);
        self.last_outcome = Some(outcome);
        self.consecutive_failures = if ok { 0 } else { self.consecutive_failures.saturating_add(1) };
        let regular = self.next_after(now, &clock.tz(), anchors);
        self.next_run_at = if ok {
            regular
        } else {
            let retry = now + backoff(self.consecutive_failures);
            Some(regular.map_or(retry, |r| r.min(retry)))
        };
        self.meta.touch(clock);
    }

    /// **MD5** / skipped jobs: why this job wouldn't run now.
    pub fn blocked_by(&self, integration: &Integration, mode: &crate::settings::Mode) -> Option<&'static str> {
        if !integration.enabled {
            Some("integration disabled")
        } else if !mode.runs_jobs_of(self.module) {
            Some("module paused in this mode")
        } else if !self.enabled {
            Some("job disabled")
        } else {
            None
        }
    }

    pub fn set_enabled(self, clock: &dyn Clock, enabled: bool) -> DomainResult<Self> {
        edit_record(self, clock, Self::validate, |v| {
            v.enabled = enabled;
            Ok(())
        })
    }
}
