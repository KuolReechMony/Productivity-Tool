//! Time types, the [`Clock`] trait and conversions.
//!
//! `idazmahai-core` never reads the system clock: every `now`/`today` comes from a [`Clock`].

pub use jiff::civil::{Date, DateTime, Time};
pub use jiff::tz::TimeZone as Tz;
pub use jiff::{SignedDuration, Span, Timestamp};

use crate::ids::Id;

/// Source of the current time, time zone and new ids.
pub trait Clock: Send + Sync {
    /// The current instant.
    fn now(&self) -> Timestamp;
    /// The effective time zone (UserSettings / overrides).
    fn tz(&self) -> Tz;
    /// A new UUIDv7 id. Ids are time-ordered, so they come from the clock too.
    fn new_id(&self) -> Id;

    /// Today's date in the effective time zone.
    fn today(&self) -> Date {
        self.now().to_zoned(self.tz()).date()
    }
    /// The current civil date-time in the effective time zone.
    fn now_civil(&self) -> DateTime {
        self.now().to_zoned(self.tz()).datetime()
    }
}

/// `instant(dt, tz)` from the spec: a civil date-time resolved in `tz`.
/// Ambiguous or skipped times (DST) use jiff's "compatible" disambiguation.
pub fn instant(dt: DateTime, tz: &Tz) -> Timestamp {
    tz.to_ambiguous_zoned(dt)
        .compatible()
        .map(|z| z.timestamp())
        .unwrap_or_else(|_| dt.to_zoned(Tz::UTC).expect("UTC is never ambiguous").timestamp())
}

/// Unix microseconds (the DB encoding of `Timestamp`).
pub fn to_micros(ts: Timestamp) -> i64 {
    ts.as_microsecond()
}

/// Inverse of [`to_micros`].
pub fn from_micros(us: i64) -> Timestamp {
    Timestamp::from_microsecond(us).expect("timestamp in range")
}

/// Formats a civil date-time in the DB encoding `YYYY-MM-DDTHH:MM:SS`.
pub fn fmt_datetime(dt: DateTime) -> String {
    dt.strftime("%Y-%m-%dT%H:%M:%S").to_string()
}

/// Parses the DB encoding of a civil date-time.
pub fn parse_datetime(s: &str) -> Result<DateTime, jiff::Error> {
    DateTime::strptime("%Y-%m-%dT%H:%M:%S", s)
}

/// Formats a date as `YYYY-MM-DD`.
pub fn fmt_date(d: Date) -> String {
    d.to_string()
}

/// A clock for tests: fixed time, adjustable.
#[derive(Debug)]
pub struct FakeClock {
    now: std::sync::Mutex<Timestamp>,
    tz: Tz,
    counter: std::sync::atomic::AtomicU64,
}

impl FakeClock {
    /// `local` is a civil date-time like `2026-12-11T14:00:00`, interpreted in `tz_name`.
    pub fn at(local: &str, tz_name: &str) -> Self {
        let tz = Tz::get(tz_name).expect("known time zone");
        let dt: DateTime = local.parse().expect("civil datetime");
        Self { now: std::sync::Mutex::new(instant(dt, &tz)), tz, counter: Default::default() }
    }
    /// Moves time forward (or back with a negative span).
    pub fn advance(&self, span: Span) {
        let mut now = self.now.lock().unwrap();
        // Zoned arithmetic so calendar units (days, months) work and respect DST.
        *now = now.to_zoned(self.tz.clone()).checked_add(span).expect("in range").timestamp();
    }
    /// Jumps to an exact instant.
    pub fn set(&self, ts: Timestamp) {
        *self.now.lock().unwrap() = ts;
    }
}

impl Clock for FakeClock {
    fn now(&self) -> Timestamp {
        *self.now.lock().unwrap()
    }
    fn tz(&self) -> Tz {
        self.tz.clone()
    }
    fn new_id(&self) -> Id {
        let n = self.counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Id::deterministic(self.now(), n)
    }
}

/// A [`Span`] that can be compared field by field (jiff's `Span` has no `PartialEq`,
/// because `1h` and `60m` are different spans with equal length). Stored as ISO 8601.
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct SpanVal(pub Span);

impl PartialEq for SpanVal {
    fn eq(&self, o: &Self) -> bool {
        self.0.fieldwise() == o.0.fieldwise()
    }
}
impl Eq for SpanVal {}
impl From<Span> for SpanVal {
    fn from(s: Span) -> Self {
        Self(s)
    }
}
