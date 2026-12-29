//! Which dates a field may hold, and why not the others. A calendar asks about whole days
//! ([`Limits::day_problem`]) to grey out what can't be chosen; typed text is checked to the
//! minute ([`Limits::problem`]). Limits repeat rules that the core and the store enforce when
//! saving, early enough to keep an impossible date from being picked.

use idazmahai_core::time::{Clock, Date, DateTime, Time, Tz};

use crate::form::Kind;

/// What a limit is measured against.
#[derive(Debug, Clone, PartialEq)]
pub enum At {
    /// This day, whatever the time.
    Day(Date),
    /// This moment.
    Moment(DateTime),
    /// Today, when the check runs.
    Today,
    /// The time when the check runs.
    Now,
    /// The time when the check runs, in a record's own time zone.
    NowIn(Tz),
}

impl At {
    /// The point in time, and whether only its day counts.
    fn resolve(&self, clock: &dyn Clock) -> (DateTime, bool) {
        match self {
            At::Day(d) => (d.to_datetime(Time::midnight()), true),
            At::Moment(m) => (*m, false),
            At::Today => (clock.today().to_datetime(Time::midnight()), true),
            At::Now => (clock.now_civil(), false),
            At::NowIn(tz) => (clock.now().to_zoned(tz.clone()).datetime(), false),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Edge {
    at: At,
    /// `at` itself is allowed.
    closed: bool,
    why: String,
}

/// The dates a field may hold: any number of bounds on either side, each with its reason.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Limits {
    first: Vec<Edge>,
    last: Vec<Edge>,
    fixed: Option<String>,
}

impl Limits {
    /// Any date.
    pub fn any() -> Self {
        Self::default()
    }
    /// No date at all: the field can't be changed now, because of `why`.
    pub fn fixed(why: impl Into<String>) -> Self {
        Self { fixed: Some(why.into()), ..Self::default() }
    }
    /// Later than `at`.
    pub fn after(mut self, at: At, why: impl Into<String>) -> Self {
        self.first.push(Edge { at, closed: false, why: why.into() });
        self
    }
    /// `at` or later.
    pub fn from(mut self, at: At, why: impl Into<String>) -> Self {
        self.first.push(Edge { at, closed: true, why: why.into() });
        self
    }
    /// Earlier than `at`.
    pub fn before(mut self, at: At, why: impl Into<String>) -> Self {
        self.last.push(Edge { at, closed: false, why: why.into() });
        self
    }
    /// `at` or earlier.
    pub fn until(mut self, at: At, why: impl Into<String>) -> Self {
        self.last.push(Edge { at, closed: true, why: why.into() });
        self
    }
    /// Not in the future.
    pub fn not_future(self, at: At) -> Self {
        self.until(at, "can't be in the future")
    }

    /// Why `value` isn't allowed in a field of this kind; `None` if it is.
    pub fn problem(&self, kind: Kind, value: DateTime, clock: &dyn Clock) -> Option<String> {
        self.check(kind, value, value, clock)
    }

    /// Why no time on `day` is allowed; `None` if the day can be picked. With a date-time field
    /// a day at the edge can be picked and still needs the right time.
    pub fn day_problem(&self, kind: Kind, day: Date, clock: &dyn Clock) -> Option<String> {
        self.check(kind, day.to_datetime(Time::midnight()), day.to_datetime(Time::constant(23, 59, 0, 0)), clock)
    }

    /// `earliest` is held against the upper bounds and `latest` against the lower ones.
    fn check(&self, kind: Kind, earliest: DateTime, latest: DateTime, clock: &dyn Clock) -> Option<String> {
        if let Some(why) = &self.fixed {
            return Some(why.clone());
        }
        let cmp = |v: DateTime, at: &At| {
            let (b, day) = at.resolve(clock);
            if day || kind == Kind::Date { v.date().cmp(&b.date()) } else { v.cmp(&b) }
        };
        let low = self.first.iter().find(|e| {
            let o = cmp(latest, &e.at);
            o.is_lt() || (o.is_eq() && !e.closed)
        });
        let high = || {
            self.last.iter().find(|e| {
                let o = cmp(earliest, &e.at);
                o.is_gt() || (o.is_eq() && !e.closed)
            })
        };
        low.or_else(high).map(|e| e.why.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use idazmahai_core::time::FakeClock;

    #[test]
    fn days_at_the_edge_and_times_within_them() {
        let c = FakeClock::at("2026-12-14T10:00:00", "UTC");
        let day = |s: &str| s.parse::<Date>().unwrap();
        let at = |s: &str| s.parse::<DateTime>().unwrap();
        let after = Limits::any().after(At::Now, "past");
        let dt = Kind::DateTime;
        assert_eq!(after.day_problem(dt, day("2026-12-13"), &c).as_deref(), Some("past"));
        assert_eq!(after.day_problem(dt, day("2026-12-14"), &c), None, "later today is fine");
        assert!(after.problem(dt, at("2026-12-14T10:00"), &c).is_some());
        assert!(after.problem(dt, at("2026-12-14T10:01"), &c).is_none());
        let until = Limits::any().not_future(At::Now);
        assert_eq!(until.day_problem(dt, day("2026-12-14"), &c), None, "earlier today is fine");
        assert!(until.day_problem(dt, day("2026-12-15"), &c).is_some());
        assert!(until.problem(dt, at("2026-12-14T10:01"), &c).is_some());
        // A date field has no time: "after" means a later day.
        let later = Limits::any().after(At::Moment(at("2026-12-14T08:00")), "early");
        assert!(later.day_problem(Kind::Date, day("2026-12-14"), &c).is_some());
        assert!(later.day_problem(dt, day("2026-12-14"), &c).is_none());
        // Before midnight leaves nothing of that day.
        let before = Limits::any().before(At::Moment(at("2026-12-20T00:00")), "late");
        assert!(before.day_problem(dt, day("2026-12-20"), &c).is_some());
        assert!(before.day_problem(dt, day("2026-12-19"), &c).is_none());
        assert_eq!(Limits::fixed("no").day_problem(dt, day("2026-12-19"), &c).as_deref(), Some("no"));
        // Another zone's clock: 10:00 UTC is 19:00 in Tokyo.
        let tokyo = Limits::any().not_future(At::NowIn(Tz::get("Asia/Tokyo").unwrap()));
        assert!(tokyo.problem(dt, at("2026-12-14T18:00"), &c).is_none());
    }
}
