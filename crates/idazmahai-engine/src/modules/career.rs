//! Career: Prospects (researched, ready, applied to) · Applications (through their stages to an
//! offer, which is accepted or declined) · Positions.

use std::collections::HashMap;

use idazmahai_core::career::{
    AnyJobApplication, AnyJobProspect, Compensation, JobApplication, JobApplicationData, JobApplicationStatus,
    JobCompensationType, JobPosition, JobProspect, JobProspectData, JobProspectStatus, NewJobPosition, NewJobProspect,
    PositionPhase, PreApply, ProspectEdit, WorkMode,
};
use idazmahai_core::time::{Clock, Date, DateTime};
use idazmahai_core::{DomainError, DomainResult, Id, Ref};
use idazmahai_store::StoreResult;
use rust_decimal::Decimal;

use super::common::*;
use crate::action::Action;
use crate::form::{Creates, END_OF_DAY, Field, Form, Kind, Opt, Peers, Vals, save, split_camel};
use crate::limits::{At, Limits};
use crate::save_steps;
use crate::screen::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Which {
    Prospects,
    Applications,
    Positions,
}

/// One Career sub-view.
pub struct Career(Which);

/// The Career sub-views.
pub fn views() -> Vec<Box<dyn View>> {
    [Which::Prospects, Which::Applications, Which::Positions]
        .into_iter()
        .map(|w| Box::new(Career(w)) as Box<dyn View>)
        .collect()
}

/// Runs `$body` with `$x` bound to the application if it is still open (Applied …
/// Offer); otherwise a wrong-state error naming `$action`.
macro_rules! on_open {
    ($a:expr, $action:expr, |$x:ident| $body:expr) => {
        match $a {
            AnyJobApplication::Applied($x) => $body,
            AnyJobApplication::Screening($x) => $body,
            AnyJobApplication::Interviewing($x) => $body,
            AnyJobApplication::Offer($x) => $body,
            o => Err(DomainError::wrong_state(o.data().application_status, $action)),
        }
    };
}

fn per(p: JobCompensationType) -> &'static str {
    if p == JobCompensationType::Hourly { "hour" } else { "year" }
}

/// `78000 – 92000 EUR / year`; one amount when both ends are the same.
fn comp_text(c: &Compensation) -> String {
    let (lo, hi) = (c.range.min().amount().normalize(), c.range.max().amount().normalize());
    let range = if lo == hi { lo.to_string() } else { format!("{lo} – {hi}") };
    format!("{range} {} / {}", c.range.min().currency().code(), per(c.period))
}

/// Days before a deadline from which it is shown as close.
const SOON: i32 = 7;

/// How pressing an open deadline is.
fn urgency(c: &dyn Clock, by: DateTime) -> Tone {
    if by < c.now_civil() {
        Tone::Error
    } else if (by.date() - c.today()).get_days() <= SOON {
        Tone::Warn
    } else {
        Tone::Fg
    }
}

fn prospects(cx: &Ctx<'_>) -> StoreResult<HashMap<Id, JobProspectData>> {
    Ok(all::<JobProspectData>(cx, true)?.into_iter().map(|p| (p.meta.id, p)).collect())
}

fn prospect_item(p: &JobProspectData, n: &Names, c: &dyn Clock) -> Item {
    let (glyph, tone) = match p.status {
        JobProspectStatus::Researching => ("?", Tone::Fg),
        JobProspectStatus::ReadyToApply => ("●", Tone::Accent),
        JobProspectStatus::Applied => ("✓", Tone::Ok),
        JobProspectStatus::Abandoned => ("✗", Tone::Dim),
    };
    let open = matches!(p.status, JobProspectStatus::Researching | JobProspectStatus::ReadyToApply);
    let by = p.apply_by.filter(|_| open).map_or(Tone::Dim, |d| urgency(c, d));
    let not_open = open && p.available_from.is_some_and(|d| d > c.now_civil());
    let status = split_camel(p.status.as_str());
    let pay = p.estimated_compensation.as_ref().map(comp_text);
    let mut d = vec![Detail::Heading(p.role_title.as_str().into()), Detail::Text(p.company_name.as_str().into())];
    d.push(Detail::Gap);
    d.push(Detail::Kv("Status".into(), status.clone(), tone));
    d.push(kv("Pay", pay.clone().unwrap_or_else(|| "—".into())));
    d.push(kv("Work mode", split_camel(p.work_mode.as_str())));
    if let Some(a) = p.available_from {
        d.push(Detail::Kv("Opens".into(), dt(a), if not_open { Tone::Warn } else { Tone::Fg }));
    }
    if let Some(a) = p.apply_by {
        d.push(Detail::Kv("Apply by".into(), dt(a), if open { by } else { Tone::Fg }));
    }
    d.push(Detail::Gap);
    d.push(Detail::Heading("Description".into()));
    d.push(Detail::Text(p.description.as_str().into()));
    d.push(n.attached("Location", p.location.as_slice()));
    d.push(n.attached("Contacts", &p.contacts));
    d.extend(ref_details(n, &p.tags, &p.resources));
    Item {
        id: p.meta.id,
        record: "JobProspect",
        glyph: (glyph, tone),
        cells: vec![
            Cell::text(p.role_title.as_str()),
            Cell::text(p.company_name.as_str()),
            Cell::text(status.clone()).tone(tone),
            Cell::keyed(p.apply_by.map(dt).unwrap_or_default(), p.apply_by.map_or(Key::None, dt_key)).tone(by),
            Cell::keyed(p.available_from.map(dt).unwrap_or_default(), p.available_from.map_or(Key::None, dt_key))
                .tone(if not_open { Tone::Warn } else { Tone::Dim }),
            Cell::text(split_camel(p.work_mode.as_str())).dim(),
            Cell::keyed(
                pay.unwrap_or_default(),
                p.estimated_compensation.as_ref().map_or(Key::None, |c| money_key(c.range.max())),
            )
            .dim(),
            Cell::text(n.opt(&p.location)).dim(),
            Cell::text(n.list(&p.tags)).dim(),
        ],
        status,
        title: format!("{} · {}", p.role_title.as_str(), p.company_name.as_str()),
        details: d,
        archived: p.meta.archived_at.is_some(),
    }
}

fn stage_tone(s: JobApplicationStatus) -> Tone {
    use JobApplicationStatus as S;
    match s {
        S::Applied | S::Screening => Tone::Fg,
        S::Interviewing => Tone::Accent,
        S::Offer | S::Accepted => Tone::Ok,
        S::Rejected => Tone::Error,
        S::Declined | S::Withdrawn => Tone::Dim,
    }
}

fn app_item(a: &JobApplicationData, prospect: Option<&JobProspectData>, n: &Names, c: &dyn Clock) -> Item {
    let role = prospect.map(|p| p.role_title.as_str()).unwrap_or_default();
    let company = prospect.map(|p| p.company_name.as_str()).unwrap_or_default();
    let title = format!("{role} · {company}");
    let stage = split_camel(a.application_status.as_str());
    let tone = stage_tone(a.application_status);
    let respond = a.response_required_by.map_or(Tone::Dim, |r| urgency(c, r));
    let mut d = vec![Detail::Heading(role.into()), Detail::Text(company.into()), Detail::Gap];
    d.push(Detail::Kv("Status".into(), stage.clone(), tone));
    d.push(kv("Applied", dt(a.applied_at)));
    if let Some(r) = a.response_required_by {
        d.push(Detail::Kv("Respond by".into(), format!("{} ({})", dt(r), rel_days(c.today(), r.date())), respond));
    }
    if let Some(f) = a.last_feedback_date {
        d.push(kv("Last feedback", format!("{f} ({})", rel_days(c.today(), f))));
    }
    d.push(Detail::Gap);
    d.push(Detail::Heading("Stage timeline".into()));
    d.extend(a.status_log.iter().rev().enumerate().map(|(i, e)| {
        let tone = if i == 0 { stage_tone(e.status) } else { Tone::Fg };
        Detail::Kv(split_camel(e.status.as_str()), dt(e.on), tone)
    }));
    d.push(Detail::Gap);
    d.push(Detail::Heading("Application".into()));
    d.push(Detail::Markdown(a.application_form.as_str().into()));
    let linked =
        prospect.map(|p| Linked { id: p.meta.id, title: title.clone(), detail: split_camel(p.status.as_str()) });
    d.push(Detail::Attached("Prospect", linked.into_iter().collect()));
    d.push(n.attached("Tags", &a.tags));
    Item {
        id: a.meta.id,
        record: "JobApplication",
        glyph: ("◆", tone),
        cells: vec![
            Cell::text(title.clone()),
            Cell::text(stage.clone()).tone(tone),
            Cell::keyed(a.applied_at.date().to_string(), dt_key(a.applied_at)).dim(),
            Cell::keyed(
                a.response_required_by.map(dt).unwrap_or_default(),
                a.response_required_by.map_or(Key::None, dt_key),
            )
            .tone(respond),
            Cell::keyed(
                a.last_feedback_date.map(|d| d.to_string()).unwrap_or_default(),
                a.last_feedback_date.map_or(Key::None, date_key),
            )
            .dim(),
            Cell::text(n.list(&a.tags)).dim(),
        ],
        status: stage,
        title,
        details: d,
        archived: a.meta.archived_at.is_some(),
    }
}

/// Whole years and months from `a` to `b` (`2 yr 10 mo`), or days within the first month.
fn time_between(a: Date, b: Date) -> String {
    let Ok(s) = a.until((jiff::Unit::Year, b)) else { return String::new() };
    match (s.get_years(), s.get_months()) {
        (0, 0) => format!("{} d", s.get_days()),
        (0, m) => format!("{m} mo"),
        (y, 0) => format!("{y} yr"),
        (y, m) => format!("{y} yr {m} mo"),
    }
}

fn position_item(p: &JobPosition, company: &str, n: &Names, c: &dyn Clock) -> Item {
    let phase = p.phase(c);
    let tone = match phase {
        PositionPhase::Current => Tone::Ok,
        PositionPhase::Upcoming => Tone::Accent,
        PositionPhase::Ended => Tone::Dim,
    };
    let pay = format!("{} / {}", money(&p.compensation), per(p.pay_period));
    let end = p.end.map_or_else(|| "Present".into(), |e| e.to_string());
    let today = c.today();
    let until = p.end.filter(|e| *e < today).unwrap_or(today);
    let end_tone = if p.end.is_none() { Tone::Ok } else { Tone::Fg };
    let mut d = vec![Detail::Heading(p.title.as_str().into()), Detail::Text(company.into()), Detail::Gap];
    d.push(Detail::Kv("Status".into(), format!("{phase:?}"), tone));
    if until >= p.start {
        let side = if p.end.is_some_and(|e| e < today) { "spent in the role" } else { "in the role" };
        d.push(Detail::Big {
            value: time_between(p.start, until),
            unit: "",
            icon: None,
            side: vec![side.into()],
            tone: Tone::Fg,
        });
        d.push(Detail::Gap);
    }
    d.push(kv("Start", p.start.to_string()));
    d.push(Detail::Kv("End".into(), end.clone(), end_tone));
    d.push(kv("Pay", pay.clone()));
    d.push(kv("Hours per week", p.weekly_hours.normalize().to_string()));
    d.push(kv("Work mode", split_camel(p.work_mode.as_str())));
    d.push(n.attached("Contacts", &p.contacts));
    d.push(n.attached("Location", p.location.as_slice()));
    d.extend(ref_details(n, &p.tags, &p.resources));
    Item {
        id: p.meta.id,
        record: "JobPosition",
        glyph: ("■", tone),
        cells: vec![
            Cell::text(p.title.as_str()),
            Cell::text(company),
            Cell::keyed(p.start.to_string(), date_key(p.start)),
            Cell::keyed(end, p.end.map_or(Key::None, date_key)).tone(end_tone),
            Cell::keyed(pay, money_key(&p.compensation)).dim(),
            Cell::keyed(
                p.weekly_hours.normalize().to_string(),
                Key::Num(p.weekly_hours.to_string().parse().unwrap_or(0.0)),
            )
            .dim(),
            Cell::text(split_camel(p.work_mode.as_str())).dim(),
            Cell::text(n.opt(&p.location)).dim(),
        ],
        status: format!("{phase:?}"),
        title: p.title.as_str().into(),
        details: d,
        archived: p.meta.archived_at.is_some(),
    }
}

impl View for Career {
    fn name(&self) -> &'static str {
        match self.0 {
            Which::Prospects => "Prospects",
            Which::Applications => "Applications",
            Which::Positions => "Positions",
        }
    }
    fn columns(&self) -> Vec<Col> {
        match self.0 {
            Which::Prospects => vec![
                always("Role", W::Flex(16)).about("The job's title."),
                always("Company", W::Fixed(16)).about("Who is hiring."),
                on("Status", W::Fixed(16))
                    .badge()
                    .about("Where you are with it: researching, ready to apply, applied or abandoned."),
                on("Apply by", W::Fixed(16)).about("The deadline for applying. Amber in its last week, red once past."),
                off("Opens", W::Fixed(16)).about("When applications open. Amber until then."),
                on("Work mode", W::Fixed(9)).about("On site, remote or hybrid."),
                off("Pay", W::Fixed(26)).number().about("The expected pay, from and to, per hour or per year."),
                off("Location", W::Fixed(14)).about("Where the work is done."),
                off("Tags", W::Fixed(16)).about("Short labels for grouping prospects."),
            ],
            Which::Applications => vec![
                always("Role and company", W::Flex(20)).about("What you applied for, and where."),
                always("Stage", W::Fixed(14))
                    .badge()
                    .about("How far it has come, from applied to an offer, or how it ended."),
                on("Applied", W::Fixed(10)).about("The day you sent it."),
                on("Respond by", W::Fixed(16))
                    .about("When the company expects your answer. Amber in its last week, red once past."),
                off("Last feedback", W::Fixed(12)).about("The last day you heard from them."),
                off("Tags", W::Fixed(16)).about("Short labels for grouping applications."),
            ],
            Which::Positions => vec![
                always("Title", W::Flex(16)).about("The job's title."),
                always("Company", W::Fixed(16)).about("Where you work or worked."),
                on("Start", W::Fixed(10)).about("The first day."),
                on("End", W::Fixed(10)).about("The last day, or Present while there is none."),
                on("Pay", W::Fixed(21)).number().about("What it pays, per hour or per year."),
                off("Hours", W::Fixed(5)).number().about("Hours per week."),
                off("Work mode", W::Fixed(9)).about("On site, remote or hybrid."),
                off("Location", W::Fixed(14)).about("Where the work is done."),
            ],
        }
    }
    fn load(&self, cx: &Ctx<'_>, archived: bool) -> StoreResult<Vec<Item>> {
        let c = cx.clock;
        let n = Names::load(cx)?;
        match self.0 {
            Which::Prospects => {
                let mut v: Vec<JobProspectData> = all(cx, archived)?;
                let order = |s: JobProspectStatus| match s {
                    JobProspectStatus::ReadyToApply => 0,
                    JobProspectStatus::Researching => 1,
                    JobProspectStatus::Applied => 2,
                    JobProspectStatus::Abandoned => 3,
                };
                v.sort_by_key(|p| (order(p.status), p.apply_by.is_none(), p.apply_by));
                Ok(v.iter().map(|p| prospect_item(p, &n, c)).collect())
            }
            Which::Applications => {
                let ps = prospects(cx)?;
                let mut v: Vec<JobApplicationData> = all(cx, archived)?;
                // The furthest along first, as an offer waits for an answer; then the latest.
                let left = |s: JobApplicationStatus| match s {
                    JobApplicationStatus::Offer => 0,
                    JobApplicationStatus::Interviewing => 1,
                    JobApplicationStatus::Screening => 2,
                    JobApplicationStatus::Applied => 3,
                    _ => 4,
                };
                v.sort_by_key(|a| (left(a.application_status), std::cmp::Reverse(a.applied_at)));
                Ok(v.iter().map(|a| app_item(a, ps.get(&a.job_prospect_id.id), &n, c)).collect())
            }
            Which::Positions => {
                let ps = prospects(cx)?;
                let apps: HashMap<Id, Id> = all::<JobApplicationData>(cx, true)?
                    .into_iter()
                    .map(|a| (a.meta.id, a.job_prospect_id.id))
                    .collect();
                let mut v: Vec<JobPosition> = all(cx, archived)?;
                v.sort_by_key(|p| std::cmp::Reverse(p.start));
                Ok(v.iter()
                    .map(|p| {
                        let company = apps
                            .get(&p.job_application_id.id)
                            .and_then(|pid| ps.get(pid))
                            .map(|p| p.company_name.as_str().to_string())
                            .unwrap_or_default();
                        position_item(p, &company, &n, c)
                    })
                    .collect())
            }
        }
    }
    fn actions(&self) -> Vec<(Action, &'static str)> {
        match self.0 {
            Which::Prospects => vec![
                (Action::MarkReady, "ready"),
                (Action::Apply, "apply"),
                (Action::Revive, "revive"),
                (Action::BackToResearch, "back to research"),
                (Action::Abandon, "abandon"),
            ],
            Which::Applications => vec![
                (Action::NextStage, "next stage"),
                (Action::RecordOffer, "offer"),
                (Action::Accept, "accept"),
                (Action::Decline, "decline"),
                (Action::Reject, "rejected"),
                (Action::Withdraw, "withdraw"),
                (Action::RecordFeedback, "feedback"),
            ],
            Which::Positions => vec![(Action::EndPosition, "end")],
        }
    }
    fn actions_for(&self, it: Option<&Item>) -> Vec<(Action, &'static str)> {
        use Action::*;
        let Some(it) = it else { return vec![] };
        // The likeliest one first.
        let ok: &[Action] = match (self.0, it.status.as_str()) {
            (Which::Prospects, "Researching") => &[MarkReady, Abandon],
            (Which::Prospects, "Ready to apply") => &[Apply, BackToResearch, Abandon],
            (Which::Prospects, "Abandoned") => &[Revive],
            (Which::Applications, "Applied" | "Screening") => &[NextStage, RecordFeedback, Reject, Withdraw],
            // The next stage is the offer; NextStage also dates it.
            (Which::Applications, "Interviewing") => &[RecordOffer, RecordFeedback, Reject, Withdraw, NextStage],
            (Which::Applications, "Offer") => &[Accept, Decline, RecordFeedback, Withdraw, Reject],
            // Without an end date the cell has nothing to sort by.
            (Which::Positions, _) if it.cells[3].key == Key::None => &[EndPosition],
            _ => &[],
        };
        let all = self.actions();
        ok.iter().filter_map(|a| all.iter().find(|(x, _)| x == a).copied()).collect()
    }
    fn empty(&self) -> &'static str {
        match self.0 {
            Which::Prospects => "no job prospects yet",
            Which::Applications => "no applications: apply to a prospect that is ready",
            Which::Positions => "no positions: accept an offer in Applications",
        }
    }
    fn new_form(&self, cx: &Ctx<'_>) -> StoreResult<Option<Form>> {
        match self.0 {
            Which::Prospects => prospect_form(cx, None).map(Some),
            _ => Ok(None),
        }
    }
    fn edit_form(&self, cx: &Ctx<'_>, it: &Item) -> StoreResult<Option<Form>> {
        let id = it.id;
        Ok(Some(match self.0 {
            Which::Prospects => prospect_form(cx, Some(cx.db.peek(async |tx| tx.load_prospect(id).await)?))?,
            Which::Applications => app_form(cx, cx.db.peek(async |tx| tx.load_application(id).await)?)?,
            Which::Positions => match get::<JobPosition>(cx, id)? {
                Some(p) => position_form(cx, p)?,
                None => return Ok(None),
            },
        }))
    }
    fn act(&self, cx: &Ctx<'_>, action: Action, it: Option<&Item>) -> Act {
        let Some(it) = it else { return Act::Unhandled };
        let (id, c) = (it.id, cx.clock);
        let now = c.now_civil();
        match (self.0, action) {
            (Which::Prospects, Action::MarkReady) => prospect_step(cx, id, "mark_ready", |p| match p {
                AnyJobProspect::Researching(p) => Ok(p.try_mark_ready(c, now)?.into_data()),
                o => Err(DomainError::wrong_state(o.data().status, "mark ready")),
            }),
            (Which::Prospects, Action::BackToResearch) => prospect_step(cx, id, "back_to_research", |p| match p {
                AnyJobProspect::ReadyToApply(p) => Ok(p.try_back_to_research(c, now)?.into_data()),
                o => Err(DomainError::wrong_state(o.data().status, "go back to research")),
            }),
            (Which::Prospects, Action::Abandon) => prospect_step(cx, id, "abandon", |p| match p {
                AnyJobProspect::Researching(p) => Ok(p.try_abandon(c, now)?.into_data()),
                AnyJobProspect::ReadyToApply(p) => Ok(p.try_abandon(c, now)?.into_data()),
                o => Err(DomainError::wrong_state(o.data().status, "abandon")),
            }),
            (Which::Prospects, Action::Revive) => prospect_step(cx, id, "revive", |p| match p {
                AnyJobProspect::Abandoned(p) => Ok(p.try_revive(c, now)?.into_data()),
                o => Err(DomainError::wrong_state(o.data().status, "revive")),
            }),
            (Which::Prospects, Action::Apply) => match cx.db.peek(async |tx| tx.load_prospect(id).await) {
                Ok(AnyJobProspect::ReadyToApply(p)) => Act::Form(Box::new(apply_form(cx, p))),
                Ok(o) => Act::Err(format!(
                    "mark it ready first; it is {}",
                    split_camel(o.data().status.as_str()).to_lowercase()
                )),
                Err(e) => Act::Err(store_msg(&e)),
            },
            (Which::Applications, Action::NextStage) => {
                Act::Ask(Ask::new(next_stage(it), Kind::DateTime, "advance").prefill(dt(now)).limits(app_limits(
                    cx,
                    id,
                    |a| a.status_log.last().map(|e| At::Moment(e.on)),
                    "must be after the previous stage",
                )))
            }
            (Which::Applications, Action::RecordOffer) => Act::Ask(
                Ask::new("offer received: respond by", Kind::DateTime, "offer")
                    .button("Save offer")
                    .hint("empty if there is no deadline")
                    .limits(Limits::any().after(At::Now, "must be in the future")),
            ),
            (Which::Applications, Action::Accept) => match cx.db.peek(async |tx| tx.load_application(id).await) {
                Ok(AnyJobApplication::Offer(a)) => match accept_form(cx, a) {
                    Ok(f) => Act::Form(Box::new(f)),
                    Err(e) => Act::Err(store_msg(&e)),
                },
                Ok(o) => Act::Err(format!(
                    "only an offer can be accepted; this is {}",
                    o.data().application_status.as_str().to_lowercase()
                )),
                Err(e) => Act::Err(store_msg(&e)),
            },
            (Which::Applications, Action::Decline) => app_step(cx, id, "decline", |a| match a {
                AnyJobApplication::Offer(a) => Ok(a.try_decline(c, now)?.into_data()),
                o => Err(DomainError::wrong_state(o.data().application_status, "decline")),
            }),
            (Which::Applications, Action::Reject) => {
                app_step(cx, id, "reject", |a| on_open!(a, "mark rejected", |x| Ok(x.try_reject(c, now)?.into_data())))
            }
            (Which::Applications, Action::Withdraw) => {
                app_step(cx, id, "withdraw", |a| on_open!(a, "withdraw", |x| Ok(x.try_withdraw(c, now)?.into_data())))
            }
            (Which::Applications, Action::RecordFeedback) => Act::Ask(
                Ask::new("feedback received on", Kind::Date, "feedback").prefill(c.today().to_string()).limits(
                    app_limits(
                        cx,
                        id,
                        |a| Some(At::Day(a.applied_at.date())),
                        "must be on or after the day you applied",
                    ),
                ),
            ),
            (Which::Positions, Action::EndPosition) => {
                Act::Ask(Ask::new("last day", Kind::Date, "end").prefill(c.today().to_string()).limits(
                    match get::<JobPosition>(cx, id) {
                        Ok(Some(p)) => Limits::any().after(At::Day(p.start), "the end must be after the start"),
                        _ => Limits::any(),
                    },
                ))
            }
            _ => Act::Unhandled,
        }
    }
    fn answer(&self, cx: &Ctx<'_>, tag: &'static str, it: Option<&Item>, text: &str) -> Act {
        let Some(it) = it else { return Act::Unhandled };
        let (id, c) = (it.id, cx.clock);
        let datetime = |s: &str| crate::input::parse_datetime(s, c.now_civil(), END_OF_DAY).map_err(|e| e.to_string());
        let date = |s: &str| crate::input::parse_date(s, c.now_civil()).map_err(|e| e.to_string());
        match tag {
            "advance" => match datetime(text) {
                Ok(on) => app_step(cx, id, "advance", |a| match a {
                    AnyJobApplication::Applied(a) => Ok(a.try_to_screening(c, on)?.into_data()),
                    AnyJobApplication::Screening(a) => Ok(a.try_to_interviewing(c, on)?.into_data()),
                    AnyJobApplication::Interviewing(a) => Ok(a.try_receive_offer(c, on, None)?.into_data()),
                    o => Err(DomainError::wrong_state(o.data().application_status, "advance")),
                }),
                Err(e) => Act::Err(e),
            },
            "offer" => {
                let by = if text.trim().is_empty() {
                    None
                } else {
                    match datetime(text) {
                        Ok(d) => Some(d),
                        Err(e) => return Act::Err(e),
                    }
                };
                let now = c.now_civil();
                app_step(cx, id, "receive_offer", |a| match a {
                    AnyJobApplication::Interviewing(a) => Ok(a.try_receive_offer(c, now, by)?.into_data()),
                    o => Err(DomainError::wrong_state(o.data().application_status, "record an offer")),
                })
            }
            "feedback" => match date(text) {
                Ok(on) => app_step(cx, id, "record_feedback", |a| {
                    on_open!(a, "record feedback", |x| Ok(x.try_record_feedback(c, on)?.into_data()))
                }),
                Err(e) => Act::Err(e),
            },
            "end" => match date(text) {
                Ok(on) => {
                    let r = cx.db.write(async |tx| {
                        let p: JobPosition = tx.load(id).await?;
                        let after = p.clone().try_end(c, on)?;
                        tx.save_position("end", &p, &after).await
                    });
                    Act::from(r, "position ended")
                }
                Err(e) => Act::Err(e),
            },
            _ => Act::Unhandled,
        }
    }
}

/// What moving `it` on is called.
fn next_stage(it: &Item) -> &'static str {
    match it.status.as_str() {
        "Applied" => "moved to screening on",
        "Screening" => "started interviewing on",
        "Interviewing" => "offer received on",
        _ => "moved to the next stage on",
    }
}

/// From a point in an application's history up to now.
fn app_limits(cx: &Ctx<'_>, id: Id, first: fn(&JobApplicationData) -> Option<At>, why: &str) -> Limits {
    let Ok(Some(a)) = get::<JobApplicationData>(cx, id) else { return Limits::any().not_future(At::Now) };
    let l = Limits::any().not_future(At::NowIn(a.tz.tz()));
    match first(&a) {
        Some(at) => l.from(at, why),
        None => l,
    }
}

fn prospect_step(
    cx: &Ctx<'_>,
    id: Id,
    action: &'static str,
    f: impl FnOnce(AnyJobProspect) -> DomainResult<JobProspectData>,
) -> Act {
    let r = cx.db.write(async |tx| {
        let p = tx.load_prospect(id).await?;
        let before = p.data().clone();
        let after = f(p)?;
        tx.save_prospect(action, &before, &after).await
    });
    Act::from(r, action.replace('_', " "))
}

fn app_step(
    cx: &Ctx<'_>,
    id: Id,
    action: &'static str,
    f: impl FnOnce(AnyJobApplication) -> DomainResult<JobApplicationData>,
) -> Act {
    let r = cx.db.write(async |tx| {
        let a = tx.load_application(id).await?;
        let before = a.data().clone();
        let after = f(a)?;
        tx.save_application(action, &before, &after).await
    });
    Act::from(r, action.replace('_', " "))
}

// ───────────────────────────── forms ─────────────────────────────

const P_ROLE: usize = 0;
const P_COMPANY: usize = 1;
const P_DESC: usize = 2;
const P_OPENS: usize = 3;
const P_APPLY_BY: usize = 4;
const P_MODE: usize = 5;
const P_PAY_MIN: usize = 6;
const P_PAY_MAX: usize = 7;
const P_PERIOD: usize = 8;
const P_LOC: usize = 9;
const P_CONTACTS: usize = 10;
const P_TAGS: usize = 11;
const P_RES: usize = 12;

fn period_opts() -> Vec<Opt> {
    vec![Opt::new("Annually", "Year"), Opt::new("Hourly", "Hour")]
}

fn prospect_form(cx: &Ctx<'_>, p: Option<AnyJobProspect>) -> StoreResult<Form> {
    let d = p.as_ref().map(|p| p.data().clone());
    let g = |f: fn(&JobProspectData) -> Option<String>| d.as_ref().and_then(f);
    let mut f = Form::new(
        d.as_ref().map_or("New prospect".into(), |d| format!("Edit prospect — {}", d.role_title.as_str())),
        "prospect",
        d.is_none(),
    )
    .field(Field::new("Role", Kind::Text).req().saved(g(|d| Some(d.role_title.as_str().into()))))
    .field(Field::new("Company", Kind::Text).thirds(1).req().saved(g(|d| Some(d.company_name.as_str().into()))))
    .field(Field::new("Description", Kind::Long).req().saved(g(|d| Some(d.description.as_str().into()))))
    .field(Field::new("Opens", Kind::DateTime).saved(g(|d| d.available_from.map(dt))))
    .field(Field::new("Apply by", Kind::DateTime).saved(g(|d| d.apply_by.map(dt))))
    .field(
        Field::new("Work mode", Kind::Choice)
            .req()
            .opts(Opt::enums(WorkMode::ALL))
            .saved(g(|d| Some(d.work_mode.as_str().into()))),
    )
    .field(
        Field::new("Pay from", Kind::Money)
            .saved(g(|d| d.estimated_compensation.as_ref().map(|c| money_input(c.range.min())))),
    )
    .field(
        Field::new("Pay to", Kind::Money)
            .saved(g(|d| d.estimated_compensation.as_ref().map(|c| money_input(c.range.max())))),
    )
    .field(
        Field::new("Pay per", Kind::Choice)
            .opts(period_opts())
            .saved(g(|d| d.estimated_compensation.as_ref().map(|c| c.period.as_str().into()))),
    )
    .field(
        Field::new("Location", Kind::Choice)
            .opts(location_opts(cx)?)
            .creates(Creates::Location)
            .saved(g(|d| key(&d.location))),
    )
    .field(
        Field::new("Contacts", Kind::Multi)
            .opts(contact_opts(cx)?)
            .creates(Creates::Contact)
            .saved(g(|d| keys(&d.contacts))),
    )
    .field(Field::new("Tags", Kind::Multi).opts(tag_opts(cx)?).creates(Creates::Tag).saved(g(|d| keys(&d.tags))))
    .field(
        Field::new("Links", Kind::Multi)
            .opts(resource_opts(cx)?)
            .creates(Creates::Resource)
            .saved(g(|d| keys(&d.resources))),
    );
    if d.is_none() {
        f.fields[P_MODE] = f.fields[P_MODE].clone().prefill("Remote");
        f.fields[P_PERIOD] = f.fields[P_PERIOD].clone().prefill("Annually");
    }
    let rules = [("JP1", P_LOC), ("JP2", P_PAY_MAX), ("R1", P_PAY_MAX), ("JP5", P_APPLY_BY), ("JP6", P_OPENS)];
    let f = f.limit(P_APPLY_BY, |p| match p.at(P_OPENS) {
        Some(o) => Limits::any().after(At::Moment(o), "apply by must be after it opens"),
        None => Limits::any(),
    });
    Ok(f.rules(&rules).plan(cx.clock, move |v| {
        let c = v.clock;
        let (role, company, desc) = (v.text(P_ROLE), v.text(P_COMPANY), v.text(P_DESC));
        let (apply_by, opens) = (v.datetime(P_APPLY_BY, END_OF_DAY), v.datetime(P_OPENS, crate::form::START_OF_DAY));
        let mode = v.choice_as(P_MODE, WorkMode::parse);
        let (min, max) = (v.money(P_PAY_MIN, None), v.money(P_PAY_MAX, None));
        let period = v.raw(P_PERIOD).and_then(|_| v.choice_as(P_PERIOD, JobCompensationType::parse));
        let loc = v.raw(P_LOC).and_then(|_| v.id(P_LOC)).map(Ref::new);
        let (contacts, tags, res) = (refs(v.ids(P_CONTACTS)), refs(v.ids(P_TAGS)), refs(v.ids(P_RES)));
        needs_location(v, P_LOC, mode, loc.is_some());
        if let (Some(lo), Some(hi)) = (&min, &max)
            && lo.currency() == hi.currency()
            && lo.amount() > hi.amount()
        {
            v.problem(Some(P_PAY_MAX), "pay from can't be more than pay to");
        }
        v.stop()?;
        let comp = match (min, max) {
            (None, None) => None,
            (Some(lo), Some(hi)) => {
                let per = period.unwrap_or(JobCompensationType::Annually);
                Some(v.at(P_PAY_MAX, Compensation::new(lo, hi, per))?)
            }
            (None, _) => {
                v.problem(Some(P_PAY_MIN), "give both ends of the range (or neither)");
                return None;
            }
            (_, None) => {
                v.problem(Some(P_PAY_MAX), "give both ends of the range (or neither)");
                return None;
            }
        };
        let (role, company, desc, mode) = (role?, company?, desc?, mode?);
        let Some(any) = &p else {
            let n = NewJobProspect {
                role_title: role,
                company_name: company,
                description: desc,
                apply_by,
                estimated_compensation: comp,
                work_mode: mode,
                available_from: opens,
                location: loc,
                on: c.now_civil(),
            };
            let mut np = v.ok(None, JobProspect::try_new(c, n))?;
            if !contacts.is_empty() {
                np = v.at(P_CONTACTS, np.set_contacts(c, contacts))?;
            }
            if !tags.is_empty() {
                np = v.at(P_TAGS, np.set_tags(c, tags))?;
            }
            if !res.is_empty() {
                np = v.at(P_RES, np.set_resources(c, res))?;
            }
            let id = np.data().meta.id;
            return Some(save(move |tx| {
                Box::pin(async move {
                    tx.create_prospect(&np).await?;
                    Ok(Some(id))
                })
            }));
        };
        let before = any.data().clone();
        let edit = ProspectEdit {
            role_title: role,
            company_name: company,
            description: desc,
            apply_by,
            estimated_compensation: comp,
            work_mode: mode,
            available_from: opens,
            location: loc,
        };
        let details_changed = (P_ROLE..=P_LOC).any(|i| v.changed(i));
        let mut out = vec![];
        macro_rules! lists {
            ($p:expr) => {{
                let mut p = $p;
                if v.changed(P_CONTACTS) {
                    p = v.at(P_CONTACTS, p.set_contacts(c, contacts.clone()))?;
                    out.push(("set_contacts", p.data().clone()));
                }
                if v.changed(P_TAGS) {
                    p = v.at(P_TAGS, p.set_tags(c, tags.clone()))?;
                    out.push(("set_tags", p.data().clone()));
                }
                if v.changed(P_RES) {
                    p = v.at(P_RES, p.set_resources(c, res.clone()))?;
                    out.push(("set_resources", p.data().clone()));
                }
                let _ = p;
            }};
        }
        fn upd<S: PreApply>(
            p: JobProspect<S>,
            v: &mut Vals<'_>,
            e: ProspectEdit,
            changed: bool,
            out: &mut Vec<(&'static str, JobProspectData)>,
        ) -> Option<JobProspect<S>> {
            if !changed {
                return Some(p);
            }
            let p = v.ok(None, p.try_update(v.clock, e))?;
            out.push(("update", p.data().clone()));
            Some(p)
        }
        match any.clone() {
            AnyJobProspect::Researching(x) => lists!(upd(x, v, edit, details_changed, &mut out)?),
            AnyJobProspect::ReadyToApply(x) => lists!(upd(x, v, edit, details_changed, &mut out)?),
            AnyJobProspect::Applied(x) => {
                if details_changed {
                    v.problem(None, "an applied prospect's details are fixed");
                    return None;
                }
                lists!(x)
            }
            AnyJobProspect::Abandoned(x) => {
                if details_changed {
                    v.problem(None, "revive the prospect to change it");
                    return None;
                }
                lists!(x)
            }
        }
        Some(save_steps!(before.clone(), out, before.meta.id, save_prospect))
    }))
}

/// Says so when a job that isn't remote has no location, before the core refuses it.
fn needs_location(v: &mut Vals<'_>, field: usize, mode: Option<WorkMode>, has: bool) {
    if !has && mode.is_some_and(|m| m != WorkMode::Remote) {
        v.problem(Some(field), "add a location unless the job is remote");
    }
}

/// Weekly hours, more than 0 and at most the 168 a week has.
fn weekly_hours(v: &mut Vals<'_>, field: usize) -> Option<Decimal> {
    let h = v.decimal(field)?;
    if h <= Decimal::ZERO || h > Decimal::from(168) {
        v.problem(Some(field), "hours per week must be more than 0 and at most 168");
        return None;
    }
    Some(h)
}

/// The application form for a ReadyToApply prospect.
fn apply_form(cx: &Ctx<'_>, p: JobProspect<idazmahai_core::career::ReadyToApply>) -> Form {
    let title = format!("Apply — {} · {}", p.data().role_title.as_str(), p.data().company_name.as_str());
    let f = Form::new(title, "application", true)
        .field(Field::new("Application", Kind::Long).req())
        .field(Field::new("Applied on", Kind::DateTime).req().prefill(dt(cx.clock.now_civil())));
    let mut limits = Limits::any().not_future(At::NowIn(p.data().tz.tz()));
    if let Some(o) = p.data().available_from {
        limits = limits.from(At::Moment(o), format!("applications open on {}", dt(o)));
    }
    if let Some(r) = p.data().ready_since() {
        limits = limits.from(At::Moment(r), format!("you marked it ready on {}", dt(r)));
    }
    let f = f.limit(1, move |_| limits.clone());
    f.rules(&[("JP6", 1), ("JA2", 1)]).plan(cx.clock, move |v| {
        let c = v.clock;
        let form = v.markdown(0);
        let on = v.datetime(1, END_OF_DAY);
        v.stop()?;
        let (form, on) = (form?, on?);
        let (after, app) = v.ok(Some(1), p.clone().try_apply(c, form, on))?;
        let before = p.clone();
        let id = app.data().meta.id;
        Some(save(move |tx| {
            Box::pin(async move {
                tx.apply_to_job(&before, &after, &app).await?;
                Ok(Some(id))
            })
        }))
    })
}

fn app_form(cx: &Ctx<'_>, a: AnyJobApplication) -> StoreResult<Form> {
    let d = a.data().clone();
    let f = Form::new("Edit application", "application", false)
        .field(Field::new("Application", Kind::Long).req().saved(Some(d.application_form.as_str())))
        .field(Field::new("Tags", Kind::Multi).opts(tag_opts(cx)?).creates(Creates::Tag).saved(keys(&d.tags)));
    Ok(f.plan(cx.clock, move |v| {
        let c = v.clock;
        let form = v.markdown(0);
        let tags = refs(v.ids(1));
        v.stop()?;
        let form = form?;
        let before = a.data().clone();
        let mut out: Vec<(&'static str, JobApplicationData)> = vec![];
        macro_rules! go {
            ($x:expr) => {{
                let mut x = $x;
                if v.changed(0) {
                    x = v.at(0, x.try_update_application_form(c, form.clone()))?;
                    out.push(("update_application_form", x.data().clone()));
                }
                if v.changed(1) {
                    x = v.at(1, x.set_tags(c, tags.clone()))?;
                    out.push(("set_tags", x.data().clone()));
                }
                let _ = x;
            }};
        }
        match a.clone() {
            AnyJobApplication::Applied(x) => go!(x),
            AnyJobApplication::Screening(x) => go!(x),
            AnyJobApplication::Interviewing(x) => go!(x),
            AnyJobApplication::Offer(x) => go!(x),
            AnyJobApplication::Accepted(x) => go!(x),
            AnyJobApplication::Declined(x) => go!(x),
            AnyJobApplication::Rejected(x) => go!(x),
            AnyJobApplication::Withdrawn(x) => go!(x),
        }
        Some(save_steps!(before.clone(), out, before.meta.id, save_application))
    }))
}

fn position_end(p: &Peers<'_>) -> Limits {
    match p.date(1) {
        Some(s) => Limits::any().after(At::Day(s), "the end must be after the start"),
        None => Limits::any(),
    }
}

/// The form for accepting an offer: the new position.
fn accept_form(cx: &Ctx<'_>, a: JobApplication<idazmahai_core::career::Offer>) -> StoreResult<Form> {
    let prospect: Option<JobProspectData> = get(cx, a.data().job_prospect_id.id)?;
    let (role, mode, loc, pay) = match &prospect {
        Some(p) => (
            Some(p.role_title.as_str().to_string()),
            p.work_mode.as_str().to_string(),
            key(&p.location),
            p.estimated_compensation.as_ref().map(|c| (money_input(c.range.max()), c.period.as_str().to_string())),
        ),
        None => (None, "Hybrid".into(), None, None),
    };
    let mut f = Form::new("Accept offer — new position", "position", true)
        .save_label("Accept and save")
        .field(Field::new("Title", Kind::Text).req())
        .field(Field::new("Start", Kind::Date).req().prefill(cx.clock.today().to_string()))
        .field(Field::new("End", Kind::Date))
        .range(1, 2)
        .field(Field::new("Pay", Kind::Money).req())
        .field(Field::new("Pay per", Kind::Choice).req().opts(period_opts()).prefill("Annually"))
        .field(Field::new("Hours per week", Kind::Decimal).req().prefill("40"))
        .field(Field::new("Work mode", Kind::Choice).req().opts(Opt::enums(WorkMode::ALL)).prefill(mode))
        .field(Field::new("Location", Kind::Choice).opts(location_opts(cx)?).creates(Creates::Location))
        .field(Field::new("Contacts", Kind::Multi).opts(contact_opts(cx)?).creates(Creates::Contact))
        .field(Field::new("Tags", Kind::Multi).opts(tag_opts(cx)?).creates(Creates::Tag))
        .field(Field::new("Links", Kind::Multi).opts(resource_opts(cx)?).creates(Creates::Resource));
    if let Some(r) = role {
        f.fields[0] = f.fields[0].clone().prefill(r);
    }
    if let Some((m, per)) = pay {
        f.fields[3] = f.fields[3].clone().prefill(m);
        f.fields[4] = f.fields[4].clone().prefill(per);
    }
    if let Some(l) = loc {
        f.fields[7] = f.fields[7].clone().prefill(l);
    }
    let f = f
        .limit(1, |_| Limits::any().from(At::Today, "must be on or after the day you accept (today)"))
        .limit(2, position_end);
    Ok(f.rules(&[("JPo2", 2), ("JPo3", 3), ("JPo4", 7)]).plan(cx.clock, move |v| position_plan_new(v, a.clone())))
}

fn position_plan_new(v: &mut Vals<'_>, a: JobApplication<idazmahai_core::career::Offer>) -> Option<crate::form::Out> {
    let c = v.clock;
    let title = v.text(0);
    let (start, end) = (v.date(1), v.date(2));
    let pay = v.money(3, None);
    let per = v.choice_as(4, JobCompensationType::parse);
    let hours = weekly_hours(v, 5);
    let mode = v.choice_as(6, WorkMode::parse);
    let loc = v.raw(7).and_then(|_| v.id(7)).map(Ref::new);
    let (contacts, tags, res) = (refs(v.ids(8)), refs(v.ids(9)), refs(v.ids(10)));
    needs_location(v, 7, mode, loc.is_some());
    v.stop()?;
    let (title, start, pay, per, hours, mode) = (title?, start?, pay?, per?, hours?, mode?);
    let n = NewJobPosition {
        title,
        start,
        end,
        compensation: pay,
        pay_period: per,
        weekly_hours: hours,
        work_mode: mode,
        location: loc,
    };
    let (after, mut pos) = v.ok(None, a.clone().try_accept(c, c.now_civil(), n))?;
    if !contacts.is_empty() {
        pos = v.at(8, pos.set_contacts(c, contacts))?;
    }
    if !tags.is_empty() {
        pos = v.at(9, pos.set_tags(c, tags))?;
    }
    if !res.is_empty() {
        pos = v.at(10, pos.set_resources(c, res))?;
    }
    let id = pos.meta.id;
    Some(save(move |tx| {
        Box::pin(async move {
            tx.accept(&a, &after, &pos).await?;
            Ok(Some(id))
        })
    }))
}

fn position_form(cx: &Ctx<'_>, p: JobPosition) -> StoreResult<Form> {
    let f = Form::new(format!("Edit position — {}", p.title.as_str()), "position", false)
        .field(Field::new("Title", Kind::Text).req().saved(Some(p.title.as_str())))
        .field(Field::new("Start", Kind::Date).read_only().saved(Some(p.start.to_string())))
        .field(Field::new("End", Kind::Date).saved(p.end.map(|e| e.to_string())))
        .range(1, 2)
        .field(Field::new("Pay", Kind::Money).req().saved(Some(money_input(&p.compensation))))
        .field(Field::new("Pay per", Kind::Choice).req().opts(period_opts()).saved(Some(p.pay_period.as_str())))
        .field(Field::new("Hours per week", Kind::Decimal).req().saved(Some(p.weekly_hours.normalize().to_string())))
        .field(
            Field::new("Work mode", Kind::Choice)
                .req()
                .opts(Opt::enums(WorkMode::ALL))
                .saved(Some(p.work_mode.as_str())),
        )
        .field(
            Field::new("Location", Kind::Choice)
                .opts(location_opts(cx)?)
                .creates(Creates::Location)
                .saved(key(&p.location)),
        )
        .field(
            Field::new("Contacts", Kind::Multi)
                .opts(contact_opts(cx)?)
                .creates(Creates::Contact)
                .saved(keys(&p.contacts)),
        )
        .field(Field::new("Tags", Kind::Multi).opts(tag_opts(cx)?).creates(Creates::Tag).saved(keys(&p.tags)))
        .field(
            Field::new("Links", Kind::Multi)
                .opts(resource_opts(cx)?)
                .creates(Creates::Resource)
                .saved(keys(&p.resources)),
        );
    Ok(f.limit(2, position_end).rules(&[("JPo2", 2), ("JPo3", 3), ("JPo4", 7)]).plan(cx.clock, move |v| {
        let c = v.clock;
        let title = v.text(0);
        let end = v.date(2);
        let pay = v.money(3, Some(p.compensation.currency()));
        let per = v.choice_as(4, JobCompensationType::parse);
        let hours = weekly_hours(v, 5);
        let mode = v.choice_as(6, WorkMode::parse);
        let loc = v.raw(7).and_then(|_| v.id(7)).map(Ref::new);
        let (contacts, tags, res) = (refs(v.ids(8)), refs(v.ids(9)), refs(v.ids(10)));
        needs_location(v, 7, mode, loc.is_some());
        v.stop()?;
        let (title, pay, per, hours, mode) = (title?, pay?, per?, hours?, mode?);
        let mut cur = p.clone();
        let mut out = vec![];
        if [0, 3, 4, 5, 6, 7].iter().any(|&i| v.changed(i)) {
            cur = v.ok(None, cur.try_update(c, title, pay, per, hours, mode, loc))?;
            out.push(("update", cur.clone()));
        }
        if v.changed(2) {
            if cur.end.is_some() {
                cur = v.at(2, cur.try_clear_end(c))?;
                out.push(("clear_end", cur.clone()));
            }
            if let Some(e) = end {
                cur = v.at(2, cur.try_end(c, e))?;
                out.push(("end", cur.clone()));
            }
        }
        if v.changed(8) {
            cur = v.at(8, cur.set_contacts(c, contacts))?;
            out.push(("set_contacts", cur.clone()));
        }
        if v.changed(9) {
            cur = v.at(9, cur.set_tags(c, tags))?;
            out.push(("set_tags", cur.clone()));
        }
        if v.changed(10) {
            cur = v.at(10, cur.set_resources(c, res))?;
            out.push(("set_resources", cur.clone()));
        }
        Some(save_steps!(p.clone(), out, p.meta.id, save_position))
    }))
}
