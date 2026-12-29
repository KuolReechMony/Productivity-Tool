//! The weekly schedule of a course in its form: up to [`SLOTS`] kinds of session, each on its days
//! and times, every week or every other one, or once. A repeating one is a series, whose sessions
//! are all stored up to the last day of the course.

use idazmahai_core::college::{Course, CourseSession, NewCourseSession, Scheduled, SessionKind};
use idazmahai_core::primitives::Location;
use idazmahai_core::recurrence::{
    Day, NewSeries, Offsets, Repeat, RepeatFrom, Series, SeriesEnd, SeriesTarget, SessionTemplate,
};
use idazmahai_core::time::{Clock, Date, Span, SpanVal, Time};
use idazmahai_core::{Id, Ref};
use idazmahai_store::{StoreResult, WriteTx};

use super::common::key;
use crate::form::{Creates, Field, Form, Kind, Opt, Vals};

/// How many kinds of session a course can have.
pub const SLOTS: usize = 8;
/// The fields of one of them.
pub const PER: usize = 8;

/// What kind of session; empty while the slot isn't used.
pub const KIND: usize = 0;
/// Every week, every other week, or once.
pub const REPEATS: usize = 1;
/// The weekdays.
pub const DAYS: usize = 2;
/// The date of one that happens once.
pub const DATE: usize = 3;
/// When it starts.
pub const FROM: usize = 4;
/// When it ends.
pub const TO: usize = 5;
/// Where it is, if not where the course usually is.
pub const PLACE: usize = 6;
/// The first day of one that is held every other week, which says which weeks those are.
pub const FIRST: usize = 7;

const LABELS: [&str; SLOTS] =
    ["Session", "Session 2", "Session 3", "Session 4", "Session 5", "Session 6", "Session 7", "Session 8"];
const ONCE: &str = "once";
/// Instances are made at least this many days ahead.
const AHEAD: i32 = 92;

/// How far ahead to make instances so that all of them are there up to `end`.
pub fn horizon(c: &dyn Clock, end: Date) -> SpanVal {
    SpanVal(Span::new().days((end - c.today()).get_days().max(AHEAD)))
}

/// `Every week`, `Every 2 weeks`, `Every month`.
pub fn how_often(p: &Repeat) -> String {
    let every = |n: u16, unit: &str| if n == 1 { format!("Every {unit}") } else { format!("Every {n} {unit}s") };
    match p {
        Repeat::EveryNDays { n } => every(*n, "day"),
        Repeat::Weekly { every_n_weeks, .. } => every(*every_n_weeks, "week"),
        Repeat::MonthlyOnDay { every_n_months, .. } | Repeat::MonthlyOnWeekday { every_n_months, .. } => {
            every(*every_n_months, "month")
        }
        Repeat::Yearly { .. } => "Every year".into(),
        Repeat::Weekdays => "Every weekday".into(),
    }
}

/// What a session series is, for a course's details: its kind, and `Mon, Wed 10:00–11:30`.
pub fn describe(s: &Series) -> Option<(SessionKind, String)> {
    let t: SessionTemplate = serde_json::from_value(s.template.clone()).ok()?;
    let from = s.anchor.time();
    let to = s.offsets.duration.map_or(from, |d| from.wrapping_add(d.0));
    let days = match &s.pattern {
        Repeat::Weekly { days, .. } => day_names(days),
        p => how_often(p),
    };
    let rare = match &s.pattern {
        Repeat::Weekly { every_n_weeks: 2.., .. } => format!(", {}", how_often(&s.pattern).to_lowercase()),
        _ => String::new(),
    };
    Some((t.kind, format!("{days} {}–{}{rare}", hm(from), hm(to))))
}

/// Where a session series comes in a schedule: by kind, then by its first weekday and time.
pub fn place(s: &Series) -> (Option<usize>, Option<usize>, Time) {
    let kind = describe(s).and_then(|(k, _)| SessionKind::ALL.iter().position(|x| *x == k));
    let day = match &s.pattern {
        Repeat::Weekly { days, .. } => Day::ALL.iter().position(|d| days.contains(d)),
        _ => None,
    };
    (kind, day, s.anchor.time())
}

fn hm(t: Time) -> String {
    t.strftime("%H:%M").to_string()
}

fn sorted(days: &[Day]) -> Vec<Day> {
    Day::ALL.iter().filter(|d| days.contains(d)).copied().collect()
}

/// The weekdays to choose from.
pub fn day_opts() -> Vec<Opt> {
    [
        (Day::Mon, "Monday"),
        (Day::Tue, "Tuesday"),
        (Day::Wed, "Wednesday"),
        (Day::Thu, "Thursday"),
        (Day::Fri, "Friday"),
        (Day::Sat, "Saturday"),
        (Day::Sun, "Sunday"),
    ]
    .map(|(d, l)| Opt::new(d.as_str(), l))
    .to_vec()
}

/// `Mon, Wed`.
pub fn day_names(days: &[Day]) -> String {
    sorted(days).iter().map(|d| d.as_str()).collect::<Vec<_>>().join(", ")
}

/// Adds the fields, the first at `at`; `now` are the series the course has.
pub fn fields(mut f: Form, at: usize, now: &[Series], places: &[Opt]) -> Form {
    debug_assert_eq!(f.fields.len(), at);
    let repeats = [("1", "Every week"), ("2", "Every 2 weeks"), (ONCE, "Once")].map(|(k, l)| Opt::new(k, l));
    for (n, label) in LABELS.into_iter().enumerate() {
        let s = now.get(n);
        let t = s.and_then(|s| serde_json::from_value::<SessionTemplate>(s.template.clone()).ok());
        let (weeks, on) = match s.map(|s| &s.pattern) {
            Some(Repeat::Weekly { every_n_weeks, days }) => {
                (*every_n_weeks, Some(sorted(days).iter().map(|d| d.as_str()).collect::<Vec<_>>().join(",")))
            }
            _ => (1, None),
        };
        let from = s.map(|s| s.anchor.time());
        let to = s.zip(from).map(|(s, a)| s.offsets.duration.map_or(a, |d| a.wrapping_add(d.0)));
        let first = s.filter(|_| weeks > 1).map(|s| s.anchor_date().to_string());
        f = f
            .field(
                Field::new(label, Kind::Choice)
                    .opts(Opt::enums(SessionKind::ALL))
                    .saved(t.as_ref().map(|t| t.kind.as_str())),
            )
            .field(
                Field::new("Repeats", Kind::Choice)
                    .thirds(1)
                    .req()
                    .opts(repeats.to_vec())
                    .saved(Some(weeks.to_string())),
            )
            .field(Field::new("Days", Kind::Multi).req().opts(day_opts()).saved(on))
            .field(Field::new("Date", Kind::Date).req())
            .field(Field::new("From", Kind::Time).req().saved(from.map(hm)))
            .field(Field::new("To", Kind::Time).req().saved(to.map(hm)))
            .field(
                Field::new("Place, if another", Kind::Choice)
                    .opts(places.to_vec())
                    .creates(Creates::Location)
                    .saved(t.as_ref().and_then(|t| key(&t.location))),
            )
            .field(Field::new("First one on", Kind::Date).thirds(3).saved(first));
        let b = at + n * PER;
        // One free slot after the last used one.
        f = f.show_if(b + KIND, move |p| n == 0 || p.choice(b + KIND).is_some() || p.choice(b - PER + KIND).is_some());
        for i in REPEATS..PER {
            f = f.show_if(b + i, move |p| {
                let how = p.choice(b + REPEATS);
                p.choice(b + KIND).is_some()
                    && match i {
                        DAYS => how != Some(ONCE),
                        DATE => how == Some(ONCE),
                        FIRST => how == Some("2"),
                        _ => true,
                    }
            });
        }
    }
    f
}

/// When a slot's sessions are.
#[derive(Clone)]
enum When {
    Once(Date),
    Every { weeks: u16, days: Vec<Day>, first: Option<Date> },
}

/// A slot that is filled in.
#[derive(Clone)]
struct Slot {
    kind: SessionKind,
    when: When,
    from: Time,
    to: Time,
    place: Option<Ref<Location>>,
}

/// What the form says: for each slot, what is in it, and whether that was changed.
pub struct Slots(Vec<(Option<Slot>, bool)>);

/// Reads the fields and reports what is missing or wrong in them.
pub fn read(v: &mut Vals<'_>, at: usize) -> Slots {
    Slots(
        (0..SLOTS)
            .map(|n| {
                let b = at + n * PER;
                let changed = (0..PER).any(|i| v.changed(b + i));
                if v.raw(b + KIND).is_none() {
                    return (None, v.changed(b + KIND));
                }
                (slot(v, b), changed)
            })
            .collect(),
    )
}

fn slot(v: &mut Vals<'_>, b: usize) -> Option<Slot> {
    let kind = v.choice_as(b + KIND, SessionKind::parse);
    let when = match v.choice(b + REPEATS) {
        Some(ONCE) => v.date(b + DATE).map(When::Once),
        Some(n) => {
            let picked = v.raw(b + DAYS).unwrap_or_default();
            let days: Vec<Day> = picked.split(',').filter_map(|d| Day::parse(d.trim()).ok()).collect();
            let first = v.raw(b + FIRST).and_then(|_| v.date(b + FIRST));
            if !days.is_empty() && first.is_some_and(|d| !days.contains(&Day::of(d))) {
                v.problem(Some(b + FIRST), "must be on one of the days above");
            }
            (!days.is_empty()).then(|| When::Every { weeks: n.parse().unwrap_or(1), days, first })
        }
        None => None,
    };
    let (from, to) = (v.time(b + FROM), v.time(b + TO));
    if from.zip(to).is_some_and(|(a, z)| z <= a) {
        v.problem(Some(b + TO), "must be after it starts");
    }
    let place = v.raw(b + PLACE).and_then(|_| v.id(b + PLACE)).map(Ref::new);
    Some(Slot { kind: kind?, when: when?, from: from?, to: to?, place })
}

/// What a slot becomes.
enum New {
    Session(Box<CourseSession<Scheduled>>),
    Series(Box<Series>),
}

/// What saving does to the sessions.
pub struct Plan {
    /// The day from which they change; those before it stay as they are.
    from: Date,
    /// The dates of the course, if they change.
    dates: Option<(Date, Date)>,
    steps: Vec<(Option<Id>, Option<New>)>,
}

impl Plan {
    /// Whether there is nothing to do.
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty() && self.dates.is_none()
    }
    /// Before the course is saved: takes away the sessions its new dates leave out.
    pub async fn before(&self, tx: &mut WriteTx<'_>, course: Id) -> StoreResult<()> {
        match self.dates {
            Some((start, end)) => tx.clear_sessions_outside(course, start, end).await,
            None => Ok(()),
        }
    }
    /// After the course is saved: makes and changes the sessions.
    pub async fn after(&self, tx: &mut WriteTx<'_>) -> StoreResult<()> {
        for (old, new) in &self.steps {
            let series = match new {
                Some(New::Series(s)) => Some(&**s),
                _ => None,
            };
            match (old, series) {
                (Some(id), s) => tx.change_series(*id, self.from, s).await?,
                (None, Some(s)) => drop(tx.create_series(s).await?),
                (None, None) => {}
            }
            if let Some(New::Session(s)) = new {
                tx.create_session(s).await?;
            }
        }
        Ok(())
    }
}

/// Works out what the slots change for `course`, the course as it will be; `was` is the saved
/// one. Problems go to the fields.
pub fn plan(
    v: &mut Vals<'_>,
    at: usize,
    slots: &Slots,
    now: &[Series],
    course: &Course,
    was: Option<&Course>,
) -> Option<Plan> {
    let c = v.clock;
    let from = c.today().max(course.start);
    let over = from > course.end;
    let moved = was.is_some_and(|w| (w.start, w.end) != (course.start, course.end));
    let elsewhere = was.is_some_and(|w| w.location != course.location);
    let mut steps = vec![];
    let mut late = false;
    for (n, (slot, changed)) in slots.0.iter().enumerate() {
        let (b, old) = (at + n * PER, now.get(n));
        let follows =
            old.is_some() && !over && (moved || (elsewhere && slot.as_ref().is_some_and(|s| s.place.is_none())));
        if !changed && !follows {
            continue;
        }
        let new = match slot {
            None => None,
            Some(s) => match &s.when {
                When::Once(d) => {
                    let n = NewCourseSession {
                        kind: s.kind,
                        title: None,
                        start: d.to_datetime(s.from),
                        end: d.to_datetime(s.to),
                        location: s.place,
                    };
                    Some(New::Session(Box::new(v.at(b + DATE, CourseSession::try_new(c, course, n))?)))
                }
                When::Every { .. } if over => {
                    v.problem(Some(b + DAYS), "the course is over; add a single session in Sessions instead");
                    return None;
                }
                When::Every { weeks, days, first } => {
                    let pattern = Repeat::Weekly { every_n_weeks: *weeks, days: days.clone() };
                    let weekly = Repeat::Weekly { every_n_weeks: 1, days: days.clone() };
                    let day_before = |d: Date| d.yesterday().unwrap_or(d);
                    // The weeks count from the first one, which may be before today.
                    let start = first
                        .filter(|_| *weeks > 1)
                        .or_else(|| weekly.next_after(day_before(course.start), course.start));
                    let day = start.and_then(|s| pattern.next_after(day_before(from), s)).filter(|d| *d <= course.end);
                    match day {
                        Some(d) => {
                            late |= *changed && old.is_none() && course.start < from;
                            let s = v.at(b + DAYS, series(c, course, s, pattern, d))?;
                            Some(New::Series(Box::new(s)))
                        }
                        None if !changed => None,
                        None => {
                            v.problem(Some(b + DAYS), format!("none of these is from {from} to {}", course.end));
                            return None;
                        }
                    }
                }
            },
        };
        if old.is_some() || new.is_some() {
            steps.push((old.map(|o| o.meta.id), new));
        }
    }
    if late {
        v.warnings.push("the course has begun, so sessions are added from today on".into());
    }
    Some(Plan { from, dates: moved.then_some((course.start, course.end)), steps })
}

fn series(
    c: &dyn Clock,
    course: &Course,
    s: &Slot,
    pattern: Repeat,
    first: Date,
) -> idazmahai_core::DomainResult<Series> {
    let t = SessionTemplate { kind: s.kind, title: None, location: s.place };
    let minutes = first.to_datetime(s.to).duration_since(first.to_datetime(s.from)).as_mins();
    Series::try_new(
        c,
        NewSeries {
            target: SeriesTarget::CourseSession,
            parent_id: Some(course.meta.id),
            template: serde_json::to_value(t).expect("plain data"),
            offsets: Offsets { duration: Some(SpanVal(Span::new().minutes(minutes))), ..Offsets::default() },
            pattern,
            anchor: first.to_datetime(s.from),
            end: SeriesEnd::Until(course.end),
            mode: RepeatFrom::Schedule,
            horizon: Some(horizon(c, course.end)),
        },
    )
}
