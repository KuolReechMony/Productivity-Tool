//! Wikis: Markdown pages, the one saved last first.

use idazmahai_core::wikis::Wiki;
use idazmahai_store::StoreResult;

use super::common::*;
use crate::form::{Creates, Field, Form, Kind, Out, Vals, save};
use crate::options::{Allowed, Choice};
use crate::save_steps;
use crate::screen::*;

/// The wiki page list.
pub struct Wikis;

/// Key of the option for what the page editor shows at first.
pub const EDITOR: &str = "editor";

/// The options of Wikis.
pub fn options() -> Vec<Choice> {
    let modes = ["Edit", "Split", "Preview"].map(String::from).to_vec();
    let about = "What the page editor opens with: the Markdown, the page as it will look, or both side by side.";
    vec![Choice::new(EDITOR, "Default editor mode", about, Allowed::Pick(modes))]
}

/// The Wikis sub-views.
pub fn views() -> Vec<Box<dyn View>> {
    vec![Box::new(Wikis)]
}

impl View for Wikis {
    fn name(&self) -> &'static str {
        "Pages"
    }
    fn columns(&self) -> Vec<Col> {
        vec![
            always("Title", W::Flex(16)).about("The page's title. No two pages have the same one."),
            on("Updated", W::Fixed(16)).number().about("When the page was last saved. The latest comes first."),
            on("Tags", W::Fixed(18)).about("The tags on the page."),
            off("Created", W::Fixed(16)).number().about("When the page was written first."),
            off("Word count", W::Fixed(10)).number().about("How many words the page has, without Markdown signs."),
            off("Links", W::Fixed(5)).number().about("How many saved web addresses are attached to the page."),
        ]
    }
    fn load(&self, cx: &Ctx<'_>, archived: bool) -> StoreResult<Vec<Item>> {
        let n = Names::load(cx)?;
        let mut v: Vec<Wiki> = all(cx, archived)?;
        v.sort_by_key(|w| (std::cmp::Reverse(w.meta.updated_at), w.title.as_str().to_lowercase()));
        Ok(v.iter()
            .map(|w| {
                let words = words(w.notes.as_str());
                let mut d = vec![Detail::Heading(w.title.as_str().into()), Detail::Markdown(w.notes.as_str().into())];
                d.push(kv("Created", ts(cx.clock, w.meta.created_at)));
                d.push(kv("Updated", ts(cx.clock, w.meta.updated_at)));
                d.push(kv("Words", words.to_string()));
                d.extend(ref_details(&n, &w.tags, &w.resources));
                Item {
                    id: w.meta.id,
                    record: "Wiki",
                    glyph: ("§", Tone::Accent),
                    cells: vec![
                        Cell::text(w.title.as_str()),
                        when(cx.clock, Some(w.meta.updated_at)),
                        Cell::text(n.list(&w.tags)).dim(),
                        when(cx.clock, Some(w.meta.created_at)),
                        Cell::keyed(words.to_string(), Key::Num(words as f64)).dim(),
                        Cell::keyed(w.resources.len().to_string(), Key::Num(w.resources.len() as f64)).dim(),
                    ],
                    status: String::new(),
                    title: w.title.as_str().into(),
                    details: d,
                    archived: w.meta.archived_at.is_some(),
                }
            })
            .collect())
    }
    fn empty(&self) -> &'static str {
        "no pages yet"
    }
    fn new_form(&self, cx: &Ctx<'_>) -> StoreResult<Option<Form>> {
        form(cx, None).map(Some)
    }
    fn edit_form(&self, cx: &Ctx<'_>, it: &Item) -> StoreResult<Option<Form>> {
        form(cx, get::<Wiki>(cx, it.id)?).map(Some)
    }
}

/// How many words a page has. Markdown signs that stand alone (`#`, `-`, `|`) don't count.
pub fn words(notes: &str) -> usize {
    notes.split_whitespace().filter(|w| w.chars().any(char::is_alphanumeric)).count()
}

fn form(cx: &Ctx<'_>, w: Option<Wiki>) -> StoreResult<Form> {
    let taken = Taken::load(cx, "SELECT id, title, trashed_at IS NOT NULL FROM wikis")?;
    let g = |f: fn(&Wiki) -> Option<String>| w.as_ref().and_then(f);
    let f = Form::new(
        w.as_ref().map_or("New page".into(), |w| format!("Edit page — {}", w.title.as_str())),
        "wiki",
        w.is_none(),
    )
    .field(Field::new("Title", Kind::Text).req().saved(g(|w| Some(w.title.as_str().into()))))
    .field(Field::new("Notes", Kind::Long).req().saved(g(|w| Some(w.notes.as_str().into()))))
    .field(Field::new("Tags", Kind::Multi).opts(tag_opts(cx)?).creates(Creates::Tag).saved(g(|w| keys(&w.tags))))
    .field(
        Field::new("Links", Kind::Multi)
            .opts(resource_opts(cx)?)
            .creates(Creates::Resource)
            .saved(g(|w| keys(&w.resources))),
    );
    Ok(f.plan(cx.clock, move |v| plan(v, w.as_ref(), &taken)))
}

fn plan(v: &mut Vals<'_>, w: Option<&Wiki>, taken: &Taken) -> Option<Out> {
    let c = v.clock;
    let title = v.text(0);
    if let Some(m) = title.as_ref().and_then(|t| taken.problem(t.as_str(), w.map(|w| w.meta.id), "a page")) {
        v.problem(Some(0), m);
    }
    let notes = v.markdown(1);
    let (tags, res) = (refs(v.ids(2)), refs(v.ids(3)));
    v.stop()?;
    let (title, notes) = (title?, notes?);
    let Some(w) = w else {
        let mut n = v.ok(None, Wiki::try_new(c, title, notes))?;
        if !tags.is_empty() {
            n = v.at(2, n.set_tags(c, tags))?;
        }
        if !res.is_empty() {
            n = v.at(3, n.set_resources(c, res))?;
        }
        let id = n.meta.id;
        return Some(save(move |tx| {
            Box::pin(async move {
                tx.create_wiki(&n).await?;
                Ok(Some(id))
            })
        }));
    };
    let mut cur = w.clone();
    let mut steps = vec![];
    if v.changed(0) {
        cur = v.at(0, cur.try_update_title(c, title))?;
        steps.push(("update_title", cur.clone()));
    }
    if v.changed(1) {
        cur = v.at(1, cur.try_update_notes(c, notes))?;
        steps.push(("update_notes", cur.clone()));
    }
    if v.changed(2) {
        cur = v.at(2, cur.set_tags(c, tags))?;
        steps.push(("set_tags", cur.clone()));
    }
    if v.changed(3) {
        cur = v.at(3, cur.set_resources(c, res))?;
        steps.push(("set_resources", cur.clone()));
    }
    Some(save_steps!(w.clone(), steps, w.meta.id, save_wiki))
}
