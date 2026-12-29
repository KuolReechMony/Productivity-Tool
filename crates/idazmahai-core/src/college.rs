//! College: courses, sessions, assignments, requirements.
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
        #[doc = concat!("Typestate marker trait for [`", stringify!($wrapper), "`].")]
        pub trait $trait {
            /// The stored status this marker stands for.
            const STATUS: $status;
        }
        $(
            #[doc = concat!("Typestate marker: status `", stringify!($st), "`.")]
            #[derive(Debug, Clone, Copy, PartialEq, Eq)]
            pub struct $st;
            impl $trait for $st {
                const STATUS: $status = $status::$st;
            }
        )+
        #[doc = concat!("A `", stringify!($data), "` in typestate `S`: only the transitions legal from `S` exist as methods.")]
        #[derive(Debug, Clone, PartialEq)]
        pub struct $wrapper<S: $trait> {
            data: $data,
            _s: PhantomData<S>,
        }
        impl<S: $trait> $wrapper<S> {
            /// Wraps a record whose status already matches `S` (no checks; callers guarantee it).
            fn wrap(data: $data) -> Self {
                Self { data, _s: PhantomData }
            }
            /// The underlying record.
            pub fn data(&self) -> &$data {
                &self.data
            }
            /// Unwraps the record (for saving).
            pub fn into_data(self) -> $data {
                self.data
            }
        }
        #[doc = concat!("A `", stringify!($data), "` loaded from storage, with its typestate recovered from `", stringify!($field), "`.")]
        #[derive(Debug, Clone, PartialEq)]
        pub enum $any {
            $(
                #[doc = concat!("Status `", stringify!($st), "`.")]
                $st($wrapper<$st>)
            ),+
        }
        impl $any {
            /// Wraps stored data by its status, after re-checking the record's own rules
            /// (status vs timestamps: **CS3**, **AG2**, **CRQ1**, …) so a corrupt row is never put
            /// in the wrong typestate (P-04). Checks against "now" can't fail here.
            pub fn from_data(d: $data) -> DomainResult<Self> {
                d.validate(Timestamp::MAX)?;
                Ok(match d.$field {
                    $($status::$st => Self::$st($wrapper::wrap(d))),+
                })
            }
            /// The underlying record, whatever the state.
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
/// Where a course is relative to today.
pub enum CoursePhase {
    /// `today < start`.
    Upcoming,
    /// `start <= today <= end`.
    Running,
    /// `end < today`.
    Finished,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// A course in a term. Sessions, assignments and requirements belong to it; course work is ordinary Tasks with `course_id` set.
pub struct Course {
    /// Record header.
    pub meta: Meta,
    /// Course code (`CS 101`); unique with `term` (**CO2**, store).
    pub code: NonEmptyString,
    /// Course title.
    pub title: NonEmptyString,
    /// Term label (`Fall 2026`).
    pub term: NonEmptyString,
    /// First day; not after `end` (**CO1**).
    pub start: Date,
    /// Last day (inclusive).
    pub end: Date,
    /// Syllabus notes.
    pub syllabus: Option<Markdown>,
    /// **CO4**: always Contact records.
    pub instructors: Vec<Ref<Contact>>,
    /// Default location for new sessions.
    pub location: Option<Ref<Location>>,
    /// Linked resources (no duplicates, **TG2**).
    pub resources: Vec<Ref<Resource>>,
    /// Tags (no duplicates, **TG2**).
    pub tags: Vec<Ref<Tag>>,
}
impl_record!(Course, "Course");

impl Course {
    /// A new course; checks **CO1**.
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
    /// Single-record rules: **L1**/**L2**, **CO1**, **TG2**.
    pub fn validate(&self, clock: &dyn Clock) -> DomainResult<()> {
        let mut c = Checks::new();
        c.extend(self.meta.validate(clock.now()));
        c.require(self.start <= self.end, "CO1", || "a course can't end before it starts".into());
        c.extend(check_no_duplicate_refs("TG2", &self.instructors));
        c.extend(check_no_duplicate_refs("TG2", &self.resources));
        c.extend(check_no_duplicate_refs("TG2", &self.tags));
        c.finish()
    }
    /// Upcoming / running / finished relative to the clock's today.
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
    /// Applies `f`, then bumps `updated_at` and re-validates; only on an Active record (**L3**, **L9**).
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
    /// Whether `start..end` falls within the course's dates (by calendar day).
    fn contains(&self, start: DateTime, end: DateTime) -> bool {
        self.start <= start.date() && end.date() <= self.end
    }
}

// ───────────────────────────── CourseSession ─────────────────────────────

str_enum! {
    /// What kind of class meeting a session is.
    pub enum SessionKind {
        /// Lecture.
        Lecture,
        /// Discussion section.
        Discussion,
        /// Recitation.
        Recitation,
        /// Lab.
        Lab,
        /// Tutorial.
        Tutorial,
        /// Seminar.
        Seminar,
        /// Exam or test.
        Exam,
        /// Instructor office hours.
        OfficeHours,
        /// Anything else.
        Other,
    }
}
str_enum! {
    /// Stored status of a course session.
    pub enum SessionStatus {
        /// Going ahead.
        Scheduled,
        /// Called off by the course (`cancelled_at` set).
        Cancelled,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// The stored record of one class meeting (lecture, lab, exam, …).
pub struct CourseSessionData {
    /// Record header.
    pub meta: Meta,
    /// The course (required ref: the course can't be trashed while a Live session exists, **L5**).
    pub course_id: Ref<Course>,
    /// What kind of meeting.
    pub kind: SessionKind,
    /// Optional title (e.g. the topic).
    pub title: Option<NonEmptyString>,
    /// Scheduled or Cancelled; agrees with `cancelled_at` (**CS3**).
    pub status: SessionStatus,
    /// Start, wall-clock time in `tz`; inside the course dates (**CS1**).
    pub start: DateTime,
    /// End; after `start` (**CS1**).
    pub end: DateTime,
    /// Effective time zone when the session was created.
    pub tz: TzName,
    /// Attended; only once ended and while Scheduled (**CS2**).
    pub attended: bool,
    /// Where it happens (defaults to the course's location).
    pub location: Option<Ref<Location>>,
    /// Notes taken in or about the session.
    pub notes: Option<Markdown>,
    /// Linked resources (no duplicates, **TG2**).
    pub resources: Vec<Ref<Resource>>,
    /// When the session was cancelled; set exactly when Cancelled (**CS3**).
    pub cancelled_at: Option<Timestamp>,
    /// Set on instances generated by a recurring series.
    pub series: Option<crate::recurrence::SeriesLink>,
}
impl_record!(CourseSessionData, "CourseSession");

impl CourseSessionData {
    /// `end` resolved in the session's time zone.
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
    /// What kind of meeting.
    pub kind: SessionKind,
    /// Optional title.
    pub title: Option<NonEmptyString>,
    /// Start (wall-clock in the effective tz).
    pub start: DateTime,
    /// End; after `start`.
    pub end: DateTime,
    /// `None` = the course's default location.
    pub location: Option<Ref<Location>>,
}

impl<S: SessionState> CourseSession<S> {
    /// Applies `f`, sets the status to `T`, bumps `updated_at` and re-validates; only on an Active record (**L3**, **L9**).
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
    /// Changes what kind of meeting it is and its title.
    pub fn try_update(self, clock: &dyn Clock, kind: SessionKind, title: Option<NonEmptyString>) -> DomainResult<Self> {
        self.edit(clock, |d| {
            d.kind = kind;
            d.title = title;
            Ok(())
        })
    }
    /// Sets or clears the notes.
    pub fn set_notes(self, clock: &dyn Clock, v: Option<Markdown>) -> DomainResult<Self> {
        self.edit(clock, |d| {
            d.notes = v;
            Ok(())
        })
    }
    /// Sets or clears the location.
    pub fn set_location(self, clock: &dyn Clock, v: Option<Ref<Location>>) -> DomainResult<Self> {
        self.edit(clock, |d| {
            d.location = v;
            Ok(())
        })
    }
    /// Replaces the resources (**TG2**).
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
    /// A new Scheduled session of `course` (which must be Active, **L3**). Checks **CS1**–**CS3**, including that it falls within the course dates.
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
    /// Marks it attended (**CS2**: only once it has ended).
    pub fn try_mark_attended(self, clock: &dyn Clock) -> DomainResult<Self> {
        self.edit(clock, |d| {
            d.attended = true;
            Ok(())
        })
    }
    /// Undoes `mark_attended()`. `WrongState` if it isn't marked attended.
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
    /// Undoes a cancellation; only before the session ends (**CS3**).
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

str_enum! {
    /// Stored status of an assignment.
    pub enum AssignmentStatus {
        /// Not handed in yet (see [`AssignmentPhase`]).
        Pending,
        /// Handed in (`submitted_at` set); may have a grade.
        Submitted,
        /// Doesn't have to be done (`excused_at` set).
        Excused,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Sub-phase of a Pending assignment.
pub enum AssignmentPhase {
    /// `now < opens_at`: can't be submitted yet (**AG3**).
    NotOpen,
    /// Between opening and the due time.
    Open,
    /// Past the due time and not submitted.
    Overdue,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// The stored record of a graded piece of course work.
pub struct AssignmentData {
    /// Record header.
    pub meta: Meta,
    /// The course (required ref, **L5**).
    pub course_id: Ref<Course>,
    /// Title.
    pub title: NonEmptyString,
    /// Instructions.
    pub instructions: Option<Markdown>,
    /// Pending, Submitted or Excused (**AG2**).
    pub status: AssignmentStatus,
    /// When it can be submitted from; before `due` (**AG1**).
    pub opens_at: DateTime,
    /// Current due time (wall-clock in `tz`); only moves later (`try_extend`, **AG1**).
    pub due: DateTime,
    /// **AG1**: immutable (DB trigger).
    pub original_due: DateTime,
    /// Effective time zone when the assignment was created.
    pub tz: TzName,
    /// Share of the course grade, ≤ 100 % (**AG4**); the per-course sum is checked by the store (**AG5**).
    pub weight: Option<Percent>,
    /// When it was submitted; set exactly when Submitted (**AG2**), between opening and now (**AG3**).
    pub submitted_at: Option<Timestamp>,
    /// When it was excused; set exactly when Excused (**AG2**).
    pub excused_at: Option<Timestamp>,
    /// Grade; only while Submitted (**AG4**).
    pub grade: Option<Percent>,
    /// Linked resources (no duplicates, **TG2**).
    pub resources: Vec<Ref<Resource>>,
    /// Tags (no duplicates, **TG2**).
    pub tags: Vec<Ref<Tag>>,
    /// Set on instances generated by a recurring series.
    pub series: Option<crate::recurrence::SeriesLink>,
}
impl_record!(AssignmentData, "Assignment");

impl AssignmentData {
    /// `opens_at` resolved in the assignment's time zone.
    pub fn opens_at_instant(&self) -> Timestamp {
        instant(self.opens_at, &self.tz.tz())
    }
    /// `due` resolved in the assignment's time zone.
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
    /// Submitted after the (current) due time.
    pub fn late(&self) -> bool {
        self.submitted_at.is_some_and(|s| s > self.due_at())
    }
    /// Single-record rules: **AG1**–**AG4**, **TG2**, **L1**/**L2**.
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
    /// Title.
    pub title: NonEmptyString,
    /// Instructions.
    pub instructions: Option<Markdown>,
    /// When it opens.
    pub opens_at: DateTime,
    /// When it is due (also becomes `original_due`).
    pub due: DateTime,
    /// Share of the course grade.
    pub weight: Option<Percent>,
}

impl<S: AssignmentState> Assignment<S> {
    /// Applies `f`, sets the status to `T`, bumps `updated_at` and re-validates; only on an Active record (**L3**, **L9**).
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
    /// Replaces the resources (**TG2**).
    pub fn set_resources(self, clock: &dyn Clock, v: Vec<Ref<Resource>>) -> DomainResult<Self> {
        self.edit(clock, |d| {
            d.resources = v;
            Ok(())
        })
    }
    /// Replaces the tags (**TG2**).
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
    /// A new Pending assignment of `course` (which must be Active); `original_due = due`. **AG5** is checked by the store.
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
    /// Changes title, instructions, opening time and weight. The due date changes only through [`Assignment::try_extend`].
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
    /// `excuse()`: the assignment no longer has to be done.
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
    /// Records (or replaces) the grade.
    pub fn try_record_grade(self, clock: &dyn Clock, g: Percent) -> DomainResult<Self> {
        self.edit(clock, |d| {
            d.grade = Some(g);
            Ok(())
        })
    }
    /// Removes the grade (needed before `unsubmit()`).
    pub fn clear_grade(self, clock: &dyn Clock) -> DomainResult<Self> {
        self.edit(clock, |d| {
            d.grade = None;
            Ok(())
        })
    }
}

impl Assignment<Excused> {
    /// `unexcuse()`: back to Pending.
    pub fn try_unexcuse(self, clock: &dyn Clock) -> DomainResult<Assignment<Pending>> {
        self.edit(clock, |d| {
            d.excused_at = None;
            Ok(())
        })
    }
}

// ───────────────────────────── CourseRequirement ─────────────────────────────

str_enum! {
    /// What kind of item a course requirement is.
    pub enum RequirementKind {
        /// Textbook or reading.
        Book,
        /// Supplies.
        Material,
        /// Software or a licence.
        Software,
        /// Equipment (calculator, lab coat, …).
        Equipment,
        /// Anything else.
        Other,
    }
}
str_enum! {
    /// Stored status of a course requirement.
    pub enum RequirementStatus {
        /// Still to get.
        Needed,
        /// Got it (`acquired_at` set).
        Acquired,
        /// Turned out not to be needed.
        NotNeeded,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// The stored record of something a course needs (a book, software, …).
pub struct CourseRequirementData {
    /// Record header.
    pub meta: Meta,
    /// The course (required ref, **L5**).
    pub course_id: Ref<Course>,
    /// What kind of item.
    pub kind: RequirementKind,
    /// Title.
    pub title: NonEmptyString,
    /// Details (edition, version, …).
    pub details: Option<NonEmptyString>,
    /// Required by the course (vs. recommended).
    pub required: bool,
    /// Needed, Acquired or NotNeeded (**CRQ1**).
    pub status: RequirementStatus,
    /// When it was acquired; set exactly when Acquired (**CRQ1**).
    pub acquired_at: Option<Timestamp>,
    /// The inventory asset it became; only when Acquired (**CRQ1**).
    pub asset_id: Option<Ref<Asset>>,
    /// Linked resources (no duplicates, **TG2**).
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
    /// Applies `f`, sets the status to `T`, bumps `updated_at` and re-validates; only on an Active record (**L3**, **L9**).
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
    /// Replaces the resources (**TG2**).
    pub fn set_resources(self, clock: &dyn Clock, v: Vec<Ref<Resource>>) -> DomainResult<Self> {
        self.edit(clock, |d| {
            d.resources = v;
            Ok(())
        })
    }
}

impl CourseRequirement<Needed> {
    /// A new Needed requirement of `course` (which must be Active).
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
    /// Changes kind, title, details and the required flag.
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
    /// `acquire(asset)`: marks it acquired now, optionally linking the inventory asset.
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
    /// `mark_not_needed()`.
    pub fn try_mark_not_needed(self, clock: &dyn Clock) -> DomainResult<CourseRequirement<NotNeeded>> {
        self.edit(clock, |_| Ok(()))
    }
}

impl<S: Resolved> CourseRequirement<S> {
    /// Back to Needed from Acquired or NotNeeded (clears `acquired_at` and `asset_id`).
    pub fn try_back_to_needed(self, clock: &dyn Clock) -> DomainResult<CourseRequirement<Needed>> {
        self.edit(clock, |d| {
            d.acquired_at = None;
            d.asset_id = None;
            Ok(())
        })
    }
}
