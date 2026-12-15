//! Career (core spec §4): JobProspect ──apply──► JobApplication ──accept──► JobPosition.
//!
//! Cross-record rules are enforced by the store: JP3 (prospect status follows its Live
//! applications), JA1 (one open application per prospect), JA6/JPo1 (FK + unique index).

use std::marker::PhantomData;

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::ids::Ref;
use crate::meta::{Meta, edit_record};
use crate::primitives::{Contact, Location, Resource, Tag, check_no_duplicate_refs};
use crate::rules::{Checks, DomainError, DomainResult};
use crate::tasks::TzName;
use crate::time::{Clock, Date, DateTime, Timestamp, instant};
use crate::types::{Markdown, Money, NonEmptyString, Range};
use crate::{impl_record, str_enum};

str_enum! {
    /// Stored status of a job prospect (allowed moves: core spec §4.1, **JP4**).
    pub enum JobProspectStatus {
        /// Finding out about the role.
        Researching,
        /// Ready; an application can be made (**JA2**).
        ReadyToApply,
        /// Has a Live application (kept in sync by the store, **JP3**).
        Applied,
        /// No longer interested.
        Abandoned,
    }
}
str_enum! {
    /// Where the work happens. On-site and hybrid need a location (**JP1**, **JPo4**).
    pub enum WorkMode {
        /// At the workplace.
        OnSite,
        /// From anywhere.
        Remote,
        /// Partly at the workplace.
        Hybrid,
    }
}
str_enum! {
    /// The period a pay amount is quoted for.
    pub enum JobCompensationType {
        /// Per hour.
        Hourly,
        /// Per year.
        Annually,
    }
}
str_enum! {
    /// Stage of a job application. Stages can't be skipped (**JA3**).
    pub enum JobApplicationStatus {
        /// Sent.
        Applied,
        /// First contact / screening call.
        Screening,
        /// In interviews.
        Interviewing,
        /// Holding an offer.
        Offer,
        /// Offer accepted (creates the JobPosition). Terminal.
        Accepted,
        /// Offer declined by the user. Terminal.
        Declined,
        /// Turned down by the company. Terminal.
        Rejected,
        /// Withdrawn by the user. Terminal.
        Withdrawn,
    }
}

impl JobApplicationStatus {
    /// Accepted, Declined, Rejected or Withdrawn: the application can't change any more.
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Accepted | Self::Declined | Self::Rejected | Self::Withdrawn)
    }
    /// **JA3**: the allowed next stages.
    fn may_follow(self, prev: Self) -> bool {
        use JobApplicationStatus::*;
        match self {
            Screening => prev == Applied,
            Interviewing => prev == Screening,
            Offer => prev == Interviewing,
            Accepted | Declined => prev == Offer,
            Rejected | Withdrawn => !prev.is_terminal(),
            Applied => false,
        }
    }
}

impl JobProspectStatus {
    /// **JP4**: the transitions of the table in §4.1 (including the automatic Applied → ReadyToApply).
    fn may_follow(self, prev: Self) -> bool {
        use JobProspectStatus::*;
        matches!(
            (prev, self),
            (Researching, ReadyToApply)
                | (ReadyToApply, Researching)
                | (ReadyToApply, Applied)
                | (Applied, ReadyToApply)
                | (Researching | ReadyToApply, Abandoned)
                | (Abandoned, Researching)
        )
    }
}

/// On-site and hybrid work need a location (**JP1**, **JPo4**).
fn requires_location(m: WorkMode) -> bool {
    m != WorkMode::Remote
}

/// Expected pay, in one currency (**JP2**, **R1**).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Compensation {
    /// Lowest and highest expected pay, same currency (**JP2**), `min <= max` (**R1**).
    pub range: Range<Money>,
    /// Hourly or yearly.
    pub period: JobCompensationType,
}

impl Compensation {
    /// Checks **JP2** (one currency) and **R1** (`min <= max`).
    pub fn new(min: Money, max: Money, period: JobCompensationType) -> DomainResult<Self> {
        if min.currency() != max.currency() {
            return Err(DomainError::rule("JP2", "min and max must use the same currency"));
        }
        Ok(Self { range: Range::new(min, max)?, period })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
/// One entry of a status history: the status and when it was entered (wall-clock time in the record's tz).
pub struct StatusEntry<St> {
    /// The status entered.
    pub status: St,
    /// When (user-supplied, so back-dating is possible; never in the future).
    pub on: DateTime,
}

/// Shared log checks: non-empty, starts with `first`, sorted, nothing in the future,
/// ends with `current`, each step allowed by `ok`.
#[allow(clippy::too_many_arguments)]
fn check_log<St: Copy + PartialEq + std::fmt::Debug>(
    c: &mut Checks,
    rule: &'static str,
    log: &[StatusEntry<St>],
    first: St,
    current: St,
    tz: &TzName,
    now: Timestamp,
    ok: impl Fn(St, St) -> bool,
) {
    let tz = tz.tz();
    c.require(log.first().is_some_and(|e| e.status == first), rule, || format!("status log must start with {first:?}"));
    c.require(log.last().is_some_and(|e| e.status == current), rule, || {
        "status log must end with the current status".into()
    });
    c.require(log.windows(2).all(|w| w[0].on <= w[1].on), rule, || "status log must be in date order".into());
    c.require(log.iter().all(|e| instant(e.on, &tz) <= now), rule, || "status dates can't be in the future".into());
    for w in log.windows(2) {
        c.require(ok(w[0].status, w[1].status), rule, || {
            format!("{:?} can't follow {:?} (no skipping)", w[1].status, w[0].status)
        });
    }
}

// ───────────────────────────── JobProspect ─────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// The stored record of a job the user is considering (before applying).
pub struct JobProspectData {
    /// Record header.
    pub meta: Meta,
    /// Role title.
    pub role_title: NonEmptyString,
    /// Company.
    pub company_name: NonEmptyString,
    /// Notes about the role.
    pub description: NonEmptyString,
    /// Current status; equals the last `status_log` entry (**JP4**).
    pub status: JobProspectStatus,
    /// Every status change in order, starting with Researching; each step allowed by the §4.1 table (**JP4**).
    pub status_log: Vec<StatusEntry<JobProspectStatus>>,
    /// Application deadline.
    pub apply_by: Option<DateTime>,
    /// Expected pay.
    pub estimated_compensation: Option<Compensation>,
    /// On-site, remote or hybrid.
    pub work_mode: WorkMode,
    /// When applications open; before `apply_by` (**JP5**); applying earlier is refused (**JP6**).
    pub available_from: Option<DateTime>,
    /// Workplace; required unless remote (**JP1**).
    pub location: Option<Ref<Location>>,
    /// Zone the user-entered date-times are in.
    pub tz: TzName,
    /// People involved (recruiter, referrer, …).
    pub contacts: Vec<Ref<Contact>>,
    /// Linked resources (job post, …).
    pub resources: Vec<Ref<Resource>>,
    /// Tags.
    pub tags: Vec<Ref<Tag>>,
}
impl_record!(JobProspectData, "JobProspect");

impl JobProspectData {
    /// Single-record rules: **JP1**, **JP2**, **JP4**, **JP5**, **TG2**, **L1**/**L2**.
    pub fn validate(&self, now: Timestamp) -> DomainResult<()> {
        let mut c = Checks::new();
        c.extend(self.meta.validate(now));
        c.require(!requires_location(self.work_mode) || self.location.is_some(), "JP1", || {
            "on-site and hybrid jobs need a location".into()
        });
        if let Some(comp) = &self.estimated_compensation {
            c.require(comp.range.min().currency() == comp.range.max().currency(), "JP2", || "one currency only".into());
        }
        if let (Some(a), Some(b)) = (self.available_from, self.apply_by) {
            c.require(a < b, "JP5", || "available-from must be before apply-by".into());
        }
        check_log(
            &mut c,
            "JP4",
            &self.status_log,
            JobProspectStatus::Researching,
            self.status,
            &self.tz,
            now,
            |p, n| n.may_follow(p),
        );
        c.extend(check_no_duplicate_refs("TG2", &self.contacts));
        c.extend(check_no_duplicate_refs("TG2", &self.resources));
        c.extend(check_no_duplicate_refs("TG2", &self.tags));
        c.finish()
    }
    /// When the prospect last became ReadyToApply (**JA2**).
    fn ready_since(&self) -> Option<DateTime> {
        self.status_log.iter().rev().find(|e| e.status == JobProspectStatus::ReadyToApply).map(|e| e.on)
    }
}

/// Typestate marker trait for [`JobProspect`].
pub trait ProspectState {
    /// The stored status this marker stands for.
    const STATUS: JobProspectStatus;
}
/// Researching | ReadyToApply: editable and abandonable.
pub trait PreApply: ProspectState {}

macro_rules! prospect_state {
    ($name:ident $(, $extra:ident)?) => {
        #[doc = concat!("Typestate marker: a prospect whose status is `", stringify!($name), "`.")]
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub struct $name;
        impl ProspectState for $name {
            const STATUS: JobProspectStatus = JobProspectStatus::$name;
        }
        $(impl $extra for $name {})?
    };
}
prospect_state!(Researching, PreApply);
prospect_state!(ReadyToApply, PreApply);
prospect_state!(Abandoned);
/// Typestate for a prospect with a Live application.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppliedProspect;
impl ProspectState for AppliedProspect {
    const STATUS: JobProspectStatus = JobProspectStatus::Applied;
}

#[derive(Debug, Clone, PartialEq)]
/// A job prospect in state `S`.
pub struct JobProspect<S: ProspectState> {
    data: JobProspectData,
    _s: PhantomData<S>,
}

/// Input for [`JobProspect::try_new`].
#[derive(Debug, Clone)]
pub struct NewJobProspect {
    /// Role title.
    pub role_title: NonEmptyString,
    /// Company.
    pub company_name: NonEmptyString,
    /// Notes.
    pub description: NonEmptyString,
    /// Application deadline.
    pub apply_by: Option<DateTime>,
    /// Expected pay.
    pub estimated_compensation: Option<Compensation>,
    /// Work mode.
    pub work_mode: WorkMode,
    /// When applications open.
    pub available_from: Option<DateTime>,
    /// Workplace (required unless remote).
    pub location: Option<Ref<Location>>,
    /// When research started (defaults to now in the UI).
    pub on: DateTime,
}

/// Fields changed by `try_update`.
#[derive(Debug, Clone)]
pub struct ProspectEdit {
    /// New role title.
    pub role_title: NonEmptyString,
    /// New company.
    pub company_name: NonEmptyString,
    /// New notes.
    pub description: NonEmptyString,
    /// New deadline.
    pub apply_by: Option<DateTime>,
    /// New expected pay.
    pub estimated_compensation: Option<Compensation>,
    /// New work mode.
    pub work_mode: WorkMode,
    /// New opening date.
    pub available_from: Option<DateTime>,
    /// New workplace.
    pub location: Option<Ref<Location>>,
}

impl<S: ProspectState> JobProspect<S> {
    /// Wraps a record whose status already matches `S` (no checks; callers guarantee it).
    fn wrap(data: JobProspectData) -> Self {
        Self { data, _s: PhantomData }
    }
    /// The underlying record.
    pub fn data(&self) -> &JobProspectData {
        &self.data
    }
    /// Unwraps the record (for saving).
    pub fn into_data(self) -> JobProspectData {
        self.data
    }
    /// Applies `f`, sets the status to `T`, bumps `updated_at` and re-validates; only on an Active record (**L3**, **L9**).
    fn edit<T: ProspectState>(
        self,
        clock: &dyn Clock,
        f: impl FnOnce(&mut JobProspectData) -> DomainResult<()>,
    ) -> DomainResult<JobProspect<T>> {
        self.data.meta.ensure_active()?;
        let mut d = self.data;
        f(&mut d)?;
        d.meta.touch(clock);
        d.validate(clock.now())?;
        Ok(JobProspect::wrap(d))
    }
    /// A status move to `T`: appends it to the status log, then validates the log (no skipped steps).
    fn go<T: ProspectState>(self, clock: &dyn Clock, on: DateTime) -> DomainResult<JobProspect<T>> {
        self.edit(clock, |d| {
            d.status = T::STATUS;
            d.status_log.push(StatusEntry { status: T::STATUS, on });
            Ok(())
        })
    }
    /// Replaces the contacts (**TG2**).
    pub fn set_contacts(self, clock: &dyn Clock, v: Vec<Ref<Contact>>) -> DomainResult<Self> {
        self.edit(clock, |d| {
            d.contacts = v;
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
    /// Replaces the tags (**TG2**).
    pub fn set_tags(self, clock: &dyn Clock, v: Vec<Ref<Tag>>) -> DomainResult<Self> {
        self.edit(clock, |d| {
            d.tags = v;
            Ok(())
        })
    }
}

impl JobProspect<Researching> {
    /// A new prospect in Researching; its log starts with that entry.
    pub fn try_new(clock: &dyn Clock, n: NewJobProspect) -> DomainResult<Self> {
        let d = JobProspectData {
            meta: Meta::new(clock),
            role_title: n.role_title,
            company_name: n.company_name,
            description: n.description,
            status: JobProspectStatus::Researching,
            status_log: vec![StatusEntry { status: JobProspectStatus::Researching, on: n.on }],
            apply_by: n.apply_by,
            estimated_compensation: n.estimated_compensation,
            work_mode: n.work_mode,
            available_from: n.available_from,
            location: n.location,
            tz: TzName::from_tz(&clock.tz()),
            contacts: vec![],
            resources: vec![],
            tags: vec![],
        };
        d.validate(clock.now())?;
        Ok(Self::wrap(d))
    }
    /// Researching → ReadyToApply.
    pub fn try_mark_ready(self, clock: &dyn Clock, on: DateTime) -> DomainResult<JobProspect<ReadyToApply>> {
        self.go(clock, on)
    }
}

impl<S: PreApply> JobProspect<S> {
    /// Edits the descriptive fields (only before applying).
    pub fn try_update(self, clock: &dyn Clock, e: ProspectEdit) -> DomainResult<Self> {
        self.edit(clock, |d| {
            d.role_title = e.role_title;
            d.company_name = e.company_name;
            d.description = e.description;
            d.apply_by = e.apply_by;
            d.estimated_compensation = e.estimated_compensation;
            d.work_mode = e.work_mode;
            d.available_from = e.available_from;
            d.location = e.location;
            Ok(())
        })
    }
    /// Researching/ReadyToApply → Abandoned.
    pub fn try_abandon(self, clock: &dyn Clock, on: DateTime) -> DomainResult<JobProspect<Abandoned>> {
        self.go(clock, on)
    }
}

impl JobProspect<ReadyToApply> {
    /// ReadyToApply → Researching.
    pub fn try_back_to_research(self, clock: &dyn Clock, on: DateTime) -> DomainResult<JobProspect<Researching>> {
        self.go(clock, on)
    }

    /// `apply()`: **JP6**, **JA2**. Returns the Applied prospect and the new application.
    pub fn try_apply(
        self,
        clock: &dyn Clock,
        application_form: Markdown,
        applied_at: DateTime,
    ) -> DomainResult<(JobProspect<AppliedProspect>, JobApplication<Applied>)> {
        if let Some(a) = self.data.available_from.filter(|a| *a > applied_at) {
            return Err(DomainError::rule("JP6", format!("applications open on {a}")));
        }
        if self.data.ready_since().is_none_or(|r| applied_at < r) {
            return Err(DomainError::rule("JA2", "can't apply before the prospect was ready"));
        }
        let pid = self.data.meta.id;
        let tz = self.data.tz.clone();
        let p = self.go::<AppliedProspect>(clock, applied_at)?;
        let d = JobApplicationData {
            meta: Meta::new(clock),
            job_prospect_id: Ref::new(pid),
            application_status: JobApplicationStatus::Applied,
            status_log: vec![StatusEntry { status: JobApplicationStatus::Applied, on: applied_at }],
            application_form,
            applied_at,
            last_feedback_date: None,
            response_required_by: None,
            tz,
            tags: vec![],
        };
        d.validate(clock)?;
        Ok((p, JobApplication::wrap(d)))
    }
}

impl JobProspect<AppliedProspect> {
    /// Automatic: the last Live application was trashed or purged (the store calls this).
    pub fn try_reopen(self, clock: &dyn Clock) -> DomainResult<JobProspect<ReadyToApply>> {
        let on = self.data.tz.tz().to_datetime(clock.now());
        self.go(clock, on)
    }
}

impl JobProspect<Abandoned> {
    /// Abandoned → Researching.
    pub fn try_revive(self, clock: &dyn Clock, on: DateTime) -> DomainResult<JobProspect<Researching>> {
        self.go(clock, on)
    }
}

impl JobProspect<ReadyToApply> {
    /// Automatic: a trashed application was restored (the store calls this; JA1/JP3).
    pub fn try_mark_applied_again(self, clock: &dyn Clock) -> DomainResult<JobProspect<AppliedProspect>> {
        let on = self.data.tz.tz().to_datetime(clock.now());
        self.go(clock, on)
    }
}

#[derive(Debug, Clone, PartialEq)]
/// A prospect loaded from storage, with its typestate recovered from `status`.
pub enum AnyJobProspect {
    /// Status Researching.
    Researching(JobProspect<Researching>),
    /// Status ReadyToApply.
    ReadyToApply(JobProspect<ReadyToApply>),
    /// Status Applied (has a Live application).
    Applied(JobProspect<AppliedProspect>),
    /// Status Abandoned.
    Abandoned(JobProspect<Abandoned>),
}

impl AnyJobProspect {
    /// Wraps stored data by status after re-checking **JP4** (the log ends with the status).
    pub fn from_data(d: JobProspectData) -> DomainResult<Self> {
        d.validate(Timestamp::MAX)?;
        Ok(match d.status {
            JobProspectStatus::Researching => Self::Researching(JobProspect::wrap(d)),
            JobProspectStatus::ReadyToApply => Self::ReadyToApply(JobProspect::wrap(d)),
            JobProspectStatus::Applied => Self::Applied(JobProspect::wrap(d)),
            JobProspectStatus::Abandoned => Self::Abandoned(JobProspect::wrap(d)),
        })
    }
    /// The underlying record, whatever the state.
    pub fn data(&self) -> &JobProspectData {
        match self {
            Self::Researching(x) => x.data(),
            Self::ReadyToApply(x) => x.data(),
            Self::Applied(x) => x.data(),
            Self::Abandoned(x) => x.data(),
        }
    }
}

// ───────────────────────────── JobApplication ─────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// The stored record of an application to a prospect. Created only by [`JobProspect::try_apply`].
pub struct JobApplicationData {
    /// Record header.
    pub meta: Meta,
    /// The prospect applied to (required ref). One open application per prospect (**JA1**, store).
    pub job_prospect_id: Ref<JobProspectData>,
    /// Current stage; equals the last `status_log` entry (**JA3**).
    pub application_status: JobApplicationStatus,
    /// Every stage in order, starting with Applied at `applied_at`; no skipped stages (**JA3**).
    pub status_log: Vec<StatusEntry<JobApplicationStatus>>,
    /// **JA7**: non-empty Markdown (questions as `##` headings + answers).
    pub application_form: Markdown,
    /// When the application was sent; not before the prospect became ready (**JA2**).
    pub applied_at: DateTime,
    /// Last time the company responded; between applying and today (**JA4**).
    pub last_feedback_date: Option<Date>,
    /// Deadline for the user's reply; only while Interviewing or Offer (**JA5**).
    pub response_required_by: Option<DateTime>,
    /// Copied from the prospect.
    pub tz: TzName,
    /// Tags.
    pub tags: Vec<Ref<Tag>>,
}
impl_record!(JobApplicationData, "JobApplication");

impl JobApplicationData {
    /// Single-record rules: **JA3**, **JA4**, **JA5**, **TG2**, **L1**/**L2**.
    pub fn validate(&self, clock: &dyn Clock) -> DomainResult<()> {
        let mut c = Checks::new();
        c.extend(self.meta.validate(clock.now()));
        c.require(self.status_log.first().is_some_and(|e| e.on == self.applied_at), "JA3", || {
            "the log must start at applied_at".into()
        });
        check_log(
            &mut c,
            "JA3",
            &self.status_log,
            JobApplicationStatus::Applied,
            self.application_status,
            &self.tz,
            clock.now(),
            |p, n| n.may_follow(p),
        );
        if let Some(d) = self.last_feedback_date {
            c.require(self.applied_at.date() <= d && d <= clock.today(), "JA4", || {
                "feedback date must be between applying and today".into()
            });
        }
        c.require(
            self.response_required_by.is_none()
                || matches!(self.application_status, JobApplicationStatus::Interviewing | JobApplicationStatus::Offer),
            "JA5",
            || "a response deadline only applies while interviewing or holding an offer".into(),
        );
        c.extend(check_no_duplicate_refs("TG2", &self.tags));
        c.finish()
    }
    /// The date of the Accepted entry, if any (**JPo2**).
    pub fn accepted_on(&self) -> Option<Date> {
        self.status_log.iter().find(|e| e.status == JobApplicationStatus::Accepted).map(|e| e.on.date())
    }
}

/// Typestate marker trait for [`JobApplication`].
pub trait ApplicationState {
    /// The stored status this marker stands for.
    const STATUS: JobApplicationStatus;
}
/// Applied | Screening | Interviewing | Offer.
pub trait OpenApplication: ApplicationState {}

macro_rules! app_state {
    ($name:ident $(, $extra:ident)?) => {
        #[doc = concat!("Typestate marker: an application at stage `", stringify!($name), "`.")]
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub struct $name;
        impl ApplicationState for $name {
            const STATUS: JobApplicationStatus = JobApplicationStatus::$name;
        }
        $(impl $extra for $name {})?
    };
}
app_state!(Applied, OpenApplication);
app_state!(Screening, OpenApplication);
app_state!(Interviewing, OpenApplication);
app_state!(Offer, OpenApplication);
app_state!(Accepted);
app_state!(Declined);
app_state!(Rejected);
app_state!(Withdrawn);

/// An application in state `S`. Illegal moves don't compile:
/// ```compile_fail
/// # use idazmahai_core::career::*;
/// fn skip(a: JobApplication<Applied>, c: &dyn idazmahai_core::time::Clock, on: jiff::civil::DateTime) {
///     let _ = a.try_to_interviewing(c, on); // must go through Screening (JA3)
/// }
/// ```
/// ```compile_fail
/// # use idazmahai_core::career::*;
/// fn reopen(a: JobApplication<Rejected>, c: &dyn idazmahai_core::time::Clock, on: jiff::civil::DateTime) {
///     let _ = a.try_withdraw(c, on); // terminal states never change
/// }
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct JobApplication<S: ApplicationState> {
    data: JobApplicationData,
    _s: PhantomData<S>,
}

impl<S: ApplicationState> JobApplication<S> {
    /// Wraps a record whose status already matches `S` (no checks; callers guarantee it).
    fn wrap(data: JobApplicationData) -> Self {
        Self { data, _s: PhantomData }
    }
    /// The underlying record.
    pub fn data(&self) -> &JobApplicationData {
        &self.data
    }
    /// Unwraps the record (for saving).
    pub fn into_data(self) -> JobApplicationData {
        self.data
    }
    /// Applies `f`, sets the status to `T`, bumps `updated_at` and re-validates; only on an Active record (**L3**, **L9**).
    fn edit<T: ApplicationState>(
        self,
        clock: &dyn Clock,
        f: impl FnOnce(&mut JobApplicationData) -> DomainResult<()>,
    ) -> DomainResult<JobApplication<T>> {
        self.data.meta.ensure_active()?;
        let mut d = self.data;
        f(&mut d)?;
        d.meta.touch(clock);
        d.validate(clock)?;
        Ok(JobApplication::wrap(d))
    }
    /// A status move to `T`: appends it to the status log, then validates the log (no skipped steps).
    fn go<T: ApplicationState>(
        self,
        clock: &dyn Clock,
        on: DateTime,
        respond_by: Option<DateTime>,
    ) -> DomainResult<JobApplication<T>> {
        self.edit(clock, |d| {
            d.application_status = T::STATUS;
            d.status_log.push(StatusEntry { status: T::STATUS, on });
            d.response_required_by = respond_by;
            Ok(())
        })
    }
    /// **JA7**: allowed in every status.
    pub fn try_update_application_form(self, clock: &dyn Clock, form: Markdown) -> DomainResult<Self> {
        self.edit(clock, |d| {
            d.application_form = form;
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

impl<S: OpenApplication> JobApplication<S> {
    /// Records the date of the latest response from the company (**JA4**).
    pub fn try_record_feedback(self, clock: &dyn Clock, on: Date) -> DomainResult<Self> {
        self.edit(clock, |d| {
            d.last_feedback_date = Some(on);
            Ok(())
        })
    }
    /// The company said no (from any open stage).
    pub fn try_reject(self, clock: &dyn Clock, on: DateTime) -> DomainResult<JobApplication<Rejected>> {
        self.go(clock, on, None)
    }
    /// The user pulled out (from any open stage).
    pub fn try_withdraw(self, clock: &dyn Clock, on: DateTime) -> DomainResult<JobApplication<Withdrawn>> {
        self.go(clock, on, None)
    }
}

impl JobApplication<Applied> {
    /// Applied → Screening.
    pub fn try_to_screening(self, clock: &dyn Clock, on: DateTime) -> DomainResult<JobApplication<Screening>> {
        self.go(clock, on, None)
    }
}
impl JobApplication<Screening> {
    /// Screening → Interviewing.
    pub fn try_to_interviewing(self, clock: &dyn Clock, on: DateTime) -> DomainResult<JobApplication<Interviewing>> {
        self.go(clock, on, None)
    }
}
impl JobApplication<Interviewing> {
    /// Interviewing → Offer, optionally with a reply deadline (**JA5**).
    pub fn try_receive_offer(
        self,
        clock: &dyn Clock,
        on: DateTime,
        respond_by: Option<DateTime>,
    ) -> DomainResult<JobApplication<Offer>> {
        self.go(clock, on, respond_by)
    }
}

/// Input for [`JobApplication::try_accept`].
#[derive(Debug, Clone)]
pub struct NewJobPosition {
    /// Job title.
    pub title: NonEmptyString,
    /// First day; not before the acceptance date (**JPo2**).
    pub start: Date,
    /// Last day, if known; after `start` (**JPo2**).
    pub end: Option<Date>,
    /// Pay per `pay_period`; positive (**JPo3**).
    pub compensation: Money,
    /// Hourly or yearly.
    pub pay_period: JobCompensationType,
    /// Hours per week, in (0, 168] (**JPo3**).
    pub weekly_hours: Decimal,
    /// Work mode.
    pub work_mode: WorkMode,
    /// Workplace; required unless remote (**JPo4**).
    pub location: Option<Ref<Location>>,
}

impl JobApplication<Offer> {
    /// `accept()`: the only way to create a [`JobPosition`] (**JPo1**, **JPo2**).
    pub fn try_accept(
        self,
        clock: &dyn Clock,
        on: DateTime,
        n: NewJobPosition,
    ) -> DomainResult<(JobApplication<Accepted>, JobPosition)> {
        if n.start < on.date() {
            return Err(DomainError::rule("JPo2", "a job can't start before the offer was accepted"));
        }
        let app = self.go::<Accepted>(clock, on, None)?;
        let p = JobPosition {
            meta: Meta::new(clock),
            job_application_id: Ref::new(app.data.meta.id),
            title: n.title,
            start: n.start,
            end: n.end,
            compensation: n.compensation,
            pay_period: n.pay_period,
            weekly_hours: n.weekly_hours,
            work_mode: n.work_mode,
            location: n.location,
            resources: vec![],
            contacts: vec![],
            tags: vec![],
        };
        p.validate(clock)?;
        Ok((app, p))
    }
    /// Offer → Declined.
    pub fn try_decline(self, clock: &dyn Clock, on: DateTime) -> DomainResult<JobApplication<Declined>> {
        self.go(clock, on, None)
    }
}

#[derive(Debug, Clone, PartialEq)]
/// An application loaded from storage, with its typestate recovered from `application_status`.
pub enum AnyJobApplication {
    /// Stage Applied.
    Applied(JobApplication<Applied>),
    /// Stage Screening.
    Screening(JobApplication<Screening>),
    /// Stage Interviewing.
    Interviewing(JobApplication<Interviewing>),
    /// Stage Offer.
    Offer(JobApplication<Offer>),
    /// Stage Accepted.
    Accepted(JobApplication<Accepted>),
    /// Stage Declined.
    Declined(JobApplication<Declined>),
    /// Stage Rejected.
    Rejected(JobApplication<Rejected>),
    /// Stage Withdrawn.
    Withdrawn(JobApplication<Withdrawn>),
}

impl AnyJobApplication {
    /// Wraps stored data by status after re-checking that the stage log ends with it (**JA3**)
    /// and **JA5**.
    pub fn from_data(d: JobApplicationData) -> DomainResult<Self> {
        use JobApplicationStatus as S;
        let mut c = Checks::new();
        c.require(d.status_log.last().is_some_and(|e| e.status == d.application_status), "JA3", || {
            "the stage log must end with the current stage".into()
        });
        c.require(
            d.response_required_by.is_none() || matches!(d.application_status, S::Interviewing | S::Offer),
            "JA5",
            || "a response deadline only applies while interviewing or holding an offer".into(),
        );
        c.finish()?;
        Ok(match d.application_status {
            S::Applied => Self::Applied(JobApplication::wrap(d)),
            S::Screening => Self::Screening(JobApplication::wrap(d)),
            S::Interviewing => Self::Interviewing(JobApplication::wrap(d)),
            S::Offer => Self::Offer(JobApplication::wrap(d)),
            S::Accepted => Self::Accepted(JobApplication::wrap(d)),
            S::Declined => Self::Declined(JobApplication::wrap(d)),
            S::Rejected => Self::Rejected(JobApplication::wrap(d)),
            S::Withdrawn => Self::Withdrawn(JobApplication::wrap(d)),
        })
    }
    /// The underlying record, whatever the state.
    pub fn data(&self) -> &JobApplicationData {
        match self {
            Self::Applied(x) => x.data(),
            Self::Screening(x) => x.data(),
            Self::Interviewing(x) => x.data(),
            Self::Offer(x) => x.data(),
            Self::Accepted(x) => x.data(),
            Self::Declined(x) => x.data(),
            Self::Rejected(x) => x.data(),
            Self::Withdrawn(x) => x.data(),
        }
    }
}

// ───────────────────────────── JobPosition ─────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Where a job is relative to today.
pub enum PositionPhase {
    /// `today < start`.
    Upcoming,
    /// Started and not ended.
    Current,
    /// `end <= today`.
    Ended,
}

/// Created only by [`JobApplication::try_accept`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobPosition {
    /// Record header.
    pub meta: Meta,
    /// The accepted application (required ref; one position per application, **JPo1**).
    pub job_application_id: Ref<JobApplicationData>,
    /// Job title.
    pub title: NonEmptyString,
    /// First day.
    pub start: Date,
    /// Last day, if ended or known; after `start` (**JPo2**).
    pub end: Option<Date>,
    /// Pay per `pay_period`; positive (**JPo3**).
    pub compensation: Money,
    /// Hourly or yearly.
    pub pay_period: JobCompensationType,
    /// Hours per week, in (0, 168] (**JPo3**).
    pub weekly_hours: Decimal,
    /// Work mode.
    pub work_mode: WorkMode,
    /// Workplace; required unless remote (**JPo4**).
    pub location: Option<Ref<Location>>,
    /// Linked resources.
    pub resources: Vec<Ref<Resource>>,
    /// People (manager, colleagues).
    pub contacts: Vec<Ref<Contact>>,
    /// Tags.
    pub tags: Vec<Ref<Tag>>,
}
impl_record!(JobPosition, "JobPosition");

impl JobPosition {
    /// JPo2 (end part), JPo3, JPo4. The start-vs-acceptance part of JPo2 is checked at accept
    /// and by the store.
    pub fn validate(&self, clock: &dyn Clock) -> DomainResult<()> {
        let mut c = Checks::new();
        c.extend(self.meta.validate(clock.now()));
        c.require(self.end.is_none_or(|e| self.start < e), "JPo2", || "end must be after start".into());
        c.require(self.weekly_hours > Decimal::ZERO && self.weekly_hours <= Decimal::from(168), "JPo3", || {
            "weekly hours must be in (0, 168]".into()
        });
        c.require(self.compensation.amount() > Decimal::ZERO, "JPo3", || "compensation must be positive".into());
        c.require(!requires_location(self.work_mode) || self.location.is_some(), "JPo4", || {
            "on-site and hybrid jobs need a location".into()
        });
        c.extend(check_no_duplicate_refs("TG2", &self.resources));
        c.extend(check_no_duplicate_refs("TG2", &self.contacts));
        c.extend(check_no_duplicate_refs("TG2", &self.tags));
        c.finish()
    }
    /// Upcoming / current / ended relative to the clock's today.
    pub fn phase(&self, clock: &dyn Clock) -> PositionPhase {
        let today = clock.today();
        if today < self.start {
            PositionPhase::Upcoming
        } else if self.end.is_some_and(|e| e <= today) {
            PositionPhase::Ended
        } else {
            PositionPhase::Current
        }
    }
    /// Applies `f`, then bumps `updated_at` and re-validates; only on an Active record (**L3**, **L9**).
    fn edit(self, clock: &dyn Clock, f: impl FnOnce(&mut Self) -> DomainResult<()>) -> DomainResult<Self> {
        edit_record(self, clock, Self::validate, f)
    }
    #[allow(clippy::too_many_arguments)]
    /// Changes title, pay, hours, work mode and location.
    pub fn try_update(
        self,
        clock: &dyn Clock,
        title: NonEmptyString,
        compensation: Money,
        pay_period: JobCompensationType,
        weekly_hours: Decimal,
        work_mode: WorkMode,
        location: Option<Ref<Location>>,
    ) -> DomainResult<Self> {
        self.edit(clock, |v| {
            v.title = title;
            v.compensation = compensation;
            v.pay_period = pay_period;
            v.weekly_hours = weekly_hours;
            v.work_mode = work_mode;
            v.location = location;
            Ok(())
        })
    }
    /// Sets the end date. `WrongState` if one is already set (use [`JobPosition::try_clear_end`] first).
    pub fn try_end(self, clock: &dyn Clock, on: Date) -> DomainResult<Self> {
        if self.end.is_some() {
            return Err(DomainError::wrong_state("Ended", "end"));
        }
        self.edit(clock, |v| {
            v.end = Some(on);
            Ok(())
        })
    }
    /// Removes the end date.
    pub fn try_clear_end(self, clock: &dyn Clock) -> DomainResult<Self> {
        self.edit(clock, |v| {
            v.end = None;
            Ok(())
        })
    }
    /// Replaces the contacts (**TG2**).
    pub fn set_contacts(self, clock: &dyn Clock, v: Vec<Ref<Contact>>) -> DomainResult<Self> {
        self.edit(clock, |p| {
            p.contacts = v;
            Ok(())
        })
    }
    /// Replaces the resources (**TG2**).
    pub fn set_resources(self, clock: &dyn Clock, v: Vec<Ref<Resource>>) -> DomainResult<Self> {
        self.edit(clock, |p| {
            p.resources = v;
            Ok(())
        })
    }
    /// Replaces the tags (**TG2**).
    pub fn set_tags(self, clock: &dyn Clock, v: Vec<Ref<Tag>>) -> DomainResult<Self> {
        self.edit(clock, |p| {
            p.tags = v;
            Ok(())
        })
    }
}
