//! Career: Prospects (researched, ready, applied to) · Applications (through their stages to an
//! offer, which is accepted or declined) · Positions.

use std::collections::HashMap;

use idazmahai_core::career::{
    AnyJobApplication, AnyJobProspect, Compensation, JobApplication, JobApplicationData, JobApplicationStatus,
    JobCompensationType, JobPosition, JobProspect, JobProspectData, JobProspectStatus, NewJobPosition, NewJobProspect,
    PositionPhase, PreApply, ProspectEdit, WorkMode,
};
use idazmahai_core::time::Clock;
use idazmahai_core::{DomainError, DomainResult, Id, Ref};
use idazmahai_store::StoreResult;
use rust_decimal::Decimal;

use super::common::*;
use crate::action::Action;
use crate::form::{Creates, END_OF_DAY, Field, Form, Kind, Opt, Peers, Vals, save};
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

fn comp_text(c: &Compensation) -> String {
    let per = if c.period == JobCompensationType::Hourly { "/h" } else { "/y" };
    format!("{:.0}–{:.0} {}{per}", c.range.min().amount(), c.range.max().amount(), c.range.min().currency().code())
}

/// Prospect id → "Role @ Company".
fn prospect_names(cx: &Ctx<'_>) -> StoreResult<HashMap<Id, (String, String)>> {
    Ok(all::<JobProspectData>(cx, true)?
        .into_iter()
        .map(|p| (p.meta.id, (p.role_title.as_str().to_string(), p.company_name.as_str().to_string())))
        .collect())
}

fn prospect_item(p: &JobProspectData, n: &Names, c: &dyn Clock) -> Item {
    let (glyph, tone) = match p.status {
        JobProspectStatus::Researching => ("?", Tone::Fg),
        JobProspectStatus::ReadyToApply => ("●", Tone::Accent),
        JobProspectStatus::Applied => ("✓", Tone::Ok),
        JobProspectStatus::Abandoned => ("✗", Tone::Dim),
    };
    let now = c.now_civil();
    let late = p.apply_by.is_some_and(|d| d < now) && p.status != JobProspectStatus::Applied;
    let not_open = p.available_from.is_some_and(|d| d > now);
    let mut d = vec![Detail::Heading(format!("{} @ {}", p.role_title.as_str(), p.company_name.as_str())), Detail::Gap];
    d.push(Detail::Text(p.description.as_str().into()));
    d.push(Detail::Gap);
    d.push(Detail::Kv("Status".into(), crate::form::split_camel(p.status.as_str()), tone));
    if let Some(a) = p.apply_by {
        d.push(Detail::Kv("Apply by".into(), dt(a), if late { Tone::Error } else { Tone::Fg }));
    }
    if let Some(a) = p.available_from {
        d.push(Detail::Kv("Opens".into(), dt(a), if not_open { Tone::Warn } else { Tone::Fg }));
    }
    d.push(kv("Work mode", crate::form::split_camel(p.work_mode.as_str())));
    if let Some(comp) = &p.estimated_compensation {
        d.push(kv("Pay (est.)", comp_text(comp)));
    }
    if p.location.is_some() {
        d.push(kv("Location", n.opt(&p.location)));
    }
    if !p.contacts.is_empty() {
        d.push(kv("Contacts", n.list(&p.contacts)));
    }
    d.extend(ref_details(n, &p.tags, &p.resources));
    d.push(Detail::Gap);
    d.push(Detail::Heading("History".into()));
    d.push(Detail::Text(
        p.status_log
            .iter()
            .map(|e| format!("{}  {}", dt(e.on), crate::form::split_camel(e.status.as_str())))
            .collect::<Vec<_>>()
            .join("\n"),
    ));
    Item {
        id: p.meta.id,
        record: "JobProspect",
        glyph: (glyph, tone),
        cells: vec![
            Cell::text(p.role_title.as_str()),
            Cell::text(p.company_name.as_str()),
            Cell::text(crate::form::split_camel(p.status.as_str())).tone(tone),
            Cell::keyed(p.apply_by.map(dt_short).unwrap_or_default(), p.apply_by.map_or(Key::None, dt_key))
                .tone(if late { Tone::Error } else { Tone::Fg }),
            Cell::keyed(p.available_from.map(dt_short).unwrap_or_default(), p.available_from.map_or(Key::None, dt_key))
                .tone(if not_open { Tone::Warn } else { Tone::Dim }),
            Cell::text(crate::form::split_camel(p.work_mode.as_str())).dim(),
            Cell::text(p.estimated_compensation.as_ref().map(comp_text).unwrap_or_default()).dim(),
        ],
        status: crate::form::split_camel(p.status.as_str()),
        title: format!("{} @ {}", p.role_title.as_str(), p.company_name.as_str()),
        details: d,
        archived: p.meta.archived_at.is_some(),
    }
}

/// `A─S─I─O` with the stages reached lit.
fn track(a: &JobApplicationData) -> (String, Tone) {
    use JobApplicationStatus as S;
    let reached = |s: S| a.status_log.iter().any(|e| e.status == s);
    let letters = [(S::Applied, 'A'), (S::Screening, 'S'), (S::Interviewing, 'I'), (S::Offer, 'O')];
    let mut s = String::new();
    for (i, (st, l)) in letters.iter().enumerate() {
        if i > 0 {
            s.push('─');
        }
        s.push(if reached(*st) { *l } else { '·' });
    }
    let tone = match a.application_status {
        S::Accepted => {
            s.push_str(" ✓");
            Tone::Ok
        }
        S::Rejected | S::Declined | S::Withdrawn => {
            s.push_str(" ✗");
            Tone::Dim
        }
        S::Offer => Tone::Warn,
        _ => Tone::Accent,
    };
    (s, tone)
}

fn app_item(a: &JobApplicationData, pn: &HashMap<Id, (String, String)>, n: &Names, c: &dyn Clock) -> Item {
    let (role, company) = pn.get(&a.job_prospect_id.id).cloned().unwrap_or_default();
    let title = format!("{role} @ {company}");
    let (stage, tone) = track(a);
    let respond_late = a.response_required_by.is_some_and(|r| r < c.now_civil())
        && a.application_status == JobApplicationStatus::Offer;
    let mut d = vec![Detail::Heading(title.clone()), Detail::Gap];
    d.push(Detail::Kv("Stage".into(), format!("{} {stage}", a.application_status.as_str()), tone));
    d.push(kv("Applied", dt(a.applied_at)));
    if let Some(r) = a.response_required_by {
        d.push(Detail::Kv("Respond by".into(), dt(r), if respond_late { Tone::Error } else { Tone::Warn }));
    }
    if let Some(f) = a.last_feedback_date {
        d.push(kv("Last feedback", format!("{f} ({})", rel_days(c.today(), f))));
    }
    d.extend(ref_details(n, &a.tags, &[]));
    d.push(Detail::Gap);
    d.push(Detail::Heading("Timeline".into()));
    d.push(Detail::Text(
        a.status_log.iter().map(|e| format!("{}  {}", dt(e.on), e.status.as_str())).collect::<Vec<_>>().join("\n"),
    ));
    d.push(Detail::Gap);
    d.push(Detail::Heading("Application".into()));
    d.push(Detail::Markdown(a.application_form.as_str().into()));
    Item {
        id: a.meta.id,
        record: "JobApplication",
        glyph: ("◆", tone),
        cells: vec![
            Cell::text(title.clone()),
            Cell::text(stage).tone(tone),
            Cell::keyed(a.applied_at.strftime("%Y-%m-%d").to_string(), dt_key(a.applied_at)).dim(),
            Cell::keyed(
                a.response_required_by.map(dt_short).unwrap_or_default(),
                a.response_required_by.map_or(Key::None, dt_key),
            )
            .tone(if respond_late { Tone::Error } else { Tone::Warn }),
            Cell::keyed(
                a.last_feedback_date.map(|d| d.to_string()).unwrap_or_default(),
                a.last_feedback_date.map_or(Key::None, date_key),
            )
            .dim(),
        ],
        status: a.application_status.as_str().into(),
        title,
        details: d,
        archived: a.meta.archived_at.is_some(),
    }
}

fn position_item(p: &JobPosition, company: &str, n: &Names, c: &dyn Clock) -> Item {
    let phase = p.phase(c);
    let tone = match phase {
        PositionPhase::Current => Tone::Ok,
        PositionPhase::Upcoming => Tone::Accent,
        PositionPhase::Ended => Tone::Dim,
    };
    let per = if p.pay_period == JobCompensationType::Hourly { "/h" } else { "/y" };
    let pay = format!("{}{per}", money(&p.compensation));
    let mut d = vec![Detail::Heading(format!("{} @ {company}", p.title.as_str())), Detail::Gap];
    d.push(Detail::Kv("Phase".into(), format!("{phase:?}"), tone));
    d.push(kv("Start", p.start.to_string()));
    d.push(kv("End", p.end.map(|e| e.to_string()).unwrap_or_else(|| "open-ended".into())));
    d.push(kv("Pay", pay.clone()));
    d.push(kv("Hours / week", p.weekly_hours.normalize().to_string()));
    d.push(kv("Work mode", crate::form::split_camel(p.work_mode.as_str())));
    if p.location.is_some() {
        d.push(kv("Location", n.opt(&p.location)));
    }
    if !p.contacts.is_empty() {
        d.push(kv("Contacts", n.list(&p.contacts)));
    }
    d.extend(ref_details(n, &p.tags, &p.resources));
    Item {
        id: p.meta.id,
        record: "JobPosition",
        glyph: ("■", tone),
        cells: vec![
            Cell::text(p.title.as_str()),
            Cell::text(company),
            Cell::keyed(p.start.to_string(), date_key(p.start)),
            Cell::keyed(p.end.map(|e| e.to_string()).unwrap_or_default(), p.end.map_or(Key::None, date_key)).dim(),
            Cell::keyed(pay, money_key(&p.compensation)).dim(),
            Cell::keyed(
                p.weekly_hours.normalize().to_string(),
                Key::Num(p.weekly_hours.to_string().parse().unwrap_or(0.0)),
            )
            .dim(),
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
                col("ROLE", W::Flex(14), 0),
                col("COMPANY", W::Fixed(14), 0),
                col("STATUS", W::Fixed(14), 60),
                col("APPLY BY", W::Fixed(16), 75),
                col("OPENS", W::Fixed(16), 100),
                col("MODE", W::Fixed(8), 110),
                col("PAY", W::Fixed(18), 130),
            ],
            Which::Applications => vec![
                col("ROLE @ COMPANY", W::Flex(16), 0),
                col("STAGE", W::Fixed(10), 0),
                col("APPLIED", W::Fixed(10), 60),
                col("RESPOND BY", W::Fixed(16), 85),
                col("FEEDBACK", W::Fixed(10), 110),
            ],
            Which::Positions => vec![
                col("TITLE", W::Flex(14), 0),
                col("COMPANY", W::Fixed(14), 0),
                col("START", W::Fixed(10), 60),
                col("END", W::Fixed(10), 75),
                col("PAY", W::Fixed(16), 100),
                col("HOURS", W::Fixed(5), 115),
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
                let pn = prospect_names(cx)?;
                let mut v: Vec<JobApplicationData> = all(cx, archived)?;
                v.sort_by_key(|a| (a.application_status.is_terminal(), std::cmp::Reverse(a.applied_at)));
                Ok(v.iter().map(|a| app_item(a, &pn, &n, c)).collect())
            }
            Which::Positions => {
                let pn = prospect_names(cx)?;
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
                            .and_then(|pid| pn.get(pid))
                            .map(|x| x.1.clone())
                            .unwrap_or_default();
                        position_item(p, &company, &n, c)
                    })
                    .collect())
            }
        }
    }
    fn actions(&self) -> Vec<(Action, &'static str)> {
        match self.0 {
            Which::Prospects => {
                vec![
                    (Action::MarkReady, "ready"),
                    (Action::BackToResearch, "back to research"),
                    (Action::Apply, "apply"),
                    (Action::Abandon, "abandon"),
                    (Action::Revive, "revive"),
                ]
            }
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
                    crate::form::split_camel(o.data().status.as_str()).to_lowercase()
                )),
                Err(e) => Act::Err(store_msg(&e)),
            },
            (Which::Applications, Action::NextStage) => Act::Ask(
                Ask::new("moved to the next stage on", Kind::DateTime, "advance").prefill(dt(now)).limits(app_limits(
                    cx,
                    id,
                    |a| a.status_log.last().map(|e| At::Moment(e.on)),
                    "must be after the previous stage",
                )),
            ),
            (Which::Applications, Action::RecordOffer) => {
                Act::Ask(Ask::new("respond by (empty = no deadline)", Kind::DateTime, "offer"))
            }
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
                        Ok(Some(p)) => Limits::any().after(At::Day(p.start), "must be after the start"),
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
const P_APPLY_BY: usize = 3;
const P_OPENS: usize = 4;
const P_MODE: usize = 5;
const P_PAY_MIN: usize = 6;
const P_PAY_MAX: usize = 7;
const P_PERIOD: usize = 8;
const P_LOC: usize = 9;
const P_CONTACTS: usize = 10;
const P_TAGS: usize = 11;
const P_RES: usize = 12;

fn period_opts() -> Vec<Opt> {
    vec![Opt::new("Annually", "per year"), Opt::new("Hourly", "per hour")]
}

fn prospect_form(cx: &Ctx<'_>, p: Option<AnyJobProspect>) -> StoreResult<Form> {
    let d = p.as_ref().map(|p| p.data().clone());
    let g = |f: fn(&JobProspectData) -> Option<String>| d.as_ref().and_then(f);
    let mut f = Form::new(
        d.as_ref().map_or("New job prospect".into(), |d| format!("Edit prospect — {}", d.role_title.as_str())),
        "prospect",
        d.is_none(),
    )
    .field(Field::new("Role", Kind::Text).req().saved(g(|d| Some(d.role_title.as_str().into()))))
    .field(Field::new("Company", Kind::Text).req().saved(g(|d| Some(d.company_name.as_str().into()))))
    .field(Field::new("Description", Kind::Long).req().saved(g(|d| Some(d.description.as_str().into()))))
    .field(Field::new("Apply by", Kind::DateTime).saved(g(|d| d.apply_by.map(dt))))
    .field(Field::new("Opens", Kind::DateTime).saved(g(|d| d.available_from.map(dt))))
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
        Field::new("Resources", Kind::Multi)
            .opts(resource_opts(cx)?)
            .creates(Creates::Resource)
            .saved(g(|d| keys(&d.resources))),
    );
    if d.is_none() {
        f.fields[P_MODE] = f.fields[P_MODE].clone().prefill("Remote");
    }
    let rules = [("JP1", P_LOC), ("JP2", P_PAY_MAX), ("R1", P_PAY_MAX), ("JP5", P_APPLY_BY), ("JP6", P_OPENS)];
    let f = f.limit(P_APPLY_BY, |p| match p.at(P_OPENS) {
        Some(o) => Limits::any().after(At::Moment(o), "must be after it opens"),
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

/// The application form for a ReadyToApply prospect.
fn apply_form(cx: &Ctx<'_>, p: JobProspect<idazmahai_core::career::ReadyToApply>) -> Form {
    let title = format!("Apply — {} @ {}", p.data().role_title.as_str(), p.data().company_name.as_str());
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
        Some(s) => Limits::any().after(At::Day(s), "must be after the start"),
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
        .field(Field::new("Title", Kind::Text).req())
        .field(Field::new("Start", Kind::Date).req().prefill(cx.clock.today().to_string()))
        .field(Field::new("End", Kind::Date))
        .range(1, 2)
        .field(Field::new("Pay", Kind::Money).req())
        .field(Field::new("Pay per", Kind::Choice).req().opts(period_opts()).prefill("Annually"))
        .field(Field::new("Hours / week", Kind::Decimal).req().prefill("40"))
        .field(Field::new("Work mode", Kind::Choice).req().opts(Opt::enums(WorkMode::ALL)).prefill(mode))
        .field(Field::new("Location", Kind::Choice).opts(location_opts(cx)?).creates(Creates::Location));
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
    Ok(f.rules(&[("JPo2", 1), ("JPo3", 2)]).plan(cx.clock, move |v| position_plan_new(v, a.clone())))
}

fn position_plan_new(v: &mut Vals<'_>, a: JobApplication<idazmahai_core::career::Offer>) -> Option<crate::form::Out> {
    let c = v.clock;
    let title = v.text(0);
    let (start, end) = (v.date(1), v.date(2));
    let pay = v.money(3, None);
    let per = v.choice_as(4, JobCompensationType::parse);
    let hours = v.decimal(5);
    let mode = v.choice_as(6, WorkMode::parse);
    let loc = v.raw(7).and_then(|_| v.id(7)).map(Ref::new);
    v.stop()?;
    let (title, start, pay, per, hours, mode) = (title?, start?, pay?, per?, hours?, mode?);
    if hours <= Decimal::ZERO {
        v.problem(Some(5), "must be more than 0");
        return None;
    }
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
    let (after, pos) = v.ok(None, a.clone().try_accept(c, c.now_civil(), n))?;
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
        .field(Field::new("Hours / week", Kind::Decimal).req().saved(Some(p.weekly_hours.normalize().to_string())))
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
            Field::new("Resources", Kind::Multi)
                .opts(resource_opts(cx)?)
                .creates(Creates::Resource)
                .saved(keys(&p.resources)),
        );
    Ok(f.limit(2, position_end).rules(&[("JPo3", 2)]).plan(cx.clock, move |v| {
        let c = v.clock;
        let title = v.text(0);
        let end = v.date(2);
        let pay = v.money(3, Some(p.compensation.currency()));
        let per = v.choice_as(4, JobCompensationType::parse);
        let hours = v.decimal(5);
        let mode = v.choice_as(6, WorkMode::parse);
        let loc = v.raw(7).and_then(|_| v.id(7)).map(Ref::new);
        let (contacts, tags, res) = (refs(v.ids(8)), refs(v.ids(9)), refs(v.ids(10)));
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
