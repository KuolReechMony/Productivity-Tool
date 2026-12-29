//! Me → Trash: everything trashed, across modules, with what was saved in it. Nothing leaves the
//! trash by itself.

use idazmahai_core::Id;
use idazmahai_store::StoreResult;
use serde_json::Value;

use super::common::*;
use crate::action::Action;
use crate::form::split_camel;
use crate::records::{self, Op};
use crate::screen::*;

/// The Trash sub-view.
pub struct Trash;

/// The module a kind of record belongs to, as its name is shown, and what one is called.
fn kind(record: &str) -> (&'static str, String) {
    let module = match record {
        "Task" => "Tasks",
        "Event" => "Events",
        "Wiki" => "Wikis",
        "FinanceInstitute" | "FinanceAccount" | "FinanceTransaction" | "FinanceBudget" | "Subscription" => "Money",
        "JobProspect" | "JobApplication" | "JobPosition" => "Career",
        "Course" | "CourseSession" | "Assignment" | "CourseRequirement" => "School",
        "Recipe" | "Grocery" => "Food",
        "Checklist" | "ChecklistRun" => "Lists",
        "Asset" | "Document" | "LentItem" => "Items",
        "FilmEntry" => "Feeds",
        _ => "Me",
    };
    let name = match record {
        "Wiki" => "Page",
        "Checklist" => "List template",
        "ChecklistRun" => "List run",
        "Asset" => "Belonging",
        "FilmEntry" => "Film",
        "Location" => "Place",
        "Resource" => "Link",
        r => return (module, sentence(&split_camel(r.trim_start_matches("Finance").trim_start_matches("Job")))),
    };
    (module, name.into())
}

fn sentence(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// The attached kinds, by field name.
fn attached(field: &str) -> Option<&'static str> {
    Some(match field {
        "tags" => "Tags",
        "resources" => "Links",
        "locations" => "Places",
        "contacts" | "instructors" => "Contacts",
        "depends_on" => "Depends on",
        _ => return None,
    })
}

/// A saved value in a few words; `None` for what says nothing to the user.
fn plain(cx: &Ctx<'_>, names: &Names, v: &Value) -> Option<String> {
    match v {
        Value::Bool(b) => Some(if *b { "yes" } else { "no" }.into()),
        Value::Number(n) => Some(n.to_string()),
        Value::String(s) => {
            if let Ok(id) = s.parse::<uuid::Uuid>() {
                return names.known(Id(id));
            }
            if let Ok(t) = s.parse::<idazmahai_core::time::Timestamp>() {
                return Some(ts(cx.clock, t));
            }
            if let Ok(d) = s.parse::<idazmahai_core::time::DateTime>()
                && s.contains('T')
            {
                return Some(dt(d));
            }
            // A stored name such as `InProgress`, not something typed.
            let stored = s.len() > 1
                && s.chars().next().is_some_and(char::is_uppercase)
                && s.chars().all(|c| c.is_ascii_alphabetic())
                && s.chars().any(char::is_lowercase);
            Some(if stored { split_camel(s) } else { s.clone() })
        }
        Value::Object(o) => match (o.get("amount"), o.get("currency")) {
            (Some(Value::String(a)), Some(Value::String(c))) => Some(format!("{a} {c}")),
            _ => None,
        },
        _ => None,
    }
    .filter(|s| !s.trim().is_empty())
}

/// What was saved in a trashed record: its values, its longer texts, and what was attached.
fn saved(cx: &Ctx<'_>, names: &Names, record: &Value, title: &str) -> Vec<Detail> {
    let Some(fields) = record.as_object() else { return vec![] };
    let (mut values, mut texts, mut lists) = (vec![], vec![], vec![]);
    for (k, v) in fields {
        // Bookkeeping, not something the user wrote.
        if matches!(k.as_str(), "meta" | "id" | "tz" | "series" | "series_id" | "series_occurrence" | "external_ref") {
            continue;
        }
        let label = || sentence(&k.replace('_', " "));
        if let (Some(kind), Value::Array(ids)) = (attached(k), v) {
            let ids = ids.iter().filter_map(|x| x.as_str()?.parse::<uuid::Uuid>().ok()).map(Id);
            lists.push(names.attached::<()>(kind, &refs(ids.collect())));
        } else if let Value::Array(a) = v {
            if !a.is_empty() {
                values.push(kv(label(), a.len().to_string()));
            }
        } else if matches!(k.as_str(), "description" | "notes" | "content" | "body")
            && let Value::String(s) = v
            && s != title
            && !s.trim().is_empty()
        {
            texts.extend([Detail::Gap, Detail::Heading(label()), Detail::Markdown(s.clone())]);
        } else if let Some(x) = plain(cx, names, v).filter(|x| x != title) {
            values.push(kv(label(), x));
        }
    }
    values.into_iter().chain(texts).chain(lists).collect()
}

impl View for Trash {
    fn name(&self) -> &'static str {
        "Trash"
    }
    fn columns(&self) -> Vec<Col> {
        vec![
            always("Type", W::Fixed(14)).about("What kind of record it is"),
            always("Title", W::Flex(14)).about("Its title or name"),
            on("Trashed on", W::Fixed(17)).number().about("When you moved it to the trash"),
            off("Module", W::Fixed(9)).about("Where it goes back to when you restore it"),
        ]
    }
    fn load(&self, cx: &Ctx<'_>, _archived: bool) -> StoreResult<Vec<Item>> {
        let v = cx.db.read(async |c| records::trashed(c).await)?;
        let mut names = Names::load(cx)?;
        for t in &v {
            names.add(t.id, t.title.clone());
        }
        for t in all::<idazmahai_core::tasks::TaskData>(cx, true)? {
            names.add(t.meta.id, t.title.as_str());
        }
        Ok(v.into_iter()
            .map(|t| {
                let at = ts(cx.clock, idazmahai_core::time::from_micros(t.at));
                let (module, what) = kind(t.record);
                let mut details = vec![kv("Module", module), kv("Type", what.clone()), kv("Trashed on", at.clone())];
                details.extend(saved(cx, &names, &t.saved, &t.title));
                Item {
                    id: t.id,
                    record: t.record,
                    glyph: ("🗑", Tone::Dim),
                    cells: vec![
                        Cell::text(what.clone()).dim(),
                        Cell::text(t.title.clone()),
                        Cell::keyed(at, Key::Num(t.at as f64)).dim(),
                        Cell::text(module).dim(),
                    ],
                    status: what,
                    title: t.title,
                    details,
                    archived: false,
                }
            })
            .collect())
    }
    fn actions(&self) -> Vec<(Action, &'static str)> {
        vec![(Action::Restore, "restore"), (Action::DeleteForever, "delete forever")]
    }
    fn empty(&self) -> &'static str {
        "the trash is empty"
    }
    fn lifecycle(&self) -> bool {
        false
    }
    fn act(&self, cx: &Ctx<'_>, action: Action, it: Option<&Item>) -> Act {
        let Some(it) = it else { return Act::Unhandled };
        let (rec, id) = (it.record, it.id);
        match action {
            Action::Restore => Act::from(
                cx.db.write(async |tx| records::apply(tx, Op::Restore, rec, id).await),
                format!("restored \"{}\"", it.title),
            ),
            Action::DeleteForever => Act::Flow(Flow::Purge(rec, id, it.title.clone())),
            _ => Act::Unhandled,
        }
    }
}
