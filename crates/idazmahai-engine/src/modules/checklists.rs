//! Lists / Checklists: Templates · Runs. A template's steps are
//! edited as lines (`Preheat oven | 15m`: the time until the next step is due). A run is
//! started from a template; its steps are checked off in order, and it can be abandoned and resumed.

use idazmahai_core::Id;
use idazmahai_core::checklists::{AnyChecklistRun, Checklist, ChecklistRunData, ChecklistRunStatus, ChecklistStep};
use idazmahai_core::time::{Clock, SignedDuration};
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

/// A step as a form keeps it: its title and the time until the next step, with a tab between.
pub fn step_row(s: &ChecklistStep) -> String {
    let d = s.duration_to_next_step.map(|d| fmt_span(&d.0)).unwrap_or_default();
    format!("{}\t{d}", s.title.as_str())
}

/// Reads a step, either in columns (see [`step_row`]) or as a line (see [`step_line`]).
pub fn parse_step(line: &str) -> Result<ChecklistStep, String> {
    if let Some((title, dur)) = line.split_once('\t') {
        let title = NonEmptyString::parse(title).map_err(|_| "say what the step is".to_string())?;
        let dur = Some(dur.trim()).filter(|d| !d.is_empty());
        let dur = dur.map(|d| parse_span(d).map(idazmahai_core::time::SpanVal)).transpose();
        return Ok(ChecklistStep { title, duration_to_next_step: dur.map_err(|e| e.to_string())? });
    }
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

/// [`parse_step`], and whether its time makes sense: the last step has no next one.
pub fn check_step(line: &str, last: bool) -> Result<ChecklistStep, String> {
    let s = parse_step(line)?;
    match s.duration_to_next_step {
        Some(d) if !d.0.is_positive() => Err("the time must be more than nothing".into()),
        Some(_) if last => Err("the last step can't have a time until the next one".into()),
        _ => Ok(s),
    }
}

/// How far a run is, as `3 / 5`, and the share of its steps that are checked.
fn progress(r: &ChecklistRunData) -> (String, f32) {
    let done = r.checked_at.iter().filter(|c| c.is_some()).count();
    let n = r.steps.len();
    (format!("{done} / {n}"), done as f32 / n.max(1) as f32)
}

/// The time from the first step to the last, if the template gives any: its steps' times added up.
pub fn total_time(steps: &[ChecklistStep]) -> Option<SignedDuration> {
    let times: Vec<_> = steps.iter().filter_map(|s| s.duration_to_next_step).collect();
    // A day in a step's time counts as 24 hours.
    let day = jiff::SpanRelativeTo::days_are_24_hours();
    (!times.is_empty()).then(|| times.iter().filter_map(|d| d.0.to_duration(day).ok()).sum())
}

/// How long the completed ones of `runs` took on average.
fn average_time(runs: &[&ChecklistRunData]) -> Option<SignedDuration> {
    let took: Vec<_> = runs.iter().filter_map(|r| Some(r.completed_at?.duration_since(r.started_at))).collect();
    let sum: SignedDuration = took.iter().sum();
    sum.checked_div(i32::try_from(took.len()).ok()?)
}

/// `2d3h`, `1h05m`, `48m`, or `<1m`.
pub fn fmt_time(d: SignedDuration) -> String {
    let m = d.as_mins();
    match (m / 1440, m / 60 % 24, m % 60) {
        (0, 0, 0) => "<1m".into(),
        (0, 0, m) => format!("{m}m"),
        (0, h, 0) => format!("{h}h"),
        (0, h, m) => format!("{h}h{m:02}m"),
        (d, 0, _) => format!("{d}d"),
        (d, h, _) => format!("{d}d{h}h"),
    }
}

/// A run's status in words, and its colour.
fn status(r: &ChecklistRunData) -> (&'static str, Tone) {
    match r.status {
        ChecklistRunStatus::Completed => ("Completed", Tone::Ok),
        ChecklistRunStatus::Abandoned => ("Abandoned", Tone::Dim),
        ChecklistRunStatus::InProgress => ("In progress", Tone::Accent),
    }
}

fn run_item(r: &ChecklistRunData, names: &std::collections::HashMap<Id, String>, c: &dyn Clock) -> Item {
    let title = names.get(&r.checklist_id.id).cloned().unwrap_or_else(|| "(removed list)".into());
    let next = r.next_step();
    let open = r.status == ChecklistRunStatus::InProgress;
    let due = next.filter(|_| open).and_then(|i| r.due_at(i));
    let overdue = due.is_some_and(|d| d < c.now());
    let (status, tone) = status(r);
    let glyph = match r.status {
        ChecklistRunStatus::Completed => "✓",
        ChecklistRunStatus::Abandoned => "✗",
        ChecklistRunStatus::InProgress => "◐",
    };
    let mut d = vec![Detail::Heading(title.clone()), Detail::Gap];
    d.push(Detail::Kv("Status".into(), status.into(), tone));
    d.push(kv("Started", ts(c, r.started_at)));
    let (done, share) = progress(r);
    d.push(kv("Progress", done.clone()));
    if let Some(t) = due {
        d.push(Detail::Kv("Next due".into(), ts(c, t), if overdue { Tone::Error } else { Tone::Fg }));
    }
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
        glyph: (glyph, tone),
        cells: vec![
            Cell::text(title.clone()),
            Cell::text(status).tone(tone),
            Cell::keyed(done, Key::Num(share.into())).share(share).tone(match r.status {
                ChecklistRunStatus::Completed => Tone::Ok,
                ChecklistRunStatus::Abandoned => Tone::Dim,
                ChecklistRunStatus::InProgress => Tone::Fg,
            }),
            Cell::text(next_txt).tone(if overdue { Tone::Error } else { Tone::Fg }),
            Cell::keyed(
                due.map(|t| ts(c, t)).unwrap_or_default(),
                due.map_or(Key::None, |t| Key::Num(t.as_second() as f64)),
            )
            .tone(if overdue { Tone::Error } else { Tone::Dim }),
            when(c, Some(r.started_at)),
            when(c, r.completed_at.or(r.abandoned_at)),
        ],
        status: status.into(),
        title,
        details: d,
        archived: r.meta.archived_at.is_some(),
    }
}

fn template_item(t: &Checklist, n: &Names, runs: &[ChecklistRunData], c: &dyn Clock) -> Item {
    // The latest first.
    let mut runs: Vec<&ChecklistRunData> = runs.iter().filter(|r| r.checklist_id.id == t.meta.id).collect();
    runs.sort_by_key(|r| std::cmp::Reverse(r.started_at));
    let total = total_time(&t.steps).map(fmt_time);
    let last = runs.first().map(|r| r.started_at);
    let mut d = vec![Detail::Heading(t.title.as_str().into()), Detail::Gap];
    d.push(kv("Steps", t.steps.len().to_string()));
    d.extend(total.clone().map(|t| kv("Total time", t)));
    d.extend(average_time(&runs).map(|t| kv("Average run", fmt_time(t))));
    d.extend(last.map(|t| kv("Last run", ts(c, t))));
    let run = |r: &&ChecklistRunData| Linked {
        id: r.meta.id,
        title: ts(c, r.started_at),
        detail: format!("{} · {}", status(r).0, progress(r).0),
    };
    d.push(Detail::Attached("Runs", runs.iter().map(run).collect()));
    d.push(n.attached("Tags", &t.tags));
    d.push(Detail::Gap);
    d.push(Detail::Heading("Steps".into()));
    d.push(Detail::Text(
        t.steps.iter().enumerate().map(|(i, s)| format!("{}. {}", i + 1, step_line(s))).collect::<Vec<_>>().join("\n"),
    ));
    let minutes = total_time(&t.steps).map_or(Key::None, |d| Key::Num(d.as_mins() as f64));
    Item {
        id: t.meta.id,
        record: "Checklist",
        glyph: ("≡", Tone::Fg),
        cells: vec![
            Cell::text(t.title.as_str()),
            Cell::keyed(t.steps.len().to_string(), Key::Num(t.steps.len() as f64)).dim(),
            Cell::keyed(runs.len().to_string(), Key::Num(runs.len() as f64)).dim(),
            Cell::text(n.list(&t.tags)).dim(),
            Cell::keyed(total.unwrap_or_default(), minutes).dim(),
            when(c, last),
        ],
        status: String::new(),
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
                always("List", W::Flex(14)).about("The template the run was started from."),
                on("Status", W::Fixed(12)).badge().about("In progress, completed or abandoned."),
                always("Progress", W::Fixed(10)).about("How many of the steps are checked."),
                on("Next step", W::Fixed(20)).about("The first step that isn't checked yet."),
                on("Next due", W::Fixed(16))
                    .number()
                    .about("When the next step is due: the time of the last check plus the time that step gives."),
                off("Started", W::Fixed(16)).number().about("When the run was started."),
                off("Finished", W::Fixed(16)).number().about("When the run was completed or abandoned."),
            ]
        } else {
            vec![
                always("Title", W::Flex(16)).about("The template's title. No two templates have the same one."),
                always("Steps", W::Fixed(6)).number().about("How many steps it has."),
                on("Runs", W::Fixed(5)).number().about("How many times it was started."),
                on("Tags", W::Fixed(16)).about("The tags on the template."),
                off("Total time", W::Fixed(10)).number().about("The times between its steps, added up."),
                off("Last run", W::Fixed(16)).number().about("When it was last started."),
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
            Ok(t.iter().map(|t| template_item(t, &n, &runs, cx.clock)).collect())
        }
    }
    fn actions(&self) -> Vec<(Action, &'static str)> {
        if self.0 {
            vec![
                (Action::CheckNext, "check next"),
                (Action::UncheckLast, "uncheck"),
                (Action::Abandon, "abandon"),
                (Action::Resume, "resume"),
            ]
        } else {
            vec![(Action::StartRun, "start run")]
        }
    }
    fn actions_for(&self, it: Option<&Item>) -> Vec<(Action, &'static str)> {
        // A run offers what its state allows.
        let state = it.filter(|_| self.0).map(|i| i.status.as_str());
        let fits = |a: Action| match state {
            Some("In progress") => a != Action::Resume,
            Some("Abandoned") => a == Action::Resume,
            Some(_) => false,
            None => true,
        };
        self.actions().into_iter().filter(|(a, _)| fits(*a)).collect()
    }
    fn editable(&self) -> bool {
        !self.0
    }
    fn empty(&self) -> &'static str {
        if self.0 { "no runs: start one from a template" } else { "no templates yet" }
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
const TAGS: usize = 1;
/// The field with a template's steps, one per line as [`step_row`]s.
pub const STEPS: usize = 2;

fn form(cx: &Ctx<'_>, t: Option<Checklist>) -> StoreResult<Form> {
    let taken = Taken::load(cx, "SELECT id, title, trashed_at IS NOT NULL FROM checklists")?;
    let g = |f: fn(&Checklist) -> Option<String>| t.as_ref().and_then(f);
    let f = Form::new(
        t.as_ref().map_or("New template".into(), |t| format!("Edit template — {}", t.title.as_str())),
        "checklist",
        t.is_none(),
    )
    .field(Field::new("Title", Kind::Text).req().saved(g(|t| Some(t.title.as_str().into()))))
    .field(
        Field::new("Tags", Kind::Multi).thirds(1).opts(tag_opts(cx)?).creates(Creates::Tag).saved(g(|t| keys(&t.tags))),
    )
    .field(
        Field::new("Steps", Kind::Long).saved(g(|t| Some(t.steps.iter().map(step_row).collect::<Vec<_>>().join("\n")))),
    );
    Ok(f.rules(&[("CL1", STEPS)]).plan(cx.clock, move |v| plan(v, t.as_ref(), &taken)))
}

fn plan(v: &mut Vals<'_>, t: Option<&Checklist>, taken: &Taken) -> Option<Out> {
    let c = v.clock;
    let title = v.text(TITLE);
    if let Some(m) = title.as_ref().and_then(|x| taken.problem(x.as_str(), t.map(|t| t.meta.id), "a template")) {
        v.problem(Some(TITLE), m);
    }
    let mut steps = vec![];
    // As typed: a step without a title starts with an empty column.
    let text = v.markdown(STEPS);
    let text = text.as_ref().map(|t| t.as_str()).unwrap_or_default();
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    if lines.is_empty() {
        v.problem(Some(STEPS), "add at least one step");
    }
    for (i, l) in lines.iter().enumerate() {
        match check_step(l, i + 1 == lines.len()) {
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
