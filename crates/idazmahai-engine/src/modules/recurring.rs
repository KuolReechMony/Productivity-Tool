//! Tasks and Events → Recurring: the series that make ordinary tasks and events again and again.
//! What is changed here goes for the coming ones; those begun, finished or changed on their own
//! stay as they are.

use std::collections::HashMap;

use idazmahai_core::events::EventData;
use idazmahai_core::recurrence::{
    Day, EventTemplate, NewSeries, Nth, Offsets, Repeat, RepeatFrom, Series, SeriesEnd, SeriesTarget, TaskTemplate,
};
use idazmahai_core::tasks::TaskData;
use idazmahai_core::time::{Clock, Date, DateTime, Span, SpanVal};
use idazmahai_core::{DomainError, DomainResult, Id, Ref};
use idazmahai_store::StoreResult;

use super::common::*;
use super::schedule::{day_names, day_opts};
use crate::action::Action;
use crate::form::{Creates, END_OF_DAY, Field, Form, Kind, Opt, Out, START_OF_DAY, Vals, save};
use crate::input::fmt_span;
use crate::limits::{At, Limits};
use crate::screen::*;

/// The Recurring sub-view of Tasks or Events.
pub struct Recurring(SeriesTarget);

/// Recurring tasks.
pub fn tasks() -> Box<dyn View> {
    Box::new(Recurring(SeriesTarget::Task))
}

/// Recurring events.
pub fn events() -> Box<dyn View> {
    Box::new(Recurring(SeriesTarget::Event))
}

/// Tasks are made a month ahead, so that they don't fill the list of open ones.
const TASKS_AHEAD: i32 = 1;
/// Events are made a year ahead, so that the calendar has them.
const EVENTS_AHEAD: i32 = 12;
/// How many coming dates there are to choose from when one is skipped.
const CHOICES: usize = 20;

/// The form's field for the title.
pub const TITLE: usize = 0;
/// The form's field for when the first one is due or starts.
pub const FIRST: usize = 1;
/// The form's field for when the first event ends.
pub const END: usize = 2;
/// The form's field for how long before it is due a task can be started.
pub const LEAD: usize = 3;
/// The form's field for the unit it repeats in.
pub const REPEATS: usize = 4;
/// The form's field for every how many of them.
pub const EVERY: usize = 5;
/// The form's field for the weekdays.
pub const DAYS: usize = 6;
/// The form's field for what the next task counts from.
pub const COUNTS: usize = 7;
/// The form's field for how it ends.
pub const ENDS: usize = 8;
/// The form's field for the last date.
pub const UNTIL: usize = 9;
/// The form's field for how many there are.
pub const TIMES: usize = 10;
/// The form's field for the description.
pub const DESC: usize = 11;
/// The form's field for a task's estimate.
pub const EST: usize = 12;
/// The form's field for the places.
pub const LOCS: usize = 13;
/// The form's field for the tags.
pub const TAGS: usize = 14;
/// The form's field for the links.
pub const LINKS: usize = 15;

/// The fields that tasks and events have in common, whichever the series makes.
struct Common {
    title: String,
    description: Option<String>,
    places: Vec<Ref<idazmahai_core::primitives::Location>>,
    tags: Vec<Ref<idazmahai_core::primitives::Tag>>,
    links: Vec<Ref<idazmahai_core::primitives::Resource>>,
    estimate: Option<SpanVal>,
}

fn common(s: &Series) -> Option<Common> {
    let text = |t: idazmahai_core::types::NonEmptyString| t.as_str().to_string();
    if s.target == SeriesTarget::Event {
        let t: EventTemplate = serde_json::from_value(s.template.clone()).ok()?;
        return Some(Common {
            title: text(t.title),
            description: t.description.map(text),
            places: t.location.into_iter().collect(),
            tags: t.tags,
            links: t.resources,
            estimate: None,
        });
    }
    let t: TaskTemplate = serde_json::from_value(s.template.clone()).ok()?;
    Some(Common {
        title: text(t.title),
        description: t.description.map(text),
        places: t.locations,
        tags: t.tags,
        links: t.resources,
        estimate: t.estimate,
    })
}

fn ordinal(n: Nth) -> &'static str {
    match n {
        Nth::First => "first",
        Nth::Second => "second",
        Nth::Third => "third",
        Nth::Fourth => "fourth",
        Nth::Last => "last",
    }
}

/// `Every 2 weeks on Mon, Wed`.
fn pattern_text(s: &Series) -> String {
    let every = super::schedule::how_often(&s.pattern);
    let text = match &s.pattern {
        Repeat::Weekly { days, .. } => format!("{every} on {}", day_names(days)),
        Repeat::MonthlyOnDay { day, .. } => format!("{every} on day {day}"),
        Repeat::MonthlyOnWeekday { nth, day, .. } => format!("{every} on the {} {}", ordinal(*nth), day.as_str()),
        Repeat::Yearly { month, day } => format!("{every} on {month:02}-{day:02}"),
        Repeat::EveryNDays { .. } | Repeat::Weekdays => every,
    };
    if s.mode == RepeatFrom::Completion { format!("{text}, after the last one is done") } else { text }
}

fn end_text(s: &Series) -> String {
    match s.end {
        SeriesEnd::Never => "Never".into(),
        SeriesEnd::Until(d) => d.to_string(),
        SeriesEnd::Count(1) => "After 1".into(),
        SeriesEnd::Count(n) => format!("After {n}"),
    }
}

/// One that a series made: its id, date, name, state, and whether it is still to come.
struct Made {
    id: Id,
    on: Date,
    title: String,
    detail: String,
    open: bool,
}

/// The day of the next one: for a series that counts from when the last is done, the open one.
fn next(s: &Series, made: &[Made], c: &dyn Clock) -> Option<Date> {
    if s.mode == RepeatFrom::Completion {
        return made.iter().filter(|m| m.open).map(|m| m.on).max();
    }
    // Today's is over once its time is.
    let from =
        if s.anchor.time() <= c.now_civil().time() { c.today().tomorrow().unwrap_or(c.today()) } else { c.today() };
    s.next_dates(from, 1).first().copied()
}

const ACTIVE: &str = "Active";

fn item(s: &Series, made: Vec<Made>, n: &Names, c: &dyn Clock) -> Option<Item> {
    let x = common(s)?;
    let on = next(s, &made, c);
    let (status, tone) = if on.is_some() { (ACTIVE, Tone::Accent) } else { ("Ended", Tone::Dim) };
    let at = s.anchor.strftime("%H:%M").to_string();
    let mut d = vec![Detail::Heading(x.title.clone()), Detail::Gap];
    if let Some(t) = &x.description {
        d.extend([Detail::Markdown(t.clone()), Detail::Gap]);
    }
    d.push(Detail::Kv("Status".into(), status.into(), tone));
    d.push(kv("Repeats", pattern_text(s)));
    if let Some(on) = on {
        d.push(kv("Next", format!("{} ({})", dt(s.occurrence_at(on)), rel_days(c.today(), on))));
    }
    if s.target == SeriesTarget::Event {
        d.push(kv("Length", s.offsets.duration.map_or("1h".into(), |l| fmt_span(&l.0))));
    }
    if let Some(l) = s.offsets.available_from {
        d.push(kv("Can start", format!("{} before it is due", fmt_span(&l.0.negate()))));
    }
    if let Some(e) = &x.estimate {
        d.push(kv("Estimate", fmt_span(&e.0)));
    }
    d.push(kv("First", dt(s.anchor)));
    d.push(kv("Ends", end_text(s)));
    let skipped: Vec<String> = s.skipped.iter().filter(|d| **d >= c.today()).map(|d| d.to_string()).collect();
    if !skipped.is_empty() {
        d.push(kv("Skipped", skipped.join(", ")));
    }
    let count = made.len();
    let made = made.into_iter().map(|m| Linked { id: m.id, title: m.title, detail: m.detail }).collect();
    d.push(Detail::Attached(if s.target == SeriesTarget::Event { "Events" } else { "Tasks" }, made));
    d.push(n.attached(if s.target == SeriesTarget::Event { "Location" } else { "Locations" }, &x.places));
    d.extend(ref_details(n, &x.tags, &x.links));
    Some(Item {
        id: s.meta.id,
        record: "Series",
        glyph: ("↻", tone),
        cells: vec![
            Cell::text(x.title.as_str()),
            Cell::text(pattern_text(s)),
            on.map_or(Cell::text(""), |d| Cell::keyed(dt(s.occurrence_at(d)), dt_key(s.occurrence_at(d)))),
            Cell::text(status).tone(tone),
            Cell::text(end_text(s)).dim(),
            Cell::text(at).dim(),
            Cell::text(n.list(&x.places)).dim(),
            Cell::text(n.list(&x.tags)).dim(),
            Cell::keyed(count.to_string(), Key::Num(count as f64)).dim(),
        ],
        status: status.into(),
        title: x.title,
        details: d,
        archived: s.meta.archived_at.is_some(),
    })
}

impl Recurring {
    fn event(&self) -> bool {
        self.0 == SeriesTarget::Event
    }

    /// What each series has made, in order.
    fn made(&self, cx: &Ctx<'_>) -> StoreResult<HashMap<Id, Vec<Made>>> {
        let mut out: HashMap<Id, Vec<Made>> = HashMap::new();
        if self.event() {
            for e in all::<EventData>(cx, true)? {
                let Some(l) = e.series else { continue };
                let open = e.end_at() > cx.clock.now();
                let m =
                    Made { id: e.meta.id, on: l.occurrence, title: e.title.as_str().into(), detail: dt(e.start), open };
                out.entry(l.series_id.id).or_default().push(m);
            }
        } else {
            for t in all::<TaskData>(cx, true)? {
                let Some(l) = t.series else { continue };
                let status = crate::form::split_camel(t.status.as_str());
                let detail = format!("{status}, due {}", dt(t.due_date));
                let open = t.status.is_open();
                let m = Made { id: t.meta.id, on: l.occurrence, title: t.title.as_str().into(), detail, open };
                out.entry(l.series_id.id).or_default().push(m);
            }
        }
        for v in out.values_mut() {
            v.sort_by_key(|m| m.on);
        }
        Ok(out)
    }
}

impl View for Recurring {
    fn name(&self) -> &'static str {
        "Recurring"
    }
    fn columns(&self) -> Vec<Col> {
        vec![
            always("Title", W::Flex(14)).about("What each one is called."),
            always("Repeats", W::Flex(14)).about("How often, and on which days."),
            on("Next", W::Fixed(16)).about("The next one that is still to come."),
            on("Status", W::Fixed(10)).badge().about("Active, or ended when no more are to come."),
            on("Ends", W::Fixed(12)).about("The last date, or after how many."),
            off("Time", W::Fixed(6)).about("The time of day of each one."),
            off("Location", W::Fixed(14)).about("Where each one is."),
            off("Tags", W::Fixed(14)).about("Short labels that each one gets."),
            off("Made", W::Fixed(6)).number().about("How many are in the lists so far."),
        ]
    }
    fn load(&self, cx: &Ctx<'_>, archived: bool) -> StoreResult<Vec<Item>> {
        let n = Names::load(cx)?;
        let mut made = self.made(cx)?;
        let mut v: Vec<Item> = all::<Series>(cx, archived)?
            .iter()
            .filter(|s| s.target == self.0)
            .filter_map(|s| item(s, made.remove(&s.meta.id).unwrap_or_default(), &n, cx.clock))
            .collect();
        v.sort_by_key(|i| (i.status != ACTIVE, i.title.to_lowercase()));
        Ok(v)
    }
    fn actions(&self) -> Vec<(Action, &'static str)> {
        vec![
            (Action::SkipDate, "skip a date"),
            (Action::UnskipDate, "take a skipped date back"),
            (Action::StopRepeating, "stop repeating"),
        ]
    }
    fn actions_for(&self, it: Option<&Item>) -> Vec<(Action, &'static str)> {
        let Some(it) = it.filter(|i| i.status == ACTIVE && !i.archived) else { return vec![] };
        let has = |k: &str| it.details.iter().any(|d| matches!(d, Detail::Kv(x, ..) if x == k));
        // Without fixed dates there is none to skip.
        let dated = !it.cells[1].text.ends_with("done");
        self.actions()
            .into_iter()
            .filter(|(a, _)| match a {
                Action::SkipDate => dated,
                Action::UnskipDate => has("Skipped"),
                _ => true,
            })
            .collect()
    }
    fn empty(&self) -> &'static str {
        if self.event() { "no recurring events" } else { "no recurring tasks" }
    }
    fn new_form(&self, cx: &Ctx<'_>) -> StoreResult<Option<Form>> {
        form(cx, self.0, None).map(Some)
    }
    fn edit_form(&self, cx: &Ctx<'_>, it: &Item) -> StoreResult<Option<Form>> {
        let Some(s) = get::<Series>(cx, it.id)? else { return Ok(None) };
        let made = self.made(cx)?.remove(&it.id).unwrap_or_default();
        match next(&s, &made, cx.clock).filter(|_| s.meta.is_active()) {
            Some(d) => form(cx, self.0, Some((s, d))).map(Some),
            None => Err(DomainError::invalid("series", "it has ended: make a new one instead").into()),
        }
    }
    fn act(&self, cx: &Ctx<'_>, action: Action, it: Option<&Item>) -> Act {
        let Some(it) = it else { return Act::Unhandled };
        let s = match get::<Series>(cx, it.id) {
            Ok(Some(s)) => s,
            Ok(None) => return Act::Unhandled,
            Err(e) => return Act::Err(store_msg(&e)),
        };
        let pick = |days: Vec<Date>| days.iter().map(|d| Opt::new(d.to_string(), dt(s.occurrence_at(*d)))).collect();
        match action {
            Action::SkipDate => {
                let days = s.next_dates(cx.clock.today(), CHOICES);
                Act::Ask(Ask::new("which date to skip?", Kind::Choice, "skip").opts(pick(days)).button("Skip it"))
            }
            Action::UnskipDate => {
                let days: Vec<Date> = s.skipped.iter().copied().filter(|d| *d >= cx.clock.today()).collect();
                Act::Ask(
                    Ask::new("which date comes back?", Kind::Choice, "unskip").opts(pick(days)).button("Take back"),
                )
            }
            Action::StopRepeating => {
                let today = cx.clock.today();
                let first = next(&s, &[], cx.clock).unwrap_or(today);
                Act::Ask(
                    Ask::new("none from this day on", Kind::Date, "stop")
                        .prefill(first.to_string())
                        .limits(Limits::any().from(At::Today, "must be today or later"))
                        .button("Stop repeating")
                        .hint("later ones you haven't touched go to the trash"),
                )
            }
            _ => Act::Unhandled,
        }
    }
    fn answer(&self, cx: &Ctx<'_>, tag: &'static str, it: Option<&Item>, text: &str) -> Act {
        let Some(it) = it else { return Act::Unhandled };
        let id = it.id;
        let d = match crate::input::parse_date(text, cx.clock.now_civil()) {
            Ok(d) => d,
            Err(e) => return Act::Err(e.to_string()),
        };
        match tag {
            "skip" => Act::from(cx.db.write(async |tx| tx.skip_date(id, d).await), format!("{d} skipped")),
            "unskip" => Act::from(cx.db.write(async |tx| tx.unskip_date(id, d).await), format!("{d} is back")),
            "stop" if d < cx.clock.today() => Act::Err("must be today or later".into()),
            "stop" => Act::from(cx.db.write(async |tx| tx.change_series(id, d, None).await), "stopped repeating"),
            _ => Act::Unhandled,
        }
    }
}

// ───────────────────────────── form ─────────────────────────────

/// The keys of the choices: what it repeats in, what the next counts from, and how it ends.
const DAY: &str = "day";
const WORKDAY: &str = "workday";
const WEEK: &str = "week";
const MONTH: &str = "month";
const MONTH_DAY: &str = "month_day";
const YEAR: &str = "year";
const DONE: &str = "done";
const DATED: &str = "dated";
const NEVER: &str = "never";
const ON_DATE: &str = "date";
const COUNT: &str = "count";

fn pick(v: &[(&str, &str)]) -> Vec<Opt> {
    v.iter().map(|(k, l)| Opt::new(*k, *l)).collect()
}

/// The unit, every how many, and the weekdays of a pattern.
fn unit(p: &Repeat) -> (&'static str, u16, Option<String>) {
    match p {
        Repeat::EveryNDays { n } => (DAY, *n, None),
        Repeat::Weekdays => (WORKDAY, 1, None),
        Repeat::Weekly { every_n_weeks, days } => {
            let days: Vec<&str> = Day::ALL.iter().filter(|d| days.contains(d)).map(|d| d.as_str()).collect();
            (WEEK, *every_n_weeks, Some(days.join(",")))
        }
        Repeat::MonthlyOnDay { every_n_months, .. } => (MONTH, *every_n_months, None),
        Repeat::MonthlyOnWeekday { every_n_months, .. } => (MONTH_DAY, *every_n_months, None),
        Repeat::Yearly { .. } => (YEAR, 1, None),
    }
}

/// The form for a new series, or for changing `s` from its next one, on `d`.
fn form(cx: &Ctx<'_>, target: SeriesTarget, s: Option<(Series, Date)>) -> StoreResult<Form> {
    let c = cx.clock;
    let event = target == SeriesTarget::Event;
    let x = s.as_ref().and_then(|(s, _)| common(s));
    let x = x.as_ref();
    let g = |f: &dyn Fn(&Series, Date) -> Option<String>| s.as_ref().and_then(|(s, d)| f(s, *d));
    let length = |s: &Series| s.offsets.duration.unwrap_or(SpanVal(Span::new().hours(1)));
    let p = s.as_ref().map(|(s, _)| unit(&s.pattern));
    // How many are left, which is what a count means from the next one on.
    let left = |s: &Series, d: Date| match s.end {
        SeriesEnd::Count(n) => Some(n.saturating_sub(s.index_of(d)).max(1)),
        _ => None,
    };
    let units = [
        (DAY, "Days"),
        (WORKDAY, "Every weekday"),
        (WEEK, "Weeks"),
        (MONTH, "Months, on the date"),
        (MONTH_DAY, "Months, on the weekday"),
        (YEAR, "Every year"),
    ];
    let places =
        Field::new(if event { "Location" } else { "Locations" }, if event { Kind::Choice } else { Kind::Multi })
            .opts(location_opts(cx)?)
            .creates(Creates::Location)
            .saved(x.and_then(|x| keys(&x.places)));
    let kind = if event { "event" } else { "task" };
    let title = match x {
        Some(x) => format!("Edit recurring {kind} — {}", x.title),
        None => format!("New recurring {kind}"),
    };
    let mut f = Form::new(title, if event { "recurring event" } else { "recurring task" }, s.is_none())
        .field(Field::new("Title", Kind::Text).thirds(3).req().saved(x.map(|x| x.title.clone())))
        .field(
            Field::new(
                match (event, s.is_some()) {
                    (true, false) => "First one starts",
                    (true, true) => "Next one starts",
                    (false, false) => "First one due",
                    (false, true) => "Next one due",
                },
                Kind::DateTime,
            )
            .req()
            .saved(g(&|s, d| Some(dt(s.occurrence_at(d))))),
        )
        .field(
            Field::new("Ends at", Kind::DateTime)
                .req()
                .saved(g(&|s, d| s.occurrence_at(d).checked_add(length(s).0).ok().map(dt))),
        )
        .field(
            Field::new("Can start this long before", Kind::Span)
                .saved(g(&|s, _| s.offsets.available_from.map(|l| fmt_span(&l.0.negate())))),
        )
        .field(
            Field::new("Repeats in", Kind::Choice)
                .req()
                .opts(pick(&units))
                .saved(Some(p.as_ref().map_or(WEEK, |p| p.0))),
        )
        .field(Field::new("Every how many", Kind::Int).req().saved(Some(p.as_ref().map_or(1, |p| p.1).to_string())))
        .field(Field::new("Days", Kind::Multi).opts(day_opts()).saved(p.and_then(|p| p.2)))
        .field(
            Field::new("Next one counts from", Kind::Choice)
                .req()
                .opts(pick(&[(DATED, "The date"), (DONE, "When it's done")]))
                .saved(Some(match &s {
                    Some((s, _)) if s.mode == RepeatFrom::Completion => DONE,
                    _ => DATED,
                })),
        )
        .field(
            Field::new("Stops", Kind::Choice)
                .req()
                .opts(pick(&[(NEVER, "Never"), (ON_DATE, "On a date"), (COUNT, "After some")]))
                .saved(Some(match s.as_ref().map(|(s, _)| s.end) {
                    Some(SeriesEnd::Until(_)) => ON_DATE,
                    Some(SeriesEnd::Count(_)) => COUNT,
                    _ => NEVER,
                })),
        )
        .field(Field::new("Last date", Kind::Date).req().saved(g(&|s, _| match s.end {
            SeriesEnd::Until(d) => Some(d.to_string()),
            _ => None,
        })))
        .field(
            Field::new(if s.is_some() { "How many more" } else { "How many" }, Kind::Int)
                .req()
                .saved(g(&|s, d| left(s, d).map(|n| n.to_string()))),
        )
        .field(Field::new("Description", Kind::Long).saved(x.and_then(|x| x.description.clone())))
        .field(Field::new("Estimate", Kind::Span).saved(x.and_then(|x| x.estimate.as_ref().map(|e| fmt_span(&e.0)))))
        .field(places)
        .field(
            Field::new("Tags", Kind::Multi)
                .opts(tag_opts(cx)?)
                .creates(Creates::Tag)
                .saved(x.and_then(|x| keys(&x.tags))),
        )
        .field(
            Field::new("Links", Kind::Multi)
                .opts(resource_opts(cx)?)
                .creates(Creates::Resource)
                .saved(x.and_then(|x| keys(&x.links))),
        );
    if event {
        f = f.range(FIRST, END);
    }
    if s.is_none() {
        let start =
            c.today().tomorrow().unwrap_or(c.today()).to_datetime(if event { START_OF_DAY } else { END_OF_DAY });
        f.fields[FIRST] = f.fields[FIRST].clone().prefill(dt(start));
        f.fields[END] = f.fields[END].clone().prefill(dt(start.saturating_add(Span::new().hours(1))));
    }
    for (i, on) in [(END, event), (LEAD, !event), (COUNTS, !event), (EST, !event)] {
        f = f.show_if(i, move |_| on);
    }
    let f = f
        .show_if(EVERY, |p| !matches!(p.choice(REPEATS), Some(WORKDAY | YEAR) | None))
        .show_if(DAYS, |p| p.choice(REPEATS) == Some(WEEK))
        .show_if(UNTIL, |p| p.choice(ENDS) == Some(ON_DATE))
        .show_if(TIMES, |p| p.choice(ENDS) == Some(COUNT))
        .limit(FIRST, |_| Limits::any().after(At::Now, "must be in the future"))
        .limit(END, |p| match p.at(FIRST) {
            Some(s) => Limits::any().after(At::Moment(s), "must be after the start"),
            None => Limits::any(),
        })
        .limit(UNTIL, |p| match p.date(FIRST) {
            Some(d) => Limits::any().from(At::Day(d), "must not be before the first one"),
            None => Limits::any(),
        });
    let f = f.rules(&[("T5", FIRST), ("T11", LEAD), ("T14", EST), ("E1", END)]);
    Ok(f.plan(c, move |v| plan(v, target, s.as_ref())))
}

/// The pattern that the fields give for a first one on `first`.
fn pattern(repeats: &str, every: u16, mut days: Vec<Day>, first: Date) -> Repeat {
    match repeats {
        DAY => Repeat::EveryNDays { n: every },
        WORKDAY => Repeat::Weekdays,
        MONTH => Repeat::MonthlyOnDay { every_n_months: every, day: first.day().unsigned_abs() },
        MONTH_DAY => {
            let nth = usize::from((first.day().unsigned_abs() - 1) / 7);
            // A fifth one isn't in every month; the last one is.
            let nth = Nth::ALL.get(nth).copied().unwrap_or(Nth::Last);
            Repeat::MonthlyOnWeekday { every_n_months: every, nth, day: Day::of(first) }
        }
        YEAR => Repeat::Yearly { month: first.month().unsigned_abs(), day: first.day().unsigned_abs() },
        _ => {
            if days.is_empty() {
                days.push(Day::of(first));
            }
            Repeat::Weekly { every_n_weeks: every, days }
        }
    }
}

fn plan(v: &mut Vals<'_>, target: SeriesTarget, old: Option<&(Series, Date)>) -> Option<Out> {
    let c = v.clock;
    let event = target == SeriesTarget::Event;
    let title = v.text(TITLE);
    let first = v.datetime(FIRST, if event { START_OF_DAY } else { END_OF_DAY });
    let end = if event { v.datetime(END, END_OF_DAY) } else { None };
    let lead = v.span(LEAD);
    let repeats = v.choice(REPEATS);
    let shown = |r: Option<&str>| !matches!(r, Some(WORKDAY | YEAR) | None);
    let every = if shown(repeats) { v.int(EVERY, 1, 999) } else { Some(1) };
    let picked = v.raw(DAYS).unwrap_or_default();
    let days: Vec<Day> = picked.split(',').filter_map(|d| Day::parse(d.trim()).ok()).collect();
    let done = v.raw(COUNTS) == Some(DONE);
    let ends = v.choice(ENDS);
    let until = if ends == Some(ON_DATE) { v.date(UNTIL) } else { None };
    let times = if ends == Some(COUNT) { v.int(TIMES, 1, 999) } else { None };
    let (desc, est) = (v.text(DESC), v.span(EST));
    let (places, tags, links) = (refs(v.ids(LOCS)), refs(v.ids(TAGS)), refs(v.ids(LINKS)));
    if done && ends == Some(COUNT) {
        v.problem(Some(ENDS), "only one with fixed dates can stop after some");
    }
    v.stop()?;
    let (title, first, repeats) = (title?, first?, repeats?);
    let every = u16::try_from(every?).ok()?;
    if event && end? <= first {
        v.problem(Some(END), "must be after the start");
        return None;
    }
    if old.is_some() && !(0..=LINKS).any(|i| v.changed(i)) {
        return Some(Out::NoChange);
    }
    // The 31st stays the 31st when the next one is in a shorter month.
    let same = old.filter(|_| !v.changed(REPEATS) && !v.changed(FIRST)).map(|(s, _)| &s.pattern);
    let pattern = match (same, pattern(repeats, every, days, first.date())) {
        (Some(Repeat::MonthlyOnDay { day, .. }), Repeat::MonthlyOnDay { every_n_months, .. }) => {
            Repeat::MonthlyOnDay { every_n_months, day: *day }
        }
        (Some(Repeat::MonthlyOnWeekday { nth, day, .. }), Repeat::MonthlyOnWeekday { every_n_months, .. }) => {
            Repeat::MonthlyOnWeekday { every_n_months, nth: *nth, day: *day }
        }
        (Some(p @ Repeat::Yearly { .. }), Repeat::Yearly { .. }) => p.clone(),
        (_, p) => p,
    };
    // The first day given may not be one of the weekdays; the pattern starts on the next that is.
    let start = first.date();
    let Some(day) = pattern.next_after(start.yesterday().unwrap_or(start), start) else {
        v.problem(Some(REPEATS), "never comes");
        return None;
    };
    if day != start {
        v.warnings.push(format!("the first one is on {day}, the next day that fits"));
    }
    let end_at = match (until, times) {
        (Some(d), _) if d < day => {
            v.problem(Some(UNTIL), "must not be before the first one");
            return None;
        }
        (Some(d), _) => SeriesEnd::Until(d),
        (_, Some(n)) => SeriesEnd::Count(u32::try_from(n).unwrap_or(1)),
        _ => SeriesEnd::Never,
    };
    let (template, offsets, months) = if event {
        let t = EventTemplate { title, description: desc, location: places.first().copied(), tags, resources: links };
        let long = Span::new().minutes(end?.duration_since(first).as_mins());
        (serde_json::to_value(t), Offsets { duration: Some(SpanVal(long)), ..Offsets::default() }, EVENTS_AHEAD)
    } else {
        let t = TaskTemplate { title, description: desc, estimate: est, tags, resources: links, locations: places };
        let before = lead.map(|l| SpanVal(l.0.negate()));
        (serde_json::to_value(t), Offsets { available_from: before, ..Offsets::default() }, TASKS_AHEAD)
    };
    let s = build(
        c,
        target,
        template.expect("plain data"),
        offsets,
        pattern,
        day.to_datetime(first.time()),
        end_at,
        done,
        months,
    );
    let s = v.ok(None, s)?;
    v.ok(None, s.check_template(c, None))?;
    let id = s.meta.id;
    let old = old.map(|(o, d)| (o.meta.id, (*d).min(day)));
    Some(save(move |tx| {
        Box::pin(async move {
            match old {
                Some((o, from)) => tx.change_series(o, from, Some(&s)).await?,
                None => drop(tx.create_series(&s).await?),
            }
            Ok(Some(id))
        })
    }))
}

#[allow(clippy::too_many_arguments)]
fn build(
    c: &dyn Clock,
    target: SeriesTarget,
    template: serde_json::Value,
    offsets: Offsets,
    pattern: Repeat,
    anchor: DateTime,
    end: SeriesEnd,
    done: bool,
    months: i32,
) -> DomainResult<Series> {
    Series::try_new(
        c,
        NewSeries {
            target,
            parent_id: None,
            template,
            offsets,
            pattern,
            anchor,
            end,
            mode: if done { RepeatFrom::Completion } else { RepeatFrom::Schedule },
            horizon: Some(SpanVal(Span::new().months(months))),
        },
    )
}
