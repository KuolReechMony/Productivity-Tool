//! The generic edit form. A [`Form`] is a list of [`Field`]s holding
//! staged text values plus a `plan` function supplied by the module. On every change the plan
//! runs as a dry run: it parses the fields through [`Vals`] and calls the real core methods.
//! Each problem is attached to the field that caused it, so the Changes pane can show, per
//! field, whether it is valid. Saving runs the plan again and executes the returned [`SaveFn`]
//! in one transaction.

use std::future::Future;
use std::pin::Pin;
use std::str::FromStr;

use idazmahai_core::time::{Clock, Date, DateTime, SpanVal, Time};
use idazmahai_core::types::{Availability, CurrencyCode, Email, Markdown, Money, NonEmptyString, Percent, PhoneNumber};
use idazmahai_core::{DomainError, DomainResult, Id};
use idazmahai_store::{StoreResult, WriteTx};
use rust_decimal::Decimal;

use crate::input::{DateMode, fmt_dt, parse_date_in, parse_datetime_in, parse_period, parse_span};
use crate::limits::Limits;

/// The future a [`SaveFn`] returns; resolves to the id to select afterwards.
pub type SaveFut<'a> = Pin<Box<dyn Future<Output = StoreResult<Option<Id>>> + 'a>>;
/// Writes a plan inside an open transaction.
pub type SaveFn = Box<dyn for<'a, 'b> FnOnce(&'a mut WriteTx<'b>) -> SaveFut<'a>>;

/// What a successful dry run produced.
pub enum Out {
    /// Saving would change nothing.
    NoChange,
    /// The writes to perform.
    Save(SaveFn),
}

/// Wraps a write closure as [`Out::Save`] (the helper fixes the closure's signature).
pub fn save<F>(f: F) -> Out
where
    F: for<'a, 'b> FnOnce(&'a mut WriteTx<'b>) -> SaveFut<'a> + 'static,
{
    Out::Save(Box::new(f))
}

/// Saves a list of `(action, record after the step)` with a typed `save_*` store method, one
/// change-log entry per step. `$before` is the record as loaded.
#[macro_export]
macro_rules! save_steps {
    ($before:expr, $steps:expr, $id:expr, $method:ident) => {{
        let before = $before;
        let steps = $steps;
        let id: idazmahai_core::Id = $id;
        if steps.is_empty() {
            $crate::form::Out::NoChange
        } else {
            $crate::form::save(move |tx| {
                Box::pin(async move {
                    let mut prev = &before;
                    for (a, d) in &steps {
                        tx.$method(a, prev, d).await?;
                        prev = d;
                    }
                    Ok(Some(id))
                })
            })
        }
    }};
}

/// How a field's text is typed and checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// One line of text.
    Text,
    /// Multi-line text or Markdown.
    Long,
    /// Date and time (calendar picker).
    DateTime,
    /// Date (calendar picker).
    Date,
    /// Time of day (`17:00`).
    Time,
    /// Duration (`1h30m`).
    Span,
    /// Amount with optional currency (`42.50`, `42.50 EUR`).
    Money,
    /// Currency code (`EUR`).
    Currency,
    /// Decimal number.
    Decimal,
    /// Percentage (`12.5`).
    Percent,
    /// Whole number.
    Int,
    /// Yes / no.
    Bool,
    /// One option from a list (picker).
    Choice,
    /// Several options from a list (multi-select picker).
    Multi,
    /// Web address.
    Url,
    /// E-mail address.
    Email,
    /// Phone number.
    Phone,
    /// Opening-hours expression (`Mo-Fr 09:00-17:00`).
    Hours,
}

impl Kind {
    /// True for fields that hold several lines.
    pub fn multiline(self) -> bool {
        self == Kind::Long
    }
    /// True if a picker opens under the form.
    pub fn has_picker(self) -> bool {
        matches!(self, Kind::Date | Kind::DateTime | Kind::Choice | Kind::Multi | Kind::Bool)
    }
    /// Syntax hint shown while typing.
    pub fn hint(self) -> &'static str {
        match self {
            Kind::Text => "text",
            Kind::Long => "text, several lines",
            Kind::DateTime => "2026-12-22 17:00 · fri 17:00 · tomorrow 9 · +2h",
            Kind::Date => "2026-12-22 · 12-22 · +3d · mon · today",
            Kind::Time => "17:00 · 5pm",
            Kind::Span => "30m · 1h30m · 2d",
            Kind::Money => "42.50 or 42.50 EUR",
            Kind::Currency => "EUR · USD · GBP",
            Kind::Decimal | Kind::Percent => "a number",
            Kind::Int => "a whole number",
            Kind::Bool => "y / n",
            Kind::Choice | Kind::Multi => "type to filter",
            Kind::Url => "https://…",
            Kind::Email => "name@example.com",
            Kind::Phone => "+49 30 1234567",
            Kind::Hours => "Mo-Fr 09:00-17:00",
        }
    }
}

/// One option of a Choice/Multi field: stored key and what the user sees.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opt {
    /// Stored value (an id or an enum name).
    pub key: String,
    /// Display label.
    pub label: String,
}

impl Opt {
    /// An option.
    pub fn new(key: impl Into<String>, label: impl Into<String>) -> Self {
        Self { key: key.into(), label: label.into() }
    }
    /// Options for an enum whose keys are its `Debug` names.
    pub fn enums<T: std::fmt::Debug>(v: &[T]) -> Vec<Opt> {
        v.iter().map(|x| Opt::new(format!("{x:?}"), split_camel(&format!("{x:?}")))).collect()
    }
}

/// `InProgress` → `In progress`, `Practice1` → `Practice 1`.
pub fn split_camel(s: &str) -> String {
    let mut out = String::new();
    let mut digit = false;
    for (i, c) in s.chars().enumerate() {
        let number = c.is_ascii_digit() && !digit;
        digit = c.is_ascii_digit();
        if i > 0 && (c.is_uppercase() || number) {
            out.push(' ');
            out.extend(c.to_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// What kind of record the "+ create" row of a picker makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Creates {
    /// A Tag (`name`).
    Tag,
    /// A Contact (`name`).
    Contact,
    /// A Location (`name, address`).
    Location,
    /// A Resource (`title https://…`).
    Resource,
}

/// Letters that fit in the options of a [`Field::segmented`] choice.
const SEGMENTS: usize = 30;

/// One row of the edit form.
#[derive(Debug, Clone)]
pub struct Field {
    /// Label.
    pub label: &'static str,
    /// Value type.
    pub kind: Kind,
    /// Must have a value.
    pub required: bool,
    /// Saved value as text (`None` = empty). Choice: option key; Multi: keys joined by `,`.
    pub saved: Option<String>,
    /// Staged value (`Some(None)` = staged clear).
    pub pending: Option<Option<String>>,
    /// Options for Choice/Multi.
    pub opts: Vec<Opt>,
    /// Picker can create a new record of this type.
    pub creates: Option<Creates>,
    /// Shown but not editable (derived or changed through an action).
    pub read_only: bool,
    /// Part of a from/to pair (set with [`Form::range`]).
    pub range: Option<RangeRole>,
    /// The user has typed into this field (a pre-filled default hasn't been touched).
    pub touched: bool,
    /// The text can be looked up in the film provider's catalogue
    /// ([`crate::workspace::Workspace::search_films`]); stage the chosen hit's id.
    pub film_search: bool,
    /// How many thirds of a row it takes (`None`: what suits its kind). The last field of a row
    /// also gets what is left of it.
    pub thirds: Option<u8>,
}

/// A field's part in a from/to pair of dates or date-times.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RangeRole {
    /// The start; the end is the field at this index. Short dates take the nearest day, and a
    /// whole range can be typed here (`dec`, `12-01..12-31`, `fri 18:00..20:00`), which sets both.
    Start(usize),
    /// The end; the start is the field at this index. Short dates and `+3d` / `+2h` count from it.
    End(usize),
}

/// How short dates in field `i` are read: the end of a range counts from its start, the start
/// takes the nearest day, anything else the next one.
pub fn date_mode(fields: &[Field], i: usize, now: DateTime) -> DateMode {
    match fields[i].range {
        Some(RangeRole::Start(_)) => DateMode::Nearest,
        Some(RangeRole::End(s)) => {
            let start = fields[s].value().and_then(|v| match fields[s].kind {
                Kind::Date => parse_date_in(v, now, DateMode::Nearest).ok().map(|d| d.to_datetime(Time::midnight())),
                _ => parse_datetime_in(v, now, START_OF_DAY, DateMode::Nearest).ok(),
            });
            start.map_or(DateMode::Next, DateMode::From)
        }
        None => DateMode::Next,
    }
}

impl Field {
    /// A field with no saved value.
    pub fn new(label: &'static str, kind: Kind) -> Self {
        Self {
            label,
            kind,
            required: false,
            saved: None,
            pending: None,
            opts: vec![],
            creates: None,
            read_only: false,
            range: None,
            touched: false,
            film_search: false,
            thirds: None,
        }
    }
    /// Takes `n` thirds of a row, so that fields that belong together share one.
    pub fn thirds(mut self, n: u8) -> Self {
        self.thirds = Some(n.clamp(1, 3));
        self
    }
    /// A choice between two or three fixed, short answers, which can all be shown at once
    /// instead of in a list. Never one between records: how many there are changes.
    pub fn segmented(&self) -> bool {
        self.kind == Kind::Choice
            && self.creates.is_none()
            && (2..=3).contains(&self.opts.len())
            && self.opts.iter().map(|o| o.label.chars().count()).sum::<usize>() <= SEGMENTS
            && !self.opts.iter().any(|o| o.key.parse::<uuid::Uuid>().is_ok())
    }
    /// Marks the field required.
    pub fn req(mut self) -> Self {
        self.required = true;
        self
    }
    /// Sets the saved value.
    pub fn saved(mut self, v: Option<impl Into<String>>) -> Self {
        self.saved = v.map(Into::into);
        self
    }
    /// Pre-fills a staged value (new records).
    pub fn prefill(mut self, v: impl Into<String>) -> Self {
        self.pending = Some(Some(v.into()));
        self
    }
    /// Sets the picker options.
    pub fn opts(mut self, o: Vec<Opt>) -> Self {
        self.opts = o;
        self
    }
    /// Allows creating records from the picker.
    pub fn creates(mut self, c: Creates) -> Self {
        self.creates = Some(c);
        self
    }
    /// Makes the field read-only.
    pub fn read_only(mut self) -> Self {
        self.read_only = true;
        self
    }
    /// The value the draft would save.
    pub fn value(&self) -> Option<&str> {
        match &self.pending {
            Some(p) => p.as_deref(),
            None => self.saved.as_deref(),
        }
    }
    /// True if a staged value differs from the saved one.
    pub fn changed(&self) -> bool {
        self.pending.as_ref().is_some_and(|p| *p != self.saved)
    }
    /// The value as the user sees it (option labels instead of keys).
    pub fn display(&self) -> String {
        display_value(self.kind, &self.opts, self.value())
    }
    /// The saved value as the user sees it.
    pub fn display_saved(&self) -> String {
        display_value(self.kind, &self.opts, self.saved.as_deref())
    }
}

/// Renders a stored value for display.
pub fn display_value(kind: Kind, opts: &[Opt], v: Option<&str>) -> String {
    let Some(v) = v else { return "∅".into() };
    let label = |k: &str| opts.iter().find(|o| o.key == k).map_or_else(|| k.to_string(), |o| o.label.clone());
    match kind {
        Kind::Choice => label(v),
        Kind::Multi => v.split(',').filter(|s| !s.is_empty()).map(label).collect::<Vec<_>>().join(", "),
        Kind::Bool => {
            if v == "yes" {
                "yes".into()
            } else {
                "no".into()
            }
        }
        _ => v.to_string(),
    }
}

/// The plan function of a form.
pub type PlanFn = Box<dyn Fn(&mut Vals<'_>) -> Option<Out>>;

/// What a field's limits may look at (see [`Form::limit`]): the form's other values.
pub struct Peers<'a> {
    fields: &'a [Field],
    dates: &'a [(usize, DateTime)],
    now: DateTime,
    /// The field was typed into or is being picked now, or the record is new. False when only
    /// another field changed, so that a saved value that was right in its day stays right.
    pub fresh: bool,
    /// The fields asked about, so that changing one of them checks this one again.
    seen: std::cell::RefCell<Vec<usize>>,
}

impl Peers<'_> {
    /// The date-time in field `i`, if there is a readable one.
    pub fn at(&self, i: usize) -> Option<DateTime> {
        self.seen.borrow_mut().push(i);
        let read = self.dates.iter().find(|(f, _)| *f == i).map(|d| d.1);
        // The plan may not read a field that can't change.
        read.or_else(|| read_date(self.fields, i, self.now))
    }
    /// The date in field `i`, if there is a readable one.
    pub fn date(&self, i: usize) -> Option<Date> {
        self.at(i).map(|d| d.date())
    }
    /// The chosen key of field `i`.
    pub fn choice(&self, i: usize) -> Option<&str> {
        self.seen.borrow_mut().push(i);
        self.fields[i].value()
    }
    /// The id chosen in field `i`.
    pub fn id(&self, i: usize) -> Option<Id> {
        self.choice(i)?.parse::<uuid::Uuid>().ok().map(Id)
    }
}

/// Works out the dates a field may hold from the other fields.
type LimitFn = Box<dyn Fn(&Peers<'_>) -> Limits>;

/// Whether a field has a place in the form, given the others.
type ShowFn = Box<dyn Fn(&Peers<'_>) -> bool>;

/// A problem found by the dry run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// The field it belongs to, if known.
    pub field: Option<usize>,
    /// What is wrong, in plain words (no rule IDs).
    pub message: String,
}

/// Field access during a dry run. Getters parse a field and record a problem on failure;
/// required fields that are empty record "required". Use [`Vals::stop`] after reading all
/// fields, then unwrap the required ones with `?`.
pub struct Vals<'a> {
    fields: &'a [Field],
    /// The clock the plan must use.
    pub clock: &'a dyn Clock,
    rules: &'a [(&'static str, usize)],
    /// Problems so far.
    pub problems: Vec<Problem>,
    /// Allowed-but-notable messages.
    pub warnings: Vec<String>,
    /// The dates read so far.
    dates: Dates,
}

/// Date and date-time fields that hold a readable value: `(field, value)`, dates at midnight.
type Dates = Vec<(usize, DateTime)>;

impl<'a> Vals<'a> {
    fn new(fields: &'a [Field], clock: &'a dyn Clock, rules: &'a [(&'static str, usize)]) -> Self {
        Self { fields, clock, rules, problems: vec![], warnings: vec![], dates: vec![] }
    }

    /// Records a problem on field `i` (or the whole form).
    pub fn problem(&mut self, i: Option<usize>, m: impl Into<String>) {
        self.problems.push(Problem { field: i, message: m.into() });
    }

    /// `None` if any problem was recorded (use with `?`).
    pub fn stop(&self) -> Option<()> {
        self.problems.is_empty().then_some(())
    }

    /// True if field `i` has a staged change.
    pub fn changed(&self, i: usize) -> bool {
        self.fields[i].changed()
    }

    /// The raw text of field `i`.
    pub fn raw(&mut self, i: usize) -> Option<&'a str> {
        let f = &self.fields[i];
        let v = f.value().map(str::trim).filter(|s| !s.is_empty());
        if v.is_none() && f.required {
            self.problem(Some(i), "required");
        }
        v
    }

    fn parse<T>(&mut self, i: usize, p: impl FnOnce(&str) -> Result<T, String>) -> Option<T> {
        let v = self.raw(i)?;
        match p(v) {
            Ok(x) => Some(x),
            Err(e) => {
                self.problem(Some(i), e);
                None
            }
        }
    }

    /// Text.
    pub fn text(&mut self, i: usize) -> Option<NonEmptyString> {
        self.parse(i, |s| NonEmptyString::parse(s).map_err(msg))
    }
    /// Markdown (multi-line, kept as typed).
    pub fn markdown(&mut self, i: usize) -> Option<Markdown> {
        let f = &self.fields[i];
        match f.value().filter(|s| !s.trim().is_empty()) {
            Some(v) => Markdown::parse(v).map_err(|e| self.problem(Some(i), msg(e))).ok(),
            None => {
                if f.required {
                    self.problem(Some(i), "required");
                }
                None
            }
        }
    }
    /// Date and time; a bare date gets `default`.
    pub fn datetime(&mut self, i: usize, default: Time) -> Option<DateTime> {
        let now = self.clock.now_civil();
        let mode = date_mode(self.fields, i, now);
        let v = self.parse(i, |s| parse_datetime_in(s, now, default, mode).map_err(|e| e.to_string()));
        self.dates.extend(v.map(|d| (i, d)));
        v
    }
    /// Date.
    pub fn date(&mut self, i: usize) -> Option<Date> {
        let now = self.clock.now_civil();
        let mode = date_mode(self.fields, i, now);
        let v = self.parse(i, |s| parse_date_in(s, now, mode).map_err(|e| e.to_string()));
        self.dates.extend(v.map(|d| (i, d.to_datetime(Time::midnight()))));
        v
    }
    /// Time of day.
    pub fn time(&mut self, i: usize) -> Option<Time> {
        self.parse(i, |s| crate::input::parse_time(s).map_err(|e| e.to_string()))
    }
    /// Duration.
    pub fn span(&mut self, i: usize) -> Option<SpanVal> {
        self.parse(i, |s| parse_span(s).map(SpanVal).map_err(|e| e.to_string()))
    }
    /// Money; `default` currency when none is typed.
    pub fn money(&mut self, i: usize, default: Option<CurrencyCode>) -> Option<Money> {
        self.parse(i, |s| Money::parse(s, default).map_err(msg))
    }
    /// Currency code.
    pub fn currency(&mut self, i: usize) -> Option<CurrencyCode> {
        self.parse(i, |s| idazmahai_core::types::parse_currency(s).map_err(msg))
    }
    /// Decimal.
    pub fn decimal(&mut self, i: usize) -> Option<Decimal> {
        self.parse(i, |s| Decimal::from_str(s).map_err(|_| "expected a number".to_string()))
    }
    /// Percentage.
    pub fn percent(&mut self, i: usize) -> Option<Percent> {
        self.parse(i, |s| Percent::parse(s).map_err(msg))
    }
    /// Whole number in `lo..=hi`.
    pub fn int(&mut self, i: usize, lo: i64, hi: i64) -> Option<i64> {
        self.parse(i, |s| match s.parse::<i64>() {
            Ok(n) if (lo..=hi).contains(&n) => Ok(n),
            _ => Err(format!("expected a whole number from {lo} to {hi}")),
        })
    }
    /// Yes / no (empty = no).
    pub fn bool(&mut self, i: usize) -> bool {
        matches!(self.fields[i].value(), Some("yes"))
    }
    /// The key of a Choice field.
    pub fn choice(&mut self, i: usize) -> Option<&'a str> {
        self.raw(i)
    }
    /// A Choice field parsed with `f` (enum keys are `Debug` names).
    pub fn choice_as<T>(&mut self, i: usize, f: impl FnOnce(&str) -> DomainResult<T>) -> Option<T> {
        self.parse(i, |s| f(s).map_err(msg))
    }
    /// A Choice field holding an id.
    pub fn id(&mut self, i: usize) -> Option<Id> {
        self.parse(i, |s| s.parse::<uuid::Uuid>().map(Id).map_err(|_| "pick one from the list".to_string()))
    }
    /// A Multi field holding ids.
    pub fn ids(&mut self, i: usize) -> Vec<Id> {
        let v = self.raw(i).unwrap_or_default();
        v.split(',').filter_map(|s| s.trim().parse::<uuid::Uuid>().ok()).map(Id).collect()
    }
    /// Web address.
    pub fn url(&mut self, i: usize) -> Option<url::Url> {
        self.parse(i, |s| url::Url::parse(s).map_err(|e| format!("not a web address ({e})")))
    }
    /// E-mail address.
    pub fn email(&mut self, i: usize) -> Option<Email> {
        self.parse(i, |s| Email::parse(s).map_err(msg))
    }
    /// Phone number.
    pub fn phone(&mut self, i: usize) -> Option<PhoneNumber> {
        self.parse(i, |s| PhoneNumber::parse(s).map_err(msg))
    }
    /// Opening hours.
    pub fn hours(&mut self, i: usize) -> Option<Availability> {
        self.parse(i, |s| Availability::parse(s).map_err(msg))
    }

    /// Unwraps a core result. On error, each rule violation is attached to `field` if given,
    /// otherwise to the field the form's rule table names, otherwise to the whole form.
    pub fn ok<T>(&mut self, field: Option<usize>, r: DomainResult<T>) -> Option<T> {
        match r {
            Ok(v) => Some(v),
            Err(e) => {
                for (keys, m) in violations(&e) {
                    let f = field.or_else(|| self.rules.iter().find(|(r, _)| keys.contains(&Some(*r))).map(|x| x.1));
                    self.problem(f, m);
                }
                None
            }
        }
    }

    /// Shorthand for [`Vals::ok`] attached to field `i`.
    pub fn at<T>(&mut self, i: usize, r: DomainResult<T>) -> Option<T> {
        self.ok(Some(i), r)
    }
}

/// `(keys, message)` pairs of a domain error, where keys are the rule ID and the core field
/// name (if the violation names one).
pub fn violations(e: &DomainError) -> Vec<([Option<&'static str>; 2], String)> {
    match e {
        DomainError::Violations(v) => v.iter().map(|x| ([Some(x.rule.0), x.field], x.message.clone())).collect(),
        DomainError::WrongState { from, action } => {
            vec![([None, None], format!("can't {action} while it is {}", split_camel(from).to_lowercase()))]
        }
        DomainError::Invalid { kind, message } => vec![([None, None], format!("{kind}: {message}"))],
    }
}

/// A domain error in plain words (no rule IDs), for toasts.
pub fn plain(e: &DomainError) -> String {
    violations(e).into_iter().map(|(_, m)| m).collect::<Vec<_>>().join("; ")
}

fn msg(e: DomainError) -> String {
    plain(&e)
}

/// The checks' verdict on text that isn't staged yet (see [`Form::preview`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preview {
    /// Broken rules and unreadable values, across the whole form.
    pub problems: Vec<Problem>,
    /// Allowed-but-notable messages.
    pub warnings: Vec<String>,
}

/// What is wrong with `text` as a value of this kind; `None` if it reads well or is empty.
pub fn check_text(kind: Kind, text: &str, clock: &dyn Clock) -> Option<String> {
    let fields = [Field::new("", kind).prefill(text)];
    let mut v = Vals::new(&fields, clock, &[]);
    match kind {
        Kind::Text | Kind::Long | Kind::Choice | Kind::Multi | Kind::Bool => {}
        Kind::DateTime => drop(v.datetime(0, END_OF_DAY)),
        Kind::Date => drop(v.date(0)),
        Kind::Time => drop(v.time(0)),
        Kind::Span => drop(v.span(0)),
        Kind::Money => drop(v.raw(0).map(str::to_string).and_then(|s| {
            // Without a currency the record's own is used when the answer is given.
            let eur = idazmahai_core::types::parse_currency("EUR").ok();
            Money::parse(&s, eur).map_err(|e| v.problem(Some(0), msg(e))).ok()
        })),
        Kind::Currency => drop(v.currency(0)),
        Kind::Decimal => drop(v.decimal(0)),
        Kind::Percent => drop(v.percent(0)),
        Kind::Int => drop(v.int(0, i64::MIN, i64::MAX)),
        Kind::Url => drop(v.url(0)),
        Kind::Email => drop(v.email(0)),
        Kind::Phone => drop(v.phone(0)),
        Kind::Hours => drop(v.hours(0)),
    }
    v.problems.into_iter().next().map(|p| p.message)
}

/// `fields` with `value` typed into field `i` (blank = clear), including what that does to the
/// other end of a from/to pair.
fn staged(fields: &[Field], i: usize, value: &str, now: DateTime) -> Vec<Field> {
    let mut out = fields.to_vec();
    let v = value.trim_end_matches(['\n', '\r']);
    out[i].touched = true;
    if let Some(RangeRole::Start(e)) = fields[i].range
        && let Some((start, end)) = split_range(&fields[i], v, now)
    {
        out[i].pending = Some(Some(start));
        out[e].pending = Some(Some(end));
        out[e].touched = true;
        return out;
    }
    out[i].pending = Some(if v.trim().is_empty() { None } else { Some(v.to_string()) });
    // Moving the start moves an end the user hasn't typed, keeping the same length (an
    // event's default end stays an hour after its start).
    if let Some(RangeRole::Start(e)) = fields[i].range
        && !fields[e].touched
        && let Some((old_start, old_end)) = range_bounds(fields, i, e, now)
        && let Some((new_start, _)) = range_bounds(&out, i, e, now)
        && new_start != old_start
        && let Ok(len) = old_start.until(old_end)
        && let Ok(new_end) = new_start.checked_add(len)
    {
        out[e].pending = Some(Some(match out[e].kind {
            Kind::Date => new_end.date().to_string(),
            _ => fmt_dt(new_end),
        }));
    }
    out
}

/// The start and end of the from/to pair in fields `s` and `e`, if both parse.
fn range_bounds(fields: &[Field], s: usize, e: usize, now: DateTime) -> Option<(DateTime, DateTime)> {
    Some((read_date(fields, s, now)?, read_date(fields, e, now)?))
}

/// The date or date-time in field `i`, if it reads as one.
fn read_date(fields: &[Field], i: usize, now: DateTime) -> Option<DateTime> {
    let v = fields[i].value()?;
    let mode = date_mode(fields, i, now);
    match fields[i].kind {
        Kind::Date => parse_date_in(v, now, mode).ok().map(|d| d.to_datetime(Time::midnight())),
        _ => parse_datetime_in(v, now, START_OF_DAY, mode).ok(),
    }
}

/// A whole range typed into `f`, the start of a from/to pair, as `(start, end)` text: for
/// dates, any period (`dec`, `this month`, `12-01..12-31`, `2026-01-01..2026-06-30`; the
/// end is the last day); for date-times, `A..B` where `B` counts from `A`
/// (`fri 18:00..20:00`, `2026-12-20 10:00..+90m`). `None` for anything else.
fn split_range(f: &Field, v: &str, now: DateTime) -> Option<(String, String)> {
    let t = v.trim();
    let ranged = t.contains("..") || t.to_lowercase().contains(" to ");
    match f.kind {
        Kind::Date => {
            // A single date stays a single date; a period word or a range fills both.
            if !ranged && parse_date_in(t, now, DateMode::Nearest).is_ok() {
                return None;
            }
            let p = parse_period(t, now).ok()?;
            let last = if p.to.time() == Time::midnight() { p.to.date().yesterday().ok()? } else { p.to.date() };
            Some((p.from.date().to_string(), last.to_string()))
        }
        Kind::DateTime if ranged => {
            let (a, b) = t.split_once("..").or_else(|| {
                let i = t.to_lowercase().find(" to ")?;
                Some((&t[..i], &t[i + 4..]))
            })?;
            let start = parse_datetime_in(a, now, START_OF_DAY, DateMode::Nearest).ok()?;
            let end = parse_datetime_in(b, now, END_OF_DAY, DateMode::From(start)).ok()?;
            Some((fmt_dt(start), fmt_dt(end)))
        }
        _ => None,
    }
}

/// An open edit form.
pub struct Form {
    /// Header (`Edit task — Renew passport`).
    pub title: String,
    /// Kind of record (`task`).
    pub record: &'static str,
    /// Rows.
    pub fields: Vec<Field>,
    /// Selected row.
    pub sel: usize,
    /// True for a record that doesn't exist yet.
    pub is_new: bool,
    rules: Vec<(&'static str, usize)>,
    plan: PlanFn,
    limits: Vec<(usize, LimitFn)>,
    shows: Vec<(usize, ShowFn)>,
    /// The fields that have no place in the form right now.
    hidden: Vec<usize>,
    /// What the button that saves says.
    pub save_label: &'static str,
    /// The dates read by the last dry run.
    dates: Dates,
    /// Problems from the last dry run.
    pub problems: Vec<Problem>,
    /// Warnings from the last dry run.
    pub warnings: Vec<String>,
    /// The last dry run found nothing to save.
    pub no_change: bool,
}

impl Form {
    /// A form; add fields with [`Form::field`] and finish with [`Form::plan`].
    pub fn new(title: impl Into<String>, record: &'static str, is_new: bool) -> Self {
        Self {
            title: title.into(),
            record,
            fields: vec![],
            sel: 0,
            is_new,
            rules: vec![],
            plan: Box::new(|_| None),
            limits: vec![],
            shows: vec![],
            hidden: vec![],
            save_label: "Save",
            dates: vec![],
            problems: vec![],
            warnings: vec![],
            no_change: false,
        }
    }
    /// Adds a row.
    pub fn field(mut self, f: Field) -> Self {
        self.fields.push(f);
        self
    }
    /// Makes fields `start` and `end` a from/to pair (see [`RangeRole`]).
    pub fn range(mut self, start: usize, end: usize) -> Self {
        self.fields[start].range = Some(RangeRole::Start(end));
        self.fields[end].range = Some(RangeRole::End(start));
        self
    }
    /// Which field a violation belongs to when a core method checks several fields at once:
    /// `(rule ID or core field name, field index)`.
    pub fn rules(mut self, r: &[(&'static str, usize)]) -> Self {
        self.rules = r.to_vec();
        self
    }
    /// Limits the dates of field `i`: `f` gets the other fields' values, so the limits move with
    /// them. A calendar asks [`Form::day_problem`]; typed text outside the limits is a problem
    /// of the field like any other.
    pub fn limit(mut self, i: usize, f: impl Fn(&Peers<'_>) -> Limits + 'static) -> Self {
        self.limits.push((i, Box::new(f)));
        self
    }
    /// Shows field `i` only while `f` says so, given the other fields' values. A hidden field isn't
    /// drawn or stopped at, and the plan reads it as empty, so a saved value is cleared on save;
    /// what was typed comes back if the field does.
    pub fn show_if(mut self, i: usize, f: impl Fn(&Peers<'_>) -> bool + 'static) -> Self {
        self.shows.push((i, Box::new(f)));
        self
    }
    /// What the button that saves says instead of "Save" (`Record payment`).
    pub fn save_label(mut self, label: &'static str) -> Self {
        self.save_label = label;
        self
    }
    /// Whether field `i` has a place in the form right now (see [`Form::show_if`]).
    pub fn shown(&self, i: usize) -> bool {
        !self.hidden.contains(&i)
    }
    /// The fields as the plan reads them, hidden ones empty, and which those are.
    fn visible(&self, fields: &[Field], now: DateTime) -> (Vec<Field>, Vec<usize>) {
        let mut out = fields.to_vec();
        let mut hidden = vec![];
        for (i, f) in &self.shows {
            if !f(&Peers { fields: &out, dates: &[], now, fresh: true, seen: Default::default() }) {
                out[*i].pending = Some(None);
                out[*i].required = false;
                hidden.push(*i);
            }
        }
        (out, hidden)
    }
    /// Sets the plan, runs the first dry run and selects the first editable field.
    pub fn plan(mut self, clock: &dyn Clock, p: impl Fn(&mut Vals<'_>) -> Option<Out> + 'static) -> Self {
        self.plan = Box::new(p);
        self.revalidate(clock);
        self.sel = (0..self.fields.len()).find(|&i| self.stops_at(i)).unwrap_or(0);
        self
    }

    /// Runs the dry run and returns its outcome.
    pub fn run(&self, clock: &dyn Clock) -> (Option<Out>, Vec<Problem>, Vec<String>) {
        let (out, problems, warnings, _) = self.run_on(&self.fields, clock);
        (out, problems, warnings)
    }

    fn run_on(&self, fields: &[Field], clock: &dyn Clock) -> (Option<Out>, Vec<Problem>, Vec<String>, Dates) {
        let fields = &self.visible(fields, clock.now_civil()).0[..];
        let mut v = Vals::new(fields, clock, &self.rules);
        let mut out = (self.plan)(&mut v);
        // The plan stops at the first unreadable or missing field, so the limits are checked
        // here as well; for a date outside them, their reason is the one shown.
        let mut outside = vec![];
        for (i, f) in &self.limits {
            let (i, field) = (*i, &fields[*i]);
            if field.read_only {
                continue;
            }
            let Some((_, at)) = v.dates.iter().find(|d| d.0 == i) else { continue };
            let fresh = self.is_new || field.changed();
            let peers = Peers { fields, dates: &v.dates, now: clock.now_civil(), fresh, seen: Default::default() };
            let limits = f(&peers);
            if !fresh && !peers.seen.borrow().iter().any(|&p| fields[p].changed()) {
                continue;
            }
            if let Some(message) = limits.problem(field.kind, *at, clock) {
                outside.push(Problem { field: Some(i), message });
            }
        }
        if !outside.is_empty() {
            v.problems.retain(|p| !outside.iter().any(|o| o.field == p.field));
            v.problems.append(&mut outside);
            out = None;
        }
        if out.is_none() && v.problems.is_empty() {
            v.problem(None, "can't be saved");
        }
        (out, v.problems, v.warnings, v.dates)
    }

    /// Why `day` can't be picked for date field `i`, given the other fields; `None` if it can.
    /// A calendar asks this for every day it shows and greys out the ones with a reason. On a
    /// date-time field a day can be picked when some time on it is allowed; the time itself is
    /// checked like typed text ([`Form::preview`]).
    pub fn day_problem(&self, i: usize, day: Date, clock: &dyn Clock) -> Option<String> {
        let field = self.fields.get(i)?;
        if !matches!(field.kind, Kind::Date | Kind::DateTime) {
            return None;
        }
        if field.read_only {
            return Some("can't be changed here".into());
        }
        let (fields, _) = self.visible(&self.fields, clock.now_civil());
        let peers = Peers {
            fields: &fields,
            dates: &self.dates,
            now: clock.now_civil(),
            fresh: true,
            seen: Default::default(),
        };
        self.limits
            .iter()
            .filter(|(f, _)| *f == i)
            .find_map(|(_, limits)| limits(&peers).day_problem(field.kind, day, clock))
    }

    /// Re-runs the dry run and refreshes problems and warnings.
    pub fn revalidate(&mut self, clock: &dyn Clock) {
        let (out, p, w, dates) = self.run_on(&self.fields, clock);
        self.dates = dates;
        self.hidden = self.visible(&self.fields, clock.now_civil()).1;
        self.no_change = matches!(out, Some(Out::NoChange));
        self.problems = p;
        self.warnings = w;
    }

    /// Problems of field `i`.
    pub fn field_problems(&self, i: usize) -> impl Iterator<Item = &str> {
        self.problems.iter().filter(move |p| p.field == Some(i)).map(|p| p.message.as_str())
    }
    /// Problems not tied to a field.
    pub fn general_problems(&self) -> impl Iterator<Item = &str> {
        self.problems.iter().filter(|p| p.field.is_none()).map(|p| p.message.as_str())
    }
    /// True if saving is allowed.
    pub fn can_save(&self) -> bool {
        self.problems.is_empty()
    }
    /// Number of staged changes.
    pub fn changes(&self) -> usize {
        self.fields.iter().filter(|f| f.changed()).count()
    }
    /// True if discarding would lose something.
    pub fn dirty(&self) -> bool {
        self.changes() > 0
    }
    /// Stages `value` for the selected field (blank = clear).
    pub fn stage(&mut self, value: &str, clock: &dyn Clock) {
        self.fields = staged(&self.fields, self.sel, value, clock.now_civil());
        self.revalidate(clock);
    }

    /// What the checks would say with `value` in field `i`, without staging it: call it on every
    /// keystroke to show problems while the user types. The other fields keep their values, so
    /// rules about several fields are checked too.
    pub fn preview(&self, i: usize, value: &str, clock: &dyn Clock) -> Preview {
        let fields = staged(&self.fields, i, value, clock.now_civil());
        let (_, problems, warnings, _) = self.run_on(&fields, clock);
        Preview { problems, warnings }
    }

    /// Drops the selected field's staged value.
    pub fn undo_field(&mut self, clock: &dyn Clock) {
        self.fields[self.sel].pending = None;
        self.revalidate(clock);
    }
    /// Drops all staged values.
    pub fn undo_all(&mut self, clock: &dyn Clock) {
        for f in &mut self.fields {
            f.pending = None;
        }
        self.revalidate(clock);
    }
    /// Whether field `i` can be filled in now.
    fn stops_at(&self, i: usize) -> bool {
        !self.fields[i].read_only && self.shown(i)
    }
    /// Moves the selection to the next/previous editable field.
    pub fn move_sel(&mut self, d: isize) {
        let n = self.fields.len() as isize;
        let mut i = self.sel as isize;
        for _ in 0..n {
            i = (i + d).clamp(0, n - 1);
            if self.stops_at(i as usize) {
                self.sel = i as usize;
                return;
            }
        }
    }
}

/// Default time for date-only input of a due date (`17:00`).
pub const END_OF_DAY: Time = Time::constant(17, 0, 0, 0);
/// Default time for date-only input of a start (`09:00`).
pub const START_OF_DAY: Time = Time::constant(9, 0, 0, 0);
