//! Pickers shown under the form while a field is being edited:
//! a month calendar (ratatui's `Monthly` widget) for dates, and a filterable single- or
//! multi-select list for choices. Typing and picking stay in sync: a date typed on the command
//! line moves the calendar cursor, and moving the cursor rewrites the command line.

use idazmahai_core::time::{Date, DateTime, Time};

use super::form::{Field, Kind, Opt};
use crate::input::{DateMode, fmt_dt, parse_date_in, parse_datetime_in};

/// The calendar cursor (and the time, for date-time fields).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Calendar {
    /// Highlighted day.
    pub cursor: Date,
    /// Time part for date-time fields.
    pub time: Option<Time>,
    /// The saved value's day, marked `·`.
    pub saved: Option<Date>,
    /// How typed short dates are read (the end of a range counts from its start).
    pub mode: DateMode,
}

impl Calendar {
    /// Moves by `days`.
    pub fn shift_days(&mut self, days: i64) {
        if let Ok(d) = self.cursor.checked_add(jiff::Span::new().days(days)) {
            self.cursor = d;
        }
    }
    /// Moves by `months` (clamped to the month's last day).
    pub fn shift_months(&mut self, months: i64) {
        if let Ok(d) = self.cursor.checked_add(jiff::Span::new().months(months)) {
            self.cursor = d;
        }
    }
    /// Moves the time by `minutes`.
    pub fn shift_minutes(&mut self, minutes: i64) {
        if let Some(t) = self.time {
            self.time = Some(t.wrapping_add(jiff::Span::new().minutes(minutes)));
        }
    }
    /// The command-line text for the cursor.
    pub fn text(&self) -> String {
        match self.time {
            Some(t) => fmt_dt(self.cursor.to_datetime(t)),
            None => self.cursor.to_string(),
        }
    }
}

/// A filterable option list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct List {
    /// All options.
    pub opts: Vec<Opt>,
    /// Several can be selected.
    pub multi: bool,
    /// Selected keys (multi).
    pub selected: Vec<String>,
    /// Highlighted row in [`List::visible`].
    pub cursor: usize,
    /// Filter (the command-line text).
    pub filter: String,
    /// Offers a "+ create" row for the filter text.
    pub can_create: bool,
}

/// A row of the visible list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    /// An option, by index into [`List::opts`].
    Opt(usize),
    /// "+ create `<filter>`".
    Create(String),
}

impl List {
    /// Rows matching the filter; selected options first for multi-select.
    pub fn visible(&self) -> Vec<Row> {
        let f = self.filter.trim().to_lowercase();
        let mut v: Vec<usize> =
            (0..self.opts.len()).filter(|&i| f.is_empty() || self.opts[i].label.to_lowercase().contains(&f)).collect();
        if self.multi {
            v.sort_by_key(|&i| !self.selected.contains(&self.opts[i].key));
        }
        let mut rows: Vec<Row> = v.into_iter().map(Row::Opt).collect();
        if self.can_create && !f.is_empty() && !self.opts.iter().any(|o| o.label.to_lowercase() == f) {
            rows.push(Row::Create(self.filter.trim().to_string()));
        }
        rows
    }
    /// Moves the highlight.
    pub fn move_cursor(&mut self, d: isize) {
        let n = self.visible().len();
        if n > 0 {
            self.cursor = (self.cursor as isize + d).clamp(0, n as isize - 1) as usize;
        }
    }
    /// The highlighted row.
    pub fn current(&self) -> Option<Row> {
        self.visible().get(self.cursor).cloned()
    }
    /// Toggles the highlighted option (multi).
    pub fn toggle(&mut self) {
        if let Some(Row::Opt(i)) = self.current() {
            let k = self.opts[i].key.clone();
            if let Some(p) = self.selected.iter().position(|s| *s == k) {
                self.selected.remove(p);
            } else {
                self.selected.push(k);
            }
        }
    }
    /// Labels of the selected options.
    pub fn selected_labels(&self) -> Vec<String> {
        self.selected
            .iter()
            .map(|k| self.opts.iter().find(|o| o.key == *k).map_or_else(|| k.clone(), |o| o.label.clone()))
            .collect()
    }
}

/// The picker of the field being edited.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Picker {
    /// Date or date-time.
    Calendar(Calendar),
    /// Choice, Multi or Bool.
    List(List),
}

impl Picker {
    /// The picker for a field, initialised from its current value, or `None` for kinds without one.
    pub fn for_field(f: &Field, now: DateTime) -> Option<Self> {
        Self::for_field_in(f, now, DateMode::Next)
    }

    /// Like [`Picker::for_field`], reading dates by `mode`. An empty end of a range opens at its
    /// start.
    pub fn for_field_in(f: &Field, now: DateTime, mode: DateMode) -> Option<Self> {
        let value = f.value();
        let anchor = if let DateMode::From(a) = mode { a } else { now };
        match f.kind {
            Kind::Date => {
                let d = value.and_then(|v| parse_date_in(v, now, mode).ok());
                Some(Picker::Calendar(Calendar {
                    cursor: d.unwrap_or(anchor.date()),
                    time: None,
                    saved: f.saved.as_deref().and_then(|v| parse_date_in(v, now, mode).ok()),
                    mode,
                }))
            }
            Kind::DateTime => {
                let dt = value.and_then(|v| parse_datetime_in(v, now, super::form::END_OF_DAY, mode).ok());
                let saved = f
                    .saved
                    .as_deref()
                    .and_then(|v| parse_datetime_in(v, now, super::form::END_OF_DAY, mode).ok())
                    .map(|d| d.date());
                let dt = dt.unwrap_or(anchor.date().to_datetime(if value.is_none() && anchor != now {
                    anchor.time()
                } else {
                    super::form::END_OF_DAY
                }));
                Some(Picker::Calendar(Calendar { cursor: dt.date(), time: Some(dt.time()), saved, mode }))
            }
            Kind::Choice | Kind::Multi => Some(Picker::List(List {
                opts: f.opts.clone(),
                multi: f.kind == Kind::Multi,
                selected: if f.kind == Kind::Multi {
                    value.unwrap_or_default().split(',').filter(|s| !s.is_empty()).map(String::from).collect()
                } else {
                    vec![]
                },
                cursor: if f.kind == Kind::Choice {
                    f.opts.iter().position(|o| Some(o.key.as_str()) == value).unwrap_or(0)
                } else {
                    0
                },
                filter: String::new(),
                can_create: f.creates.is_some(),
            })),
            Kind::Bool => Some(Picker::List(List {
                opts: vec![Opt::new("yes", "yes"), Opt::new("no", "no")],
                multi: false,
                selected: vec![],
                cursor: usize::from(value != Some("yes")),
                filter: String::new(),
                can_create: false,
            })),
            _ => None,
        }
    }

    /// Follows the command-line text: a parsable date moves the calendar; text filters a list.
    pub fn sync_from_text(&mut self, text: &str, now: DateTime) {
        match self {
            Picker::Calendar(c) => {
                if c.time.is_some() {
                    if let Ok(dt) = parse_datetime_in(text, now, c.time.unwrap_or(super::form::END_OF_DAY), c.mode) {
                        c.cursor = dt.date();
                        c.time = Some(dt.time());
                    }
                } else if let Ok(d) = parse_date_in(text, now, c.mode) {
                    c.cursor = d;
                }
            }
            Picker::List(l) => {
                l.filter = text.to_string();
                l.cursor = 0;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> DateTime {
        "2026-12-14T10:00:00".parse().unwrap()
    }

    #[test]
    fn calendar_follows_typing_and_rewrites_text() {
        let f = Field::new("Due", Kind::DateTime).saved(Some("2026-12-19 17:00"));
        let Some(Picker::Calendar(mut c)) = Picker::for_field(&f, now()) else { panic!() };
        assert_eq!(c.cursor.to_string(), "2026-12-19");
        let mut p = Picker::Calendar(c.clone());
        p.sync_from_text("2026-12-22 09:30", now());
        let Picker::Calendar(c2) = &p else { panic!() };
        assert_eq!(c2.text(), "2026-12-22 09:30");
        c.shift_days(7);
        c.shift_months(1);
        c.shift_minutes(-30);
        assert_eq!(c.text(), "2027-01-26 16:30");
    }

    #[test]
    fn list_filters_toggles_and_offers_create() {
        let f = Field::new("Tags", Kind::Multi)
            .opts(vec![Opt::new("a", "admin"), Opt::new("t", "travel")])
            .saved(Some("t"));
        let Some(Picker::List(mut l)) = Picker::for_field(&f, now()) else { panic!() };
        assert_eq!(l.selected, ["t"]);
        assert_eq!(l.visible()[0], Row::Opt(1), "selected first");
        l.can_create = true;
        l.filter = "gov".into();
        assert_eq!(l.visible(), [Row::Create("gov".into())]);
        l.filter = "adm".into();
        l.cursor = 0;
        l.toggle();
        assert_eq!(l.selected_labels(), ["travel", "admin"]);
    }
}
