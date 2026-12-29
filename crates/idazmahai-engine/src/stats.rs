//! The Stats sub-view that every module except Notifications has (the last sub-view).
//! Its rows are the module's statistics; its chart compares the selected one, or every one
//! picked, over two different periods, A and B (`this month` and `last month`, `jan..mar` and
//! `apr..may`, …), which may differ in length and overlap.
//!
//! A period has to suit the statistic: it can't start before the first record the statistic
//! counts, nor end after today unless the statistic also counts what is scheduled. A period
//! given as a word (`this month`, `last 30d`, `2026`) is cut to the days that count; one given
//! as dates (`2026-01-01..2026-03-31`) is refused with the reason instead. Statistics it
//! doesn't suit say why and have no value.
//!
//! Each statistic is computed from the records (and, for edits and activity, the change log)
//! when the view loads; nothing is cached or stored.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use idazmahai_core::Id;
use idazmahai_core::time::{Clock, Date, DateTime, Time, Timestamp, instant};
use idazmahai_store::StoreResult;
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;

use crate::action::Action;
use crate::charts::Chart;
use crate::screen::*;

/// Periods to offer by name, as [`Stats::set`] takes them; any two dates work as well
/// (`2026-01-01..2026-03-31`).
pub const PRESETS: [&str; 4] = ["this month", "last month", "this year", "last 30d"];

/// Which of the two compared periods.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// The first.
    A,
    /// The second.
    B,
}

impl Side {
    fn other(self) -> Self {
        match self {
            Side::A => Side::B,
            Side::B => Side::A,
        }
    }
}

/// The whole days a period names, before it is held against a statistic.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Days {
    first: Date,
    last: Date,
    /// Whether each end was given as a date, so is taken literally; a period word is cut to the
    /// days that count.
    exact: (bool, bool),
}

impl Days {
    fn parse(text: &str, now: DateTime) -> Result<Self, String> {
        let b = crate::input::parse_period(text, now).map_err(|e| e.to_string())?;
        let t = text.trim().to_lowercase();
        let last = match b.to.time() == Time::midnight() {
            true => b.to.date().yesterday().map_err(|e| e.to_string())?,
            false => b.to.date(),
        };
        let (a, z) = t.split_once("..").or_else(|| t.split_once(" to ")).unwrap_or((&t, &t));
        Ok(Self { first: b.from.date(), last, exact: (is_day(a), is_day(z)) })
    }
    fn same(&self, o: &Self) -> bool {
        (self.first, self.last) == (o.first, o.last)
    }
}

/// Whether a period word is one written-out day (`2026-03-05`, `03-05`).
fn is_day(word: &str) -> bool {
    let w = word.trim();
    w.parse::<Date>().is_ok()
        || w.split_once('-').is_some_and(|(m, d)| m.len() <= 2 && m.parse::<u8>().is_ok() && d.parse::<u8>().is_ok())
}

/// Which days a statistic can be asked about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Reach {
    /// The day of the first record it counts, if there is any.
    since: Option<Date>,
    /// It counts what is scheduled after today too.
    ahead: bool,
}

const NOTHING: &str = "nothing has been recorded yet";
const FUTURE: &str = "can't end after today";
const SAME: &str = "covers the same days as the other period";

fn too_early(since: Date) -> String {
    format!("nothing was recorded before {since}")
}

impl Reach {
    /// The days of `d` this statistic covers, or why it can't.
    fn fit(&self, d: Days, today: Date) -> Result<(Date, Date), String> {
        let since = self.since.ok_or(NOTHING)?;
        let (mut first, mut last) = (d.first, d.last);
        if last > today && !self.ahead {
            if d.exact.1 || first > today {
                return Err(FUTURE.into());
            }
            last = today;
        }
        if first < since {
            if d.exact.0 || last < since {
                return Err(too_early(since));
            }
            first = since;
        }
        Ok((first, last))
    }
}

/// A time window to compute a statistic for: `from` (inclusive) to `to` (exclusive).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Period {
    /// Start.
    pub from: Timestamp,
    /// End (exclusive).
    pub to: Timestamp,
}

impl Period {
    /// The whole days `first` to `last` in the clock's time zone.
    pub fn days(first: Date, last: Date, c: &dyn Clock) -> Self {
        let start = |d: Date| instant(d.to_datetime(Time::midnight()), &c.tz());
        Self { from: start(first), to: start(last.tomorrow().unwrap_or(last)) }
    }
    /// True if `t` falls in the period.
    pub fn has(&self, t: Timestamp) -> bool {
        self.from <= t && t < self.to
    }
    /// True if `t` is set and falls in the period.
    pub fn has_opt(&self, t: Option<Timestamp>) -> bool {
        t.is_some_and(|t| self.has(t))
    }
    /// The period in microseconds, for SQL.
    pub fn micros(&self) -> (i64, i64) {
        (self.from.as_microsecond(), self.to.as_microsecond())
    }
}

/// A statistic's value for one period.
#[derive(Debug, Clone, PartialEq)]
pub enum Val {
    /// How many.
    Count(i64),
    /// A measurement (an average, a total in some unit); `None` when there is nothing to measure.
    Num(Option<f64>, &'static str),
    /// Amounts of money by currency code.
    Money(BTreeMap<String, Decimal>),
    /// A word (the busiest module).
    Text(String),
}

impl Val {
    /// The mean of `xs` in `unit`, or nothing.
    pub fn mean(xs: impl IntoIterator<Item = f64>, unit: &'static str) -> Self {
        let (sum, n) = xs.into_iter().fold((0.0, 0u32), |(s, n), x| (s + x, n + 1));
        Val::Num((n > 0).then(|| sum / f64::from(n)), unit)
    }
    /// A count of the items that pass.
    pub fn count<T>(xs: &[T], f: impl Fn(&T) -> bool) -> Self {
        Val::Count(xs.iter().filter(|x| f(x)).count() as i64)
    }
    /// The value as text: `12`, `3.5 d`, `1,234.50 EUR · 20.00 USD`, `—`.
    pub fn text(&self) -> String {
        match self {
            Val::Count(n) => n.to_string(),
            Val::Num(None, _) => "—".into(),
            Val::Num(Some(v), u) => {
                let s = if v.fract().abs() < 1e-9 && v.abs() >= 10.0 { format!("{v:.0}") } else { format!("{v:.1}") };
                if u.is_empty() { s } else { format!("{s} {u}") }
            }
            Val::Money(m) if m.is_empty() => "0".into(),
            Val::Money(m) => {
                let mut v: Vec<(&String, &Decimal)> = m.iter().collect();
                v.sort_by_key(|(_, a)| std::cmp::Reverse(a.abs()));
                v.iter().map(|(c, a)| format!("{} {c}", a.round_dp(2))).collect::<Vec<_>>().join(" · ")
            }
            Val::Text(t) => t.clone(),
        }
    }
    /// The size of the value for bars (the largest amount for money); `None` for words.
    pub fn size(&self) -> Option<f64> {
        match self {
            Val::Count(n) => Some(*n as f64),
            Val::Num(v, _) => Some(v.unwrap_or(0.0)),
            Val::Money(m) => Some(m.values().map(|a| a.abs().to_f64().unwrap_or(0.0)).fold(0.0, f64::max)),
            Val::Text(_) => None,
        }
    }
}

/// Computes a statistic for a period (records are loaded once when the view loads).
pub type Compute = Box<dyn Fn(&Ctx<'_>, &Period) -> StoreResult<Val>>;

/// One statistic of a module.
pub struct Stat {
    /// Its name ("Completed").
    pub name: &'static str,
    /// What it counts, in a sentence.
    pub about: &'static str,
    /// How it is computed.
    pub compute: Compute,
    reach: Reach,
}

impl Stat {
    /// A statistic computed from `f`.
    pub fn new(
        name: &'static str,
        about: &'static str,
        f: impl Fn(&Ctx<'_>, &Period) -> StoreResult<Val> + 'static,
    ) -> Self {
        Self { name, about, compute: Box::new(f), reach: Reach { since: None, ahead: false } }
    }
    /// The first record it counts was on this day (`None`: there is none yet).
    pub fn since(mut self, day: Option<Date>) -> Self {
        self.reach.since = day;
        self
    }
    /// It also counts what is scheduled after today.
    pub fn ahead(mut self) -> Self {
        self.reach.ahead = true;
        self
    }
}

/// A module's statistics, with its records loaded.
pub type Defs = fn(&Ctx<'_>) -> StoreResult<Vec<Stat>>;

/// A statistic's value over one of the periods.
#[derive(Debug, Clone, PartialEq)]
pub struct Measure {
    /// The first day counted.
    pub first: Date,
    /// The last day counted.
    pub last: Date,
    /// The value.
    pub value: Val,
}

impl Measure {
    /// How many days were counted.
    pub fn days(&self) -> i64 {
        i64::from((self.last - self.first).get_days()) + 1
    }
}

/// One statistic over periods A and B: what was measured, or why the period doesn't suit it.
#[derive(Debug, Clone, PartialEq)]
pub struct Compared {
    /// The statistic.
    pub name: &'static str,
    /// Its value for A and B, or the reason there is none.
    pub sides: [Result<Measure, String>; 2],
}

impl Compared {
    /// Both sides have a value but cover different numbers of days: show the days beside each.
    pub fn uneven(&self) -> bool {
        matches!(&self.sides, [Ok(a), Ok(b)] if a.days() != b.days())
    }
    /// The larger [`Val::size`], for scaling the bars.
    pub fn max(&self) -> f64 {
        self.sides.iter().flatten().filter_map(|m| m.value.size()).fold(0.0, f64::max)
    }
}

/// The compared statistics.
#[derive(Debug, Clone, PartialEq)]
pub struct Comparison {
    /// Periods A and B as typed.
    pub periods: [String; 2],
    /// The picked statistics, or the selected one.
    pub rows: Vec<Compared>,
    /// How many are picked (0: the selected one is shown).
    pub picked: usize,
}

/// The Stats sub-view of one module.
pub struct Stats {
    defs: Defs,
    /// Periods A and B as typed; parsed again at every load, so `this month` stays current.
    specs: RefCell<[String; 2]>,
    /// Picked statistics, in the order they were picked.
    picked: RefCell<Vec<&'static str>>,
    /// Every statistic at the last load.
    table: RefCell<Vec<(Reach, Compared)>>,
}

impl Stats {
    /// The Stats view for a module's statistics.
    pub fn new(defs: Defs) -> Self {
        Self {
            defs,
            specs: RefCell::new(["this month".into(), "last month".into()]),
            picked: RefCell::default(),
            table: RefCell::default(),
        }
    }

    /// Periods A and B as typed.
    pub fn periods(&self) -> [String; 2] {
        self.specs.borrow().clone()
    }

    /// The statistics on show: the picked ones, or the selected one.
    fn shown(&self, selected: Option<&Item>) -> Vec<(Reach, Compared)> {
        let (picked, table) = (self.picked.borrow(), self.table.borrow());
        if picked.is_empty() {
            table.iter().filter(|(_, c)| selected.is_some_and(|i| i.title == c.name)).cloned().collect()
        } else {
            picked.iter().filter_map(|p| table.iter().find(|(_, c)| c.name == *p)).cloned().collect()
        }
    }

    /// Whether `days` can be compared with `other` for at least one statistic on show; if not,
    /// why. The statistics it doesn't suit say so themselves.
    fn usable(&self, days: Days, other: Option<Days>, sel: Option<&Item>, today: Date) -> Result<(), String> {
        if other.is_some_and(|o| o.same(&days)) {
            return Err(SAME.into());
        }
        let mut why = None;
        for (reach, _) in self.shown(sel) {
            match reach.fit(days, today) {
                Ok(fit) if other.is_some_and(|o| reach.fit(o, today) == Ok(fit)) => {
                    why.get_or_insert(SAME.to_string());
                }
                Ok(_) => return Ok(()),
                Err(e) => {
                    why.get_or_insert(e);
                }
            }
        }
        why.map_or(Ok(()), Err)
    }

    /// Whether `text` can be period `side` beside the other one, for the statistics on show;
    /// if not, why.
    pub fn check(&self, side: Side, text: &str, selected: Option<&Item>, c: &dyn Clock) -> Result<(), String> {
        let now = c.now_civil();
        let other = Days::parse(&self.specs.borrow()[side.other() as usize], now).ok();
        self.usable(Days::parse(text, now)?, other, selected, now.date())
    }

    /// Sets period `side`, if [`Stats::check`] agrees. Load the view again to see the values.
    pub fn set(&self, side: Side, text: &str, selected: Option<&Item>, c: &dyn Clock) -> Result<(), String> {
        self.check(side, text, selected, c)?;
        self.specs.borrow_mut()[side as usize] = text.trim().to_string();
        Ok(())
    }

    /// Why `day` can't be picked for period `side`; `None` if it can. Without `start` the day
    /// is the period's first; with it, the last of a period from `start`.
    pub fn day_problem(
        &self,
        side: Side,
        start: Option<Date>,
        day: Date,
        selected: Option<&Item>,
        c: &dyn Clock,
    ) -> Option<String> {
        if start.is_some_and(|s| day < s) {
            return Some("must be on or after the first day".into());
        }
        let days = Days { first: start.unwrap_or(day), last: day, exact: (true, true) };
        // One day alone may be the other period too; a first day can still grow into another.
        let other = start.and_then(|_| Days::parse(&self.specs.borrow()[side.other() as usize], c.now_civil()).ok());
        self.usable(days, other, selected, c.today()).err()
    }
}

/// `s` over both periods.
fn compare(cx: &Ctx<'_>, s: &Stat, days: &[Result<Days, String>; 2]) -> StoreResult<Compared> {
    let today = cx.clock.today();
    let fit = |d: &Result<Days, String>| d.clone().and_then(|d| s.reach.fit(d, today));
    let (a, mut b) = (fit(&days[0]), fit(&days[1]));
    if a.is_ok() && a == b {
        b = Err(SAME.into());
    }
    let measure = |f: Result<(Date, Date), String>| -> StoreResult<Result<Measure, String>> {
        Ok(match f {
            Ok((first, last)) => {
                Ok(Measure { first, last, value: (s.compute)(cx, &Period::days(first, last, cx.clock))? })
            }
            Err(e) => Err(e),
        })
    };
    Ok(Compared { name: s.name, sides: [measure(a)?, measure(b)?] })
}

/// A stable row id for a statistic's name.
fn stat_id(name: &str) -> Id {
    let h = name.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    Id(uuid::Uuid::from_u64_pair(0x5354_4154_5300_0000, h))
}

impl View for Stats {
    fn name(&self) -> &'static str {
        "Stats"
    }
    fn columns(&self) -> Vec<Col> {
        vec![always("Statistic", W::Flex(16)), always("Value", W::Fixed(16))]
    }
    fn load(&self, cx: &Ctx<'_>, _archived: bool) -> StoreResult<Vec<Item>> {
        let now = cx.clock.now_civil();
        let days = self.specs.borrow().each_ref().map(|t| Days::parse(t, now));
        let mut table = vec![];
        let mut items = vec![];
        for s in (self.defs)(cx)? {
            let c = compare(cx, &s, &days)?;
            let picked = self.picked.borrow().contains(&s.name);
            let mut details = vec![Detail::Text(s.about.to_string())];
            for (side, m) in ["A", "B"].iter().zip(&c.sides) {
                if let Err(why) = m {
                    details.push(Detail::Kv(format!("Period {side}"), why.clone(), Tone::Warn));
                }
            }
            items.push(Item {
                id: stat_id(s.name),
                record: "",
                glyph: if picked { ("●", Tone::Ok) } else { ("·", Tone::Dim) },
                cells: vec![Cell::text(s.name), Cell::text(c.sides[0].as_ref().map_or("—".into(), |m| m.value.text()))],
                status: String::new(),
                title: s.name.to_string(),
                details,
                archived: false,
            });
            table.push((s.reach, c));
        }
        *self.table.borrow_mut() = table;
        Ok(items)
    }
    fn stats(&self) -> Option<&Stats> {
        Some(self)
    }
    fn actions(&self) -> Vec<(Action, &'static str)> {
        vec![
            (Action::PickStat, "pick to compare"),
            (Action::SetPeriods, "periods"),
            (Action::ClearPicks, "clear picks"),
        ]
    }
    fn empty(&self) -> &'static str {
        "no statistics here"
    }
    fn lifecycle(&self) -> bool {
        false
    }
    fn side_list(&self) -> bool {
        true
    }
    fn chart(&self, it: &Item) -> Option<Chart> {
        Some(Chart::Comparison(Rc::new(Comparison {
            periods: self.periods(),
            rows: self.shown(Some(it)).into_iter().map(|(_, c)| c).collect(),
            picked: self.picked.borrow().len(),
        })))
    }
    fn act(&self, _cx: &Ctx<'_>, action: Action, it: Option<&Item>) -> Act {
        match action {
            Action::PickStat => {
                let Some(it) = it else { return Act::Unhandled };
                let Some(name) = self.table.borrow().iter().map(|(_, c)| c.name).find(|n| *n == it.title) else {
                    return Act::Unhandled;
                };
                let mut p = self.picked.borrow_mut();
                if let Some(i) = p.iter().position(|n| *n == name) {
                    p.remove(i);
                } else {
                    p.push(name);
                }
                Act::Ok(format!("{} picked", p.len()))
            }
            Action::ClearPicks => {
                self.picked.borrow_mut().clear();
                Act::Ok("no stats picked: the selected one is shown".into())
            }
            Action::SetPeriods => Act::Ask(
                Ask::new("two periods, separated by ;", crate::form::Kind::Text, "periods")
                    .prefill(self.specs.borrow().join("; ")),
            ),
            _ => Act::Unhandled,
        }
    }
    fn answer(&self, cx: &Ctx<'_>, tag: &'static str, it: Option<&Item>, text: &str) -> Act {
        if tag != "periods" {
            return Act::Unhandled;
        }
        let parts: Vec<&str> = text.split(';').map(str::trim).filter(|s| !s.is_empty()).collect();
        let [a, b] = parts[..] else {
            return Act::Err("give two periods, e.g. this month; last month".into());
        };
        let now = cx.clock.now_civil();
        let both = Days::parse(a, now).map_err(|e| format!("{a}: {e}")).and_then(|da| {
            let db = Days::parse(b, now).map_err(|e| format!("{b}: {e}"))?;
            self.usable(da, None, it, now.date()).map_err(|e| format!("{a}: {e}"))?;
            self.usable(db, Some(da), it, now.date()).map_err(|e| format!("{b}: {e}"))
        });
        if let Err(e) = both {
            return Act::Err(e);
        }
        *self.specs.borrow_mut() = [a.to_string(), b.to_string()];
        Act::Ok(format!("comparing {a} · {b}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_read_plainly() {
        assert_eq!(Val::Count(12).text(), "12");
        assert_eq!(Val::Num(Some(3.25), "d").text(), "3.2 d");
        assert_eq!(Val::Num(Some(40.0), "h").text(), "40 h");
        assert_eq!(Val::Num(None, "d").text(), "—");
        let m =
            BTreeMap::from([("EUR".to_string(), Decimal::new(123450, 2)), ("USD".to_string(), Decimal::new(20, 0))]);
        assert_eq!(Val::Money(m).text(), "1234.50 EUR · 20 USD");
        assert_eq!(Val::mean([1.0, 2.0, 6.0], "d"), Val::Num(Some(3.0), "d"));
    }
}
