//! Events: Upcoming · Today · Past · Cancelled · Calendar (one week at a time).
//!
//! The Calendar also has the week's course sessions. Their rows, actions and form are School's own.

use std::cell::{Cell as Slot, RefCell};
use std::collections::HashMap;

use idazmahai_core::Id;
use idazmahai_core::college::{CourseSessionData, SessionStatus};
use idazmahai_core::events::{AnyEvent, Event, EventData, EventState, EventStatus, NewEvent};
use idazmahai_core::settings::Module;
use idazmahai_core::time::{Clock, Date, DateTime, Span, Time, Timestamp, instant};
use idazmahai_store::StoreResult;

use super::common::*;
use crate::action::Action;
use crate::form::{Creates, END_OF_DAY, Field, Form, Kind, Out, START_OF_DAY, Vals, save};
use crate::input::fmt_span;
use crate::limits::{At, Limits};
use crate::options::{Allowed, Choice, Options};
use crate::save_steps;
use crate::screen::*;

/// Key of the option for the day weeks start on.
const WEEK_STARTS: &str = "week_starts";
/// Key of the option for the hours the calendar opens with.
const OPENS: &str = "calendar_opens";
/// Its value for all of the day.
const WHOLE_DAY: &str = "Whole day";
/// The record name of a course session, whose rows come from School.
pub const SESSION: &str = "CourseSession";
/// The day after which the week's number is counted: a week belongs to the year of its Thursday.
const THURSDAY: i64 = 3;

/// The options of Events.
pub fn options() -> Vec<Choice> {
    let pick = |v: &[&str]| Allowed::Pick(v.iter().map(|s| s.to_string()).collect());
    vec![
        Choice::new(
            WEEK_STARTS,
            "Week starts on",
            "The first day of a week in the calendar.",
            pick(&["Monday", "Sunday"]),
        ),
        Choice::new(
            OPENS,
            "Calendar opens with",
            "The hours in view when you open the calendar. The rest of the day is a scroll or a key away.",
            pick(&["07:00 – 17:00", WHOLE_DAY]),
        ),
    ]
}

/// The first day of the week that `day` is in.
pub fn week_of(day: Date, options: &Options) -> Date {
    let back = match options.get(Module::Events, WEEK_STARTS) {
        Some("Sunday") => day.weekday().to_sunday_zero_offset(),
        _ => day.weekday().to_monday_zero_offset(),
    };
    day.saturating_sub(Span::new().days(i64::from(back)))
}

/// Whether the calendar opens with the whole day in view, and not only its working hours.
pub fn opens_whole(options: &Options) -> bool {
    options.get(Module::Events, OPENS) == Some(WHOLE_DAY)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Which {
    Upcoming,
    Today,
    Past,
    Cancelled,
    Calendar,
}

/// The week (or weeks) a calendar shows, and when its events are.
pub struct Week {
    /// How many weeks.
    weeks: i64,
    /// A day in it; `None` follows today.
    day: Slot<Option<Date>>,
    /// Its first day, at the last load.
    first: Slot<Date>,
    /// Start and end of each event of the last load, in the clock's time zone.
    times: RefCell<HashMap<Id, (DateTime, DateTime)>>,
    /// The time picked for the next new event.
    slot: Slot<Option<(DateTime, DateTime)>>,
}

impl Default for Week {
    fn default() -> Self {
        Self::of(1)
    }
}

impl Week {
    /// A calendar of this many weeks at a time.
    pub(super) fn of(weeks: i64) -> Self {
        Self { weeks, day: Slot::default(), first: Slot::default(), times: RefCell::default(), slot: Slot::default() }
    }
    /// Works out its first day, before loading what is in it.
    pub(super) fn start(&self, cx: &Ctx<'_>) {
        self.first.set(week_of(self.day.get().unwrap_or_else(|| cx.clock.today()), cx.options));
    }
    /// Keeps when each row starts and ends.
    pub(super) fn fill(&self, times: HashMap<Id, (DateTime, DateTime)>) {
        *self.times.borrow_mut() = times;
    }
    /// Its first day.
    pub fn first(&self) -> Date {
        self.first.get()
    }
    /// Its last day.
    pub fn last(&self) -> Date {
        self.first().saturating_add(Span::new().days(7 * self.weeks - 1))
    }
    /// Whether something between `start` and `end` is in it.
    fn has(&self, start: DateTime, end: DateTime) -> bool {
        start.date() <= self.last() && end > self.first().to_datetime(Time::midnight())
    }
    /// Its number in the year.
    pub fn number(&self) -> i8 {
        // The Thursday of a week that starts on Sunday is one day further on.
        let first = self.first();
        let ahead = (THURSDAY - i64::from(first.weekday().to_monday_zero_offset())).rem_euclid(7);
        first.saturating_add(Span::new().days(ahead)).iso_week_date().week()
    }
    /// When event `id` starts and ends, in the clock's time zone.
    pub fn times(&self, id: Id) -> Option<(DateTime, DateTime)> {
        self.times.borrow().get(&id).copied()
    }
    /// Shows the week of `day`, or the current one. Load the view again to see it.
    pub fn show(&self, day: Option<Date>) {
        self.day.set(day);
    }
    /// Start and end for the next new event; `None` goes back to the next full hour.
    pub fn pick(&self, slot: Option<(DateTime, DateTime)>) {
        self.slot.set(slot);
    }
    /// Start and end to suggest for a new event.
    fn suggest(&self, now: DateTime) -> Option<(DateTime, DateTime)> {
        let hour = Span::new().hours(1);
        self.slot.get().or_else(|| {
            let first = self.first();
            if self.day.get().is_none() || (first <= now.date() && now.date() <= self.last()) {
                return None;
            }
            let start = first.at(9, 0, 0, 0);
            Some((start, start.checked_add(hour).ok()?))
        })
    }
}

/// One Events sub-view.
pub struct Events {
    which: Which,
    /// Only used by the Calendar.
    week: Week,
    /// School's list of course sessions, for the Calendar.
    sessions: Option<Box<dyn View>>,
}

/// The Events sub-views.
pub fn views() -> Vec<Box<dyn View>> {
    [Which::Upcoming, Which::Today, Which::Past, Which::Cancelled, Which::Calendar]
        .into_iter()
        .map(|which| {
            let mut school = super::college::views().into_iter();
            let sessions = (which == Which::Calendar).then(|| school.find(|v| v.name() == "Sessions")).flatten();
            Box::new(Events { which, week: Week::default(), sessions }) as Box<dyn View>
        })
        .chain([super::recurring::events()])
        .collect()
}

/// Where an event stands.
#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Planned,
    Now,
    Attended,
    Missed,
    Cancelled,
}

impl State {
    const ALL: [State; 5] = [State::Planned, State::Now, State::Attended, State::Missed, State::Cancelled];
    fn of(e: &EventData, c: &dyn Clock) -> Self {
        match e.status {
            EventStatus::Cancelled => State::Cancelled,
            _ if e.attended => State::Attended,
            _ if e.missed(c) => State::Missed,
            _ if e.start_at() <= c.now() => State::Now,
            _ => State::Planned,
        }
    }
    fn name(self) -> &'static str {
        match self {
            State::Planned => "Planned",
            State::Now => "Now",
            State::Attended => "Attended",
            State::Missed => "Missed",
            State::Cancelled => "Cancelled",
        }
    }
    fn glyph(self) -> (&'static str, Tone) {
        match self {
            State::Planned => ("○", Tone::Fg),
            State::Now => ("◉", Tone::Accent),
            State::Attended => ("✓", Tone::Ok),
            State::Missed => ("!", Tone::Error),
            State::Cancelled => ("✗", Tone::Dim),
        }
    }
    /// What can be done with it.
    fn actions(self) -> Vec<(Action, &'static str)> {
        match self {
            State::Planned | State::Now => vec![(Action::Reschedule, "reschedule"), (Action::Cancel, "cancel")],
            State::Attended => vec![(Action::UnmarkAttended, "not attended")],
            State::Missed => {
                vec![(Action::MarkAttended, "attended"), (Action::Reschedule, "reschedule"), (Action::Cancel, "cancel")]
            }
            State::Cancelled => vec![(Action::Reinstate, "reinstate")],
        }
    }
}

fn item(e: &EventData, c: &dyn Clock, n: &Names) -> Item {
    let state = State::of(e, c);
    let span = e.start.until(e.end).unwrap_or_default();
    let dur = fmt_span(&span);
    let minutes = e.end.duration_since(e.start).as_mins();
    let mut d = vec![Detail::Heading(e.title.as_str().into())];
    if let Some(x) = &e.description {
        d.push(Detail::Markdown(x.as_str().into()));
    }
    d.push(Detail::Gap);
    d.push(Detail::Kv("Status".into(), state.name().into(), state.glyph().1));
    d.push(kv("Start", format!("{} ({})", dt(e.start), rel_days(c.today(), e.start.date()))));
    d.push(kv("End", dt(e.end)));
    d.push(kv("Duration", dur.clone()));
    d.push(kv("Time zone", e.tz.as_str()));
    if e.series.is_some() {
        d.push(kv("Series", "made by a recurring series"));
    }
    d.push(n.attached("Location", e.location.as_slice()));
    d.extend(ref_details(n, &e.tags, &e.resources));
    let when = match state {
        State::Missed => Tone::Error,
        State::Now => Tone::Accent,
        State::Attended | State::Cancelled => Tone::Dim,
        State::Planned => Tone::Fg,
    };
    let links = e.resources.len();
    Item {
        id: e.meta.id,
        record: "Event",
        glyph: state.glyph(),
        cells: vec![
            Cell::keyed(dt(e.start), dt_key(e.start)).tone(when),
            Cell::text(e.title.as_str()),
            Cell::text(state.name()).tone(state.glyph().1),
            Cell::keyed(dur, Key::Num(minutes as f64)).dim(),
            Cell::text(n.opt(&e.location)).dim(),
            Cell::text(n.list(&e.tags)).dim(),
            Cell::keyed(dt(e.end), dt_key(e.end)).dim(),
            Cell::text(e.tz.as_str()).dim(),
            Cell::keyed(if links == 0 { String::new() } else { links.to_string() }, Key::Num(links as f64)).dim(),
            super::common::when(c, Some(e.meta.created_at)),
        ],
        status: state.name().into(),
        title: e.title.as_str().into(),
        details: d,
        archived: e.meta.archived_at.is_some(),
    }
}

impl Events {
    /// The view that a row is from, if it isn't an event.
    fn school(&self, it: Option<&Item>) -> Option<&dyn View> {
        it.filter(|i| i.record == SESSION).and(self.sessions.as_deref())
    }

    /// The course sessions of the week, as rows of this table, with when they start and end.
    fn course_sessions(&self, cx: &Ctx<'_>, archived: bool, n: &Names) -> StoreResult<Vec<(Item, DateTime, DateTime)>> {
        let Some(view) = &self.sessions else { return Ok(vec![]) };
        let here = |t: Timestamp| t.to_zoned(cx.clock.tz()).datetime();
        let mut found: HashMap<Id, (CourseSessionData, DateTime, DateTime)> = HashMap::new();
        for s in all::<CourseSessionData>(cx, archived)? {
            let (a, b) = (here(instant(s.start, &s.tz.tz())), here(s.end_at()));
            if s.status != SessionStatus::Cancelled && self.week.has(a, b) {
                found.insert(s.meta.id, (s, a, b));
            }
        }
        if found.is_empty() {
            return Ok(vec![]);
        }
        let row = |mut i: Item| {
            let (s, a, b) = found.remove(&i.id)?;
            let length = s.end.duration_since(s.start).as_mins();
            let links = s.resources.len();
            i.cells = vec![
                Cell::keyed(dt(s.start), dt_key(s.start)),
                Cell::text(i.title.clone()),
                Cell::text(i.status.clone()).tone(i.glyph.1),
                Cell::keyed(fmt_span(&s.start.until(s.end).unwrap_or_default()), Key::Num(length as f64)).dim(),
                Cell::text(n.opt(&s.location)).dim(),
                Cell::text("").dim(),
                Cell::keyed(dt(s.end), dt_key(s.end)).dim(),
                Cell::text(s.tz.as_str()).dim(),
                Cell::keyed(if links == 0 { String::new() } else { links.to_string() }, Key::Num(links as f64)).dim(),
                when(cx.clock, Some(s.meta.created_at)),
            ];
            Some((i, a, b))
        };
        Ok(view.load(cx, archived)?.into_iter().filter_map(row).collect())
    }
}

impl View for Events {
    fn name(&self) -> &'static str {
        match self.which {
            Which::Upcoming => "Upcoming",
            Which::Today => "Today",
            Which::Past => "Past",
            Which::Cancelled => "Cancelled",
            Which::Calendar => "Calendar",
        }
    }
    fn columns(&self) -> Vec<Col> {
        vec![
            always("When", W::Fixed(16)).about("When it starts. Red if you missed it."),
            always("Title", W::Flex(14)).about("What it is."),
            always("Status", W::Fixed(10)).badge().about("Planned, happening now, attended, missed or cancelled."),
            on("Length", W::Fixed(7)).about("The time between start and end."),
            on("Location", W::Fixed(14)).about("Where it happens."),
            on("Tags", W::Fixed(14)).about("Short labels for grouping events."),
            off("End", W::Fixed(16)).about("When it ends."),
            off("Time zone", W::Fixed(16)).about("The time zone its start and end are in."),
            off("Links", W::Fixed(5)).number().about("How many links are attached."),
            off("Created", W::Fixed(16)).about("When it was added."),
        ]
    }
    fn rows_name(&self) -> &'static str {
        "Events"
    }
    fn load(&self, cx: &Ctx<'_>, archived: bool) -> StoreResult<Vec<Item>> {
        let c = cx.clock;
        let now = c.now();
        let today = c.today();
        let n = Names::load(cx)?;
        let evs: Vec<EventData> = all(cx, archived)?;
        let here = |t: Timestamp| t.to_zoned(c.tz()).datetime();
        self.week.start(cx);
        let mut v: Vec<&EventData> = evs
            .iter()
            .filter(|e| match self.which {
                Which::Cancelled => e.status == EventStatus::Cancelled,
                _ if e.status != EventStatus::Planned => false,
                Which::Upcoming => e.end_at() > now,
                Which::Today => e.start.date() <= today && e.end.date() >= today,
                Which::Past => e.end_at() <= now,
                Which::Calendar => self.week.has(here(e.start_at()), here(e.end_at())),
            })
            .collect();
        match self.which {
            Which::Upcoming | Which::Today => v.sort_by_key(|e| e.start),
            _ => v.sort_by_key(|e| std::cmp::Reverse(e.start)),
        }
        if self.which == Which::Calendar {
            let event = |e: &EventData| (item(e, c, &n), here(e.start_at()), here(e.end_at()));
            let mut rows: Vec<_> = v.into_iter().map(event).collect();
            rows.extend(self.course_sessions(cx, archived, &n)?);
            rows.sort_by_key(|(_, a, b)| (*a, *b));
            self.week.fill(rows.iter().map(|(i, a, b)| (i.id, (*a, *b))).collect());
            return Ok(rows.into_iter().map(|r| r.0).collect());
        }
        Ok(v.into_iter().map(|e| item(e, c, &n)).collect())
    }
    fn week(&self) -> Option<&Week> {
        (self.which == Which::Calendar).then_some(&self.week)
    }
    fn actions(&self) -> Vec<(Action, &'static str)> {
        vec![
            (Action::MarkAttended, "attended"),
            (Action::UnmarkAttended, "not attended"),
            (Action::Reschedule, "reschedule"),
            (Action::Cancel, "cancel"),
            (Action::Reinstate, "reinstate"),
        ]
    }
    fn actions_for(&self, it: Option<&Item>) -> Vec<(Action, &'static str)> {
        if let Some(v) = self.school(it) {
            let mut k = v.actions_for(it);
            k.push((Action::OpenInModule, "open in School"));
            return k;
        }
        let state = it.and_then(|i| State::ALL.into_iter().find(|s| s.name() == i.status));
        state.map(State::actions).unwrap_or_default()
    }
    fn created(&self, cx: &Ctx<'_>, id: Id) -> Option<String> {
        // The calendar goes to the week of the new event.
        if let (Some(w), Ok(Some(e))) = (self.week(), cx.db.get::<EventData>(id)) {
            w.show(Some(e.start_at().to_zoned(cx.clock.tz()).date()));
        }
        None
    }
    fn empty(&self) -> &'static str {
        match self.which {
            Which::Upcoming => "no upcoming events",
            Which::Today => "nothing planned for today",
            Which::Past => "no past events",
            Which::Cancelled => "no cancelled events",
            Which::Calendar => "nothing planned this week",
        }
    }
    fn new_form(&self, cx: &Ctx<'_>) -> StoreResult<Option<Form>> {
        let slot = self.week().and_then(|w| w.suggest(cx.clock.now_civil()));
        form(cx, None, slot).map(Some)
    }
    fn edit_form(&self, cx: &Ctx<'_>, it: &Item) -> StoreResult<Option<Form>> {
        if let Some(v) = self.school(Some(it)) {
            return v.edit_form(cx, it);
        }
        let id = it.id;
        form(cx, Some(cx.db.peek(async |tx| tx.load_event(id).await)?), None).map(Some)
    }
    fn act(&self, cx: &Ctx<'_>, action: Action, it: Option<&Item>) -> Act {
        if let Some(v) = self.school(it) {
            return match (action, it) {
                (Action::OpenInModule, Some(i)) => Act::Open { module: Module::College, view: "Sessions", id: i.id },
                _ => v.act(cx, action, it),
            };
        }
        let Some(it) = it else { return Act::Unhandled };
        let c = cx.clock;
        match action {
            Action::MarkAttended => transition(cx, it.id, "mark_attended", |e| {
                Ok(e.into_planned("mark attended")?.try_mark_attended(c)?.into_data())
            }),
            Action::UnmarkAttended => transition(cx, it.id, "unmark_attended", |e| {
                Ok(e.into_planned("unmark attended")?.try_unmark_attended(c)?.into_data())
            }),
            Action::Cancel => {
                transition(cx, it.id, "cancel", |e| Ok(e.into_planned("cancel")?.try_cancel(c)?.into_data()))
            }
            Action::Reinstate => {
                transition(cx, it.id, "reinstate", |e| Ok(e.into_cancelled("reinstate")?.try_reinstate(c)?.into_data()))
            }
            Action::Reschedule => match self.edit_form(cx, it) {
                Ok(Some(mut f)) => {
                    f.sel = START;
                    Act::Form(Box::new(f))
                }
                Ok(None) => Act::Unhandled,
                Err(e) => Act::Err(store_msg(&e)),
            },
            _ => Act::Unhandled,
        }
    }
    fn answer(&self, cx: &Ctx<'_>, tag: &'static str, it: Option<&Item>, text: &str) -> Act {
        self.school(it).map_or(Act::Unhandled, |v| v.answer(cx, tag, it, text))
    }
}

fn transition(
    cx: &Ctx<'_>,
    id: Id,
    action: &'static str,
    f: impl FnOnce(AnyEvent) -> idazmahai_core::DomainResult<EventData>,
) -> Act {
    let r = cx.db.write(async |tx| {
        let e = tx.load_event(id).await?;
        let before = e.data().clone();
        let after = f(e)?;
        tx.save_event(action, &before, &after).await
    });
    Act::from(r, action.replace('_', " "))
}

const TITLE: usize = 0;
const LOC: usize = 1;
const DESC: usize = 2;
/// The form field for the start.
pub const START: usize = 3;
/// The form field for the end.
pub const END: usize = 4;
const TAGS: usize = 5;
const RES: usize = 6;

/// The form for a new event (starting at `slot`, or at the next full hour), or for editing `e`.
fn form(cx: &Ctx<'_>, e: Option<AnyEvent>, slot: Option<(DateTime, DateTime)>) -> StoreResult<Form> {
    let c = cx.clock;
    let d = e.as_ref().map(|e| e.data().clone());
    let g = |f: fn(&EventData) -> Option<String>| d.as_ref().and_then(f);
    let mut f = Form::new(
        d.as_ref().map_or("New event".into(), |d| format!("Edit event — {}", d.title.as_str())),
        "event",
        d.is_none(),
    )
    .field(Field::new("Title", Kind::Text).req().saved(g(|d| Some(d.title.as_str().into()))))
    .field(
        Field::new("Location", Kind::Choice)
            .opts(location_opts(cx)?)
            .creates(Creates::Location)
            .saved(g(|d| key(&d.location))),
    )
    .field(Field::new("Description", Kind::Long).saved(g(|d| d.description.as_ref().map(|x| x.as_str().into()))))
    .field(Field::new("Start", Kind::DateTime).req().saved(g(|d| Some(dt(d.start)))))
    .field(Field::new("End", Kind::DateTime).req().saved(g(|d| Some(dt(d.end)))))
    .range(START, END)
    .field(Field::new("Tags", Kind::Multi).opts(tag_opts(cx)?).creates(Creates::Tag).saved(g(|d| keys(&d.tags))))
    .field(
        Field::new("Links", Kind::Multi)
            .opts(resource_opts(cx)?)
            .creates(Creates::Resource)
            .saved(g(|d| keys(&d.resources))),
    );
    if d.is_none() {
        let now = c.now_civil();
        let start = now
            .date()
            .to_datetime(idazmahai_core::time::Time::constant(now.hour(), 0, 0, 0))
            .checked_add(jiff::Span::new().hours(1))
            .unwrap_or(now);
        let end = start.checked_add(jiff::Span::new().hours(1)).unwrap_or(start);
        let (start, end) = slot.unwrap_or((start, end));
        f.fields[START] = f.fields[START].clone().prefill(dt(start));
        f.fields[END] = f.fields[END].clone().prefill(dt(end));
    }
    let fixed = d.as_ref().and_then(|d| match d.status {
        EventStatus::Cancelled => Some("reinstate the event before rescheduling it"),
        _ if d.attended => Some("unmark it as attended before rescheduling it"),
        _ => None,
    });
    let f = f.limit(START, move |_| fixed.map_or(Limits::any(), Limits::fixed)).limit(END, move |p| {
        match (fixed, p.at(START)) {
            (Some(why), _) => Limits::fixed(why),
            (None, Some(s)) => Limits::any().after(At::Moment(s), "must be after the start"),
            (None, None) => Limits::any(),
        }
    });
    Ok(f.rules(&[("E1", END), ("E6", START), ("E5", START)]).plan(c, move |v| plan(v, e.as_ref())))
}

fn plan(v: &mut Vals<'_>, e: Option<&AnyEvent>) -> Option<Out> {
    let c = v.clock;
    let title = v.text(TITLE);
    let desc = v.text(DESC);
    let start = v.datetime(START, START_OF_DAY);
    let end = v.datetime(END, END_OF_DAY);
    let loc = v.raw(LOC).and_then(|_| v.id(LOC)).map(idazmahai_core::Ref::new);
    let (tags, res) = (refs(v.ids(TAGS)), refs(v.ids(RES)));
    v.stop()?;
    let (title, start, end) = (title?, start?, end?);
    if end <= start {
        v.problem(Some(END), "must be after the start");
        return None;
    }
    let Some(any) = e else {
        let mut n = NewEvent::new(title, start, end);
        n.description = desc;
        n.location = loc;
        n.tags = tags;
        n.resources = res;
        let ev = v.ok(None, Event::try_new(c, n))?.into_data();
        let id = ev.meta.id;
        return Some(save(move |tx| {
            Box::pin(async move {
                tx.create_event(&ev).await?;
                Ok(Some(id))
            })
        }));
    };
    let before = any.data().clone();
    let mut steps = vec![];
    let resched = v.changed(START) || v.changed(END);
    match any.clone() {
        AnyEvent::Planned(ev) => {
            let mut ev = common(ev, v, title, desc, loc, tags, res, &mut steps)?;
            if resched {
                ev = v.ok(None, ev.try_reschedule(c, start, end))?;
                steps.push(("reschedule", ev.data().clone()));
            }
        }
        AnyEvent::Cancelled(ev) => {
            if resched {
                v.problem(Some(START), "reinstate the event before rescheduling it");
                return None;
            }
            common(ev, v, title, desc, loc, tags, res, &mut steps)?;
        }
    }
    Some(save_steps!(before, steps, any.data().meta.id, save_event))
}

#[allow(clippy::too_many_arguments)]
fn common<S: EventState>(
    mut ev: Event<S>,
    v: &mut Vals<'_>,
    title: idazmahai_core::types::NonEmptyString,
    desc: Option<idazmahai_core::types::NonEmptyString>,
    loc: Option<idazmahai_core::Ref<idazmahai_core::primitives::Location>>,
    tags: Vec<idazmahai_core::Ref<idazmahai_core::primitives::Tag>>,
    res: Vec<idazmahai_core::Ref<idazmahai_core::primitives::Resource>>,
    steps: &mut Vec<(&'static str, EventData)>,
) -> Option<Event<S>> {
    let c = v.clock;
    if v.changed(TITLE) {
        ev = v.at(TITLE, ev.try_update_title(c, title))?;
        steps.push(("update_title", ev.data().clone()));
    }
    if v.changed(DESC) {
        ev = v.at(DESC, ev.try_update_description(c, desc))?;
        steps.push(("update_description", ev.data().clone()));
    }
    if v.changed(LOC) {
        ev = v.at(LOC, ev.set_location(c, loc))?;
        steps.push(("set_location", ev.data().clone()));
    }
    if v.changed(TAGS) {
        ev = v.at(TAGS, ev.set_tags(c, tags))?;
        steps.push(("set_tags", ev.data().clone()));
    }
    if v.changed(RES) {
        ev = v.at(RES, ev.set_resources(c, res))?;
        steps.push(("set_resources", ev.data().clone()));
    }
    Some(ev)
}
