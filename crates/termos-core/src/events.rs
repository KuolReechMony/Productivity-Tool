//! Events (core spec §2): constraints E1–E4, attendance, cancel/reinstate.
//!
//! `series` (Recurrence) is added with the Recurrence module.

use std::marker::PhantomData;

use serde::{Deserialize, Serialize};

use crate::ids::Ref;
use crate::meta::{Meta, Record};
use crate::primitives::{Location, Resource, Tag, check_no_duplicate_refs};
use crate::rules::{Checks, DomainError, DomainResult};
use crate::tasks::TzName;
use crate::time::{Clock, DateTime, Timestamp, instant};
use crate::types::NonEmptyString;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EventStatus {
    Planned,
    Cancelled,
}

impl EventStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Planned => "Planned",
            Self::Cancelled => "Cancelled",
        }
    }
    pub fn parse(s: &str) -> DomainResult<Self> {
        match s {
            "Planned" => Ok(Self::Planned),
            "Cancelled" => Ok(Self::Cancelled),
            _ => Err(DomainError::invalid("event status", s.to_string())),
        }
    }
}

/// The stored event record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EventData {
    pub meta: Meta,
    pub title: NonEmptyString,
    pub description: Option<NonEmptyString>,
    pub status: EventStatus,
    pub start: DateTime,
    pub end: DateTime,
    pub tz: TzName,
    pub attended: bool,
    pub location: Option<Ref<Location>>,
    pub resources: Vec<Ref<Resource>>,
    pub tags: Vec<Ref<Tag>>,
    pub cancelled_at: Option<Timestamp>,
}

impl Record for EventData {
    const RECORD_TYPE: &'static str = "Event";
    fn meta(&self) -> &Meta {
        &self.meta
    }
    fn meta_mut(&mut self) -> &mut Meta {
        &mut self.meta
    }
}

/// Derived phase of a Planned event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventPhase {
    Upcoming,
    Ongoing,
    Past,
}

impl EventData {
    pub fn start_at(&self) -> Timestamp {
        instant(self.start, &self.tz.tz())
    }
    pub fn end_at(&self) -> Timestamp {
        instant(self.end, &self.tz.tz())
    }
    pub fn phase(&self, clock: &dyn Clock) -> Option<EventPhase> {
        let now = clock.now();
        (self.status == EventStatus::Planned).then(|| {
            if now < self.start_at() {
                EventPhase::Upcoming
            } else if now < self.end_at() {
                EventPhase::Ongoing
            } else {
                EventPhase::Past
            }
        })
    }
    /// `missed() = Planned && !attended && end_at <= now`.
    pub fn missed(&self, clock: &dyn Clock) -> bool {
        self.status == EventStatus::Planned && !self.attended && self.end_at() <= clock.now()
    }

    /// `[ALWAYS]` rules: E1, E2, E3 (+ TG2 on vecs, L1/L2).
    pub fn validate(&self, now: Timestamp) -> DomainResult<()> {
        let mut c = Checks::new();
        c.extend(self.meta.validate(now));
        c.require(self.start < self.end, "E1", || "start must be before end".into());
        if self.attended {
            c.require(self.end_at() <= now && self.status == EventStatus::Planned, "E2", || {
                "only a Planned event that has ended can be attended".into()
            });
        }
        c.require(self.cancelled_at.is_some() == (self.status == EventStatus::Cancelled), "E3", || {
            "cancelled_at is set exactly when the event is Cancelled".into()
        });
        c.extend(check_no_duplicate_refs("TG2", &self.tags));
        c.extend(check_no_duplicate_refs("TG2", &self.resources));
        c.finish()
    }
}

pub trait EventState {
    const STATUS: EventStatus;
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Planned;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cancelled;
impl EventState for Planned {
    const STATUS: EventStatus = EventStatus::Planned;
}
impl EventState for Cancelled {
    const STATUS: EventStatus = EventStatus::Cancelled;
}

#[derive(Debug, Clone, PartialEq)]
pub struct Event<S: EventState> {
    data: EventData,
    _s: PhantomData<S>,
}

/// Input for [`Event::try_new`].
#[derive(Debug, Clone)]
pub struct NewEvent {
    pub title: NonEmptyString,
    pub description: Option<NonEmptyString>,
    pub start: DateTime,
    pub end: DateTime,
    pub location: Option<Ref<Location>>,
    pub resources: Vec<Ref<Resource>>,
    pub tags: Vec<Ref<Tag>>,
}

impl NewEvent {
    pub fn new(title: NonEmptyString, start: DateTime, end: DateTime) -> Self {
        Self { title, description: None, start, end, location: None, resources: vec![], tags: vec![] }
    }
}

impl<S: EventState> Event<S> {
    fn wrap(data: EventData) -> Self {
        Self { data, _s: PhantomData }
    }
    pub fn data(&self) -> &EventData {
        &self.data
    }
    pub fn into_data(self) -> EventData {
        self.data
    }
    fn edit<T: EventState>(
        self,
        clock: &dyn Clock,
        f: impl FnOnce(&mut EventData) -> DomainResult<()>,
    ) -> DomainResult<Event<T>> {
        self.data.meta.ensure_active()?;
        let mut d = self.data;
        f(&mut d)?;
        d.status = T::STATUS;
        d.meta.touch(clock);
        d.validate(clock.now())?;
        Ok(Event::wrap(d))
    }
    pub fn try_update_title(self, clock: &dyn Clock, title: NonEmptyString) -> DomainResult<Self> {
        self.edit(clock, |d| {
            d.title = title;
            Ok(())
        })
    }
    pub fn try_update_description(self, clock: &dyn Clock, v: Option<NonEmptyString>) -> DomainResult<Self> {
        self.edit(clock, |d| {
            d.description = v;
            Ok(())
        })
    }
    pub fn set_location(self, clock: &dyn Clock, v: Option<Ref<Location>>) -> DomainResult<Self> {
        self.edit(clock, |d| {
            d.location = v;
            Ok(())
        })
    }
    pub fn set_resources(self, clock: &dyn Clock, v: Vec<Ref<Resource>>) -> DomainResult<Self> {
        self.edit(clock, |d| {
            d.resources = v;
            Ok(())
        })
    }
    pub fn set_tags(self, clock: &dyn Clock, v: Vec<Ref<Tag>>) -> DomainResult<Self> {
        self.edit(clock, |d| {
            d.tags = v;
            Ok(())
        })
    }
}

impl Event<Planned> {
    /// **E1**, **E4** (Planned and not attended on create). `tz` = the effective tz.
    pub fn try_new(clock: &dyn Clock, n: NewEvent) -> DomainResult<Self> {
        let d = EventData {
            meta: Meta::new(clock),
            title: n.title,
            description: n.description,
            status: EventStatus::Planned,
            start: n.start,
            end: n.end,
            tz: TzName::from_tz(&clock.tz()),
            attended: false,
            location: n.location,
            resources: n.resources,
            tags: n.tags,
            cancelled_at: None,
        };
        d.validate(clock.now())?;
        Ok(Self::wrap(d))
    }
    /// Guard: not attended; **E1**.
    pub fn try_reschedule(self, clock: &dyn Clock, start: DateTime, end: DateTime) -> DomainResult<Self> {
        if self.data.attended {
            return Err(DomainError::rule("E6", "an attended event cannot be rescheduled"));
        }
        self.edit(clock, |d| {
            d.start = start;
            d.end = end;
            Ok(())
        })
    }
    /// `mark_attended()`: only once the event has ended (**E2**).
    pub fn try_mark_attended(self, clock: &dyn Clock) -> DomainResult<Self> {
        self.edit(clock, |d| {
            d.attended = true;
            Ok(())
        })
    }
    pub fn try_unmark_attended(self, clock: &dyn Clock) -> DomainResult<Self> {
        if !self.data.attended {
            return Err(DomainError::wrong_state("not attended", "unmark_attended"));
        }
        self.edit(clock, |d| {
            d.attended = false;
            Ok(())
        })
    }
    /// `cancel()`: guard `!attended && now < end_at`.
    pub fn try_cancel(self, clock: &dyn Clock) -> DomainResult<Event<Cancelled>> {
        let mut c = Checks::new();
        c.require(!self.data.attended, "E6", || "an attended event cannot be cancelled".into());
        c.require(clock.now() < self.data.end_at(), "E5", || "an event that has ended cannot be cancelled".into());
        c.finish()?;
        let now = clock.now();
        self.edit(clock, |d| {
            d.cancelled_at = Some(now);
            Ok(())
        })
    }
}

impl Event<Cancelled> {
    /// `reinstate()`: guard `now < end_at`.
    pub fn try_reinstate(self, clock: &dyn Clock) -> DomainResult<Event<Planned>> {
        if clock.now() >= self.data.end_at() {
            return Err(DomainError::rule("E5", "an event that has ended cannot be reinstated"));
        }
        self.edit(clock, |d| {
            d.cancelled_at = None;
            Ok(())
        })
    }
}

/// An event loaded from storage.
#[derive(Debug, Clone, PartialEq)]
pub enum AnyEvent {
    Planned(Event<Planned>),
    Cancelled(Event<Cancelled>),
}

impl AnyEvent {
    /// Wraps stored data after checking **E3**.
    pub fn from_data(d: EventData) -> DomainResult<Self> {
        if d.cancelled_at.is_some() != (d.status == EventStatus::Cancelled) {
            return Err(DomainError::rule("E3", "cancelled_at doesn't match status"));
        }
        Ok(match d.status {
            EventStatus::Planned => Self::Planned(Event::wrap(d)),
            EventStatus::Cancelled => Self::Cancelled(Event::wrap(d)),
        })
    }
    pub fn data(&self) -> &EventData {
        match self {
            Self::Planned(e) => e.data(),
            Self::Cancelled(e) => e.data(),
        }
    }
    pub fn into_planned(self, action: &'static str) -> DomainResult<Event<Planned>> {
        match self {
            Self::Planned(e) => Ok(e),
            Self::Cancelled(_) => Err(DomainError::wrong_state(EventStatus::Cancelled, action)),
        }
    }
    pub fn into_cancelled(self, action: &'static str) -> DomainResult<Event<Cancelled>> {
        match self {
            Self::Cancelled(e) => Ok(e),
            Self::Planned(_) => Err(DomainError::wrong_state(EventStatus::Planned, action)),
        }
    }
}
