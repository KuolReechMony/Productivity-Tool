//! Opening-hours expressions as a plain week, for showing them at a glance.

use opening_hours_syntax::rules::RuleKind;
use opening_hours_syntax::rules::RuleOperator;
use opening_hours_syntax::rules::day::WeekDayRange;
use opening_hours_syntax::rules::time::Time;

/// The hours of each day, Monday first: `08:00-22:00`, one entry per stretch.
pub type Week = [Vec<String>; 7];

/// Monday to Sunday, as short as they are typed.
pub const DAYS: [&str; 7] = ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"];

/// The week that `text` describes. `None` if it can't be read, or if it isn't the same every
/// week (months, holidays, sunrise, …) and a week would tell only half of it.
pub fn week(text: &str) -> Option<Week> {
    let all = opening_hours_syntax::parse(text.trim()).ok()?;
    let mut out = Week::default();
    for r in &all.rules {
        let d = &r.day_selector;
        if !(d.year.is_empty() && d.monthday.is_empty() && d.week.is_empty()) || r.kind == RuleKind::Unknown {
            return None;
        }
        let mut on = [d.weekday.is_empty(); 7];
        for w in &d.weekday {
            let WeekDayRange::Fixed { range, offset: 0, nth_from_start, nth_from_end } = w else { return None };
            if nth_from_start.contains(&false) || nth_from_end.contains(&false) {
                return None;
            }
            let (a, b) = (range.start().num_days_from_monday(), range.end().num_days_from_monday());
            let mut i = a as usize;
            on[i] = true;
            // `Sa-Mo` goes over the end of the week.
            while i != b as usize {
                i = (i + 1) % 7;
                on[i] = true;
            }
        }
        let mut hours = vec![];
        for s in &r.time_selector.spans {
            let (Time::Fixed(a), Time::Fixed(b)) = (s.range.start, s.range.end) else { return None };
            if s.repeats.is_some() {
                return None;
            }
            hours.push(if s.open_end { format!("{a}+") } else { format!("{a}-{b}") });
        }
        for (day, _) in out.iter_mut().zip(on).filter(|(_, on)| *on) {
            match (r.kind, r.operator) {
                (RuleKind::Closed, _) => day.clear(),
                (_, RuleOperator::Normal) => *day = hours.clone(),
                (_, RuleOperator::Additional) => day.extend(hours.iter().cloned()),
                (_, RuleOperator::Fallback) if day.is_empty() => *day = hours.clone(),
                _ => {}
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::week;

    #[test]
    fn a_week_from_an_expression() {
        let w = week("Mo-Fr 08:00-12:00,13:00-17:00; We off; Sa 10:00-14:00").unwrap();
        assert_eq!(w[0], ["08:00-12:00", "13:00-17:00"]);
        assert!(w[2].is_empty() && w[6].is_empty());
        assert_eq!(w[5], ["10:00-14:00"]);
        assert!(week("24/7").unwrap().iter().all(|d| d == &["00:00-24:00"]));
        let w = week("Sa-Mo 09:00-10:00").unwrap();
        assert_eq!(w.iter().map(|d| d.len()).collect::<Vec<_>>(), [1, 0, 0, 0, 0, 1, 1]);
        for odd in ["Mo[1] 09:00-10:00", "Dec Mo 09:00-10:00", "sunrise-sunset", "nonsense", "PH off"] {
            assert!(week(odd).is_none(), "{odd}");
        }
    }
}
