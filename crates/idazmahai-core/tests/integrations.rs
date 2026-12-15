//! Integrations & credentials: IG2, IG3, CD1–CD3, AC2, rate limiting, backoff, fetch jobs.

use idazmahai_core::auth::EncryptedSecret;
use idazmahai_core::integrations::*;
use idazmahai_core::settings::{Mode, Module};
use idazmahai_core::time::{Clock, FakeClock, SignedDuration, SpanVal};
use idazmahai_core::types::NonEmptyString;
use idazmahai_core::{Id, Ref};
use jiff::ToSpan;

fn c() -> FakeClock {
    FakeClock::at("2026-12-12T10:00:00", "America/Chicago")
}
fn s(x: &str) -> NonEmptyString {
    NonEmptyString::parse(x).unwrap()
}
fn integ(c: &FakeClock, auth: AuthScheme) -> Integration {
    Integration::try_new(c, Provider::BigBallsData, s("BigBallsData"), "https://api.example.com".parse().unwrap(), auth)
        .unwrap()
}
fn sealed() -> SealedSecret {
    SealedSecret {
        secret: EncryptedSecret { ciphertext: vec![1, 2, 3], nonce: [7; 24], key_version: 1 },
        fingerprint: s("…abcd"),
    }
}
fn key_header() -> AuthScheme {
    AuthScheme::ApiKeyHeader { header: s("x-api-key") }
}

#[test]
fn rule_ig2_enable_needs_a_credential() {
    let c = c();
    let i = integ(&c, key_header());
    assert!(i.clone().try_enable(&c, false).unwrap_err().has_rule("IG2"));
    assert!(i.try_enable(&c, true).unwrap().enabled);
    let open = integ(&c, AuthScheme::None);
    assert!(open.try_enable(&c, false).is_ok());
}

#[test]
fn rule_ig3_calls_need_enabled_credential_and_budget() {
    let c = c();
    let i = integ(&c, key_header());
    let cred = Credential::try_new(&c, &i, s("free tier"), CredentialKind::ApiKey, sealed(), None).unwrap();
    assert!(i.check_call(Some(cred.data()), c.now(), true).unwrap_err().has_rule("IG3"));
    let on = i.try_enable(&c, true).unwrap();
    on.check_call(Some(cred.data()), c.now(), true).unwrap();
    assert!(on.check_call(None, c.now(), true).unwrap_err().has_rule("IG3"));
    assert!(on.check_call(Some(cred.data()), c.now(), false).unwrap_err().has_rule("IG3"));
    let expiring = cred.try_set_expiry(&c, Some(c.now() + 1.hour())).unwrap();
    c.advance(2.hours());
    assert_eq!(expiring.data().effective_status(c.now()), CredentialStatus::Expired);
    assert!(on.check_call(Some(expiring.data()), c.now(), true).unwrap_err().has_rule("IG3"));
    let rotated = expiring.try_rotate(&c, sealed()).unwrap();
    assert_eq!(rotated.data().effective_status(c.now()), CredentialStatus::Active);
}

#[test]
fn rule_cd1_revoked_iff_revoked_at() {
    let c = c();
    let i = integ(&c, key_header());
    let cred = Credential::try_new(&c, &i, s("k"), CredentialKind::ApiKey, sealed(), None).unwrap();
    let r = cred.try_revoke(&c).unwrap();
    assert!(r.data().revoked_at.is_some() && r.data().status == CredentialStatus::Revoked);
    let mut bad = r.into_data();
    bad.revoked_at = None;
    assert!(bad.validate(c.now()).unwrap_err().has_rule("CD1"));
}

#[test]
fn rule_cd2_kind_matches_auth_scheme() {
    let c = c();
    let i = integ(&c, AuthScheme::Bearer);
    let aws = CredentialKind::AwsKeys { access_key_id: s("AKIA"), region: s("us-east-1") };
    assert!(Credential::try_new(&c, &i, s("k"), aws, sealed(), None).unwrap_err().has_rule("CD2"));
    assert!(Credential::try_new(&c, &i, s("k"), CredentialKind::BearerToken, sealed(), None).is_ok());
    let mail = integ(&c, AuthScheme::Basic);
    let kind = CredentialKind::MailServer {
        imap: HostPort { host: s("imap.example.com"), port: 993 },
        smtp: HostPort { host: s("smtp.example.com"), port: 465 },
        username: s("me"),
    };
    assert!(Credential::try_new(&c, &mail, s("mail"), kind, sealed(), None).is_ok());
    // An API key sent as a query parameter (OMDb's `apikey=`) is still an API key.
    let query = integ(&c, AuthScheme::ApiKeyQuery { param: s("apikey") });
    assert!(Credential::try_new(&c, &query, s("k"), CredentialKind::ApiKey, sealed(), None).is_ok());
    assert!(
        Credential::try_new(&c, &query, s("k"), CredentialKind::BearerToken, sealed(), None)
            .unwrap_err()
            .has_rule("CD2")
    );
}

#[test]
fn rule_cd3_only_active_can_be_default() {
    let c = c();
    let i = integ(&c, key_header());
    let cred = Credential::try_new(&c, &i, s("k"), CredentialKind::ApiKey, sealed(), None)
        .unwrap()
        .try_set_default(&c, true)
        .unwrap();
    let r = cred.try_revoke(&c).unwrap();
    assert!(!r.data().is_default);
    let mut bad = r.into_data();
    bad.is_default = true;
    assert!(bad.validate(c.now()).unwrap_err().has_rule("CD3"));
}

#[test]
fn rule_ac2_endpoint_is_a_path_template() {
    let c = c();
    let call = |ep: &str| ApiCall {
        id: c.new_id(),
        at: c.now(),
        integration_id: Ref::new(Id(uuid::Uuid::nil())),
        credential_id: None,
        job: s("soccer.live_poll"),
        method: s("GET"),
        endpoint: s(ep),
        status: Some(200),
        latency_ms: 120,
        response_bytes: 2048,
        records_changed: 0,
        rate_remaining: None,
        error: None,
    };
    assert!(call("/v1/matches/live").validate().is_ok());
    assert!(call("/v1/matches?apikey=secret").validate().unwrap_err().has_rule("AC2"));
    assert!(call("https://user:pw@host/v1").validate().unwrap_err().has_rule("AC2"));
    assert!(!call("/x").is_error());
}

#[test]
fn rate_limit_and_backoff() {
    let c = c();
    let mut b = TokenBucket::per_minute(2, c.now());
    assert!(b.try_take(c.now()) && b.try_take(c.now()) && !b.try_take(c.now()));
    assert!(b.try_take(c.now() + SignedDuration::from_secs(30)));
    assert_eq!(backoff(0), SignedDuration::ZERO);
    assert_eq!(backoff(1), SignedDuration::from_mins(1));
    assert_eq!(backoff(3), SignedDuration::from_mins(4));
    assert_eq!(backoff(9), SignedDuration::from_mins(30));
}

#[test]
fn fetch_job_schedules_and_backs_off() {
    let c = c();
    let i = integ(&c, AuthScheme::None).try_enable(&c, false).unwrap();
    let mut daily = FetchJob::try_new(
        &c,
        s("weather.daily"),
        &i,
        Module::Feeds,
        JobTrigger::Daily { at: "06:30".parse().unwrap() },
    )
    .unwrap();
    assert_eq!(daily.next_run_at.unwrap().to_zoned(c.tz()).datetime().to_string(), "2026-12-13T06:30:00");
    c.advance(1.day());
    assert!(daily.is_due(c.now()));
    daily.record_run(&c, false, s("HTTP 503"), &[]);
    assert_eq!(daily.consecutive_failures, 1);
    assert_eq!(daily.next_run_at, Some(c.now() + SignedDuration::from_mins(1)));
    daily.record_run(&c, true, s("ok"), &[]);
    assert_eq!(daily.consecutive_failures, 0);

    // around a kickoff: from 10 min before, every 2 min, until 2 h after
    let kickoff = c.now() + 3.hours();
    let live = FetchJob::try_new(
        &c,
        s("soccer.live_poll"),
        &i,
        Module::Feeds,
        JobTrigger::Relative {
            to: JobAnchor::MatchKickoff,
            offset: SpanVal((-10).minutes()),
            repeat: Some(SpanVal(2.minutes())),
            until: SpanVal(2.hours()),
        },
    )
    .unwrap();
    assert_eq!(live.next_after(c.now(), &c.tz(), &[kickoff]), Some(kickoff - SignedDuration::from_mins(10)));
    assert_eq!(live.next_after(kickoff, &c.tz(), &[kickoff]), Some(kickoff + SignedDuration::from_mins(2)));
    assert_eq!(live.next_after(kickoff + SignedDuration::from_hours(3), &c.tz(), &[kickoff]), None);

    // MD5: a job of a module paused in the current mode is blocked
    let study = &Mode::defaults(&c)[1];
    assert_eq!(live.blocked_by(&i, study), Some("module paused in this mode"));
    let personal = &Mode::defaults(&c)[2];
    assert_eq!(live.blocked_by(&i, personal), None);
}
