//! Parsing command-line input (`design/01-ui.md` §7): dates, date-times and durations.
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

/// Parses a date: `2026-12-22`, `12-22` (this year, or next if already past), `today`,
/// `tomorrow`, a weekday (`fri`: the next one, today excluded), `+3d`, `+2w`.
pub fn parse_date(s: &str, now: DateTime) -> Result<Date> {
    let t = s.trim().to_lowercase();
    let today = now.date();
    if t == "today" {
        return Ok(today);
    }
    if t == "tomorrow" {
        return Ok(today.tomorrow()?);
    }
    if let Some(w) = weekday(&t) {
        let mut d = today.tomorrow()?;
        while d.weekday() != w {
            d = d.tomorrow()?;
        }
        return Ok(d);
    }
    if let Some(rel) = t.strip_prefix('+') {
        let span = parse_span(rel)?;
        return Ok(today.checked_add(span)?);
    }
    if let Ok(d) = t.parse::<Date>() {
        return Ok(d);
    }
    if let Some((m, d)) = t.split_once('-')
        && let (Ok(m), Ok(d)) = (m.parse::<i8>(), d.parse::<i8>())
    {
        let this = Date::new(today.year(), m, d)?;
        return Ok(if this < today { Date::new(today.year() + 1, m, d)? } else { this });
    }
    bail!("{DATETIME_HELP}")
}

/// Parses a date-time: a date (as [`parse_date`]) optionally followed by a time
/// (`2026-12-22 17:00`, `tomorrow 9`, `fri 5pm`), `+2h`/`+30m` from now, or a date-time with `T`.
/// A date without a time gets `default_time`.
pub fn parse_datetime(s: &str, now: DateTime, default_time: Time) -> Result<DateTime> {
    let t = s.trim().to_lowercase();
    if t.is_empty() {
        bail!("{DATETIME_HELP}");
    }
    if let Some(rel) = t.strip_prefix('+') {
        let span = parse_span(rel)?;
        let has_clock_unit = rel.contains('h') || (rel.contains('m') && !rel.ends_with("mo"));
        if has_clock_unit {
            return Ok(now.checked_add(span)?);
        }
        return Ok(now.date().checked_add(span)?.to_datetime(default_time));
    }
    if let Ok(dt) = t.replace(' ', "T").parse::<DateTime>() {
        return Ok(dt);
    }
    let mut parts = t.split_whitespace();
    let first = parts.next().unwrap_or_default();
    let rest: Vec<&str> = parts.collect();
    let date = parse_date(first, now).map_err(|_| anyhow!("{DATETIME_HELP}"))?;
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
}
