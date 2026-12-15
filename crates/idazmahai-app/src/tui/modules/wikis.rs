//! Wikis (`design/01-ui.md` §10.7): Markdown pages, edited in `$EDITOR`.

use idazmahai_core::wikis::Wiki;
use idazmahai_store::StoreResult;

use super::common::*;
use crate::save_steps;
use crate::tui::form::{Creates, Field, Form, Kind, Out, Vals, save};
use crate::tui::screen::*;

/// The wiki page list.
pub struct Wikis;

/// The Wikis sub-views.
pub fn views() -> Vec<Box<dyn View>> {
    vec![Box::new(Wikis)]
}

impl View for Wikis {
    fn name(&self) -> &'static str {
        "Pages"
    }
    fn columns(&self) -> Vec<Col> {
        vec![col("TITLE", W::Flex(16), 0), col("UPDATED", W::Fixed(16), 50), col("TAGS", W::Fixed(18), 80)]
    }
    fn load(&self, cx: &Ctx<'_>, archived: bool) -> StoreResult<Vec<Item>> {
        let n = Names::load(cx)?;
        let mut v: Vec<Wiki> = all(cx, archived)?;
        v.sort_by_key(|w| w.title.as_str().to_lowercase());
        Ok(v.iter()
            .map(|w| {
                let mut d = vec![Detail::Heading(w.title.as_str().into())];
                d.extend(ref_details(&n, &w.tags, &w.resources));
                d.push(Detail::Gap);
                d.push(Detail::Markdown(w.notes.as_str().into()));
                Item {
                    id: w.meta.id,
                    record: "Wiki",
                    glyph: ("§", Tone::Accent),
                    cells: vec![
                        Cell::text(w.title.as_str()),
                        Cell::keyed(ts(cx.clock, w.meta.updated_at), Key::Num(w.meta.updated_at.as_second() as f64))
                            .dim(),
                        Cell::text(n.list(&w.tags)).dim(),
                    ],
                    status: "Page".into(),
                    title: w.title.as_str().into(),
                    details: d,
                    archived: w.meta.archived_at.is_some(),
                }
            })
            .collect())
    }
    fn empty(&self) -> &'static str {
        "no pages yet: [n] new page"
    }
    fn new_form(&self, cx: &Ctx<'_>) -> StoreResult<Option<Form>> {
        form(cx, None).map(Some)
    }
    fn edit_form(&self, cx: &Ctx<'_>, it: &Item) -> StoreResult<Option<Form>> {
        form(cx, get::<Wiki>(cx, it.id)?).map(Some)
    }
}

fn form(cx: &Ctx<'_>, w: Option<Wiki>) -> StoreResult<Form> {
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
        Field::new("Resources", Kind::Multi)
            .opts(resource_opts(cx)?)
            .creates(Creates::Resource)
            .saved(g(|w| keys(&w.resources))),
    );
    Ok(f.plan(cx.clock, move |v| plan(v, w.as_ref())))
}

fn plan(v: &mut Vals<'_>, w: Option<&Wiki>) -> Option<Out> {
    let c = v.clock;
    let title = v.text(0);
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
