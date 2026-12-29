//! Events: Upcoming · Today · Past · Cancelled.

use idazmahai_core::Id;
use idazmahai_core::events::{AnyEvent, Event, EventData, EventState, EventStatus, NewEvent};
use idazmahai_core::time::Clock;
use idazmahai_store::StoreResult;

use super::common::*;
use crate::action::Action;
use crate::form::{Creates, END_OF_DAY, Field, Form, Kind, Out, START_OF_DAY, Vals, save};
use crate::input::fmt_span;
use crate::limits::{At, Limits};
use crate::save_steps;
use crate::screen::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Which {
    Upcoming,
    Today,
    Past,
    Cancelled,
}

/// One Events sub-view.
pub struct Events(Which);

/// The Events sub-views.
pub fn views() -> Vec<Box<dyn View>> {
    [Which::Upcoming, Which::Today, Which::Past, Which::Cancelled]
        .into_iter()
        .map(|w| Box::new(Events(w)) as Box<dyn View>)
        .collect()
}

fn glyph(e: &EventData, c: &dyn Clock) -> (&'static str, Tone) {
    let now = c.now();
    match e.status {
        EventStatus::Cancelled => ("✗", Tone::Dim),
        _ if e.attended => ("✓", Tone::Ok),
        _ if e.missed(c) => ("!", Tone::Error),
        _ if e.start_at() <= now && now < e.end_at() => ("◉", Tone::Accent),
        _ if e.end_at() <= now => ("○", Tone::Dim),
        _ => ("○", Tone::Fg),
    }
}

fn status(e: &EventData, c: &dyn Clock) -> String {
    let now = c.now();
    match e.status {
        EventStatus::Cancelled => "Cancelled".into(),
        _ if e.attended => "Attended".into(),
        _ if e.missed(c) => "Missed".into(),
        _ if e.start_at() <= now && now < e.end_at() => "Ongoing".into(),
        _ if e.end_at() <= now => "Ended".into(),
        _ => "Upcoming".into(),
    }
}

fn item(e: &EventData, c: &dyn Clock, n: &Names) -> Item {
    let dur = e.start.until(e.end).map(|s| fmt_span(&s)).unwrap_or_default();
    let mut d = vec![Detail::Heading(e.title.as_str().into()), Detail::Gap];
    d.push(Detail::Kv("Status".into(), status(e, c), glyph(e, c).1));
    d.push(kv("Start", format!("{} ({})", dt(e.start), rel_days(c.today(), e.start.date()))));
    d.push(kv("End", dt(e.end)));
    d.push(kv("Duration", dur.clone()));
    d.push(n.attached("Locations", e.location.as_slice()));
    d.extend(ref_details(n, &e.tags, &e.resources));
    d.push(kv("Time zone", e.tz.as_str()));
    if let Some(x) = &e.description {
        d.push(Detail::Gap);
        d.push(Detail::Markdown(x.as_str().into()));
    }
    Item {
        id: e.meta.id,
        record: "Event",
        glyph: glyph(e, c),
        cells: vec![
            Cell::keyed(dt_short(e.start), dt_key(e.start)),
            Cell::text(e.title.as_str()),
            Cell::text(dur).dim(),
            Cell::text(n.opt(&e.location)).dim(),
            Cell::text(n.list(&e.tags)).dim(),
        ],
        status: status(e, c),
        title: e.title.as_str().into(),
        details: d,
        archived: e.meta.archived_at.is_some(),
    }
}

impl View for Events {
    fn name(&self) -> &'static str {
        match self.0 {
            Which::Upcoming => "Upcoming",
            Which::Today => "Today",
            Which::Past => "Past",
            Which::Cancelled => "Cancelled",
        }
    }
    fn columns(&self) -> Vec<Col> {
        vec![
            always("When", W::Fixed(16)),
            always("Title", W::Flex(14)),
            on("Length", W::Fixed(8)),
            on("Location", W::Fixed(16)),
            on("Tags", W::Fixed(16)),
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
        let mut v: Vec<&EventData> = evs
            .iter()
            .filter(|e| match self.0 {
                Which::Upcoming => e.status == EventStatus::Planned && e.end_at() > now,
                Which::Today => e.status == EventStatus::Planned && e.start.date() <= today && e.end.date() >= today,
                Which::Past => e.status == EventStatus::Planned && e.end_at() <= now,
                Which::Cancelled => e.status == EventStatus::Cancelled,
            })
            .collect();
        match self.0 {
            Which::Upcoming | Which::Today => v.sort_by_key(|e| e.start),
            _ => v.sort_by_key(|e| std::cmp::Reverse(e.start)),
        }
        Ok(v.into_iter().map(|e| item(e, c, &n)).collect())
    }
    fn actions(&self) -> Vec<(Action, &'static str)> {
        vec![
            (Action::MarkAttended, "attended"),
            (Action::UnmarkAttended, "unmark"),
            (Action::Cancel, "cancel"),
            (Action::Reinstate, "reinstate"),
            (Action::Reschedule, "reschedule"),
        ]
    }
    fn empty(&self) -> &'static str {
        "no events here"
    }
    fn new_form(&self, cx: &Ctx<'_>) -> StoreResult<Option<Form>> {
        form(cx, None).map(Some)
    }
    fn edit_form(&self, cx: &Ctx<'_>, it: &Item) -> StoreResult<Option<Form>> {
        let id = it.id;
        form(cx, Some(cx.db.peek(async |tx| tx.load_event(id).await)?)).map(Some)
    }
    fn act(&self, cx: &Ctx<'_>, action: Action, it: Option<&Item>) -> Act {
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
const DESC: usize = 1;
const START: usize = 2;
const END: usize = 3;
const LOC: usize = 4;
const TAGS: usize = 5;
const RES: usize = 6;

fn form(cx: &Ctx<'_>, e: Option<AnyEvent>) -> StoreResult<Form> {
    let c = cx.clock;
    let d = e.as_ref().map(|e| e.data().clone());
    let g = |f: fn(&EventData) -> Option<String>| d.as_ref().and_then(f);
    let mut f = Form::new(
        d.as_ref().map_or("New event".into(), |d| format!("Edit event — {}", d.title.as_str())),
        "event",
        d.is_none(),
    )
    .field(Field::new("Title", Kind::Text).req().saved(g(|d| Some(d.title.as_str().into()))))
    .field(Field::new("Description", Kind::Long).saved(g(|d| d.description.as_ref().map(|x| x.as_str().into()))))
    .field(Field::new("Start", Kind::DateTime).req().saved(g(|d| Some(dt(d.start)))))
    .field(Field::new("End", Kind::DateTime).req().saved(g(|d| Some(dt(d.end)))))
    .range(2, 3)
    .field(
        Field::new("Location", Kind::Choice)
            .opts(location_opts(cx)?)
            .creates(Creates::Location)
            .saved(g(|d| key(&d.location))),
    )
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
