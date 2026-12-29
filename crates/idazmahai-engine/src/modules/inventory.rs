//! Items / Inventory: Assets · Documents (expiring first, expired
//! red) · Lent (`→` lent out, `←` borrowed; overdue red). A lent item can be returned, and the return undone.

use idazmahai_core::inventory::{
    AnyLentItem, Asset, Document, DocumentValidity, LendDirection, LentItem, LentItemData, NewLentItem,
};
use idazmahai_core::time::Clock;
use idazmahai_core::{Id, Ref};
use idazmahai_store::StoreResult;

use super::common::*;
use crate::action::Action;
use crate::form::{Creates, END_OF_DAY, Field, Form, Kind, Opt, save};
use crate::limits::{At, Limits};
use crate::save_steps;
use crate::screen::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Which {
    Assets,
    Documents,
    Lent,
}

/// One Items sub-view.
pub struct Items(Which);

/// The Items sub-views.
pub fn views() -> Vec<Box<dyn View>> {
    [Which::Assets, Which::Documents, Which::Lent].into_iter().map(|w| Box::new(Items(w)) as Box<dyn View>).collect()
}

fn asset_opts(cx: &Ctx<'_>) -> StoreResult<Vec<Opt>> {
    opts::<Asset>(cx, |a| a.title.as_str().to_string())
}

fn asset_names(cx: &Ctx<'_>, n: &mut Names) -> StoreResult<()> {
    for a in all::<Asset>(cx, true)? {
        n.add(a.meta.id, a.title.as_str());
    }
    Ok(())
}

fn asset_item(a: &Asset, n: &Names, docs: usize) -> Item {
    let mut d = vec![
        Detail::Heading(a.title.as_str().into()),
        Detail::Gap,
        Detail::Text(a.description.as_str().into()),
        Detail::Gap,
    ];
    if a.location.is_some() {
        d.push(kv("Location", n.opt(&a.location)));
    }
    d.push(kv("Documents", docs.to_string()));
    d.extend(ref_details(n, &a.tags, &a.resources));
    Item {
        id: a.meta.id,
        record: "Asset",
        glyph: ("■", Tone::Fg),
        cells: vec![
            Cell::text(a.title.as_str()),
            Cell::text(n.opt(&a.location)).dim(),
            Cell::keyed(docs.to_string(), Key::Num(docs as f64)).dim(),
            Cell::text(n.list(&a.tags)).dim(),
        ],
        status: "Asset".into(),
        title: a.title.as_str().into(),
        details: d,
        archived: a.meta.archived_at.is_some(),
    }
}

fn doc_item(x: &Document, n: &Names, c: &dyn Clock) -> Item {
    let today = c.today();
    let expired = x.validity(c) == DocumentValidity::Expired;
    let soon = !expired && x.expires.is_some_and(|e| (e - today).get_days() <= 30);
    let tone = if expired {
        Tone::Error
    } else if soon {
        Tone::Warn
    } else {
        Tone::Fg
    };
    let status = if expired {
        "Expired"
    } else if soon {
        "Expiring soon"
    } else {
        "Valid"
    };
    let exp = x.expires.map(|e| format!("{e} ({})", rel_days(today, e))).unwrap_or_else(|| "never".into());
    let mut d = vec![Detail::Heading(x.title.as_str().into()), Detail::Gap];
    d.push(Detail::Kv("Status".into(), status.into(), tone));
    d.push(kv("Received", x.received.to_string()));
    d.push(Detail::Kv("Expires".into(), exp, tone));
    if x.asset_id.is_some() {
        d.push(kv("Belongs to", n.opt(&x.asset_id)));
    }
    d.extend(ref_details(n, &x.tags, &x.resources));
    Item {
        id: x.meta.id,
        record: "Document",
        glyph: (if expired { "!" } else { "▤" }, tone),
        cells: vec![
            Cell::text(x.title.as_str()),
            Cell::keyed(
                x.expires.map(|e| e.to_string()).unwrap_or_else(|| "—".into()),
                x.expires.map_or(Key::None, date_key),
            )
            .tone(tone),
            Cell::text(n.opt(&x.asset_id)).dim(),
            Cell::keyed(x.received.to_string(), date_key(x.received)).dim(),
        ],
        status: status.into(),
        title: x.title.as_str().into(),
        details: d,
        archived: x.meta.archived_at.is_some(),
    }
}

fn lent_item(x: &LentItemData, n: &Names, c: &dyn Clock) -> Item {
    let overdue = x.overdue(c);
    let back = x.returned_at.is_some();
    let arrow = if x.direction == LendDirection::LentOut { "→" } else { "←" };
    let tone = if back {
        Tone::Dim
    } else if overdue {
        Tone::Error
    } else {
        Tone::Fg
    };
    let status = if back {
        "Returned"
    } else if overdue {
        "Overdue"
    } else {
        "Out"
    };
    let who = n.of(x.contact.id);
    let mut d = vec![
        Detail::Heading(x.title.as_str().into()),
        Detail::Gap,
        Detail::Text(x.description.as_str().into()),
        Detail::Gap,
    ];
    d.push(Detail::Kv("Status".into(), status.into(), tone));
    let dir =
        if x.direction == LendDirection::LentOut { format!("lent to {who}") } else { format!("borrowed from {who}") };
    d.push(kv("Direction", dir));
    d.push(kv("Since", dt(x.checked_out_at)));
    if let Some(due) = x.due_date {
        d.push(Detail::Kv("Due back".into(), dt(due), if overdue { Tone::Error } else { Tone::Fg }));
    }
    if let Some(r) = x.returned_at {
        d.push(kv("Returned", dt(r)));
    }
    if x.asset_id.is_some() {
        d.push(kv("Asset", n.opt(&x.asset_id)));
    }
    d.extend(ref_details(n, &x.tags, &x.resources));
    Item {
        id: x.meta.id,
        record: "LentItem",
        glyph: (arrow, tone),
        cells: vec![
            Cell::text(x.title.as_str()),
            Cell::text(who),
            Cell::keyed(x.due_date.map(dt_short).unwrap_or_default(), x.due_date.map_or(Key::None, dt_key)).tone(tone),
            Cell::keyed(dt_short(x.checked_out_at), dt_key(x.checked_out_at)).dim(),
        ],
        status: status.into(),
        title: x.title.as_str().into(),
        details: d,
        archived: x.meta.archived_at.is_some(),
    }
}

impl View for Items {
    fn name(&self) -> &'static str {
        match self.0 {
            Which::Assets => "Assets",
            Which::Documents => "Documents",
            Which::Lent => "Lent",
        }
    }
    fn columns(&self) -> Vec<Col> {
        match self.0 {
            Which::Assets => vec![
                col("TITLE", W::Flex(16), 0),
                col("LOCATION", W::Fixed(16), 60),
                col("DOCS", W::Fixed(5), 70),
                col("TAGS", W::Fixed(16), 100),
            ],
            Which::Documents => vec![
                col("TITLE", W::Flex(16), 0),
                col("EXPIRES", W::Fixed(10), 0),
                col("ASSET", W::Fixed(16), 70),
                col("RECEIVED", W::Fixed(10), 100),
            ],
            Which::Lent => vec![
                col("ITEM", W::Flex(14), 0),
                col("WHO", W::Fixed(14), 0),
                col("DUE BACK", W::Fixed(16), 70),
                col("SINCE", W::Fixed(16), 100),
            ],
        }
    }
    fn load(&self, cx: &Ctx<'_>, archived: bool) -> StoreResult<Vec<Item>> {
        let c = cx.clock;
        let mut n = Names::load(cx)?;
        asset_names(cx, &mut n)?;
        match self.0 {
            Which::Assets => {
                let docs: Vec<Document> = all(cx, false)?;
                let mut v: Vec<Asset> = all(cx, archived)?;
                v.sort_by_key(|a| a.title.as_str().to_lowercase());
                Ok(v.iter()
                    .map(|a| {
                        asset_item(
                            a,
                            &n,
                            docs.iter().filter(|d| d.asset_id.as_ref().is_some_and(|r| r.id == a.meta.id)).count(),
                        )
                    })
                    .collect())
            }
            Which::Documents => {
                let mut v: Vec<Document> = all(cx, archived)?;
                // Expiring soonest first; documents that never expire last.
                v.sort_by_key(|d| (d.expires.is_none(), d.expires));
                Ok(v.iter().map(|d| doc_item(d, &n, c)).collect())
            }
            Which::Lent => {
                let mut v: Vec<LentItemData> = all(cx, archived)?;
                v.sort_by_key(|x| {
                    (x.returned_at.is_some(), x.due_date.is_none(), x.due_date, std::cmp::Reverse(x.checked_out_at))
                });
                Ok(v.iter().map(|x| lent_item(x, &n, c)).collect())
            }
        }
    }
    fn actions(&self) -> Vec<(Action, &'static str)> {
        match self.0 {
            Which::Lent => vec![(Action::MarkReturned, "returned"), (Action::UndoReturn, "undo return")],
            _ => vec![],
        }
    }
    fn empty(&self) -> &'static str {
        match self.0 {
            Which::Assets => "no assets yet",
            Which::Documents => "no documents yet",
            Which::Lent => "nothing lent or borrowed",
        }
    }
    fn new_form(&self, cx: &Ctx<'_>) -> StoreResult<Option<Form>> {
        match self.0 {
            Which::Assets => asset_form(cx, None),
            Which::Documents => doc_form(cx, None),
            Which::Lent => lent_form(cx, None),
        }
        .map(Some)
    }
    fn edit_form(&self, cx: &Ctx<'_>, it: &Item) -> StoreResult<Option<Form>> {
        let id = it.id;
        match self.0 {
            Which::Assets => asset_form(cx, get::<Asset>(cx, id)?),
            Which::Documents => doc_form(cx, get::<Document>(cx, id)?),
            Which::Lent => lent_form(cx, Some(cx.db.peek(async |tx| tx.load_lent_item(id).await)?)),
        }
        .map(Some)
    }
    fn act(&self, cx: &Ctx<'_>, action: Action, it: Option<&Item>) -> Act {
        let (Some(it), Which::Lent) = (it, self.0) else { return Act::Unhandled };
        match action {
            Action::MarkReturned => Act::Ask(
                Ask::new("returned when", Kind::DateTime, "returned")
                    .prefill(dt(cx.clock.now_civil()))
                    .limits(returned_limits(cx, it.id)),
            ),
            Action::UndoReturn => {
                let (id, c) = (it.id, cx.clock);
                let r = cx.db.write(async |tx| {
                    let x = tx.load_lent_item(id).await?;
                    let before = x.data().clone();
                    let after = match x {
                        AnyLentItem::Returned(x) => x.try_undo_return(c)?.into_data(),
                        AnyLentItem::Out(_) => {
                            return Err(idazmahai_core::DomainError::invalid("item", "it hasn't been returned").into());
                        }
                    };
                    tx.save_lent_item("undo_return", &before, &after).await
                });
                Act::from(r, "return undone")
            }
            _ => Act::Unhandled,
        }
    }
    fn answer(&self, cx: &Ctx<'_>, tag: &'static str, it: Option<&Item>, text: &str) -> Act {
        let (Some(it), "returned") = (it, tag) else { return Act::Unhandled };
        let c = cx.clock;
        let at = match crate::input::parse_datetime(text, c.now_civil(), END_OF_DAY) {
            Ok(d) => d,
            Err(e) => return Act::Err(e.to_string()),
        };
        let id = it.id;
        let r = cx.db.write(async |tx| {
            let x = tx.load_lent_item(id).await?;
            let before = x.data().clone();
            let after = match x {
                AnyLentItem::Out(x) => x.try_mark_returned(c, at)?.into_data(),
                AnyLentItem::Returned(_) => {
                    return Err(idazmahai_core::DomainError::invalid("item", "it is already returned").into());
                }
            };
            tx.save_lent_item("mark_returned", &before, &after).await
        });
        Act::from(r, "marked returned")
    }
}

// ───────────────────────────── forms ─────────────────────────────

/// A return: from the check-out up to now.
fn returned_limits(cx: &Ctx<'_>, id: Id) -> Limits {
    match get::<LentItemData>(cx, id) {
        Ok(Some(x)) => Limits::any()
            .from(At::Moment(x.checked_out_at), "must be on or after the day it changed hands")
            .not_future(At::NowIn(x.tz.tz())),
        _ => Limits::any().not_future(At::Now),
    }
}

fn asset_form(cx: &Ctx<'_>, a: Option<Asset>) -> StoreResult<Form> {
    let g = |f: fn(&Asset) -> Option<String>| a.as_ref().and_then(f);
    let f = Form::new(
        a.as_ref().map_or("New asset".into(), |a| format!("Edit asset — {}", a.title.as_str())),
        "asset",
        a.is_none(),
    )
    .field(Field::new("Title", Kind::Text).req().saved(g(|a| Some(a.title.as_str().into()))))
    .field(Field::new("Description", Kind::Long).req().saved(g(|a| Some(a.description.as_str().into()))))
    .field(
        Field::new("Location", Kind::Choice)
            .opts(location_opts(cx)?)
            .creates(Creates::Location)
            .saved(g(|a| key(&a.location))),
    )
    .field(Field::new("Tags", Kind::Multi).opts(tag_opts(cx)?).creates(Creates::Tag).saved(g(|a| keys(&a.tags))))
    .field(
        Field::new("Resources", Kind::Multi)
            .opts(resource_opts(cx)?)
            .creates(Creates::Resource)
            .saved(g(|a| keys(&a.resources))),
    );
    Ok(f.plan(cx.clock, move |v| {
        let c = v.clock;
        let (title, desc) = (v.text(0), v.text(1));
        let loc = v.raw(2).and_then(|_| v.id(2)).map(Ref::new);
        let (tags, res) = (refs(v.ids(3)), refs(v.ids(4)));
        v.stop()?;
        let (title, desc) = (title?, desc?);
        let Some(a) = &a else {
            let mut n = v.ok(None, Asset::try_new(c, title, desc))?;
            if loc.is_some() {
                n = v.at(2, n.set_location(c, loc))?;
            }
            if !tags.is_empty() {
                n = v.at(3, n.set_tags(c, tags))?;
            }
            if !res.is_empty() {
                n = v.at(4, n.set_resources(c, res))?;
            }
            let id = n.meta.id;
            return Some(save(move |tx| {
                Box::pin(async move {
                    tx.create_asset(&n).await?;
                    Ok(Some(id))
                })
            }));
        };
        let mut cur = a.clone();
        let mut out = vec![];
        if v.changed(0) || v.changed(1) {
            cur = v.ok(None, cur.try_update(c, title, desc))?;
            out.push(("update", cur.clone()));
        }
        if v.changed(2) {
            cur = v.at(2, cur.set_location(c, loc))?;
            out.push(("set_location", cur.clone()));
        }
        if v.changed(3) {
            cur = v.at(3, cur.set_tags(c, tags))?;
            out.push(("set_tags", cur.clone()));
        }
        if v.changed(4) {
            cur = v.at(4, cur.set_resources(c, res))?;
            out.push(("set_resources", cur.clone()));
        }
        Some(save_steps!(a.clone(), out, a.meta.id, save_asset))
    }))
}

fn doc_form(cx: &Ctx<'_>, x: Option<Document>) -> StoreResult<Form> {
    let g = |f: fn(&Document) -> Option<String>| x.as_ref().and_then(f);
    let mut f = Form::new(
        x.as_ref().map_or("New document".into(), |x| format!("Edit document — {}", x.title.as_str())),
        "document",
        x.is_none(),
    )
    .field(Field::new("Title", Kind::Text).req().saved(g(|x| Some(x.title.as_str().into()))))
    .field(Field::new("Received", Kind::Date).req().saved(g(|x| Some(x.received.to_string()))))
    .field(Field::new("Expires", Kind::Date).saved(g(|x| x.expires.map(|e| e.to_string()))))
    .field(Field::new("Asset", Kind::Choice).opts(asset_opts(cx)?).saved(g(|x| key(&x.asset_id))))
    .field(Field::new("Tags", Kind::Multi).opts(tag_opts(cx)?).creates(Creates::Tag).saved(g(|x| keys(&x.tags))))
    .field(
        Field::new("Resources", Kind::Multi)
            .opts(resource_opts(cx)?)
            .creates(Creates::Resource)
            .saved(g(|x| keys(&x.resources))),
    );
    if x.is_none() {
        f.fields[1] = f.fields[1].clone().prefill(cx.clock.today().to_string());
    }
    let f = f.limit(1, |_| Limits::any().not_future(At::Today)).limit(2, |p| match p.date(1) {
        Some(r) => Limits::any().after(At::Day(r), "must be after the received date"),
        None => Limits::any(),
    });
    Ok(f.rules(&[("DO1", 2), ("received", 1), ("expires", 2)]).plan(cx.clock, move |v| {
        let c = v.clock;
        let title = v.text(0);
        let (received, expires) = (v.date(1), v.date(2));
        let asset = v.raw(3).and_then(|_| v.id(3)).map(Ref::new);
        let (tags, res) = (refs(v.ids(4)), refs(v.ids(5)));
        v.stop()?;
        let (title, received) = (title?, received?);
        if received > c.today() {
            v.problem(Some(1), "can't be in the future");
        }
        if expires.is_some_and(|e| e <= received) {
            v.problem(Some(2), "must be after the received date");
        }
        v.stop()?;
        let Some(x) = &x else {
            let mut n = v.ok(None, Document::try_new(c, title, received, expires))?;
            if asset.is_some() {
                n = v.at(3, n.set_asset(c, asset))?;
            }
            if !tags.is_empty() {
                n = v.at(4, n.set_tags(c, tags))?;
            }
            if !res.is_empty() {
                n = v.at(5, n.set_resources(c, res))?;
            }
            let id = n.meta.id;
            return Some(save(move |tx| {
                Box::pin(async move {
                    tx.create_document(&n).await?;
                    Ok(Some(id))
                })
            }));
        };
        let mut cur = x.clone();
        let mut out = vec![];
        if v.changed(0) || v.changed(1) || v.changed(2) {
            cur = v.ok(None, cur.try_update(c, title, received, expires))?;
            out.push(("update", cur.clone()));
        }
        if v.changed(3) {
            cur = v.at(3, cur.set_asset(c, asset))?;
            out.push(("set_asset", cur.clone()));
        }
        if v.changed(4) {
            cur = v.at(4, cur.set_tags(c, tags))?;
            out.push(("set_tags", cur.clone()));
        }
        if v.changed(5) {
            cur = v.at(5, cur.set_resources(c, res))?;
            out.push(("set_resources", cur.clone()));
        }
        Some(save_steps!(x.clone(), out, x.meta.id, save_document))
    }))
}

fn lent_form(cx: &Ctx<'_>, x: Option<AnyLentItem>) -> StoreResult<Form> {
    let d = x.as_ref().map(|x| x.data().clone());
    let g = |f: fn(&LentItemData) -> Option<String>| d.as_ref().and_then(f);
    let mut f = Form::new(
        d.as_ref().map_or("New lent / borrowed item".into(), |d| format!("Edit — {}", d.title.as_str())),
        "lent",
        d.is_none(),
    )
    .field(Field::new("Title", Kind::Text).req().saved(g(|d| Some(d.title.as_str().into()))))
    .field(Field::new("Description", Kind::Long).req().saved(g(|d| Some(d.description.as_str().into()))))
    .field(
        Field::new("Direction", Kind::Choice)
            .req()
            .opts(vec![Opt::new("LentOut", "I lent it out"), Opt::new("Borrowed", "I borrowed it")])
            .saved(g(|d| Some(d.direction.as_str().into()))),
    )
    .field(
        Field::new("Who", Kind::Choice)
            .req()
            .opts(contact_opts(cx)?)
            .creates(Creates::Contact)
            .saved(g(|d| Some(d.contact.id.to_string()))),
    )
    .field(Field::new("Since", Kind::DateTime).req().saved(g(|d| Some(dt(d.checked_out_at)))))
    .field(Field::new("Due back", Kind::DateTime).saved(g(|d| d.due_date.map(dt))))
    .field(Field::new("Asset", Kind::Choice).opts(asset_opts(cx)?).saved(g(|d| key(&d.asset_id))))
    .field(Field::new("Tags", Kind::Multi).opts(tag_opts(cx)?).creates(Creates::Tag).saved(g(|d| keys(&d.tags))))
    .field(
        Field::new("Resources", Kind::Multi)
            .opts(resource_opts(cx)?)
            .creates(Creates::Resource)
            .saved(g(|d| keys(&d.resources))),
    );
    if d.is_some() {
        // Direction, check-out time and asset are fixed once recorded.
        for i in [2, 4, 6] {
            f.fields[i] = f.fields[i].clone().read_only();
        }
    } else {
        f.fields[2] = f.fields[2].clone().prefill("LentOut");
        f.fields[4] = f.fields[4].clone().prefill(dt(cx.clock.now_civil()));
    }
    let returned = d.as_ref().is_some_and(|d| d.returned_at.is_some());
    let f = f.limit(4, |_| Limits::any().not_future(At::Now)).limit(5, move |p| match p.at(4) {
        _ if returned => Limits::fixed("undo the return before changing these details"),
        Some(s) => Limits::any().after(At::Moment(s), "must be after the check-out time"),
        None => Limits::any(),
    });
    Ok(f.rules(&[("LI1", 4), ("LI2", 5)]).plan(cx.clock, move |v| {
        let c = v.clock;
        let (title, desc) = (v.text(0), v.text(1));
        let dir = v.choice_as(2, LendDirection::parse);
        let who = v.id(3).map(Ref::new);
        let since = v.datetime(4, END_OF_DAY);
        let due = v.datetime(5, END_OF_DAY);
        let asset = v.raw(6).and_then(|_| v.id(6)).map(Ref::new);
        let (tags, res) = (refs(v.ids(7)), refs(v.ids(8)));
        v.stop()?;
        let (title, desc, dir, who, since) = (title?, desc?, dir?, who?, since?);
        if due.is_some_and(|d| d <= since) {
            v.problem(Some(5), "must be after the check-out time");
            return None;
        }
        let Some(any) = &x else {
            let n = NewLentItem {
                title,
                description: desc,
                direction: dir,
                contact: who,
                asset_id: asset,
                checked_out_at: since,
                due_date: due,
            };
            let mut item: LentItem<idazmahai_core::inventory::Out> = v.ok(None, LentItem::try_new(c, n))?;
            if !tags.is_empty() {
                item = v.at(7, item.set_tags(c, tags))?;
            }
            if !res.is_empty() {
                item = v.at(8, item.set_resources(c, res))?;
            }
            let data = item.into_data();
            let id = data.meta.id;
            return Some(save(move |tx| {
                Box::pin(async move {
                    tx.create_lent_item(&data).await?;
                    Ok(Some(id))
                })
            }));
        };
        let before = any.data().clone();
        let mut out: Vec<(&'static str, LentItemData)> = vec![];
        match any.clone() {
            AnyLentItem::Out(mut it) => {
                if [0, 1, 3, 5].iter().any(|&i| v.changed(i)) {
                    it = v.ok(None, it.try_update(c, title, desc, due, who))?;
                    out.push(("update", it.data().clone()));
                }
                if v.changed(7) {
                    it = v.at(7, it.set_tags(c, tags))?;
                    out.push(("set_tags", it.data().clone()));
                }
                if v.changed(8) {
                    it = v.at(8, it.set_resources(c, res))?;
                    out.push(("set_resources", it.data().clone()));
                }
            }
            AnyLentItem::Returned(mut it) => {
                if [0, 1, 3, 5].iter().any(|&i| v.changed(i)) {
                    v.problem(None, "undo the return before changing these details");
                    return None;
                }
                if v.changed(7) {
                    it = v.at(7, it.set_tags(c, tags))?;
                    out.push(("set_tags", it.data().clone()));
                }
                if v.changed(8) {
                    it = v.at(8, it.set_resources(c, res))?;
                    out.push(("set_resources", it.data().clone()));
                }
            }
        }
        let id: Id = before.meta.id;
        Some(save_steps!(before, out, id, save_lent_item))
    }))
}
