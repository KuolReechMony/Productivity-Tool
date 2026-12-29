//! Lists / Checklists: Templates · Runs. A template's steps are
//! edited as lines (`Preheat oven | 15m`: the time until the next step is due). A run is
//! started from a template; its steps are checked off in order, and it can be abandoned and resumed.

use idazmahai_core::Id;
use idazmahai_core::checklists::{AnyChecklistRun, Checklist, ChecklistRunData, ChecklistRunStatus, ChecklistStep};
use idazmahai_core::time::Clock;
use idazmahai_core::types::NonEmptyString;
use idazmahai_store::StoreResult;

use super::common::*;
use crate::action::Action;
use crate::form::{Creates, Field, Form, Kind, Out, Vals, save};
use crate::input::{fmt_span, parse_span};
use crate::save_steps;
use crate::screen::*;

/// Templates or runs.
pub struct Lists(bool);

/// The Lists sub-views: Templates, Runs.
pub fn views() -> Vec<Box<dyn View>> {
    vec![Box::new(Lists(false)), Box::new(Lists(true))]
}

/// A step as a line: `Title | 15m`.
pub fn step_line(s: &ChecklistStep) -> String {
    match &s.duration_to_next_step {
        Some(d) => format!("{} | {}", s.title.as_str(), fmt_span(&d.0)),
        None => s.title.as_str().into(),
    }
}

/// Reads a step line (see [`step_line`]).
pub fn parse_step(line: &str) -> Result<ChecklistStep, String> {
    let (title, dur) = match line.rsplit_once('|') {
        Some((t, d)) => (t.trim(), Some(d.trim())),
        None => (line.trim(), None),
    };
    let title = NonEmptyString::parse(title).map_err(|_| format!("\"{line}\": no step title"))?;
    let duration_to_next_step = match dur.filter(|d| !d.is_empty()) {
        Some(d) => Some(idazmahai_core::time::SpanVal(parse_span(d).map_err(|e| format!("\"{line}\": {e}"))?)),
        None => None,
    };
    Ok(ChecklistStep { title, duration_to_next_step })
}

/// `■■■□□ 3/5`.
fn track(r: &ChecklistRunData) -> String {
    let done = r.checked_at.iter().filter(|c| c.is_some()).count();
    let n = r.steps.len();
    let bar: String = (0..n.min(12)).map(|i| if i < done { '■' } else { '□' }).collect();
    format!("{bar} {done}/{n}")
}

fn run_item(r: &ChecklistRunData, names: &std::collections::HashMap<Id, String>, c: &dyn Clock) -> Item {
    let title = names.get(&r.checklist_id.id).cloned().unwrap_or_else(|| "(removed list)".into());
    let next = r.next_step();
    let due = next.and_then(|i| r.due_at(i));
    let overdue = r.status == ChecklistRunStatus::InProgress && due.is_some_and(|d| d < c.now());
    let (glyph, status) = match r.status {
        ChecklistRunStatus::Completed => (("✓", Tone::Ok), "Completed"),
        ChecklistRunStatus::Abandoned => (("✗", Tone::Dim), "Abandoned"),
        ChecklistRunStatus::InProgress if overdue => (("◐", Tone::Error), "Overdue"),
        ChecklistRunStatus::InProgress => (("◐", Tone::Accent), "In progress"),
    };
    let mut d = vec![Detail::Heading(title.clone()), Detail::Gap];
    d.push(Detail::Kv("Status".into(), status.into(), glyph.1));
    d.push(kv("Started", ts(c, r.started_at)));
    if let Some(t) = r.completed_at {
        d.push(kv("Completed", ts(c, t)));
    }
    if let Some(t) = r.abandoned_at {
        d.push(kv("Abandoned", ts(c, t)));
    }
    d.push(Detail::Gap);
    d.push(Detail::Heading("Steps".into()));
    let lines: Vec<String> = r
        .steps
        .iter()
        .zip(&r.checked_at)
        .enumerate()
        .map(|(i, (s, at))| {
            let mark = if at.is_some() {
                "■"
            } else if Some(i) == next {
                "▶"
            } else {
                "□"
            };
            let when = match (at, r.due_at(i)) {
                (Some(t), _) => format!("  ✓ {}", ts(c, *t)),
                (None, Some(due)) => format!("  due {}", ts(c, due)),
                _ => String::new(),
            };
            format!("{mark} {}. {}{when}", i + 1, s.title.as_str())
        })
        .collect();
    d.push(Detail::Text(lines.join("\n")));
    let next_txt = match (next, r.status) {
        (Some(i), ChecklistRunStatus::InProgress) => r.steps[i].title.as_str().to_string(),
        _ => String::new(),
    };
    Item {
        id: r.meta.id,
        record: "ChecklistRun",
        glyph,
        cells: vec![
            Cell::text(title.clone()),
            Cell::text(track(r)),
            Cell::text(next_txt).tone(if overdue { Tone::Error } else { Tone::Fg }),
            Cell::keyed(
                due.map(|t| ts(c, t)).unwrap_or_default(),
                Key::Num(due.map_or(f64::MAX, |t| t.as_second() as f64)),
            )
            .tone(if overdue { Tone::Error } else { Tone::Dim }),
        ],
        status: status.into(),
        title,
        details: d,
        archived: r.meta.archived_at.is_some(),
    }
}

fn template_item(t: &Checklist, n: &Names, runs: usize) -> Item {
    let mut d = vec![Detail::Heading(t.title.as_str().into()), Detail::Gap];
    d.push(kv("Steps", t.steps.len().to_string()));
    d.push(kv("Runs", runs.to_string()));
    d.extend(ref_details(n, &t.tags, &[]));
    d.push(Detail::Gap);
    d.push(Detail::Text(
        t.steps.iter().enumerate().map(|(i, s)| format!("{}. {}", i + 1, step_line(s))).collect::<Vec<_>>().join("\n"),
    ));
    Item {
        id: t.meta.id,
        record: "Checklist",
        glyph: ("≡", Tone::Fg),
        cells: vec![
            Cell::text(t.title.as_str()),
            Cell::keyed(t.steps.len().to_string(), Key::Num(t.steps.len() as f64)).dim(),
            Cell::keyed(runs.to_string(), Key::Num(runs as f64)).dim(),
            Cell::text(n.list(&t.tags)).dim(),
        ],
        status: "Template".into(),
        title: t.title.as_str().into(),
        details: d,
        archived: t.meta.archived_at.is_some(),
    }
}

impl View for Lists {
    fn name(&self) -> &'static str {
        if self.0 { "Runs" } else { "Templates" }
    }
    fn columns(&self) -> Vec<Col> {
        if self.0 {
            vec![
                col("LIST", W::Flex(14), 0),
                col("PROGRESS", W::Fixed(18), 0),
                col("NEXT STEP", W::Fixed(20), 70),
                col("NEXT DUE", W::Fixed(16), 100),
            ]
        } else {
            vec![
                col("TITLE", W::Flex(16), 0),
                col("STEPS", W::Fixed(6), 0),
                col("RUNS", W::Fixed(5), 50),
                col("TAGS", W::Fixed(16), 80),
            ]
        }
    }
    fn load(&self, cx: &Ctx<'_>, archived: bool) -> StoreResult<Vec<Item>> {
        let templates: Vec<Checklist> = all(cx, true)?;
        let runs: Vec<ChecklistRunData> = all(cx, archived)?;
        if self.0 {
            let names = templates.iter().map(|t| (t.meta.id, t.title.as_str().to_string())).collect();
            let mut runs = runs;
            // In progress first, then newest.
            runs.sort_by_key(|r| (r.status != ChecklistRunStatus::InProgress, std::cmp::Reverse(r.started_at)));
            Ok(runs.iter().map(|r| run_item(r, &names, cx.clock)).collect())
        } else {
            let n = Names::load(cx)?;
            let mut t: Vec<&Checklist> =
                templates.iter().filter(|t| archived || t.meta.archived_at.is_none()).collect();
            t.sort_by_key(|t| t.title.as_str().to_lowercase());
            Ok(t.iter()
                .map(|t| template_item(t, &n, runs.iter().filter(|r| r.checklist_id.id == t.meta.id).count()))
                .collect())
        }
    }
    fn actions(&self) -> Vec<(Action, &'static str)> {
        if self.0 {
            vec![
                (Action::CheckNext, "check next"),
                (Action::UncheckLast, "uncheck last"),
                (Action::Abandon, "abandon"),
                (Action::Resume, "resume"),
            ]
        } else {
            vec![(Action::StartRun, "start run")]
        }
    }
    fn empty(&self) -> &'static str {
        if self.0 { "no runs: start one from a template" } else { "no checklists yet" }
    }
    fn new_form(&self, cx: &Ctx<'_>) -> StoreResult<Option<Form>> {
        if self.0 { Ok(None) } else { form(cx, None).map(Some) }
    }
    fn edit_form(&self, cx: &Ctx<'_>, it: &Item) -> StoreResult<Option<Form>> {
        if self.0 { Ok(None) } else { form(cx, get::<Checklist>(cx, it.id)?).map(Some) }
    }
    fn act(&self, cx: &Ctx<'_>, action: Action, it: Option<&Item>) -> Act {
        let Some(it) = it else { return Act::Unhandled };
        let c = cx.clock;
        if !self.0 {
            if action != Action::StartRun {
                return Act::Unhandled;
            }
            let t = match get::<Checklist>(cx, it.id) {
                Ok(Some(t)) => t,
                Ok(None) => return Act::Unhandled,
                Err(e) => return Act::Err(store_msg(&e)),
            };
            let run = match t.start_run(c) {
                Ok(r) => r.into_data(),
                Err(e) => return Act::Err(crate::form::plain(&e)),
            };
            let r = cx.db.write(async |tx| tx.create_run(&run).await);
            return match r {
                Ok(()) => Act::Sub(1),
                Err(e) => Act::Err(store_msg(&e)),
            };
        }
        let step = |action: &'static str,
                    f: &dyn Fn(AnyChecklistRun) -> idazmahai_core::DomainResult<ChecklistRunData>| {
            let id = it.id;
            let r = cx.db.write(async |tx| {
                let run = tx.load_run(id).await?;
                let before = run.data().clone();
                let after = f(run)?;
                tx.save_run(action, &before, &after).await
            });
            Act::from(r, action.replace('_', " "))
        };
        match action {
            Action::CheckNext => step("check_next", &|r| match r {
                AnyChecklistRun::InProgress(r) => Ok(r.try_check_next(c)?.data().clone()),
                _ => Err(idazmahai_core::DomainError::invalid("run", "this run is not in progress")),
            }),
            Action::UncheckLast => step("uncheck_last", &|r| match r {
                AnyChecklistRun::InProgress(r) => Ok(r.try_uncheck_last(c)?.into_data()),
                _ => Err(idazmahai_core::DomainError::invalid("run", "only a run in progress can be unchecked")),
            }),
            Action::Abandon => step("abandon", &|r| match r {
                AnyChecklistRun::InProgress(r) => Ok(r.try_abandon(c)?.into_data()),
                _ => Err(idazmahai_core::DomainError::invalid("run", "this run is not in progress")),
            }),
            Action::Resume => step("resume", &|r| match r {
                AnyChecklistRun::Abandoned(r) => Ok(r.try_resume(c)?.into_data()),
                _ => Err(idazmahai_core::DomainError::invalid("run", "only an abandoned run can be resumed")),
            }),
            _ => Act::Unhandled,
        }
    }
}

const TITLE: usize = 0;
const STEPS: usize = 1;
const TAGS: usize = 2;

fn form(cx: &Ctx<'_>, t: Option<Checklist>) -> StoreResult<Form> {
    let g = |f: fn(&Checklist) -> Option<String>| t.as_ref().and_then(f);
    let f = Form::new(
        t.as_ref().map_or("New checklist".into(), |t| format!("Edit checklist — {}", t.title.as_str())),
        "checklist",
        t.is_none(),
    )
    .field(Field::new("Title", Kind::Text).req().saved(g(|t| Some(t.title.as_str().into()))))
    .field(
        Field::new("Steps", Kind::Long)
            .req()
            .saved(g(|t| Some(t.steps.iter().map(step_line).collect::<Vec<_>>().join("\n")))),
    )
    .field(Field::new("Tags", Kind::Multi).opts(tag_opts(cx)?).creates(Creates::Tag).saved(g(|t| keys(&t.tags))));
    Ok(f.rules(&[("CL1", STEPS)]).plan(cx.clock, move |v| plan(v, t.as_ref())))
}

fn plan(v: &mut Vals<'_>, t: Option<&Checklist>) -> Option<Out> {
    let c = v.clock;
    let title = v.text(TITLE);
    let mut steps = vec![];
    for l in v.raw(STEPS).unwrap_or("").lines().map(str::trim).filter(|l| !l.is_empty()) {
        match parse_step(l) {
            Ok(s) => steps.push(s),
            Err(e) => v.problem(Some(STEPS), e),
        }
    }
    let tags = refs(v.ids(TAGS));
    v.stop()?;
    let title = title?;
    let Some(t) = t else {
        let mut n = v.ok(Some(STEPS), Checklist::try_new(c, title, steps))?;
        if !tags.is_empty() {
            n = v.at(TAGS, n.set_tags(c, tags))?;
        }
        let id = n.meta.id;
        return Some(save(move |tx| {
            Box::pin(async move {
                tx.create_checklist(&n).await?;
                Ok(Some(id))
            })
        }));
    };
    let mut cur = t.clone();
    let mut out = vec![];
    if v.changed(TITLE) {
        cur = v.at(TITLE, cur.try_update_title(c, title))?;
        out.push(("update_title", cur.clone()));
    }
    if v.changed(STEPS) {
        cur = v.at(STEPS, cur.try_set_steps(c, steps))?;
        out.push(("set_steps", cur.clone()));
    }
    if v.changed(TAGS) {
        cur = v.at(TAGS, cur.set_tags(c, tags))?;
        out.push(("set_tags", cur.clone()));
    }
    Some(save_steps!(t.clone(), out, t.meta.id, save_checklist))
}
