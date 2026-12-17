//! The Stats sub-view that every module except Notifications has (the last sub-view, `[` /
//! `]`). The right pane lists the module's statistics (scroll with `j` / `k` or the arrows);
//! the main pane compares the highlighted one, or every one picked with `Space`, across up to
//! three periods set with `p` (`this month; last month`, `jan..jun; jan..today`, …).
//!
//! Each statistic is computed from the records (and, for edits and activity, the change log)
//! when the view loads; nothing is cached or stored.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use idazmahai_core::Id;
use idazmahai_core::time::{Clock, Timestamp, instant};
use idazmahai_store::StoreResult;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;

use super::screen::*;
use super::style::{ACCENT, DIM, FG, OK};

/// At most this many periods are compared.
pub const MAX_PERIODS: usize = 3;

/// A time window: `from` (inclusive) to `to` (exclusive), with the words it was given as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Period {
    /// What the user typed (`jan..jun`).
    pub label: String,
    /// Start.
    pub from: Timestamp,
    /// End (exclusive).
    pub to: Timestamp,
}

impl Period {
    /// Parses `spec` (see [`crate::input::parse_period`]) in the clock's time zone.
    pub fn parse(spec: &str, c: &dyn Clock) -> anyhow::Result<Self> {
        let b = crate::input::parse_period(spec, c.now_civil())?;
        Ok(Self { label: spec.trim().to_string(), from: instant(b.from, &c.tz()), to: instant(b.to, &c.tz()) })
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
}

impl Stat {
    /// A statistic computed from `f`.
    pub fn new(
        name: &'static str,
        about: &'static str,
        f: impl Fn(&Ctx<'_>, &Period) -> StoreResult<Val> + 'static,
    ) -> Self {
        Self { name, about, compute: Box::new(f) }
    }
}

/// A module's statistics, with its records loaded.
pub type Defs = fn(&Ctx<'_>) -> StoreResult<Vec<Stat>>;

/// The values of the compared statistics, drawn in the main pane.
#[derive(Debug, Clone, PartialEq)]
pub struct Comparison {
    /// The periods' labels, in order.
    pub periods: Vec<String>,
    /// `(statistic, value per period)`.
    pub rows: Vec<(String, Vec<Val>)>,
    /// How many are picked (0: the highlighted one is shown).
    pub picked: usize,
}

/// The Stats sub-view of one module.
pub struct Stats {
    defs: Defs,
    /// The periods as typed; parsed again at every load, so `this month` stays current.
    specs: RefCell<Vec<String>>,
    /// Picked statistics, in the order they were picked.
    picked: RefCell<Vec<&'static str>>,
    /// Every statistic's values at the last load.
    table: RefCell<Vec<(&'static str, Vec<Val>)>>,
    /// The parsed periods' labels at the last load.
    labels: RefCell<Vec<String>>,
}

impl Stats {
    /// The Stats view for a module's statistics.
    pub fn new(defs: Defs) -> Self {
        Self {
            defs,
            specs: RefCell::new(vec!["this month".into(), "last month".into()]),
            picked: RefCell::default(),
            table: RefCell::default(),
            labels: RefCell::default(),
        }
    }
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
        vec![col("STAT", W::Flex(16), 0), col("VALUE", W::Fixed(16), 0)]
    }
    fn load(&self, cx: &Ctx<'_>, _archived: bool) -> StoreResult<Vec<Item>> {
        let periods: Vec<Period> = self.specs.borrow().iter().filter_map(|s| Period::parse(s, cx.clock).ok()).collect();
        let stats = (self.defs)(cx)?;
        let mut table = vec![];
        let mut items = vec![];
        for s in &stats {
            let vals = periods.iter().map(|p| (s.compute)(cx, p)).collect::<StoreResult<Vec<Val>>>()?;
            let picked = self.picked.borrow().contains(&s.name);
            items.push(Item {
                id: stat_id(s.name),
                record: "",
                glyph: if picked { ("●", Tone::Ok) } else { ("·", Tone::Dim) },
                cells: vec![Cell::text(s.name), Cell::text(vals.first().map(Val::text).unwrap_or_default())],
                status: String::new(),
                title: s.name.to_string(),
                details: vec![Detail::Text(s.about.to_string())],
                archived: false,
            });
            table.push((s.name, vals));
        }
        *self.labels.borrow_mut() = periods.into_iter().map(|p| p.label).collect();
        *self.table.borrow_mut() = table;
        Ok(items)
    }
    fn keys(&self) -> Vec<(&'static str, &'static str)> {
        vec![("Space", "pick to compare"), ("p", "periods"), ("x", "clear picks")]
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
    fn canvas(&self, it: &Item) -> Option<Rc<dyn Canvas>> {
        let picked = self.picked.borrow();
        let table = self.table.borrow();
        let rows: Vec<(String, Vec<Val>)> = if picked.is_empty() {
            table.iter().filter(|(n, _)| *n == it.title).map(|(n, v)| (n.to_string(), v.clone())).collect()
        } else {
            picked
                .iter()
                .filter_map(|p| table.iter().find(|(n, _)| n == p))
                .map(|(n, v)| (n.to_string(), v.clone()))
                .collect()
        };
        Some(Rc::new(Comparison { periods: self.labels.borrow().clone(), rows, picked: picked.len() }))
    }
    fn act(&self, _cx: &Ctx<'_>, key: char, it: Option<&Item>) -> Act {
        match key {
            ' ' => {
                let Some(it) = it else { return Act::Unhandled };
                let Some(name) = self.table.borrow().iter().map(|(n, _)| *n).find(|n| *n == it.title) else {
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
            'x' => {
                self.picked.borrow_mut().clear();
                Act::Ok("no stats picked: the highlighted one is shown".into())
            }
            'p' => Act::Ask(
                Ask::new(
                    format!("periods (up to {MAX_PERIODS}, separated by ;)"),
                    crate::tui::form::Kind::Text,
                    "periods",
                )
                .prefill(self.specs.borrow().join("; ")),
            ),
            _ => Act::Unhandled,
        }
    }
    fn answer(&self, cx: &Ctx<'_>, tag: &'static str, _it: Option<&Item>, text: &str) -> Act {
        if tag != "periods" {
            return Act::Unhandled;
        }
        let specs: Vec<String> = text.split(';').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
        if specs.is_empty() {
            return Act::Err("give at least one period, e.g. this month".into());
        }
        if specs.len() > MAX_PERIODS {
            return Act::Err(format!("at most {MAX_PERIODS} periods"));
        }
        for s in &specs {
            if let Err(e) = Period::parse(s, cx.clock) {
                return Act::Err(format!("{s}: {e}"));
            }
        }
        let msg = format!("comparing {}", specs.join(" · "));
        *self.specs.borrow_mut() = specs;
        Act::Ok(msg)
    }
}

fn put(buf: &mut Buffer, x: u16, y: u16, s: &str, w: u16, style: Style) {
    if w > 0 {
        buf.set_stringn(x, y, s, w as usize, style);
    }
}

/// A bar of `frac` (0–1) of `w` cells, in eighths.
fn bar(frac: f64, w: u16) -> String {
    const PART: [&str; 8] = ["", "▏", "▎", "▍", "▌", "▋", "▊", "▉"];
    let eighths = (frac.clamp(0.0, 1.0) * f64::from(w) * 8.0).round() as usize;
    let mut s = "█".repeat(eighths / 8);
    s.push_str(PART[eighths % 8]);
    s
}

impl Canvas for Comparison {
    fn draw(&self, area: Rect, buf: &mut Buffer) {
        if area.width < 20 || area.height < 4 {
            return;
        }
        let (x0, w) = (area.x + 1, area.width - 2);
        let head = if self.picked == 0 {
            "the highlighted stat · [Space] pick several · [p] periods".to_string()
        } else {
            format!("{} picked · [Space] pick or drop · [x] clear · [p] periods", self.picked)
        };
        put(buf, x0, area.y, &head, w, Style::default().fg(DIM));
        let mut y = area.y + 2;
        let bottom = area.y + area.height;
        if self.periods.is_empty() {
            put(buf, x0, y, "no valid period: press [p]", w, Style::default().fg(DIM));
            return;
        }
        let label_w = self.periods.iter().map(|p| p.chars().count()).max().unwrap_or(0).clamp(6, 24) as u16;
        for (name, vals) in &self.rows {
            if y + 1 >= bottom {
                break;
            }
            put(buf, x0, y, name, w, Style::default().fg(FG).add_modifier(Modifier::BOLD));
            y += 1;
            let max = vals.iter().filter_map(Val::size).fold(0.0, f64::max);
            let texts: Vec<String> = vals.iter().map(Val::text).collect();
            let val_w = texts.iter().map(|t| t.chars().count()).max().unwrap_or(1).min(40) as u16;
            for (i, (label, (v, text))) in self.periods.iter().zip(vals.iter().zip(&texts)).enumerate() {
                if y >= bottom {
                    break;
                }
                let colour = [ACCENT, OK, super::style::WARN][i % 3];
                put(buf, x0 + 2, y, label, label_w, Style::default().fg(DIM));
                let vx = x0 + 3 + label_w;
                put(buf, vx, y, &format!("{text:>width$}", width = val_w as usize), val_w, Style::default().fg(FG));
                let bx = vx + val_w + 2;
                let bw = (x0 + w).saturating_sub(bx);
                if let Some(size) = v.size()
                    && max > 0.0
                    && bw > 0
                {
                    put(buf, bx, y, &bar(size.abs() / max, bw), bw, Style::default().fg(colour));
                }
                y += 1;
            }
            y += 1;
        }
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
        assert_eq!(bar(0.5, 4), "██");
        assert_eq!(bar(1.0 / 16.0, 4), "▎");
    }

    #[test]
    fn comparison_draws_one_bar_per_period() {
        let c = Comparison {
            periods: vec!["jan..jun".into(), "jan..today".into()],
            rows: vec![("Completed".into(), vec![Val::Count(10), Val::Count(20)])],
            picked: 0,
        };
        let mut buf = Buffer::empty(Rect::new(0, 0, 60, 8));
        c.draw(buf.area, &mut buf);
        let text: String = buf.content().iter().map(|c| c.symbol()).collect();
        assert!(text.contains("Completed") && text.contains("jan..jun") && text.contains("jan..today"));
        let bars: Vec<usize> = (0..8)
            .map(|y| (0..60).filter(|&x| buf[(x as u16, y as u16)].symbol() == "█").count())
            .filter(|&n| n > 0)
            .collect();
        assert_eq!(bars.len(), 2);
        assert!(bars[1] > bars[0] && bars[1] <= bars[0] * 2 + 1, "twice as long: {bars:?}");
    }
}
