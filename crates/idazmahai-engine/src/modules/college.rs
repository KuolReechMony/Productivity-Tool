//! School / College: Courses · Sessions (attendance) · Assignments (submitting, grading,
//! extensions, a linked task) · Requirements.

use std::collections::HashMap;

use idazmahai_core::college::{
    AnyAssignment, AnyCourseRequirement, AnyCourseSession, Assignment, AssignmentData, AssignmentPhase,
    AssignmentStatus, Course, CoursePhase, CourseRequirement, CourseRequirementData, CourseSession, CourseSessionData,
    NewAssignment, NewCourseSession, RequirementKind, RequirementStatus, SessionKind, SessionStatus,
};
use idazmahai_core::inventory::Asset;
use idazmahai_core::recurrence::{
    AssignmentTemplate, Day, NewSeries, Offsets, Repeat, RepeatFrom, Series, SeriesEnd, SeriesLink, SeriesTarget,
};
use idazmahai_core::settings::Module;
use idazmahai_core::tasks::TaskData;
use idazmahai_core::time::{Clock, Date, DateTime, Span, SpanVal};
use idazmahai_core::types::Percent;
use idazmahai_core::{DomainError, DomainResult, Id, Ref};
use idazmahai_store::StoreResult;
use rust_decimal::Decimal;

use super::common::*;
use super::schedule;
use crate::action::Action;
use crate::form::{Creates, END_OF_DAY, Field, Form, Kind, Opt, Out, START_OF_DAY, Vals, plain, save, split_camel};
use crate::input::fmt_span;
use crate::limits::{At, Limits};
use crate::options::{Allowed, Choice};
use crate::save_steps;
use crate::screen::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Which {
    Courses,
    Sessions,
    Assignments,
    Requirements,
}

/// One School sub-view.
pub struct School(Which);

/// The School sub-views.
pub fn views() -> Vec<Box<dyn View>> {
    [Which::Courses, Which::Sessions, Which::Assignments, Which::Requirements]
        .into_iter()
        .map(|w| Box::new(School(w)) as Box<dyn View>)
        .collect()
}

/// The course form's field for what kind the first session of the schedule is
/// ([`schedule::PER`] fields each).
pub const SCHEDULE: usize = 6;
/// The course form's field for the syllabus.
pub const SYLLABUS: usize = SCHEDULE + schedule::SLOTS * schedule::PER;
/// The course form's field for the instructors.
pub const INSTRUCTORS: usize = SYLLABUS + 1;
/// The course form's field for the tags.
pub const COURSE_TAGS: usize = SYLLABUS + 2;
/// The course form's field for the links.
pub const COURSE_LINKS: usize = SYLLABUS + 3;

/// The assignment form's field for how often it repeats.
pub const REPEATS: usize = 6;
/// The assignment form's field for the last due date.
pub const UNTIL: usize = 7;
/// The assignment form's field for numbering the titles.
pub const NUMBER: usize = 8;
/// The assignment form's field for changing the later ones as well.
pub const SCOPE: usize = 9;
/// The assignment form's field for the tags.
pub const TAGS: usize = 10;
/// The assignment form's field for the links.
pub const LINKS: usize = 11;
/// The line of an assignment or session that repeats.
const REPEATING: &str = "Repeats";
const ONCE: &str = "once";
const THIS: &str = "this";

/// Key of the option for the current term.
const TERM: &str = "term";

/// School's own options.
pub fn options() -> Vec<Choice> {
    vec![Choice::new(
        TERM,
        "Current term",
        "Filled in for a new course. Its courses come first when you choose one, for an assignment for example.",
        Allowed::Typed(Kind::Text),
    )]
}

/// The term set as the current one.
fn current_term<'a>(cx: &Ctx<'a>) -> Option<&'a str> {
    cx.options.get(Module::College, TERM).map(str::trim).filter(|t| !t.is_empty())
}

fn courses(cx: &Ctx<'_>) -> StoreResult<HashMap<Id, Course>> {
    Ok(all::<Course>(cx, true)?.into_iter().map(|c| (c.meta.id, c)).collect())
}
fn course_opts(cx: &Ctx<'_>) -> StoreResult<Vec<Opt>> {
    let mut v = opts::<Course>(cx, |c| format!("{} {} ({})", c.code.as_str(), c.title.as_str(), c.term.as_str()))?;
    if let Some(t) = current_term(cx) {
        let now: Vec<String> = all::<Course>(cx, false)?
            .iter()
            .filter(|c| c.term.as_str().eq_ignore_ascii_case(t))
            .map(|c| c.meta.id.to_string())
            .collect();
        v.sort_by_key(|o| !now.contains(&o.key));
    }
    Ok(v)
}
fn code(cs: &HashMap<Id, Course>, id: Id) -> String {
    cs.get(&id).map(|c| c.code.as_str().to_string()).unwrap_or_default()
}

/// `CS 412 · Distributed Systems`.
fn course_name(cs: &HashMap<Id, Course>, id: Id) -> String {
    cs.get(&id).map(|c| format!("{} · {}", c.code.as_str(), c.title.as_str())).unwrap_or_default()
}

/// Days before a due date from which it is shown as close.
const SOON: i32 = 7;

/// How a course is going: the average grade so far, and the sessions attended of those held.
fn progress(work: &[&AssignmentData], sessions: &[&CourseSessionData], c: &dyn Clock) -> Option<Detail> {
    let grades: Vec<Decimal> = work.iter().filter_map(|a| a.grade.map(|g| g.value())).collect();
    let held = |s: &&&CourseSessionData| s.attended || s.missed(c);
    let (went, held) = (sessions.iter().filter(|s| s.attended).count(), sessions.iter().filter(held).count());
    let attended = (held > 0).then(|| format!("{went} of {held} sessions attended"));
    if grades.is_empty() && attended.is_none() {
        return None;
    }
    let mean = (!grades.is_empty())
        .then(|| (grades.iter().sum::<Decimal>() / Decimal::from(grades.len())).round_dp(1).normalize());
    Some(Detail::Big {
        value: mean.map_or("—".into(), |m| m.to_string()),
        unit: if mean.is_some() { "%" } else { "" },
        icon: None,
        side: [Some(if mean.is_some() { "average grade" } else { "no grades yet" }.into()), attended]
            .into_iter()
            .flatten()
            .collect(),
        tone: Tone::Fg,
    })
}

/// How the series of `link` repeats, if there is one.
fn repeats(link: Option<SeriesLink>, all: &HashMap<Id, Series>) -> Option<Detail> {
    let link = link?;
    let s = all.get(&link.series_id.id).filter(|s| running(s))?;
    let own = if link.detached { ", this one changed" } else { "" };
    Some(kv(REPEATING, format!("{}{own}", schedule::how_often(&s.pattern))))
}

fn course_item(
    co: &Course,
    (work, met): (Vec<Linked>, Vec<Linked>),
    going: Option<Detail>,
    weekly: &[&Series],
    n: &Names,
    c: &dyn Clock,
) -> Item {
    let phase = co.phase(c);
    let name = match phase {
        CoursePhase::Running => "Active",
        CoursePhase::Upcoming => "Upcoming",
        CoursePhase::Finished => "Completed",
    };
    let tone = match phase {
        CoursePhase::Running => Tone::Accent,
        CoursePhase::Upcoming => Tone::Fg,
        CoursePhase::Finished => Tone::Ok,
    };
    let mut d = vec![Detail::Heading(co.title.as_str().into()), Detail::Text(co.code.as_str().into()), Detail::Gap];
    d.push(Detail::Kv("Status".into(), name.into(), tone));
    if let Some(x) = going {
        d.extend([x, Detail::Gap]);
    }
    d.push(kv("Term", co.term.as_str()));
    d.push(kv("Start", co.start.to_string()));
    d.push(kv("End", co.end.to_string()));
    let weekly: Vec<_> = weekly.iter().filter_map(|s| schedule::describe(s)).collect();
    if !weekly.is_empty() {
        d.push(Detail::Heading("Schedule".into()));
        d.extend(weekly.into_iter().map(|(k, when)| kv(&split_camel(k.as_str()), when)));
        d.push(Detail::Gap);
    }
    d.push(n.attached("Instructors", &co.instructors));
    d.push(Detail::Attached("Sessions", met));
    d.push(Detail::Attached("Assignments", work));
    d.push(n.attached("Location", co.location.as_slice()));
    d.extend(ref_details(n, &co.tags, &co.resources));
    if let Some(s) = &co.syllabus {
        d.push(Detail::Gap);
        d.push(Detail::Heading("Syllabus".into()));
        d.push(Detail::Markdown(s.as_str().into()));
    }
    Item {
        id: co.meta.id,
        record: "Course",
        glyph: ("Δ", tone),
        cells: vec![
            Cell::text(co.code.as_str()),
            Cell::text(co.title.as_str()),
            Cell::text(co.term.as_str()).dim(),
            Cell::keyed(format!("{} – {}", co.start, co.end), date_key(co.start)).dim(),
            Cell::text(name).tone(tone),
            Cell::text(n.opt(&co.location)).dim(),
            Cell::text(n.list(&co.instructors)).dim(),
            Cell::text(n.list(&co.tags)).dim(),
        ],
        status: name.into(),
        title: format!("{} {}", co.code.as_str(), co.title.as_str()),
        details: d,
        archived: co.meta.archived_at.is_some(),
    }
}

/// Its title, or its kind if it has none.
fn session_name(s: &CourseSessionData) -> String {
    s.title.as_ref().map_or_else(|| split_camel(s.kind.as_str()), |t| t.as_str().to_string())
}

fn session_item(
    s: &CourseSessionData,
    cs: &HashMap<Id, Course>,
    all: &HashMap<Id, Series>,
    n: &Names,
    c: &dyn Clock,
) -> Item {
    let (glyph, status) = match s.status {
        SessionStatus::Cancelled => (("✗", Tone::Dim), "Cancelled"),
        _ if s.attended => (("✓", Tone::Ok), "Attended"),
        _ if s.missed(c) => (("!", Tone::Error), "Missed"),
        _ => (("○", Tone::Accent), "Scheduled"),
    };
    let title = session_name(s);
    let course = code(cs, s.course_id.id);
    let kind = split_camel(s.kind.as_str());
    let len = s.start.until(s.end).ok();
    let length = len.as_ref().map(fmt_span).unwrap_or_default();
    let minutes = len.and_then(|x| x.total(jiff::Unit::Minute).ok()).map_or(Key::None, Key::Num);
    let mut d = vec![Detail::Heading(title.clone()), Detail::Text(format!("{course} · {kind}")), Detail::Gap];
    d.push(kv("Course", course_name(cs, s.course_id.id)));
    d.push(kv("Kind", kind.clone()));
    d.push(kv("Start", format!("{} ({})", dt(s.start), rel_days(c.today(), s.start.date()))));
    d.push(kv("End", dt(s.end)));
    d.push(kv("Length", length.clone()));
    d.push(Detail::Kv("Attendance".into(), status.into(), glyph.1));
    d.extend(repeats(s.series, all));
    d.push(n.attached("Location", s.location.as_slice()));
    d.push(n.attached("Links", &s.resources));
    if let Some(x) = &s.notes {
        d.push(Detail::Gap);
        d.push(Detail::Heading("Notes".into()));
        d.push(Detail::Markdown(x.as_str().into()));
    }
    Item {
        id: s.meta.id,
        record: "CourseSession",
        glyph,
        cells: vec![
            Cell::keyed(dt(s.start), dt_key(s.start)),
            Cell::text(course.clone()),
            Cell::text(kind).dim(),
            Cell::text(s.title.as_ref().map(|t| t.as_str()).unwrap_or("")),
            Cell::text(status).tone(glyph.1),
            Cell::text(n.opt(&s.location)).dim(),
            Cell::keyed(length, minutes).dim(),
        ],
        status: status.into(),
        title: format!("{course} · {title}"),
        details: d,
        archived: s.meta.archived_at.is_some(),
    }
}

fn assignment_item(
    a: &AssignmentData,
    tasks: Vec<Linked>,
    cs: &HashMap<Id, Course>,
    all: &HashMap<Id, Series>,
    n: &Names,
    c: &dyn Clock,
) -> Item {
    let (phase, tone, glyph) = match (a.status, a.phase(c)) {
        (AssignmentStatus::Submitted, _) if a.grade.is_some() => ("Graded", Tone::Ok, "✓"),
        (AssignmentStatus::Submitted, _) => ("Submitted", Tone::Ok, "✓"),
        (AssignmentStatus::Excused, _) => ("Excused", Tone::Dim, "–"),
        (_, Some(AssignmentPhase::NotOpen)) => ("Not open", Tone::Dim, "○"),
        (_, Some(AssignmentPhase::Overdue)) => ("Overdue", Tone::Error, "!"),
        _ => ("Open", Tone::Accent, "●"),
    };
    let due = match phase {
        "Overdue" => Tone::Error,
        "Open" if (a.due.date() - c.today()).get_days() <= SOON => Tone::Warn,
        "Open" | "Not open" => Tone::Fg,
        _ => Tone::Dim,
    };
    let course = code(cs, a.course_id.id);
    let percent = |p: &Option<Percent>| p.as_ref().map(|p| format!("{p}%"));
    let sort =
        |p: &Option<Percent>| p.as_ref().and_then(|p| p.value().to_string().parse().ok()).map_or(Key::None, Key::Num);
    let mut d = vec![Detail::Heading(a.title.as_str().into()), Detail::Text(course.clone()), Detail::Gap];
    d.push(Detail::Kv("Status".into(), phase.into(), tone));
    d.push(kv("Course", course_name(cs, a.course_id.id)));
    d.push(kv("Opens", dt(a.opens_at)));
    let open = a.status == AssignmentStatus::Pending;
    d.push(Detail::Kv(
        "Due".into(),
        if open { format!("{} ({})", dt(a.due), rel_days(c.today(), a.due.date())) } else { dt(a.due) },
        if open { due } else { Tone::Fg },
    ));
    d.push(Detail::Kv("Original due date".into(), dt(a.original_due), Tone::Dim));
    d.extend(repeats(a.series, all));
    d.push(kv("Weight", percent(&a.weight).unwrap_or_else(|| "—".into())));
    d.push(Detail::Kv(
        "Grade".into(),
        percent(&a.grade).unwrap_or_else(|| "—".into()),
        if a.grade.is_some() { Tone::Ok } else { Tone::Fg },
    ));
    if let Some(t) = a.submitted_at {
        let (late, tone) = if a.late() { (" (late)", Tone::Warn) } else { ("", Tone::Fg) };
        d.push(Detail::Kv("Submitted".into(), format!("{}{late}", ts(c, t)), tone));
    }
    d.push(Detail::Attached("Tasks", tasks));
    d.extend(ref_details(n, &a.tags, &a.resources));
    if let Some(x) = &a.instructions {
        d.push(Detail::Gap);
        d.push(Detail::Heading("Instructions".into()));
        d.push(Detail::Markdown(x.as_str().into()));
    }
    Item {
        id: a.meta.id,
        record: "Assignment",
        glyph: (glyph, tone),
        cells: vec![
            Cell::keyed(dt(a.due), dt_key(a.due)).tone(due),
            Cell::text(course),
            Cell::text(a.title.as_str()),
            Cell::text(phase).tone(tone),
            Cell::keyed(percent(&a.weight).unwrap_or_default(), sort(&a.weight)).dim(),
            Cell::keyed(percent(&a.grade).unwrap_or_default(), sort(&a.grade)).tone(Tone::Ok),
            Cell::keyed(dt(a.opens_at), dt_key(a.opens_at)).dim(),
            Cell::keyed(dt(a.original_due), dt_key(a.original_due)).dim(),
            Cell::text(n.list(&a.tags)).dim(),
        ],
        status: phase.into(),
        title: a.title.as_str().into(),
        details: d,
        archived: a.meta.archived_at.is_some(),
    }
}

fn requirement_item(r: &CourseRequirementData, cs: &HashMap<Id, Course>, n: &Names, c: &dyn Clock) -> Item {
    let (glyph, tone) = match r.status {
        RequirementStatus::Needed => ("□", Tone::Warn),
        RequirementStatus::Acquired => ("■", Tone::Ok),
        RequirementStatus::NotNeeded => ("–", Tone::Dim),
    };
    let course = code(cs, r.course_id.id);
    let status = split_camel(r.status.as_str());
    let need = if r.required { "Required" } else { "Optional" };
    let mut d = vec![
        Detail::Heading(r.title.as_str().into()),
        Detail::Text(format!("{course} · {}", r.kind.as_str())),
        Detail::Gap,
    ];
    d.push(Detail::Kv("Status".into(), status.clone(), tone));
    d.push(kv("Course", course_name(cs, r.course_id.id)));
    d.push(kv("Kind", r.kind.as_str()));
    d.push(kv("Need", need));
    if let Some(t) = r.acquired_at {
        d.push(kv("Acquired on", ts(c, t)));
    }
    if let Some(x) = &r.details {
        d.push(Detail::Gap);
        d.push(Detail::Heading("Details".into()));
        d.push(Detail::Text(x.as_str().into()));
    }
    d.push(n.attached("Belongings", r.asset_id.as_slice()));
    d.push(n.attached("Links", &r.resources));
    Item {
        id: r.meta.id,
        record: "CourseRequirement",
        glyph: (glyph, tone),
        cells: vec![
            Cell::text(r.title.as_str()),
            Cell::text(course),
            Cell::text(status.clone()).tone(tone),
            Cell::text(r.kind.as_str()).dim(),
            Cell::text(need).tone(if r.required { Tone::Fg } else { Tone::Dim }),
            when(c, r.acquired_at),
            Cell::text(n.opt(&r.asset_id)).dim(),
        ],
        status,
        title: r.title.as_str().into(),
        details: d,
        archived: r.meta.archived_at.is_some(),
    }
}

impl View for School {
    fn name(&self) -> &'static str {
        match self.0 {
            Which::Courses => "Courses",
            Which::Sessions => "Sessions",
            Which::Assignments => "Assignments",
            Which::Requirements => "Requirements",
        }
    }
    fn columns(&self) -> Vec<Col> {
        match self.0 {
            Which::Courses => vec![
                always("Code", W::Fixed(10)).about("The short name on the timetable."),
                always("Title", W::Flex(16)).about("The course's full name."),
                on("Term", W::Fixed(12)).about("The semester or year it belongs to."),
                on("Dates", W::Fixed(23)).about("The first and last day. Its sessions stay inside them."),
                on("Phase", W::Fixed(12)).badge().about("Upcoming, active or completed, by its dates."),
                off("Location", W::Fixed(14)).about("Where it is usually held."),
                off("Instructors", W::Fixed(18)).about("Who teaches it."),
                off("Tags", W::Fixed(16)).about("Short labels for grouping courses."),
            ],
            Which::Sessions => vec![
                always("When", W::Fixed(16)).about("When it starts."),
                always("Course", W::Fixed(10)).about("The course it belongs to."),
                on("Kind", W::Fixed(12)).about("Lecture, discussion, recitation, lab, exam and so on."),
                on("Title", W::Flex(14)).about("What it is about."),
                on("Attendance", W::Fixed(13))
                    .badge()
                    .about("Scheduled until it ends, then attended or missed. Cancelled ones count as neither."),
                off("Location", W::Fixed(14)).about("Where it is held."),
                off("Length", W::Fixed(8)).number().about("From start to end."),
            ],
            Which::Assignments => vec![
                always("Due", W::Fixed(16)).about("The deadline. Amber in its last week, red once overdue."),
                always("Course", W::Fixed(10)).about("The course it belongs to."),
                always("Title", W::Flex(16)).about("What has to be handed in."),
                on("Phase", W::Fixed(12)).badge().about("Not open, open, overdue, submitted, graded or excused."),
                on("Weight", W::Fixed(7)).number().about("Its share of the course grade."),
                on("Grade", W::Fixed(7)).number().about("The grade you got. Empty until it is entered."),
                off("Opens", W::Fixed(16)).about("When it can be handed in from."),
                off("Original due date", W::Fixed(17)).about("The deadline before any extension."),
                off("Tags", W::Fixed(16)).about("Short labels for grouping assignments."),
            ],
            Which::Requirements => vec![
                always("Title", W::Flex(16)).about("What the course asks for."),
                always("Course", W::Fixed(10)).about("The course that asks for it."),
                always("Status", W::Fixed(12)).badge().about("Needed, acquired or not needed."),
                on("Kind", W::Fixed(10)).about("Book, material, software, equipment or other."),
                on("Need", W::Fixed(9)).about("Whether the course requires it or it is optional."),
                off("Acquired on", W::Fixed(16)).about("When you got it."),
                off("Linked belonging", W::Fixed(18)).about("The thing in Items it became."),
            ],
        }
    }
    fn load(&self, cx: &Ctx<'_>, archived: bool) -> StoreResult<Vec<Item>> {
        let c = cx.clock;
        let mut n = Names::load(cx)?;
        let cs = courses(cx)?;
        let series: HashMap<Id, Series> = all::<Series>(cx, false)?.into_iter().map(|s| (s.meta.id, s)).collect();
        match self.0 {
            Which::Courses => {
                let sessions: Vec<CourseSessionData> = all(cx, false)?;
                let asg: Vec<AssignmentData> = all(cx, false)?;
                let mut v: Vec<&Course> = cs.values().filter(|x| archived || x.meta.archived_at.is_none()).collect();
                let order = |p: CoursePhase| match p {
                    CoursePhase::Running => 0,
                    CoursePhase::Upcoming => 1,
                    CoursePhase::Finished => 2,
                };
                v.sort_by_key(|x| (order(x.phase(c)), std::cmp::Reverse(x.start), x.code.as_str().to_string()));
                Ok(v.into_iter()
                    .map(|co| {
                        let mut own: Vec<_> = asg.iter().filter(|a| a.course_id.id == co.meta.id).collect();
                        own.sort_by_key(|a| a.due);
                        let mut met: Vec<_> = sessions.iter().filter(|s| s.course_id.id == co.meta.id).collect();
                        met.sort_by_key(|s| s.start);
                        let of = |s: &&Series| {
                            s.parent_id == Some(co.meta.id) && s.target == SeriesTarget::CourseSession && running(s)
                        };
                        let mut weekly: Vec<&Series> = series.values().filter(of).collect();
                        weekly.sort_by_key(|s| schedule::place(s));
                        let going = progress(&own, &met, c);
                        let work = own.into_iter().map(|a| Linked {
                            id: a.meta.id,
                            title: a.title.as_str().into(),
                            detail: format!("due {}", dt(a.due)),
                        });
                        let held =
                            met.iter().map(|s| Linked { id: s.meta.id, title: session_name(s), detail: dt(s.start) });
                        course_item(co, (work.collect(), held.collect()), going, &weekly, &n, c)
                    })
                    .collect())
            }
            Which::Sessions => {
                let now = c.now();
                let mut v: Vec<CourseSessionData> = all(cx, archived)?;
                // Upcoming first (soonest first), then past (most recent first), cancelled last.
                let rank = |s: &CourseSessionData| (s.status == SessionStatus::Cancelled, s.end_at() <= now);
                v.sort_by(|a, b| {
                    rank(a)
                        .cmp(&rank(b))
                        .then_with(|| if rank(a).1 { b.start.cmp(&a.start) } else { a.start.cmp(&b.start) })
                });
                Ok(v.iter().map(|s| session_item(s, &cs, &series, &n, c)).collect())
            }
            Which::Assignments => {
                let mut v: Vec<AssignmentData> = all(cx, archived)?;
                v.sort_by_key(|a| (a.status != AssignmentStatus::Pending, a.due));
                let tasks: Vec<TaskData> = all(cx, false)?;
                let of = |id: Id| {
                    let own = tasks.iter().filter(|t| t.assignment_id.is_some_and(|a| a.id == id));
                    own.map(|t| Linked {
                        id: t.meta.id,
                        title: t.title.as_str().into(),
                        detail: format!("{}, due {}", split_camel(t.status.as_str()), dt(t.due_date)),
                    })
                    .collect()
                };
                Ok(v.iter().map(|a| assignment_item(a, of(a.meta.id), &cs, &series, &n, c)).collect())
            }
            Which::Requirements => {
                for a in all::<Asset>(cx, true)? {
                    n.add(a.meta.id, a.title.as_str());
                }
                let mut v: Vec<CourseRequirementData> = all(cx, archived)?;
                v.sort_by_key(|r| {
                    (r.status != RequirementStatus::Needed, !r.required, r.title.as_str().to_lowercase())
                });
                Ok(v.iter().map(|r| requirement_item(r, &cs, &n, c)).collect())
            }
        }
    }
    fn actions(&self) -> Vec<(Action, &'static str)> {
        match self.0 {
            Which::Courses => vec![],
            Which::Sessions => vec![
                (Action::MarkAttended, "attended"),
                (Action::UnmarkAttended, "unmark"),
                (Action::Cancel, "cancel"),
                (Action::Reinstate, "reinstate"),
            ],
            Which::Assignments => vec![
                (Action::Submit, "submit"),
                (Action::Unsubmit, "unsubmit"),
                (Action::Excuse, "excuse"),
                (Action::Unexcuse, "unexcuse"),
                (Action::Extend, "extend"),
                (Action::Grade, "grade"),
                (Action::MakeTask, "make task"),
                (Action::StopRepeating, "stop repeating"),
            ],
            Which::Requirements => vec![
                (Action::Acquire, "acquired"),
                (Action::MarkNotNeeded, "not needed"),
                (Action::BackToNeeded, "back to needed"),
            ],
        }
    }
    fn actions_for(&self, it: Option<&Item>) -> Vec<(Action, &'static str)> {
        use Action::*;
        let Some(it) = it else { return vec![] };
        // The likeliest one first. Only a session that has ended can be marked attended, and
        // only one that hasn't can be cancelled.
        let ok: &[Action] = match (self.0, it.status.as_str()) {
            (Which::Sessions, "Missed") => &[MarkAttended],
            (Which::Sessions, "Attended") => &[UnmarkAttended],
            (Which::Sessions, "Scheduled") => &[Cancel],
            (Which::Sessions, "Cancelled") => &[Reinstate],
            (Which::Assignments, "Not open") => &[Extend, MakeTask, Excuse],
            (Which::Assignments, "Open" | "Overdue") => &[Submit, Extend, MakeTask, Excuse],
            (Which::Assignments, "Submitted") => &[Grade, Unsubmit],
            // Clearing the grade comes before taking the work back.
            (Which::Assignments, "Graded") => &[Grade],
            (Which::Assignments, "Excused") => &[Unexcuse],
            (Which::Requirements, "Needed") => &[Acquire, MarkNotNeeded],
            (Which::Requirements, _) => &[BackToNeeded],
            _ => &[],
        };
        let all = self.actions();
        let repeats = it.details.iter().any(|d| matches!(d, Detail::Kv(k, ..) if k == REPEATING));
        let stop = (self.0 == Which::Assignments && repeats).then_some(&StopRepeating);
        ok.iter().chain(stop).filter_map(|a| all.iter().find(|(x, _)| x == a).copied()).collect()
    }
    fn empty(&self) -> &'static str {
        match self.0 {
            Which::Courses => "no courses yet",
            Which::Sessions => "no sessions yet (set up a course's weekly sessions in the course)",
            Which::Assignments => "no assignments yet (they need a course)",
            Which::Requirements => "no books or materials listed",
        }
    }
    fn new_form(&self, cx: &Ctx<'_>) -> StoreResult<Option<Form>> {
        if self.0 != Which::Courses && course_opts(cx)?.is_empty() {
            return Ok(None);
        }
        match self.0 {
            Which::Courses => course_form(cx, None),
            Which::Sessions => session_form(cx, None),
            Which::Assignments => assignment_form(cx, None),
            Which::Requirements => requirement_form(cx, None),
        }
        .map(Some)
    }
    fn edit_form(&self, cx: &Ctx<'_>, it: &Item) -> StoreResult<Option<Form>> {
        let id = it.id;
        Ok(Some(match self.0 {
            Which::Courses => match get::<Course>(cx, id)? {
                Some(co) => course_form(cx, Some(co))?,
                None => return Ok(None),
            },
            Which::Sessions => session_form(cx, Some(cx.db.peek(async |tx| tx.load_session(id).await)?))?,
            Which::Assignments => assignment_form(cx, Some(cx.db.peek(async |tx| tx.load_assignment(id).await)?))?,
            Which::Requirements => match get::<CourseRequirementData>(cx, id)? {
                Some(r) => requirement_form(cx, Some(AnyCourseRequirement::from_data(r)?))?,
                None => return Ok(None),
            },
        }))
    }
    fn act(&self, cx: &Ctx<'_>, action: Action, it: Option<&Item>) -> Act {
        let Some(it) = it else { return Act::Unhandled };
        let (id, c) = (it.id, cx.clock);
        match (self.0, action) {
            (Which::Sessions, Action::MarkAttended) => session_step(cx, id, "mark_attended", |s| match s {
                AnyCourseSession::Scheduled(s) => Ok(s.try_mark_attended(c)?.into_data()),
                o => Err(DomainError::wrong_state(o.data().status, "mark attended")),
            }),
            (Which::Sessions, Action::UnmarkAttended) => session_step(cx, id, "unmark_attended", |s| match s {
                AnyCourseSession::Scheduled(s) => Ok(s.try_unmark_attended(c)?.into_data()),
                o => Err(DomainError::wrong_state(o.data().status, "unmark attended")),
            }),
            (Which::Sessions, Action::Cancel) => session_step(cx, id, "cancel", |s| match s {
                AnyCourseSession::Scheduled(s) => Ok(s.try_cancel(c)?.into_data()),
                o => Err(DomainError::wrong_state(o.data().status, "cancel")),
            }),
            (Which::Sessions, Action::Reinstate) => session_step(cx, id, "reinstate", |s| match s {
                AnyCourseSession::Cancelled(s) => Ok(s.try_reinstate(c)?.into_data()),
                o => Err(DomainError::wrong_state(o.data().status, "reinstate")),
            }),
            (Which::Assignments, Action::Submit) => assignment_step(cx, id, "submit", |a| match a {
                AnyAssignment::Pending(a) => Ok(a.try_submit(c)?.into_data()),
                o => Err(DomainError::wrong_state(o.data().status, "submit")),
            }),
            (Which::Assignments, Action::Unsubmit) => assignment_step(cx, id, "unsubmit", |a| match a {
                AnyAssignment::Submitted(a) => Ok(a.try_unsubmit(c)?.into_data()),
                o => Err(DomainError::wrong_state(o.data().status, "unsubmit")),
            }),
            (Which::Assignments, Action::Excuse) => assignment_step(cx, id, "excuse", |a| match a {
                AnyAssignment::Pending(a) => Ok(a.try_excuse(c)?.into_data()),
                o => Err(DomainError::wrong_state(o.data().status, "excuse")),
            }),
            (Which::Assignments, Action::Unexcuse) => assignment_step(cx, id, "unexcuse", |a| match a {
                AnyAssignment::Excused(a) => Ok(a.try_unexcuse(c)?.into_data()),
                o => Err(DomainError::wrong_state(o.data().status, "unexcuse")),
            }),
            (Which::Assignments, Action::Extend) => {
                let due = get::<AssignmentData>(cx, id).ok().flatten().map(|a| dt(a.due)).unwrap_or_default();
                Act::Ask(Ask::new("new due date", Kind::DateTime, "extend").prefill(due).limits(extend_limits(cx, id)))
            }
            (Which::Assignments, Action::Grade) => {
                let now = get::<AssignmentData>(cx, id).ok().flatten().and_then(|a| a.grade);
                Act::Ask(
                    Ask::new("grade in %", Kind::Percent, "grade")
                        .prefill(now.map(|g| g.to_string()).unwrap_or_default())
                        .button("Save grade")
                        .hint("empty clears it"),
                )
            }
            (Which::Assignments, Action::StopRepeating) => {
                let Ok(Some(l)) = get::<AssignmentData>(cx, id).map(|a| a.and_then(|a| a.series)) else {
                    return Act::Unhandled;
                };
                let next = l.occurrence.tomorrow().unwrap_or(l.occurrence);
                Act::from(
                    cx.db.write(async |tx| tx.change_course_series(l.series_id.id, next, None).await),
                    "stopped repeating; the later ones are in the trash",
                )
            }
            (Which::Assignments, Action::MakeTask) => {
                let due = get::<AssignmentData>(cx, id).ok().flatten().map(|a| dt(a.due)).unwrap_or_default();
                Act::Ask(
                    Ask::new("task due", Kind::DateTime, "task")
                        .prefill(due)
                        .limits(Limits::any().after(At::Now, "must be in the future")),
                )
            }
            (Which::Requirements, Action::Acquire) => match opts::<Asset>(cx, |a| a.title.as_str().to_string()) {
                Ok(mut o) if !o.is_empty() => {
                    o.insert(0, Opt::new("none", "None of my belongings"));
                    Act::Ask(
                        Ask::new("which of your belongings is it?", Kind::Choice, "acquire").opts(o).button("Acquired"),
                    )
                }
                Ok(_) => req_step(cx, id, "acquire", |r| match r {
                    AnyCourseRequirement::Needed(r) => Ok(r.try_acquire(c, None)?.into_data()),
                    o => Err(DomainError::wrong_state(o.data().status, "acquire")),
                }),
                Err(e) => Act::Err(store_msg(&e)),
            },
            (Which::Requirements, Action::MarkNotNeeded) => req_step(cx, id, "mark_not_needed", |r| match r {
                AnyCourseRequirement::Needed(r) => Ok(r.try_mark_not_needed(c)?.into_data()),
                o => Err(DomainError::wrong_state(o.data().status, "mark not needed")),
            }),
            (Which::Requirements, Action::BackToNeeded) => req_step(cx, id, "back_to_needed", |r| match r {
                AnyCourseRequirement::Acquired(r) => Ok(r.try_back_to_needed(c)?.into_data()),
                AnyCourseRequirement::NotNeeded(r) => Ok(r.try_back_to_needed(c)?.into_data()),
                o => Err(DomainError::wrong_state(o.data().status, "go back to needed")),
            }),
            _ => Act::Unhandled,
        }
    }
    fn answer(&self, cx: &Ctx<'_>, tag: &'static str, it: Option<&Item>, text: &str) -> Act {
        let Some(it) = it else { return Act::Unhandled };
        let (id, c) = (it.id, cx.clock);
        let datetime = |s: &str| crate::input::parse_datetime(s, c.now_civil(), END_OF_DAY).map_err(|e| e.to_string());
        match tag {
            "extend" => match datetime(text) {
                Ok(due) => assignment_step(cx, id, "extend", |a| match a {
                    AnyAssignment::Pending(a) => Ok(a.try_extend(c, due)?.into_data()),
                    o => Err(DomainError::wrong_state(o.data().status, "extend")),
                }),
                Err(e) => Act::Err(e),
            },
            "grade" => {
                let g = if text.trim().is_empty() {
                    None
                } else {
                    match Percent::parse(text.trim()) {
                        Ok(p) => Some(p),
                        Err(e) => return Act::Err(plain(&e)),
                    }
                };
                assignment_step(cx, id, if g.is_some() { "record_grade" } else { "clear_grade" }, |a| match (a, g) {
                    (AnyAssignment::Submitted(a), Some(g)) => Ok(a.try_record_grade(c, g)?.into_data()),
                    (AnyAssignment::Submitted(a), None) => Ok(a.clear_grade(c)?.into_data()),
                    (o, _) => Err(DomainError::wrong_state(o.data().status, "grade")),
                })
            }
            "task" => {
                let due = match datetime(text) {
                    Ok(d) => d,
                    Err(e) => return Act::Err(e),
                };
                let task = match cx.db.peek(async |tx| tx.load_assignment(id).await) {
                    Ok(AnyAssignment::Pending(a)) => {
                        let title = a.data().title.clone();
                        match a.create_task(c, title, due) {
                            Ok(t) => t,
                            Err(e) => return Act::Err(plain(&e)),
                        }
                    }
                    Ok(o) => {
                        return Act::Err(format!(
                            "only a pending assignment gets a task; this one is {}",
                            o.data().status.as_str().to_lowercase()
                        ));
                    }
                    Err(e) => return Act::Err(store_msg(&e)),
                };
                Act::from(cx.db.write(async |tx| tx.create_task(&task).await), "task created (Tasks)")
            }
            "acquire" => {
                let asset = text.trim().parse::<uuid::Uuid>().ok().map(|u| Ref::<Asset>::new(Id(u)));
                req_step(cx, id, "acquire", |r| match r {
                    AnyCourseRequirement::Needed(r) => Ok(r.try_acquire(c, asset)?.into_data()),
                    o => Err(DomainError::wrong_state(o.data().status, "acquire")),
                })
            }
            _ => Act::Unhandled,
        }
    }
}

/// An extension moves the due date later.
fn extend_limits(cx: &Ctx<'_>, id: Id) -> Limits {
    match get::<AssignmentData>(cx, id) {
        Ok(Some(a)) => Limits::any().after(At::Moment(a.due), "must be later than the current due date"),
        _ => Limits::any(),
    }
}

fn session_step(
    cx: &Ctx<'_>,
    id: Id,
    action: &'static str,
    f: impl FnOnce(AnyCourseSession) -> DomainResult<CourseSessionData>,
) -> Act {
    let r = cx.db.write(async |tx| {
        let s = tx.load_session(id).await?;
        let before = s.data().clone();
        let after = f(s)?;
        tx.save_session(action, &before, &after).await
    });
    Act::from(r, action.replace('_', " "))
}

fn assignment_step(
    cx: &Ctx<'_>,
    id: Id,
    action: &'static str,
    f: impl FnOnce(AnyAssignment) -> DomainResult<AssignmentData>,
) -> Act {
    let r = cx.db.write(async |tx| {
        let a = tx.load_assignment(id).await?;
        let before = a.data().clone();
        let after = f(a)?;
        tx.save_assignment(action, &before, &after).await
    });
    Act::from(r, action.replace('_', " "))
}

fn req_step(
    cx: &Ctx<'_>,
    id: Id,
    action: &'static str,
    f: impl FnOnce(AnyCourseRequirement) -> DomainResult<CourseRequirementData>,
) -> Act {
    let r = cx.db.write(async |tx| {
        let d: CourseRequirementData = tx.load(id).await?;
        let after = f(AnyCourseRequirement::from_data(d.clone())?)?;
        tx.save_requirement(action, &d, &after).await
    });
    Act::from(r, action.replace('_', " "))
}

// ───────────────────────────── forms ─────────────────────────────

fn course_form(cx: &Ctx<'_>, co: Option<Course>) -> StoreResult<Form> {
    let g = |f: fn(&Course) -> Option<String>| co.as_ref().and_then(f);
    let mut sched = match &co {
        Some(x) => cx.db.peek(async |tx| tx.course_series(x.meta.id, SeriesTarget::CourseSession).await)?,
        None => vec![],
    };
    sched.sort_by_key(schedule::place);
    let f = Form::new(
        co.as_ref().map_or("New course".into(), |x| format!("Edit course — {}", x.code.as_str())),
        "course",
        co.is_none(),
    )
    .field(Field::new("Code", Kind::Text).thirds(1).req().saved(g(|x| Some(x.code.as_str().into()))))
    .field(Field::new("Title", Kind::Text).thirds(1).req().saved(g(|x| Some(x.title.as_str().into()))))
    .field(Field::new("Term", Kind::Text).thirds(1).req().saved(g(|x| Some(x.term.as_str().into()))))
    .field(Field::new("Start", Kind::Date).req().saved(g(|x| Some(x.start.to_string()))))
    .field(Field::new("End", Kind::Date).req().saved(g(|x| Some(x.end.to_string()))))
    .range(3, 4)
    .field(
        Field::new("Location", Kind::Choice)
            .opts(location_opts(cx)?)
            .creates(Creates::Location)
            .saved(g(|x| key(&x.location))),
    );
    let mut f = schedule::fields(f, SCHEDULE, &sched, &location_opts(cx)?)
        .field(Field::new("Syllabus", Kind::Long).saved(g(|x| x.syllabus.as_ref().map(|s| s.as_str().into()))))
        .field(
            Field::new("Instructors", Kind::Multi)
                .opts(contact_opts(cx)?)
                .creates(Creates::Contact)
                .saved(g(|x| keys(&x.instructors))),
        )
        .field(Field::new("Tags", Kind::Multi).opts(tag_opts(cx)?).creates(Creates::Tag).saved(g(|x| keys(&x.tags))))
        .field(
            Field::new("Links", Kind::Multi)
                .opts(resource_opts(cx)?)
                .creates(Creates::Resource)
                .saved(g(|x| keys(&x.resources))),
        );
    if co.is_none() {
        if let Some(t) = current_term(cx) {
            f.fields[2] = f.fields[2].clone().prefill(t);
        }
        let t = cx.clock.today();
        f.fields[3] = f.fields[3].clone().prefill(t.to_string());
        f.fields[4] = f.fields[4].clone().prefill(t.checked_add(jiff::Span::new().months(4)).unwrap_or(t).to_string());
    }
    let f = f.limit(4, |p| match p.date(3) {
        Some(s) => Limits::any().from(At::Day(s), "a course can't end before it starts"),
        None => Limits::any(),
    });
    Ok(f.rules(&[("CO1", 4)]).plan(cx.clock, move |v| {
        let c = v.clock;
        let (code, title, term) = (v.text(0), v.text(1), v.text(2));
        let (start, end) = (v.date(3), v.date(4));
        let loc = v.raw(5).and_then(|_| v.id(5)).map(Ref::new);
        let syl = v.markdown(SYLLABUS);
        let instr = refs(v.ids(INSTRUCTORS));
        let (tags, res) = (refs(v.ids(COURSE_TAGS)), refs(v.ids(COURSE_LINKS)));
        let slots = schedule::read(v, SCHEDULE);
        v.stop()?;
        let (code, title, term, start, end) = (code?, title?, term?, start?, end?);
        if end < start {
            v.problem(Some(4), "a course can't end before it starts");
            return None;
        }
        let mut out = vec![];
        let (mut cur, before) = match &co {
            Some(x) => {
                let mut cur = x.clone();
                if (0..=4).any(|i| v.changed(i)) {
                    cur = v.ok(None, cur.try_update(c, code, title, term, start, end))?;
                    out.push(("update", cur.clone()));
                }
                (cur, Some(x.clone()))
            }
            None => (v.ok(None, Course::try_new(c, code, title, term, start, end))?, None),
        };
        let new = before.is_none();
        if v.changed(SYLLABUS) || (new && syl.is_some()) {
            cur = v.at(SYLLABUS, cur.try_set_syllabus(c, syl))?;
            out.push(("set_syllabus", cur.clone()));
        }
        if v.changed(INSTRUCTORS) || (new && !instr.is_empty()) {
            cur = v.at(INSTRUCTORS, cur.set_instructors(c, instr))?;
            out.push(("set_instructors", cur.clone()));
        }
        if v.changed(5) || (new && loc.is_some()) {
            cur = v.at(5, cur.set_location(c, loc))?;
            out.push(("set_location", cur.clone()));
        }
        if v.changed(COURSE_TAGS) || (new && !tags.is_empty()) {
            cur = v.at(COURSE_TAGS, cur.set_tags(c, tags))?;
            out.push(("set_tags", cur.clone()));
        }
        if v.changed(COURSE_LINKS) || (new && !res.is_empty()) {
            cur = v.at(COURSE_LINKS, cur.set_resources(c, res))?;
            out.push(("set_resources", cur.clone()));
        }
        let plan = schedule::plan(v, SCHEDULE, &slots, &sched, &cur, before.as_ref())?;
        match before {
            None => {
                let id = cur.meta.id;
                Some(save(move |tx| {
                    Box::pin(async move {
                        tx.create_course(&cur).await?;
                        plan.after(tx).await?;
                        Ok(Some(id))
                    })
                }))
            }
            Some(_) if out.is_empty() && plan.is_empty() => Some(Out::NoChange),
            Some(b) => Some(save(move |tx| {
                Box::pin(async move {
                    plan.before(tx, b.meta.id).await?;
                    let mut prev = &b;
                    for (action, next) in &out {
                        tx.save_course(action, prev, next).await?;
                        prev = next;
                    }
                    plan.after(tx).await?;
                    Ok(Some(b.meta.id))
                })
            })),
        }
    }))
}

fn session_form(cx: &Ctx<'_>, s: Option<AnyCourseSession>) -> StoreResult<Form> {
    let d = s.as_ref().map(|s| s.data().clone());
    let g = |f: fn(&CourseSessionData) -> Option<String>| d.as_ref().and_then(f);
    let cs = courses(cx)?;
    let mut f = Form::new(if d.is_some() { "Edit session" } else { "New session" }, "session", d.is_none())
        .field(
            Field::new("Course", Kind::Choice)
                .req()
                .opts(course_opts(cx)?)
                .saved(g(|d| Some(d.course_id.id.to_string()))),
        )
        .field(
            Field::new("Kind", Kind::Choice)
                .req()
                .opts(Opt::enums(SessionKind::ALL))
                .saved(g(|d| Some(d.kind.as_str().into()))),
        )
        .field(
            Field::new("Location", Kind::Choice)
                .opts(location_opts(cx)?)
                .creates(Creates::Location)
                .saved(g(|d| key(&d.location))),
        )
        .field(Field::new("Title", Kind::Text).thirds(3).saved(g(|d| d.title.as_ref().map(|t| t.as_str().into()))))
        .field(Field::new("Start", Kind::DateTime).req().saved(g(|d| Some(dt(d.start)))))
        .field(Field::new("End", Kind::DateTime).req().saved(g(|d| Some(dt(d.end)))))
        .range(4, 5)
        .field(Field::new("Notes", Kind::Long).saved(g(|d| d.notes.as_ref().map(|n| n.as_str().into()))))
        .field(
            Field::new("Links", Kind::Multi)
                .opts(resource_opts(cx)?)
                .creates(Creates::Resource)
                .saved(g(|d| keys(&d.resources))),
        );
    if d.is_some() {
        f.fields[0] = f.fields[0].clone().read_only();
    } else {
        let now = cx.clock.now_civil();
        let start = now
            .date()
            .to_datetime(idazmahai_core::time::Time::constant(now.hour(), 0, 0, 0))
            .checked_add(jiff::Span::new().hours(1))
            .unwrap_or(now);
        f.fields[1] = f.fields[1].clone().prefill("Lecture");
        f.fields[4] = f.fields[4].clone().prefill(dt(start));
        f.fields[5] =
            f.fields[5].clone().prefill(dt(start.checked_add(jiff::Span::new().minutes(90)).unwrap_or(start)));
    }
    let fixed = d.as_ref().and_then(|d| match d.status {
        SessionStatus::Cancelled => Some("reinstate the session before rescheduling it"),
        _ if d.attended => Some("unmark it as attended before rescheduling it"),
        _ => None,
    });
    for i in [4, 5] {
        let dates: HashMap<Id, (Date, Date)> = cs.iter().map(|(id, c)| (*id, (c.start, c.end))).collect();
        f = f.limit(i, move |p| {
            if let Some(why) = fixed {
                return Limits::fixed(why);
            }
            let mut l = Limits::any();
            if let Some((a, b)) = p.id(0).and_then(|c| dates.get(&c)) {
                let why = format!("the course runs from {a} to {b}");
                l = l.from(At::Day(*a), why.clone()).until(At::Day(*b), why);
            }
            match p.at(4) {
                Some(s) if i == 5 => l.after(At::Moment(s), "a session must start before it ends"),
                _ => l,
            }
        });
    }
    Ok(f.rules(&[("CS1", 4), ("CS2", 5), ("E1", 5)]).plan(cx.clock, move |v| {
        let c = v.clock;
        let course = v.id(0).and_then(|i| {
            let co = cs.get(&i).cloned();
            if co.is_none() {
                v.problem(Some(0), "pick one from the list");
            }
            co
        });
        let kind = v.choice_as(1, SessionKind::parse);
        let title = v.text(3);
        let (start, end) = (v.datetime(4, START_OF_DAY), v.datetime(5, END_OF_DAY));
        let loc = v.raw(2).and_then(|_| v.id(2)).map(Ref::new);
        let notes = v.markdown(6);
        let res = refs(v.ids(7));
        v.stop()?;
        let (course, kind, start, end) = (course?, kind?, start?, end?);
        if end <= start {
            v.problem(Some(5), "a session must start before it ends");
            return None;
        }
        let Some(any) = &s else {
            let n = NewCourseSession { kind, title, start, end, location: loc };
            let mut ns = v.ok(Some(4), CourseSession::try_new(c, &course, n))?;
            if notes.is_some() {
                ns = v.at(6, ns.set_notes(c, notes))?;
            }
            if !res.is_empty() {
                ns = v.at(7, ns.set_resources(c, res))?;
            }
            let id = ns.data().meta.id;
            return Some(save(move |tx| {
                Box::pin(async move {
                    tx.create_session(&ns).await?;
                    Ok(Some(id))
                })
            }));
        };
        let before = any.data().clone();
        let mut out: Vec<(&'static str, CourseSessionData)> = vec![];
        macro_rules! lists {
            ($s:expr) => {{
                let mut s = $s;
                if v.changed(1) || v.changed(3) {
                    s = v.at(3, s.try_update(c, kind, title))?;
                    out.push(("update", s.data().clone()));
                }
                if v.changed(2) {
                    s = v.at(2, s.set_location(c, loc))?;
                    out.push(("set_location", s.data().clone()));
                }
                if v.changed(6) {
                    s = v.at(6, s.set_notes(c, notes.clone()))?;
                    out.push(("set_notes", s.data().clone()));
                }
                if v.changed(7) {
                    s = v.at(7, s.set_resources(c, res.clone()))?;
                    out.push(("set_resources", s.data().clone()));
                }
                let _ = s;
            }};
        }
        let resched = v.changed(4) || v.changed(5);
        match any.clone() {
            AnyCourseSession::Scheduled(mut x) => {
                if resched {
                    x = v.ok(Some(4), x.try_reschedule(c, &course, start, end))?;
                    out.push(("reschedule", x.data().clone()));
                }
                lists!(x)
            }
            AnyCourseSession::Cancelled(x) => {
                if resched {
                    v.problem(Some(4), "reinstate the session before rescheduling it");
                    return None;
                }
                lists!(x)
            }
        }
        Some(save_steps!(before.clone(), out, before.meta.id, save_session))
    }))
}

fn assignment_form(cx: &Ctx<'_>, a: Option<AnyAssignment>) -> StoreResult<Form> {
    let d = a.as_ref().map(|a| a.data().clone());
    let g = |f: fn(&AssignmentData) -> Option<String>| d.as_ref().and_then(f);
    let cs = courses(cx)?;
    let repeats = [(ONCE, "Doesn't repeat"), ("1", "Every week"), ("2", "Every 2 weeks"), ("month", "Every month")]
        .map(|(k, l)| Opt::new(k, l));
    let scope = [(THIS, "Only this"), ("later", "This and later")].map(|(k, l)| Opt::new(k, l));
    // The series it can be changed with.
    let series =
        match d.as_ref().and_then(|d| d.series.filter(|l| !l.detached && d.status == AssignmentStatus::Pending)) {
            Some(l) => get::<Series>(cx, l.series_id.id)?.filter(running),
            None => None,
        };
    let (is_new, joined) = (d.is_none(), series.is_some());
    let mut f = Form::new(
        d.as_ref().map_or("New assignment".into(), |d| format!("Edit assignment — {}", d.title.as_str())),
        "assignment",
        d.is_none(),
    )
    .field(
        Field::new("Course", Kind::Choice).req().opts(course_opts(cx)?).saved(g(|d| Some(d.course_id.id.to_string()))),
    )
    .field(Field::new("Title", Kind::Text).req().saved(g(|d| Some(d.title.as_str().into()))))
    .field(Field::new("Instructions", Kind::Long).saved(g(|d| d.instructions.as_ref().map(|x| x.as_str().into()))))
    .field(Field::new("Opens", Kind::DateTime).req().saved(g(|d| Some(dt(d.opens_at)))))
    .field(Field::new("Due", Kind::DateTime).req().saved(g(|d| Some(dt(d.due)))))
    .field(Field::new("Weight", Kind::Percent).saved(g(|d| d.weight.map(|w| w.to_string()))))
    .field(Field::new("Repeats", Kind::Choice).opts(repeats.to_vec()).saved(Some(ONCE)))
    .field(Field::new("Last due by", Kind::Date))
    .field(Field::new("Number them", Kind::Bool).saved(Some("yes")))
    .field(Field::new("Change", Kind::Choice).opts(scope.to_vec()).saved(Some(THIS)))
    .field(Field::new("Tags", Kind::Multi).opts(tag_opts(cx)?).creates(Creates::Tag).saved(g(|d| keys(&d.tags))))
    .field(
        Field::new("Links", Kind::Multi)
            .opts(resource_opts(cx)?)
            .creates(Creates::Resource)
            .saved(g(|d| keys(&d.resources))),
    );
    if d.is_some() {
        f.fields[0] = f.fields[0].clone().read_only();
    } else {
        let now = cx.clock.now_civil();
        f.fields[3] = f.fields[3].clone().prefill(dt(now));
        let due = now.date().checked_add(jiff::Span::new().days(7)).unwrap_or(now.date()).to_datetime(END_OF_DAY);
        f.fields[4] = f.fields[4].clone().prefill(dt(due));
    }
    let fixed = d.as_ref().and_then(|d| match d.status {
        AssignmentStatus::Pending => None,
        AssignmentStatus::Submitted => Some("unsubmit it to change a submitted assignment"),
        AssignmentStatus::Excused => Some("unexcuse it to change an excused assignment"),
    });
    let was_due = d.as_ref().map(|d| d.due);
    let ends: HashMap<Id, Date> = cs.iter().map(|(id, c)| (*id, c.end)).collect();
    f = f.show_if(REPEATS, move |_| is_new).show_if(SCOPE, move |_| joined);
    for i in [UNTIL, NUMBER] {
        f = f.show_if(i, move |p| is_new && p.choice(REPEATS).is_some_and(|r| r != ONCE));
    }
    f = f.limit(UNTIL, move |p| {
        let mut l = Limits::any();
        if let Some(due) = p.date(4) {
            l = l.from(At::Day(due), "must not be before the first is due");
        }
        match p.id(0).and_then(|c| ends.get(&c)) {
            Some(end) => l.until(At::Day(*end), format!("the course ends on {end}")),
            None => l,
        }
    });
    let f = f.limit(3, move |_| fixed.map_or(Limits::any(), Limits::fixed)).limit(4, move |p| {
        if let Some(why) = fixed {
            return Limits::fixed(why);
        }
        let mut l = Limits::any();
        if let Some(o) = p.at(3) {
            l = l.after(At::Moment(o), "an assignment must open before it is due");
        }
        match was_due {
            Some(due) => l.from(At::Moment(due), "can only move later (an extension)"),
            None => l,
        }
    });
    Ok(f.rules(&[("AG1", 4), ("AG2", 4), ("AG4", 4), ("AG5", 5), ("opens_at", 3)]).plan(cx.clock, move |v| {
        let c = v.clock;
        let course = v.id(0).and_then(|i| cs.get(&i).cloned());
        let title = v.text(1);
        let instr = v.markdown(2);
        let (opens, due) = (v.datetime(3, START_OF_DAY), v.datetime(4, END_OF_DAY));
        let weight = v.percent(5);
        let (tags, res) = (refs(v.ids(TAGS)), refs(v.ids(LINKS)));
        let repeat = v.raw(REPEATS).filter(|r| *r != ONCE);
        let until = v.raw(UNTIL).and_then(|_| v.date(UNTIL));
        let number = v.bool(NUMBER);
        let later = v.raw(SCOPE).is_some_and(|x| x != THIS);
        if weight.as_ref().is_some_and(|w| w.value() > 100.into()) {
            v.problem(Some(5), "weight must be between 0 and 100 %");
        }
        v.stop()?;
        let (title, opens, due) = (title?, opens?, due?);
        if due <= opens {
            v.problem(Some(4), "an assignment must open before it is due");
            return None;
        }
        let Some(any) = &a else {
            let Some(course) = course else {
                v.problem(Some(0), "pick one from the list");
                return None;
            };
            if let Some(every) = repeat {
                let t = AssignmentTemplate {
                    title,
                    instructions: instr,
                    weight,
                    first_number: number.then_some(1),
                    tags,
                    resources: res,
                };
                let s = repeated(v, &course, t, every, (opens, due), until)?;
                return Some(save(move |tx| Box::pin(async move { Ok(tx.create_series(&s).await?.first().copied()) })));
            }
            let n = NewAssignment { title, instructions: instr, opens_at: opens, due, weight };
            let mut na = v.ok(None, Assignment::try_new(c, &course, n))?;
            if !tags.is_empty() {
                na = v.at(TAGS, na.set_tags(c, tags))?;
            }
            if !res.is_empty() {
                na = v.at(LINKS, na.set_resources(c, res))?;
            }
            let id = na.data().meta.id;
            return Some(save(move |tx| {
                Box::pin(async move {
                    tx.create_assignment(&na).await?;
                    Ok(Some(id))
                })
            }));
        };
        let before = any.data().clone();
        let mut out: Vec<(&'static str, AssignmentData)> = vec![];
        macro_rules! lists {
            ($s:expr) => {{
                let mut s = $s;
                if v.changed(TAGS) {
                    s = v.at(TAGS, s.set_tags(c, tags.clone()))?;
                    out.push(("set_tags", s.data().clone()));
                }
                if v.changed(LINKS) {
                    s = v.at(LINKS, s.set_resources(c, res.clone()))?;
                    out.push(("set_resources", s.data().clone()));
                }
                let _ = s;
            }};
        }
        if later && let Some(old) = &series {
            if ![1, 2, 3, 4, 5, TAGS, LINKS].iter().any(|&i| v.changed(i)) {
                return Some(Out::NoChange);
            }
            if v.changed(3) {
                v.problem(Some(3), "can only change for this one");
                return None;
            }
            let id = before.meta.id;
            let new =
                AssignmentTemplate { title, instructions: instr, weight, first_number: None, tags, resources: res };
            let (from, s) = later_ones(v, old, &before, new, due)?;
            let old = old.meta.id;
            return Some(save(move |tx| {
                Box::pin(async move {
                    tx.change_course_series(old, from, Some(&s)).await?;
                    Ok(Some(id))
                })
            }));
        }
        let details = [1, 2, 3, 5].iter().any(|&i| v.changed(i));
        match any.clone() {
            AnyAssignment::Pending(mut x) => {
                if details {
                    x = v.ok(None, x.try_update(c, title, instr, opens, weight))?;
                    out.push(("update", x.data().clone()));
                }
                if v.changed(4) {
                    if due < before.due {
                        v.problem(Some(4), "can only move later (an extension)");
                        return None;
                    }
                    x = v.at(4, x.try_extend(c, due))?;
                    out.push(("extend", x.data().clone()));
                }
                lists!(x)
            }
            AnyAssignment::Submitted(x) => {
                if details || v.changed(4) {
                    v.problem(None, "unsubmit it to change a submitted assignment");
                    return None;
                }
                lists!(x)
            }
            AnyAssignment::Excused(x) => {
                if details || v.changed(4) {
                    v.problem(None, "unexcuse it to change an excused assignment");
                    return None;
                }
                lists!(x)
            }
        }
        Some(save_steps!(before.clone(), out, before.meta.id, save_assignment))
    }))
}

/// Whether a series still goes on.
fn running(s: &Series) -> bool {
    s.meta.is_active() && s.stopped_at.is_none()
}

/// The days between opening and the due date, and the rest of the time.
fn due_after(opens: DateTime, due: DateTime) -> Option<Span> {
    opens.until((jiff::Unit::Day, due)).ok()
}

/// The series of a new assignment that repeats: it opens and is due the same time apart, `every`
/// so often, and the last one is due by `until`, or by the end of the course.
fn repeated(
    v: &mut Vals<'_>,
    course: &Course,
    t: AssignmentTemplate,
    every: &str,
    (opens, due): (DateTime, DateTime),
    until: Option<Date>,
) -> Option<Series> {
    let c = v.clock;
    let first = opens.date();
    if first < course.start {
        v.problem(Some(3), format!("the course starts on {}", course.start));
        return None;
    }
    let weekly = |n| Repeat::Weekly { every_n_weeks: n, days: vec![Day::of(first)] };
    let pattern = match every {
        "1" => weekly(1),
        "2" => weekly(2),
        _ => Repeat::MonthlyOnDay { every_n_months: 1, day: first.day().unsigned_abs() },
    };
    let last = until.unwrap_or(course.end);
    let end = last.saturating_sub(Span::new().days((due.date() - first).get_days()));
    if end < first {
        v.problem(Some(4), format!("the course ends on {}", course.end));
        return None;
    }
    let s = Series::try_new(
        c,
        NewSeries {
            target: SeriesTarget::Assignment,
            parent_id: Some(course.meta.id),
            template: serde_json::to_value(t).expect("plain data"),
            offsets: Offsets { due: due_after(opens, due).map(SpanVal), ..Offsets::default() },
            pattern,
            anchor: opens,
            end: SeriesEnd::Until(end),
            mode: RepeatFrom::Schedule,
            horizon: Some(schedule::horizon(c, course.end)),
        },
    );
    let s = v.ok(Some(REPEATS), s)?;
    let all = s.due_dates(end);
    if let Some(d) = all.last() {
        let due = d.saturating_add(Span::new().days((due.date() - first).get_days()));
        let n = all.len();
        v.warnings.push(format!("makes {n} assignment{}, the last due {due}", if n == 1 { "" } else { "s" }));
    }
    Some(s)
}

/// The series that goes on from assignment `a` with the fields of `t` and a due date `due`.
fn later_ones(
    v: &mut Vals<'_>,
    old: &Series,
    a: &AssignmentData,
    mut t: AssignmentTemplate,
    due: DateTime,
) -> Option<(Date, Series)> {
    let from = a.series?.occurrence;
    let was: AssignmentTemplate = serde_json::from_value(old.template.clone()).ok()?;
    if was.first_number.is_some() {
        // `Problem set 3` is number 3 of `Problem set`, and stays that under another name.
        let number =
            |s: &str| s.rsplit_once(' ').and_then(|(name, n)| Some((name.to_string(), n.parse::<u32>().ok()?)));
        let (_, n) = number(a.title.as_str())?;
        t.first_number = Some(n);
        if let Some((name, m)) = number(t.title.as_str())
            && m == n
        {
            t.title = v.at(1, idazmahai_core::types::NonEmptyString::parse(name))?;
        }
    }
    let mut offsets = old.offsets.clone();
    offsets.due = due_after(a.opens_at, due).map(SpanVal);
    let s = Series::try_new(
        v.clock,
        NewSeries {
            target: old.target,
            parent_id: old.parent_id,
            template: serde_json::to_value(t).expect("plain data"),
            offsets,
            pattern: old.pattern.clone(),
            anchor: from.to_datetime(old.anchor.time()),
            end: old.end,
            mode: old.mode,
            horizon: Some(old.horizon),
        },
    );
    Some((from, v.ok(None, s)?))
}

fn requirement_form(cx: &Ctx<'_>, r: Option<AnyCourseRequirement>) -> StoreResult<Form> {
    let d = r.as_ref().map(|r| r.data().clone());
    let g = |f: fn(&CourseRequirementData) -> Option<String>| d.as_ref().and_then(f);
    let cs = courses(cx)?;
    let mut f = Form::new(
        d.as_ref().map_or("New requirement".into(), |d| format!("Edit requirement — {}", d.title.as_str())),
        "requirement",
        d.is_none(),
    )
    .field(
        Field::new("Course", Kind::Choice).req().opts(course_opts(cx)?).saved(g(|d| Some(d.course_id.id.to_string()))),
    )
    .field(
        Field::new("Kind", Kind::Choice)
            .req()
            .opts(Opt::enums(RequirementKind::ALL))
            .saved(g(|d| Some(d.kind.as_str().into()))),
    )
    .field(Field::new("Required", Kind::Bool).saved(g(|d| Some(if d.required { "yes" } else { "no" }.into()))))
    .field(Field::new("Title", Kind::Text).thirds(3).req().saved(g(|d| Some(d.title.as_str().into()))))
    .field(Field::new("Details", Kind::Long).saved(g(|d| d.details.as_ref().map(|x| x.as_str().into()))))
    .field(
        Field::new("Links", Kind::Multi)
            .opts(resource_opts(cx)?)
            .creates(Creates::Resource)
            .saved(g(|d| keys(&d.resources))),
    );
    if d.is_some() {
        f.fields[0] = f.fields[0].clone().read_only();
    } else {
        f.fields[1] = f.fields[1].clone().prefill("Book");
        f.fields[2] = f.fields[2].clone().prefill("yes");
    }
    Ok(f.plan(cx.clock, move |v| {
        let c = v.clock;
        let course = v.id(0).and_then(|i| cs.get(&i).cloned());
        let kind = v.choice_as(1, RequirementKind::parse);
        let title = v.text(3);
        let details = v.text(4);
        let required = v.bool(2);
        let res = refs(v.ids(5));
        v.stop()?;
        let (kind, title) = (kind?, title?);
        let Some(any) = &r else {
            let Some(course) = course else {
                v.problem(Some(0), "pick one from the list");
                return None;
            };
            let mut nr = v.ok(None, CourseRequirement::try_new(c, &course, kind, title, details, required))?;
            if !res.is_empty() {
                nr = v.at(5, nr.set_resources(c, res))?;
            }
            let id = nr.data().meta.id;
            return Some(save(move |tx| {
                Box::pin(async move {
                    tx.create_requirement(&nr).await?;
                    Ok(Some(id))
                })
            }));
        };
        let before = any.data().clone();
        let mut out: Vec<(&'static str, CourseRequirementData)> = vec![];
        let details_changed = (1..=4).any(|i| v.changed(i));
        macro_rules! res {
            ($s:expr) => {{
                let s = $s;
                if v.changed(5) {
                    let s = v.at(5, s.set_resources(c, res.clone()))?;
                    out.push(("set_resources", s.data().clone()));
                }
            }};
        }
        match any.clone() {
            AnyCourseRequirement::Needed(mut x) => {
                if details_changed {
                    x = v.ok(None, x.try_update(c, kind, title, details, required))?;
                    out.push(("update", x.data().clone()));
                }
                res!(x)
            }
            AnyCourseRequirement::Acquired(x) => {
                if details_changed {
                    v.problem(None, "move it back to needed to change it");
                    return None;
                }
                res!(x)
            }
            AnyCourseRequirement::NotNeeded(x) => {
                if details_changed {
                    v.problem(None, "move it back to needed to change it");
                    return None;
                }
                res!(x)
            }
        }
        Some(save_steps!(before.clone(), out, before.meta.id, save_requirement))
    }))
}
