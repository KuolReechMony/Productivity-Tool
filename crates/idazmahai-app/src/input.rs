//! Parsing command-line input: dates, date-times, durations and periods.
//!
//! Relative forms are resolved against `now` (the local civil date-time), so parsing is pure
//! and testable.

use anyhow::{Result, anyhow, bail};
use jiff::Span;
use jiff::civil::{Date, DateTime, Time, Weekday};

const DATETIME_HELP: &str = "expected e.g. 2026-12-22 17:00, 12-22, today 9, tomorrow 17:30, fri, +3d, +2h";

/// Parses a duration: `30m`, `1h30m`, `2d`, `1w`, `90` (minutes), or an ISO-8601 span (`PT2H`).
pub fn parse_span(s: &str) -> Result<Span> {
    let t = s.trim().to_lowercase();
    if t.is_empty() {
        bail!("expected a duration like 30m, 1h30m, 2d");
    }
    if t.starts_with('p') {
        return t.to_uppercase().parse::<Span>().map_err(|e| anyhow!("{e}"));
    }
    if let Ok(mins) = t.parse::<i64>() {
        return Ok(Span::new().minutes(mins));
    }
    let mut span = Span::new();
    let mut num = String::new();
    let mut any = false;
    for c in t.chars().filter(|c| !c.is_whitespace()) {
        if c.is_ascii_digit() {
            num.push(c);
            continue;
        }
        let n: i64 = num.parse().map_err(|_| anyhow!("expected a duration like 30m, 1h30m, 2d"))?;
        num.clear();
        span = match c {
            'w' => span.weeks(n),
            'd' => span.days(n),
            'h' => span.hours(n),
            'm' => span.minutes(n),
            _ => bail!("unknown unit '{c}' (use w, d, h, m)"),
        };
        any = true;
    }
    if !num.is_empty() || !any {
        bail!("expected a duration like 30m, 1h30m, 2d");
    }
    Ok(span)
}

/// Parses a time of day: `17:00`, `9`, `9:30`, `5pm`, `12am`.
pub fn parse_time(s: &str) -> Result<Time> {
    let t = s.trim().to_lowercase();
    let (body, pm) = if let Some(b) = t.strip_suffix("pm") {
        (b.trim(), Some(true))
    } else if let Some(b) = t.strip_suffix("am") {
        (b.trim(), Some(false))
    } else {
        (t.as_str(), None)
    };
    let (h, m) = match body.split_once(':') {
        Some((h, m)) => (h.parse::<i8>()?, m.parse::<i8>()?),
        None => (body.parse::<i8>().map_err(|_| anyhow!("expected a time like 17:00 or 5pm"))?, 0),
    };
    let h = match pm {
        Some(true) if h < 12 => h + 12,
        Some(false) if h == 12 => 0,
        _ => h,
    };
    Time::new(h, m, 0, 0).map_err(|_| anyhow!("{s} is not a time of day"))
}

fn weekday(s: &str) -> Option<Weekday> {
    Some(match s {
        "mon" | "monday" => Weekday::Monday,
        "tue" | "tuesday" => Weekday::Tuesday,
        "wed" | "wednesday" => Weekday::Wednesday,
        "thu" | "thursday" => Weekday::Thursday,
        "fri" | "friday" => Weekday::Friday,
        "sat" | "saturday" => Weekday::Saturday,
        "sun" | "sunday" => Weekday::Sunday,
        _ => return None,
    })
}

/// How short dates (`12-22`, `fri`, `+3d`) are resolved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DateMode {
    /// The next such day, from today on: what a due date or a plan means. `12-01` typed on
    /// 17 December is next December.
    Next,
    /// The nearest such day, before or after today: the start of a range. `12-01` typed on
    /// 17 December is this December; `mon` on a Thursday is this week's Monday.
    Nearest,
    /// Counted from the start of a range: the first such day on or after the anchor, and
    /// `+3d` (or `+2h` for a date-time) is that long after it.
    From(DateTime),
}

/// Parses a date as [`DateMode::Next`]: `2026-12-22`, `12-22`, `today`, `tomorrow`, a weekday
/// (`fri`, the next one), or `+3d` / `+2w` from today.
pub fn parse_date(s: &str, now: DateTime) -> Result<Date> {
    parse_date_in(s, now, DateMode::Next)
}

/// Parses a date, resolving short forms by `mode`.
pub fn parse_date_in(s: &str, now: DateTime, mode: DateMode) -> Result<Date> {
    let t = s.trim().to_lowercase();
    let today = now.date();
    if t == "today" {
        return Ok(today);
    }
    if t == "tomorrow" {
        return Ok(today.tomorrow()?);
    }
    if let Some(w) = weekday(&t) {
        let on_or_after = |d: Date| -> Result<Date> {
            let mut d = d;
            while d.weekday() != w {
                d = d.tomorrow()?;
            }
            Ok(d)
        };
        return match mode {
            DateMode::Next => on_or_after(today.tomorrow()?),
            DateMode::From(a) => on_or_after(a.date()),
            DateMode::Nearest => {
                let ahead = on_or_after(today)?;
                let back = ahead.checked_sub(Span::new().weeks(1))?;
                Ok(if (today - back).get_days() < (ahead - today).get_days() { back } else { ahead })
            }
        };
    }
    if let Some(rel) = t.strip_prefix('+') {
        let span = parse_span(rel)?;
        let base = if let DateMode::From(a) = mode { a.date() } else { today };
        return Ok(base.checked_add(span)?);
    }
    if let Ok(d) = t.parse::<Date>() {
        return Ok(d);
    }
    if let Some((m, d)) = t.split_once('-')
        && let (Ok(m), Ok(d)) = (m.parse::<i8>(), d.parse::<i8>())
    {
        let in_year = |y: i16| Date::new(y, m, d);
        return Ok(match mode {
            DateMode::Next => {
                let this = in_year(today.year())?;
                if this < today { in_year(today.year() + 1)? } else { this }
            }
            DateMode::From(a) => {
                let this = in_year(a.date().year())?;
                if this < a.date() { in_year(a.date().year() + 1)? } else { this }
            }
            DateMode::Nearest => [today.year() - 1, today.year(), today.year() + 1]
                .into_iter()
                .filter_map(|y| in_year(y).ok())
                .min_by_key(|x| (*x - today).get_days().abs())
                .ok_or_else(|| anyhow!("{DATETIME_HELP}"))?,
        });
    }
    bail!("{DATETIME_HELP}")
}

/// Parses a date-time as [`DateMode::Next`]: a date (as [`parse_date`]) optionally followed by
/// a time (`2026-12-22 17:00`, `tomorrow 9`, `fri 5pm`), `+2h`/`+30m` from now, or a date-time
/// with `T`. A date without a time gets `default_time`.
pub fn parse_datetime(s: &str, now: DateTime, default_time: Time) -> Result<DateTime> {
    parse_datetime_in(s, now, default_time, DateMode::Next)
}

/// Parses a date-time, resolving short forms by `mode`. Counted from a start
/// ([`DateMode::From`]), a time alone (`20:00`) is on the start's day, or the next day if that
/// would be before the start.
pub fn parse_datetime_in(s: &str, now: DateTime, default_time: Time, mode: DateMode) -> Result<DateTime> {
    let t = s.trim().to_lowercase();
    if t.is_empty() {
        bail!("{DATETIME_HELP}");
    }
    let base = if let DateMode::From(a) = mode { a } else { now };
    if let Some(rel) = t.strip_prefix('+') {
        let span = parse_span(rel)?;
        let has_clock_unit = rel.contains('h') || (rel.contains('m') && !rel.ends_with("mo"));
        if has_clock_unit {
            return Ok(base.checked_add(span)?);
        }
        return Ok(base.date().checked_add(span)?.to_datetime(default_time));
    }
    if let Ok(dt) = t.replace(' ', "T").parse::<DateTime>() {
        return Ok(dt);
    }
    if let DateMode::From(a) = mode
        && let Ok(time) = parse_time(&t)
    {
        let same_day = a.date().to_datetime(time);
        return Ok(if same_day < a { same_day.checked_add(Span::new().days(1))? } else { same_day });
    }
    let mut parts = t.split_whitespace();
    let first = parts.next().unwrap_or_default();
    let rest: Vec<&str> = parts.collect();
    let date = parse_date_in(first, now, mode).map_err(|_| anyhow!("{DATETIME_HELP}"))?;
    let time = if rest.is_empty() { default_time } else { parse_time(&rest.join(" "))? };
    Ok(date.to_datetime(time))
}

/// Formats a date-time the way the UI shows and accepts it (`2026-12-22 17:00`).
pub fn fmt_dt(dt: DateTime) -> String {
    dt.strftime("%Y-%m-%d %H:%M").to_string()
}

/// Formats a span compactly (`1h30m`, `2d`).
pub fn fmt_span(s: &Span) -> String {
    let mut out = String::new();
    for (n, u) in
        [(s.get_weeks() as i64, "w"), (s.get_days() as i64, "d"), (s.get_hours() as i64, "h"), (s.get_minutes(), "m")]
    {
        if n != 0 {
            out.push_str(&format!("{n}{u}"));
        }
    }
    if out.is_empty() { "0m".into() } else { out }
}

const PERIOD_HELP: &str = "expected a period such as this month, last year, last 30d, jan, 2026-03, \
     2026, jan..jun, jan..today, 2026-01-01..2026-06-30";

/// The days `from..until` (exclusive end) that a period word covers, or `None` for "now".
fn period_days(t: &str, today: Date) -> Result<Option<(Date, Date)>> {
    let month = |y: i16, m: i8| -> Result<(Date, Date)> {
        let a = Date::new(y, m, 1)?;
        Ok((a, a.checked_add(Span::new().months(1))?))
    };
    let year = |y: i16| -> Result<(Date, Date)> { Ok((Date::new(y, 1, 1)?, Date::new(y + 1, 1, 1)?)) };
    let day = |d: Date| -> Result<(Date, Date)> { Ok((d, d.tomorrow()?)) };
    let monday = today.checked_sub(Span::new().days(i64::from(today.weekday().to_monday_zero_offset())))?;
    let t = t.trim();
    Ok(Some(match t {
        "now" => return Ok(None),
        "today" => day(today)?,
        "yesterday" => day(today.yesterday()?)?,
        "this week" => (monday, monday.checked_add(Span::new().weeks(1))?),
        "last week" => (monday.checked_sub(Span::new().weeks(1))?, monday),
        "this month" => month(today.year(), today.month())?,
        "last month" => {
            let a = today.first_of_month().checked_sub(Span::new().months(1))?;
            month(a.year(), a.month())?
        }
        "this year" => year(today.year())?,
        "last year" => year(today.year() - 1)?,
        _ => {
            if let Some(n) = t.strip_prefix("last ") {
                // Rolling, including today: last 30d, last 4w, last 6m, last 1y.
                let span = match n.trim().split_at(n.trim().len().saturating_sub(1)) {
                    (k, "d") => Span::new().days(k.parse::<i64>()?),
                    (k, "w") => Span::new().weeks(k.parse::<i64>()?),
                    (k, "m") => Span::new().months(k.parse::<i64>()?),
                    (k, "y") => Span::new().years(k.parse::<i64>()?),
                    _ => bail!("{PERIOD_HELP}"),
                };
                let end = today.tomorrow()?;
                (end.checked_sub(span)?, end)
            } else if let Some(m) = MONTHS.iter().position(|m| t.len() >= 3 && m.starts_with(t)) {
                month(today.year(), m as i8 + 1)?
            } else if t.len() == 4
                && let Ok(y) = t.parse::<i16>()
            {
                year(y)?
            } else if t.len() == 7
                && let Some((y, m)) = t.split_once('-')
                && let (Ok(y), Ok(m)) = (y.parse::<i16>(), m.parse::<i8>())
            {
                month(y, m)?
            } else if let Ok(d) = t.parse::<Date>() {
                day(d)?
            } else if let Some((m, d)) = t.split_once('-')
                && let (Ok(m), Ok(d)) = (m.parse::<i8>(), d.parse::<i8>())
            {
                day(Date::new(today.year(), m, d)?)?
            } else {
                bail!("{PERIOD_HELP}")
            }
        }
    }))
}

const MONTHS: [&str; 12] = [
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];

/// Where a period starts and ends, as local date-times (the end is exclusive).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeriodBounds {
    /// The first moment in the period.
    pub from: DateTime,
    /// The first moment after it (`now` for periods that end now).
    pub to: DateTime,
}

/// Parses a period for statistics: a word (`this month`, `last year`, `last 30d`, `jan`,
/// `2026`, `2026-03`, `2026-03-05`, `today`) or a range `A..B` (also `A to B`) whose ends are
/// such words (`jan..jun`, `jan..today`, `jan..now`, `2026-01-01..2026-06-30`). A range runs
/// from the start of `A` to the end of `B`, so `jan..jun` is the first half of the year.
pub fn parse_period(s: &str, now: DateTime) -> Result<PeriodBounds> {
    let t = s.trim().to_lowercase();
    let today = now.date();
    let (a, b) = match t.split_once("..").or_else(|| t.split_once(" to ")) {
        Some((a, b)) => (a.trim().to_string(), b.trim().to_string()),
        None => (t.clone(), t.clone()),
    };
    if a.is_empty() || b.is_empty() {
        bail!("{PERIOD_HELP}");
    }
    let from = match period_days(&a, today)? {
        Some((d, _)) => d.to_datetime(Time::midnight()),
        None => now,
    };
    let to = match period_days(&b, today)? {
        Some((_, d)) => d.to_datetime(Time::midnight()),
        None => now,
    };
    if from >= to {
        return Err(anyhow!("the period {s:?} ends before it starts"));
    }
    Ok(PeriodBounds { from, to })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> DateTime {
        "2026-12-12T10:30".parse().unwrap() // a Saturday
    }
    fn nine() -> Time {
        Time::new(9, 0, 0, 0).unwrap()
    }

    #[test]
    fn spans() {
        assert_eq!(fmt_span(&parse_span("1h30m").unwrap()), "1h30m");
        assert_eq!(fmt_span(&parse_span("2d").unwrap()), "2d");
        assert_eq!(fmt_span(&parse_span("90").unwrap()), "90m");
        assert_eq!(fmt_span(&parse_span("PT2H").unwrap()), "2h");
        assert!(parse_span("3x").is_err() && parse_span("h").is_err() && parse_span("").is_err());
    }

    #[test]
    fn times() {
        assert_eq!(parse_time("17:00").unwrap(), Time::new(17, 0, 0, 0).unwrap());
        assert_eq!(parse_time("5pm").unwrap(), Time::new(17, 0, 0, 0).unwrap());
        assert_eq!(parse_time("12am").unwrap(), Time::new(0, 0, 0, 0).unwrap());
        assert_eq!(parse_time("9").unwrap(), nine());
        assert!(parse_time("25:00").is_err());
    }

    #[test]
    fn dates() {
        let n = now();
        assert_eq!(parse_date("today", n).unwrap().to_string(), "2026-12-12");
        assert_eq!(parse_date("tomorrow", n).unwrap().to_string(), "2026-12-13");
        assert_eq!(parse_date("sat", n).unwrap().to_string(), "2026-12-19", "the next one, not today");
        assert_eq!(parse_date("fri", n).unwrap().to_string(), "2026-12-18");
        assert_eq!(parse_date("+3d", n).unwrap().to_string(), "2026-12-15");
        assert_eq!(parse_date("12-22", n).unwrap().to_string(), "2026-12-22");
        assert_eq!(parse_date("01-05", n).unwrap().to_string(), "2027-01-05", "already past this year");
        assert_eq!(parse_date("2027-03-01", n).unwrap().to_string(), "2027-03-01");
        assert!(parse_date("someday", n).is_err() && parse_date("02-30", n).is_err());
    }

    #[test]
    fn datetimes() {
        let n = now();
        let p = |s| fmt_dt(parse_datetime(s, n, nine()).unwrap());
        assert_eq!(p("2026-12-22 17:00"), "2026-12-22 17:00");
        assert_eq!(p("2026-12-22T17:00"), "2026-12-22 17:00");
        assert_eq!(p("tomorrow 9"), "2026-12-13 09:00");
        assert_eq!(p("fri 5pm"), "2026-12-18 17:00");
        assert_eq!(p("12-22"), "2026-12-22 09:00");
        assert_eq!(p("+2h"), "2026-12-12 12:30");
        assert_eq!(p("+1d"), "2026-12-13 09:00");
        assert!(parse_datetime("next week", n, nine()).is_err());
    }

    #[test]
    fn periods() {
        let now: DateTime = "2026-12-17T15:30".parse().unwrap();
        let p = |s: &str| {
            let b = parse_period(s, now).unwrap();
            (b.from.to_string(), b.to.to_string())
        };
        let d = |a: &str, b: &str| (format!("{a}T00:00:00"), format!("{b}T00:00:00"));
        assert_eq!(p("this month"), d("2026-12-01", "2027-01-01"));
        assert_eq!(p("last month"), d("2026-11-01", "2026-12-01"));
        assert_eq!(p("last year"), d("2025-01-01", "2026-01-01"));
        assert_eq!(p("this week"), d("2026-12-14", "2026-12-21"));
        assert_eq!(p("last 30d"), d("2026-11-18", "2026-12-18"));
        assert_eq!(p("jan..jun"), d("2026-01-01", "2026-07-01"), "first half of the year");
        assert_eq!(p("Jan .. Today"), d("2026-01-01", "2026-12-18"));
        assert_eq!(p("jan..now"), ("2026-01-01T00:00:00".into(), "2026-12-17T15:30:00".into()));
        assert_eq!(p("2026-01-01..2026-06-30"), d("2026-01-01", "2026-07-01"));
        assert_eq!(p("2026-03 to 2026-04"), d("2026-03-01", "2026-05-01"));
        assert_eq!(p("2025"), d("2025-01-01", "2026-01-01"));
        assert_eq!(p("march"), d("2026-03-01", "2026-04-01"));
        assert_eq!(p("12-01..12-07"), d("2026-12-01", "2026-12-08"));
        assert!(parse_period("jun..jan", now).unwrap_err().to_string().contains("ends before"));
        assert!(parse_period("someday", now).is_err());
        assert!(parse_period("..jun", now).is_err());
    }

    #[test]
    fn date_modes_for_ranges() {
        let now: DateTime = "2026-12-17T15:30".parse().unwrap(); // a Thursday
        let d = |s: &str, m| parse_date_in(s, now, m).unwrap().to_string();
        // A due date moves forward; the start of a range takes the nearest day.
        assert_eq!(d("12-01", DateMode::Next), "2027-12-01");
        assert_eq!(d("12-01", DateMode::Nearest), "2026-12-01");
        assert_eq!(d("01-05", DateMode::Nearest), "2027-01-05");
        assert_eq!(d("mon", DateMode::Nearest), "2026-12-14");
        assert_eq!(d("sat", DateMode::Nearest), "2026-12-19");
        // The end of a range counts from its start.
        let start: DateTime = "2026-12-01T00:00".parse().unwrap();
        assert_eq!(d("12-31", DateMode::From(start)), "2026-12-31");
        assert_eq!(d("11-30", DateMode::From(start)), "2027-11-30");
        assert_eq!(d("+30d", DateMode::From(start)), "2026-12-31");
        assert_eq!(d("fri", DateMode::From(start)), "2026-12-04");
        let t = |s: &str, m| parse_datetime_in(s, now, Time::constant(9, 0, 0, 0), m).unwrap().to_string();
        let evening: DateTime = "2026-12-18T18:00".parse().unwrap();
        assert_eq!(t("20:00", DateMode::From(evening)), "2026-12-18T20:00:00");
        assert_eq!(t("01:00", DateMode::From(evening)), "2026-12-19T01:00:00", "past midnight");
        assert_eq!(t("+2h", DateMode::From(evening)), "2026-12-18T20:00:00");
        assert_eq!(t("12-01 10:00", DateMode::Nearest), "2026-12-01T10:00:00");
    }
}
