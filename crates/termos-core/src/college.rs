//! College (core spec §10): courses, sessions, assignments, requirements.
//! Course work itself is ordinary Tasks linked through `course_id` / `assignment_id` (**T10**).
//!
//! Store-enforced: CO2 (unique index), CO3 (sessions inside new course dates), AG5 (weights ≤ 100
//! per course), AG1 immutability of `original_due` (trigger), L5 for course children.

use std::marker::PhantomData;

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::ids::Ref;
use crate::inventory::Asset;
use crate::meta::{Meta, edit_record};
use crate::primitives::{Contact, Location, Resource, Tag, check_no_duplicate_refs};
use crate::rules::{Checks, DomainError, DomainResult};
use crate::tasks::{NewTask, Task, Todo, TzName};
use crate::time::{Clock, Date, DateTime, Timestamp, instant};
use crate::types::{Markdown, NonEmptyString, Percent};
use crate::{impl_record, setters, str_enum};

/// Wrapper type, state marker types and an `Any*` enum for a status-driven record.
macro_rules! typestate {
    ($wrapper:ident, $data:ty, $trait:ident, $status:ident, $field:ident, $any:ident, [$($st:ident),+]) => {
        pub trait $trait {
            const STATUS: $status;
        }
        $(
            #[derive(Debug, Clone, Copy, PartialEq, Eq)]
            pub struct $st;
            impl $trait for $st {
                const STATUS: $status = $status::$st;
            }
        )+
        #[derive(Debug, Clone, PartialEq)]
        pub struct $wrapper<S: $trait> {
            data: $data,
            _s: PhantomData<S>,
        }
        impl<S: $trait> $wrapper<S> {
            fn wrap(data: $data) -> Self {
                Self { data, _s: PhantomData }
            }
            pub fn data(&self) -> &$data {
                &self.data
            }
            pub fn into_data(self) -> $data {
                self.data
            }
        }
        #[derive(Debug, Clone, PartialEq)]
        pub enum $any {
            $($st($wrapper<$st>)),+
        }
        impl $any {
            pub fn from_data(d: $data) -> Self {
                match d.$field {
                    $($status::$st => Self::$st($wrapper::wrap(d))),+
                }
            }
            pub fn data(&self) -> &$data {
                match self {
                    $(Self::$st(x) => x.data()),+
                }
            }
        }
    };
}

// ───────────────────────────── Course ─────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoursePhase {
    Upcoming,
    Running,
    Finished,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Course {
    pub meta: Meta,
    pub code: NonEmptyString,
    pub title: NonEmptyString,
    pub term: NonEmptyString,
    pub start: Date,
    pub end: Date,
    pub syllabus: Option<Markdown>,
    /// **CO4**: always Contact records.
    pub instructors: Vec<Ref<Contact>>,
    pub location: Option<Ref<Location>>,
    pub resources: Vec<Ref<Resource>>,
    pub tags: Vec<Ref<Tag>>,
}
impl_record!(Course, "Course");

impl Course {
    pub fn try_new(
        clock: &dyn Clock,
        code: NonEmptyString,
        title: NonEmptyString,
        term: NonEmptyString,
        start: Date,
        end: Date,
    ) -> DomainResult<Self> {
        let v = Self {
            meta: Meta::new(clock),
            code,
            title,
            term,
            start,
            end,
            syllabus: None,
            instructors: vec![],
            location: None,
            resources: vec![],
            tags: vec![],
        };
        v.validate(clock)?;
        Ok(v)
    }
    pub fn validate(&self, clock: &dyn Clock) -> DomainResult<()> {
        let mut c = Checks::new();
        c.extend(self.meta.validate(clock.now()));
        c.require(self.start <= self.end, "CO1", || "a course can't end before it starts".into());
        c.extend(check_no_duplicate_refs("TG2", &self.instructors));
        c.extend(check_no_duplicate_refs("TG2", &self.resources));
        c.extend(check_no_duplicate_refs("TG2", &self.tags));
        c.finish()
    }
    pub fn phase(&self, clock: &dyn Clock) -> CoursePhase {
        let t = clock.today();
        if t < self.start {
            CoursePhase::Upcoming
        } else if t <= self.end {
            CoursePhase::Running
        } else {
            CoursePhase::Finished
        }
    }
    fn edit(self, clock: &dyn Clock, f: impl FnOnce(&mut Self) -> DomainResult<()>) -> DomainResult<Self> {
        edit_record(self, clock, Self::validate, f)
    }
    /// CO3 (sessions inside the new dates) is checked by the store.
    pub fn try_update(
        self,
        clock: &dyn Clock,
        code: NonEmptyString,
        title: NonEmptyString,
        term: NonEmptyString,
        start: Date,
        end: Date,
    ) -> DomainResult<Self> {
        self.edit(clock, |v| {
            v.code = code;
            v.title = title;
            v.term = term;
            v.start = start;
            v.end = end;
            Ok(())
        })
    }
    setters! {
        try_set_syllabus => syllabus: Option<Markdown>,
        set_instructors => instructors: Vec<Ref<Contact>>,
        set_location => location: Option<Ref<Location>>,
        set_resources => resources: Vec<Ref<Resource>>,
        set_tags => tags: Vec<Ref<Tag>>,
    }
    fn contains(&self, start: DateTime, end: DateTime) -> bool {
        self.start <= start.date() && end.date() <= self.end
    }
}

// ───────────────────────────── CourseSession ─────────────────────────────

str_enum! { pub enum SessionKind { Lecture, Lab, Tutorial, Seminar, Exam, OfficeHours, Other } }
str_enum! { pub enum SessionStatus { Scheduled, Cancelled } }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CourseSessionData {
    pub meta: Meta,
    pub course_id: Ref<Course>,
    pub kind: SessionKind,
    pub title: Option<NonEmptyString>,
    pub status: SessionStatus,
    pub start: DateTime,
    pub end: DateTime,
    pub tz: TzName,
    pub attended: bool,
    pub location: Option<Ref<Location>>,
    pub notes: Option<Markdown>,
    pub resources: Vec<Ref<Resource>>,
    pub cancelled_at: Option<Timestamp>,
    /// Set on instances generated by a recurring series.
    pub series: Option<crate::recurrence::SeriesLink>,
}
impl_record!(CourseSessionData, "CourseSession");

impl CourseSessionData {
    pub fn end_at(&self) -> Timestamp {
        instant(self.end, &self.tz.tz())
    }
    /// `missed() = Scheduled && !attended && end_at() <= now`.
    pub fn missed(&self, clock: &dyn Clock) -> bool {
        self.status == SessionStatus::Scheduled && !self.attended && self.end_at() <= clock.now()
    }
    /// CS1 (the course-date part needs the course: see [`CourseSessionData::check_in_course`]), CS2, CS3.
    pub fn validate(&self, now: Timestamp) -> DomainResult<()> {
        let mut c = Checks::new();
        c.extend(self.meta.validate(now));
        c.require(self.start < self.end, "CS1", || "a session must start before it ends".into());
        if self.attended {
            c.require(self.end_at() <= now && self.status == SessionStatus::Scheduled, "CS2", || {
                "only a scheduled session that has ended can be attended".into()
            });
        }
        c.require(self.cancelled_at.is_some() == (self.status == SessionStatus::Cancelled), "CS3", || {
            "cancelled_at is set exactly when the session is Cancelled".into()
        });
        c.extend(check_no_duplicate_refs("TG2", &self.resources));
        c.finish()
    }
    /// **CS1**: inside the course dates.
    pub fn check_in_course(&self, course: &Course) -> DomainResult<()> {
        if course.meta.id != self.course_id.id {
            return Err(DomainError::invalid("course", "session belongs to another course"));
        }
        if !course.contains(self.start, self.end) {
            return Err(DomainError::rule(
                "CS1",
                format!("sessions must fall within {} – {}", course.start, course.end),
            ));
        }
        Ok(())
    }
}

typestate!(
    CourseSession,
    CourseSessionData,
    SessionState,
    SessionStatus,
    status,
    AnyCourseSession,
    [Scheduled, Cancelled]
);

/// Input for [`CourseSession::try_new`].
#[derive(Debug, Clone)]
pub struct NewCourseSession {
    pub kind: SessionKind,
    pub title: Option<NonEmptyString>,
    pub start: DateTime,
    pub end: DateTime,
    /// `None` = the course's default location.
    pub location: Option<Ref<Location>>,
}

impl<S: SessionState> CourseSession<S> {
    fn edit<T: SessionState>(
        self,
        clock: &dyn Clock,
        f: impl FnOnce(&mut CourseSessionData) -> DomainResult<()>,
    ) -> DomainResult<CourseSession<T>> {
        self.data.meta.ensure_active()?;
        let mut d = self.data;
        f(&mut d)?;
        d.status = T::STATUS;
        d.meta.touch(clock);
        d.validate(clock.now())?;
        Ok(CourseSession::wrap(d))
    }
    pub fn set_notes(self, clock: &dyn Clock, v: Option<Markdown>) -> DomainResult<Self> {
        self.edit(clock, |d| {
            d.notes = v;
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
}

impl CourseSession<Scheduled> {
    pub(crate) fn with_series(mut self, link: crate::recurrence::SeriesLink) -> Self {
        self.data.series = Some(link);
        self
    }
    pub fn try_new(clock: &dyn Clock, course: &Course, n: NewCourseSession) -> DomainResult<Self> {
        course.meta.ensure_active()?;
        let d = CourseSessionData {
            meta: Meta::new(clock),
            course_id: Ref::new(course.meta.id),
            kind: n.kind,
            title: n.title,
            status: SessionStatus::Scheduled,
            start: n.start,
            end: n.end,
            tz: TzName::from_tz(&clock.tz()),
            attended: false,
            location: n.location.or(course.location),
            notes: None,
            resources: vec![],
            cancelled_at: None,
            series: None,
        };
        let mut c = Checks::new();
        c.extend(d.validate(clock.now()));
        c.extend(d.check_in_course(course));
        c.finish()?;
        Ok(Self::wrap(d))
    }
    /// Guard: not attended (**CS2**); **CS1**.
    pub fn try_reschedule(
        self,
        clock: &dyn Clock,
        course: &Course,
        start: DateTime,
        end: DateTime,
    ) -> DomainResult<Self> {
        if self.data.attended {
            return Err(DomainError::rule("CS2", "an attended session can't be rescheduled"));
        }
        let s = self.edit::<Scheduled>(clock, |d| {
            d.start = start;
            d.end = end;
            Ok(())
        })?;
        s.data.check_in_course(course)?;
        Ok(s)
    }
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
    /// The course cancelled it. Guards as for events: not attended, not yet ended (**CS3**).
    pub fn try_cancel(self, clock: &dyn Clock) -> DomainResult<CourseSession<Cancelled>> {
        let mut c = Checks::new();
        c.require(!self.data.attended, "CS3", || "an attended session can't be cancelled".into());
        c.require(clock.now() < self.data.end_at(), "CS3", || "a session that has ended can't be cancelled".into());
        c.finish()?;
        let now = clock.now();
        self.edit(clock, |d| {
            d.cancelled_at = Some(now);
            Ok(())
        })
    }
}

impl CourseSession<Cancelled> {
    pub fn try_reinstate(self, clock: &dyn Clock) -> DomainResult<CourseSession<Scheduled>> {
        if clock.now() >= self.data.end_at() {
            return Err(DomainError::rule("CS3", "a session that has ended can't be reinstated"));
        }
        self.edit(clock, |d| {
            d.cancelled_at = None;
            Ok(())
        })
    }
}

// ───────────────────────────── Assignment ─────────────────────────────

str_enum! { pub enum AssignmentStatus { Pending, Submitted, Excused } }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssignmentPhase {
    NotOpen,
    Open,
    Overdue,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssignmentData {
    pub meta: Meta,
    pub course_id: Ref<Course>,
    pub title: NonEmptyString,
    pub instructions: Option<Markdown>,
    pub status: AssignmentStatus,
    pub opens_at: DateTime,
    pub due: DateTime,
    /// **AG1**: immutable (DB trigger).
    pub original_due: DateTime,
    pub tz: TzName,
    pub weight: Option<Percent>,
    pub submitted_at: Option<Timestamp>,
    pub excused_at: Option<Timestamp>,
    pub grade: Option<Percent>,
    pub resources: Vec<Ref<Resource>>,
    pub tags: Vec<Ref<Tag>>,
    /// Set on instances generated by a recurring series.
    pub series: Option<crate::recurrence::SeriesLink>,
}
impl_record!(AssignmentData, "Assignment");

impl AssignmentData {
    pub fn opens_at_instant(&self) -> Timestamp {
        instant(self.opens_at, &self.tz.tz())
    }
    pub fn due_at(&self) -> Timestamp {
        instant(self.due, &self.tz.tz())
    }
    /// Pending only.
    pub fn phase(&self, clock: &dyn Clock) -> Option<AssignmentPhase> {
        let now = clock.now();
        (self.status == AssignmentStatus::Pending).then(|| {
            if now < self.opens_at_instant() {
                AssignmentPhase::NotOpen
            } else if now > self.due_at() {
                AssignmentPhase::Overdue
            } else {
                AssignmentPhase::Open
            }
        })
    }
    pub fn late(&self) -> bool {
        self.submitted_at.is_some_and(|s| s > self.due_at())
    }
    pub fn validate(&self, now: Timestamp) -> DomainResult<()> {
        let mut c = Checks::new();
        c.extend(self.meta.validate(now));
        c.require(self.opens_at < self.due, "AG1", || "an assignment must open before it is due".into());
        c.require(self.submitted_at.is_some() == (self.status == AssignmentStatus::Submitted), "AG2", || {
            "submitted_at is set exactly when Submitted".into()
        });
        c.require(self.excused_at.is_some() == (self.status == AssignmentStatus::Excused), "AG2", || {
            "excused_at is set exactly when Excused".into()
        });
        if let Some(s) = self.submitted_at {
            c.require(s >= self.opens_at_instant() && s <= now, "AG3", || "submitted between opening and now".into());
        }
        c.require(self.grade.is_none() || self.status == AssignmentStatus::Submitted, "AG4", || {
            "only a submitted assignment has a grade".into()
        });
        c.require(self.weight.is_none_or(|w| w.value() <= Decimal::from(100)), "AG4", || {
            "weight is at most 100%".into()
        });
        c.extend(check_no_duplicate_refs("TG2", &self.resources));
        c.extend(check_no_duplicate_refs("TG2", &self.tags));
        c.finish()
    }
}

typestate!(
    Assignment,
    AssignmentData,
    AssignmentState,
    AssignmentStatus,
    status,
    AnyAssignment,
    [Pending, Submitted, Excused]
);

/// Input for [`Assignment::try_new`].
#[derive(Debug, Clone)]
pub struct NewAssignment {
    pub title: NonEmptyString,
    pub instructions: Option<Markdown>,
    pub opens_at: DateTime,
    pub due: DateTime,
    pub weight: Option<Percent>,
}

impl<S: AssignmentState> Assignment<S> {
    fn edit<T: AssignmentState>(
        self,
        clock: &dyn Clock,
        f: impl FnOnce(&mut AssignmentData) -> DomainResult<()>,
    ) -> DomainResult<Assignment<T>> {
        self.data.meta.ensure_active()?;
        let mut d = self.data;
        f(&mut d)?;
        d.status = T::STATUS;
        d.meta.touch(clock);
        d.validate(clock.now())?;
        Ok(Assignment::wrap(d))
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

impl Assignment<Pending> {
    pub(crate) fn with_series(mut self, link: crate::recurrence::SeriesLink) -> Self {
        self.data.series = Some(link);
        self
    }
    pub fn try_new(clock: &dyn Clock, course: &Course, n: NewAssignment) -> DomainResult<Self> {
        course.meta.ensure_active()?;
        let d = AssignmentData {
            meta: Meta::new(clock),
            course_id: Ref::new(course.meta.id),
            title: n.title,
            instructions: n.instructions,
            status: AssignmentStatus::Pending,
            opens_at: n.opens_at,
            due: n.due,
            original_due: n.due,
            tz: TzName::from_tz(&clock.tz()),
            weight: n.weight,
            submitted_at: None,
            excused_at: None,
            grade: None,
            resources: vec![],
            tags: vec![],
            series: None,
        };
        d.validate(clock.now())?;
        Ok(Self::wrap(d))
    }
    pub fn try_update(
        self,
        clock: &dyn Clock,
        title: NonEmptyString,
        instructions: Option<Markdown>,
        opens_at: DateTime,
        weight: Option<Percent>,
    ) -> DomainResult<Self> {
        self.edit(clock, |d| {
            d.title = title;
            d.instructions = instructions;
            d.opens_at = opens_at;
            d.weight = weight;
            Ok(())
        })
    }
    /// `extend(new_due)`: guard `new_due > due` (**AG1**); `original_due` stays.
    pub fn try_extend(self, clock: &dyn Clock, new_due: DateTime) -> DomainResult<Self> {
        if new_due <= self.data.due {
            return Err(DomainError::rule("AG1", "an extension must move the due date later"));
        }
        self.edit(clock, |d| {
            d.due = new_due;
            Ok(())
        })
    }
    /// `submit()`: guard `now >= opens_at` (**AG3**).
    pub fn try_submit(self, clock: &dyn Clock) -> DomainResult<Assignment<Submitted>> {
        let now = clock.now();
        self.edit(clock, |d| {
            d.submitted_at = Some(now);
            Ok(())
        })
    }
    pub fn try_excuse(self, clock: &dyn Clock) -> DomainResult<Assignment<Excused>> {
        let now = clock.now();
        self.edit(clock, |d| {
            d.excused_at = Some(now);
            Ok(())
        })
    }
    /// A Todo task linked to this assignment and its course (**T10**).
    pub fn create_task(
        &self,
        clock: &dyn Clock,
        title: NonEmptyString,
        due_date: DateTime,
    ) -> DomainResult<Task<Todo>> {
        let t = Task::try_new(clock, NewTask::new(title, due_date))?;
        t.try_set_course(clock, Some(self.data.course_id), Some(Ref::new(self.data.meta.id)))
    }
}

impl Assignment<Submitted> {
    /// `unsubmit()`: guard `grade.is_none()` (**AG4**).
    pub fn try_unsubmit(self, clock: &dyn Clock) -> DomainResult<Assignment<Pending>> {
        if self.data.grade.is_some() {
            return Err(DomainError::rule("AG4", "clear the grade before unsubmitting"));
        }
        self.edit(clock, |d| {
            d.submitted_at = None;
            Ok(())
        })
    }
    pub fn try_record_grade(self, clock: &dyn Clock, g: Percent) -> DomainResult<Self> {
        self.edit(clock, |d| {
            d.grade = Some(g);
            Ok(())
        })
    }
    pub fn clear_grade(self, clock: &dyn Clock) -> DomainResult<Self> {
        self.edit(clock, |d| {
            d.grade = None;
            Ok(())
        })
    }
}

impl Assignment<Excused> {
    pub fn try_unexcuse(self, clock: &dyn Clock) -> DomainResult<Assignment<Pending>> {
        self.edit(clock, |d| {
            d.excused_at = None;
            Ok(())
        })
    }
}

// ───────────────────────────── CourseRequirement ─────────────────────────────

str_enum! { pub enum RequirementKind { Book, Material, Software, Equipment, Other } }
str_enum! { pub enum RequirementStatus { Needed, Acquired, NotNeeded } }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CourseRequirementData {
    pub meta: Meta,
    pub course_id: Ref<Course>,
    pub kind: RequirementKind,
    pub title: NonEmptyString,
    pub details: Option<NonEmptyString>,
    pub required: bool,
    pub status: RequirementStatus,
    pub acquired_at: Option<Timestamp>,
    pub asset_id: Option<Ref<Asset>>,
    pub resources: Vec<Ref<Resource>>,
}
impl_record!(CourseRequirementData, "CourseRequirement");

impl CourseRequirementData {
    /// **CRQ1**.
    pub fn validate(&self, now: Timestamp) -> DomainResult<()> {
        let mut c = Checks::new();
        c.extend(self.meta.validate(now));
        let acquired = self.status == RequirementStatus::Acquired;
        c.require(self.acquired_at.is_some() == acquired, "CRQ1", || "acquired_at is set exactly when Acquired".into());
        c.require(self.asset_id.is_none() || acquired, "CRQ1", || "only an acquired item links to an asset".into());
        c.extend(check_no_duplicate_refs("TG2", &self.resources));
        c.finish()
    }
}

typestate!(
    CourseRequirement,
    CourseRequirementData,
    RequirementState,
    RequirementStatus,
    status,
    AnyCourseRequirement,
    [Needed, Acquired, NotNeeded]
);

/// Acquired | NotNeeded.
pub trait Resolved: RequirementState {}
impl Resolved for Acquired {}
impl Resolved for NotNeeded {}

impl<S: RequirementState> CourseRequirement<S> {
    fn edit<T: RequirementState>(
        self,
        clock: &dyn Clock,
        f: impl FnOnce(&mut CourseRequirementData) -> DomainResult<()>,
    ) -> DomainResult<CourseRequirement<T>> {
        self.data.meta.ensure_active()?;
        let mut d = self.data;
        f(&mut d)?;
        d.status = T::STATUS;
        d.meta.touch(clock);
        d.validate(clock.now())?;
        Ok(CourseRequirement::wrap(d))
    }
    pub fn set_resources(self, clock: &dyn Clock, v: Vec<Ref<Resource>>) -> DomainResult<Self> {
        self.edit(clock, |d| {
            d.resources = v;
            Ok(())
        })
    }
}

impl CourseRequirement<Needed> {
    pub fn try_new(
        clock: &dyn Clock,
        course: &Course,
        kind: RequirementKind,
        title: NonEmptyString,
        details: Option<NonEmptyString>,
        required: bool,
    ) -> DomainResult<Self> {
        course.meta.ensure_active()?;
        let d = CourseRequirementData {
            meta: Meta::new(clock),
            course_id: Ref::new(course.meta.id),
            kind,
            title,
            details,
            required,
            status: RequirementStatus::Needed,
            acquired_at: None,
            asset_id: None,
            resources: vec![],
        };
        d.validate(clock.now())?;
        Ok(Self::wrap(d))
    }
    pub fn try_update(
        self,
        clock: &dyn Clock,
        kind: RequirementKind,
        title: NonEmptyString,
        details: Option<NonEmptyString>,
        required: bool,
    ) -> DomainResult<Self> {
        self.edit(clock, |d| {
            d.kind = kind;
            d.title = title;
            d.details = details;
            d.required = required;
            Ok(())
        })
    }
    pub fn try_acquire(
        self,
        clock: &dyn Clock,
        asset_id: Option<Ref<Asset>>,
    ) -> DomainResult<CourseRequirement<Acquired>> {
        let now = clock.now();
        self.edit(clock, |d| {
            d.acquired_at = Some(now);
            d.asset_id = asset_id;
            Ok(())
        })
    }
    pub fn try_mark_not_needed(self, clock: &dyn Clock) -> DomainResult<CourseRequirement<NotNeeded>> {
        self.edit(clock, |_| Ok(()))
    }
}

impl<S: Resolved> CourseRequirement<S> {
    pub fn try_back_to_needed(self, clock: &dyn Clock) -> DomainResult<CourseRequirement<Needed>> {
        self.edit(clock, |d| {
            d.acquired_at = None;
            d.asset_id = None;
            Ok(())
        })
    }
}
