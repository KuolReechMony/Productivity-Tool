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

/// How a loan's direction is called.
const LENT: &str = "I lent it";
const BORROWED: &str = "I borrowed it";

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

/// The open loan of each asset that is lent out now.
fn lent_out(loans: &[LentItemData]) -> impl Iterator<Item = (Id, &LentItemData)> {
    loans
        .iter()
        .filter(|x| x.direction == LendDirection::LentOut && x.returned_at.is_none())
        .filter_map(|x| Some((x.asset_id.as_ref()?.id, x)))
}

fn asset_item(a: &Asset, n: &Names, docs: &[Document], loan: Option<&LentItemData>, c: &dyn Clock) -> Item {
    let docs: Vec<&Document> = docs.iter().filter(|d| d.asset_id.as_ref().is_some_and(|r| r.id == a.meta.id)).collect();
    let (status, tone) = if loan.is_some() { ("Lent out", Tone::Warn) } else { ("Not lent out", Tone::Ok) };
    let doc = |d: &&Document| Linked {
        id: d.meta.id,
        title: d.title.as_str().into(),
        detail: d.expires.map(|e| format!("expires {e}")).unwrap_or_default(),
    };
    let mut d = vec![
        Detail::Heading(a.title.as_str().into()),
        Detail::Gap,
        Detail::Text(a.description.as_str().into()),
        Detail::Gap,
    ];
    d.push(match loan.and_then(|x| x.due_date) {
        Some(due) => Detail::Kv("Lent out".into(), format!("Yes, due back {}", dt(due)), tone),
        None => Detail::Kv("Lent out".into(), if loan.is_some() { "Yes" } else { "No" }.into(), tone),
    });
    d.push(kv("Created", ts(c, a.meta.created_at)));
    d.push(Detail::Attached("Documents", docs.iter().map(doc).collect()));
    d.push(n.attached("Location", a.location.as_slice()));
    d.extend(ref_details(n, &a.tags, &a.resources));
    Item {
        id: a.meta.id,
        record: "Asset",
        glyph: ("■", tone),
        cells: vec![
            Cell::text(a.title.as_str()),
            Cell::text(n.opt(&a.location)).dim(),
            Cell::keyed(docs.len().to_string(), Key::Num(docs.len() as f64)).dim(),
            Cell::text(n.list(&a.tags)).dim(),
            // The first line is enough for a table.
            Cell::text(a.description.as_str().lines().next().unwrap_or_default()).dim(),
            Cell::text(if loan.is_some() { "Lent out" } else { "" }).tone(tone),
            when(c, Some(a.meta.created_at)),
        ],
        status: status.into(),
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
    let left = x.expires.map(|e| (e - today).get_days());
    let days = |n: i32| if n == 1 { "1 day".into() } else { format!("{n} days") };
    let expires = match (x.expires, left) {
        (Some(e), Some(_)) if expired => format!("Expired ({e})"),
        (Some(_), Some(n)) if soon => format!("Expires in {}", days(n)),
        (Some(e), _) => e.to_string(),
        (None, _) => "—".into(),
    };
    let mut d = vec![Detail::Heading(x.title.as_str().into()), Detail::Gap];
    d.push(Detail::Kv("Status".into(), status.into(), tone));
    d.push(kv("Received", x.received.to_string()));
    d.push(Detail::Kv("Expires".into(), x.expires.map_or("Never".into(), |e| e.to_string()), tone));
    d.extend(left.map(|n| match n {
        n if n < 0 => Detail::Kv("Expired".into(), format!("{} ago", days(-n)), tone),
        n => Detail::Kv("Days left".into(), days(n), tone),
    }));
    if x.asset_id.is_some() {
        d.push(kv("Asset", n.opt(&x.asset_id)));
    }
    d.extend(ref_details(n, &x.tags, &x.resources));
    Item {
        id: x.meta.id,
        record: "Document",
        glyph: (if expired { "!" } else { "▤" }, tone),
        cells: vec![
            Cell::text(x.title.as_str()),
            Cell::keyed(expires, x.expires.map_or(Key::None, date_key)).tone(tone),
            Cell::text(n.opt(&x.asset_id)).dim(),
            Cell::keyed(x.received.to_string(), date_key(x.received)).dim(),
            Cell::keyed(
                left.map(|n| n.max(0).to_string()).unwrap_or_default(),
                left.map_or(Key::None, |n| Key::Num(n.into())),
            )
            .tone(tone),
            Cell::text(n.list(&x.tags)).dim(),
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
    let soon = x.due_date.is_some_and(|d| (d.date() - c.today()).get_days() <= 2);
    let tone = if back {
        Tone::Dim
    } else if overdue {
        Tone::Error
    } else if soon {
        Tone::Warn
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
    let direction = if x.direction == LendDirection::LentOut { LENT } else { BORROWED };
    d.push(kv("Direction", direction));
    d.push(kv("Since", dt(x.checked_out_at)));
    if let Some(due) = x.due_date {
        d.push(Detail::Kv("Due back".into(), dt(due), tone));
    }
    if let Some(r) = x.returned_at {
        d.push(kv("Returned", dt(r)));
    }
    d.push(n.attached("Contact", std::slice::from_ref(&x.contact)));
    d.push(n.attached("Asset", x.asset_id.as_slice()));
    d.extend(ref_details(n, &x.tags, &x.resources));
    Item {
        id: x.meta.id,
        record: "LentItem",
        glyph: (arrow, tone),
        cells: vec![
            Cell::text(x.title.as_str()),
            Cell::text(direction).dim(),
            Cell::text(who),
            Cell::keyed(x.due_date.map(dt).unwrap_or_default(), x.due_date.map_or(Key::None, dt_key)).tone(tone),
            Cell::keyed(dt(x.checked_out_at), dt_key(x.checked_out_at)).dim(),
            Cell::keyed(x.returned_at.map(dt).unwrap_or_default(), x.returned_at.map_or(Key::None, dt_key)).dim(),
            Cell::text(n.opt(&x.asset_id)).dim(),
            Cell::text(n.list(&x.tags)).dim(),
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
                always("Title", W::Flex(16)).about("The asset's title. No two assets have the same one."),
                on("Location", W::Fixed(16)).about("Where it is kept."),
                on("Documents", W::Fixed(9)).number().about("How many documents belong to it, such as a warranty."),
                on("Tags", W::Fixed(16)).about("The tags on the asset."),
                off("Description", W::Fixed(24)).about("The first line of its description."),
                off("Lent out", W::Fixed(9)).about("Whether someone has it now."),
                off("Created", W::Fixed(16)).number().about("When the asset was added."),
            ],
            Which::Documents => vec![
                always("Title", W::Flex(16)).about("The document's title."),
                always("Expires", W::Fixed(20)).about(
                    "The day it stops being valid: amber in the last 30 days, red after. What expires first comes first.",
                ),
                on("Asset", W::Fixed(16)).about("The asset it belongs to, if any."),
                on("Received", W::Fixed(11)).number().about("The day you got it."),
                off("Days left", W::Fixed(9)).number().about("How many days it is still valid."),
                off("Tags", W::Fixed(16)).about("The tags on the document."),
            ],
            Which::Lent => vec![
                always("Item", W::Flex(14)).about("What was lent or borrowed."),
                on("Direction", W::Fixed(13)).about("Whether you lent it or borrowed it."),
                always("Who", W::Fixed(14)).about("The person who has it, or whose it is."),
                on("Due back", W::Fixed(16))
                    .number()
                    .about("When it should come back: amber when that is near, red when it is late."),
                on("Since", W::Fixed(16)).number().about("When it changed hands."),
                off("Returned on", W::Fixed(16)).number().about("When it came back."),
                off("Asset", W::Fixed(16)).about("The asset you lent, if it is one of yours."),
                off("Tags", W::Fixed(16)).about("The tags on it."),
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
                let loans: Vec<LentItemData> = all(cx, true)?;
                let loan = |id| lent_out(&loans).find(|(a, _)| *a == id).map(|x| x.1);
                Ok(v.iter().map(|a| asset_item(a, &n, &docs, loan(a.meta.id), c)).collect())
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
    fn actions_for(&self, it: Option<&Item>) -> Vec<(Action, &'static str)> {
        let back = it.map(|i| i.status == "Returned");
        let fits = |a: Action| back.is_none_or(|back| back == (a == Action::UndoReturn));
        self.actions().into_iter().filter(|(a, _)| fits(*a)).collect()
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
    let taken = Taken::load(cx, "SELECT id, title, trashed_at IS NOT NULL FROM assets")?;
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
        Field::new("Links", Kind::Multi)
            .opts(resource_opts(cx)?)
            .creates(Creates::Resource)
            .saved(g(|a| keys(&a.resources))),
    );
    Ok(f.plan(cx.clock, move |v| {
        let c = v.clock;
        let (title, desc) = (v.text(0), v.text(1));
        if let Some(m) =
            title.as_ref().and_then(|t| taken.problem(t.as_str(), a.as_ref().map(|a| a.meta.id), "an asset"))
        {
            v.problem(Some(0), m);
        }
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
    const TITLE: usize = 0;
    const ASSET: usize = 1;
    const RECEIVED: usize = 2;
    const EXPIRES: usize = 3;
    const TAGS: usize = 4;
    const LINKS: usize = 5;
    let g = |f: fn(&Document) -> Option<String>| x.as_ref().and_then(f);
    let mut f = Form::new(
        x.as_ref().map_or("New document".into(), |x| format!("Edit document — {}", x.title.as_str())),
        "document",
        x.is_none(),
    )
    .field(Field::new("Title", Kind::Text).req().saved(g(|x| Some(x.title.as_str().into()))))
    .field(Field::new("Asset", Kind::Choice).opts(asset_opts(cx)?).saved(g(|x| key(&x.asset_id))))
    .field(Field::new("Received", Kind::Date).req().saved(g(|x| Some(x.received.to_string()))))
    .field(Field::new("Expires", Kind::Date).saved(g(|x| x.expires.map(|e| e.to_string()))))
    .field(Field::new("Tags", Kind::Multi).opts(tag_opts(cx)?).creates(Creates::Tag).saved(g(|x| keys(&x.tags))))
    .field(
        Field::new("Links", Kind::Multi)
            .opts(resource_opts(cx)?)
            .creates(Creates::Resource)
            .saved(g(|x| keys(&x.resources))),
    );
    if x.is_none() {
        f.fields[RECEIVED] = f.fields[RECEIVED].clone().prefill(cx.clock.today().to_string());
    }
    let f = f.limit(RECEIVED, |_| Limits::any().not_future(At::Today)).limit(EXPIRES, |p| match p.date(RECEIVED) {
        Some(r) => Limits::any().after(At::Day(r), "must be after the received date"),
        None => Limits::any(),
    });
    Ok(f.rules(&[("DO1", EXPIRES), ("received", RECEIVED), ("expires", EXPIRES)]).plan(cx.clock, move |v| {
        let c = v.clock;
        let title = v.text(TITLE);
        let (received, expires) = (v.date(RECEIVED), v.date(EXPIRES));
        let asset = v.raw(ASSET).and_then(|_| v.id(ASSET)).map(Ref::new);
        let (tags, res) = (refs(v.ids(TAGS)), refs(v.ids(LINKS)));
        v.stop()?;
        let (title, received) = (title?, received?);
        if received > c.today() {
            v.problem(Some(RECEIVED), "can't be in the future");
        }
        if expires.is_some_and(|e| e <= received) {
            v.problem(Some(EXPIRES), "must be after the received date");
        }
        v.stop()?;
        let Some(x) = &x else {
            let mut n = v.ok(None, Document::try_new(c, title, received, expires))?;
            if asset.is_some() {
                n = v.at(ASSET, n.set_asset(c, asset))?;
            }
            if !tags.is_empty() {
                n = v.at(TAGS, n.set_tags(c, tags))?;
            }
            if !res.is_empty() {
                n = v.at(LINKS, n.set_resources(c, res))?;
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
        if v.changed(TITLE) || v.changed(RECEIVED) || v.changed(EXPIRES) {
            cur = v.ok(None, cur.try_update(c, title, received, expires))?;
            out.push(("update", cur.clone()));
        }
        if v.changed(ASSET) {
            cur = v.at(ASSET, cur.set_asset(c, asset))?;
            out.push(("set_asset", cur.clone()));
        }
        if v.changed(TAGS) {
            cur = v.at(TAGS, cur.set_tags(c, tags))?;
            out.push(("set_tags", cur.clone()));
        }
        if v.changed(LINKS) {
            cur = v.at(LINKS, cur.set_resources(c, res))?;
            out.push(("set_resources", cur.clone()));
        }
        Some(save_steps!(x.clone(), out, x.meta.id, save_document))
    }))
}

fn lent_form(cx: &Ctx<'_>, x: Option<AnyLentItem>) -> StoreResult<Form> {
    const TITLE: usize = 0;
    const DIRECTION: usize = 1;
    const WHO: usize = 2;
    const DESC: usize = 3;
    const SINCE: usize = 4;
    const DUE: usize = 5;
    const ASSET: usize = 6;
    const TAGS: usize = 7;
    const LINKS: usize = 8;
    let d = x.as_ref().map(|x| x.data().clone());
    let away: Vec<Id> = lent_out(&all::<LentItemData>(cx, true)?).map(|x| x.0).collect();
    let g = |f: fn(&LentItemData) -> Option<String>| d.as_ref().and_then(f);
    let mut f = Form::new(
        d.as_ref().map_or("New lent or borrowed item".into(), |d| format!("Edit — {}", d.title.as_str())),
        "lent",
        d.is_none(),
    )
    .field(Field::new("Title", Kind::Text).thirds(1).req().saved(g(|d| Some(d.title.as_str().into()))))
    .field(
        Field::new("Direction", Kind::Choice)
            .thirds(1)
            .req()
            .opts(vec![Opt::new("LentOut", LENT), Opt::new("Borrowed", BORROWED)])
            .saved(g(|d| Some(d.direction.as_str().into()))),
    )
    .field(
        Field::new("Who", Kind::Choice)
            .thirds(1)
            .req()
            .opts(contact_opts(cx)?)
            .creates(Creates::Contact)
            .saved(g(|d| Some(d.contact.id.to_string()))),
    )
    .field(Field::new("Description", Kind::Long).thirds(1).req().saved(g(|d| Some(d.description.as_str().into()))))
    .field(Field::new("Since", Kind::DateTime).thirds(1).req().saved(g(|d| Some(dt(d.checked_out_at)))))
    .field(Field::new("Due back", Kind::DateTime).thirds(1).saved(g(|d| d.due_date.map(dt))))
    .field(Field::new("Asset", Kind::Choice).opts(asset_opts(cx)?).saved(g(|d| key(&d.asset_id))))
    .field(Field::new("Tags", Kind::Multi).opts(tag_opts(cx)?).creates(Creates::Tag).saved(g(|d| keys(&d.tags))))
    .field(
        Field::new("Links", Kind::Multi)
            .opts(resource_opts(cx)?)
            .creates(Creates::Resource)
            .saved(g(|d| keys(&d.resources))),
    );
    if d.is_some() {
        // Direction, check-out time and asset are fixed once recorded.
        for i in [DIRECTION, SINCE, ASSET] {
            f.fields[i] = f.fields[i].clone().read_only();
        }
    } else {
        f.fields[DIRECTION] = f.fields[DIRECTION].clone().prefill("LentOut");
        f.fields[SINCE] = f.fields[SINCE].clone().prefill(dt(cx.clock.now_civil()));
    }
    let returned = d.as_ref().is_some_and(|d| d.returned_at.is_some());
    let f = f.limit(SINCE, |_| Limits::any().not_future(At::Now)).limit(DUE, move |p| match p.at(SINCE) {
        _ if returned => Limits::fixed("undo the return before changing these details"),
        Some(s) => Limits::any().after(At::Moment(s), "must be after the check-out time"),
        None => Limits::any(),
    });
    Ok(f.rules(&[("LI1", SINCE), ("LI2", DUE)]).plan(cx.clock, move |v| {
        let c = v.clock;
        let (title, desc) = (v.text(TITLE), v.text(DESC));
        let dir = v.choice_as(DIRECTION, LendDirection::parse);
        let who = v.id(WHO).map(Ref::new);
        let since = v.datetime(SINCE, END_OF_DAY);
        let due = v.datetime(DUE, END_OF_DAY);
        let asset = v.raw(ASSET).and_then(|_| v.id(ASSET)).map(Ref::new);
        if x.is_none()
            && dir == Some(LendDirection::LentOut)
            && asset.as_ref().is_some_and(|a: &Ref<Asset>| away.contains(&a.id))
        {
            v.problem(Some(ASSET), "someone has this asset already");
        }
        let (tags, res) = (refs(v.ids(TAGS)), refs(v.ids(LINKS)));
        v.stop()?;
        let (title, desc, dir, who, since) = (title?, desc?, dir?, who?, since?);
        if due.is_some_and(|d| d <= since) {
            v.problem(Some(DUE), "must be after the check-out time");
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
                item = v.at(TAGS, item.set_tags(c, tags))?;
            }
            if !res.is_empty() {
                item = v.at(LINKS, item.set_resources(c, res))?;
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
                if [TITLE, DESC, WHO, DUE].iter().any(|&i| v.changed(i)) {
                    it = v.ok(None, it.try_update(c, title, desc, due, who))?;
                    out.push(("update", it.data().clone()));
                }
                if v.changed(TAGS) {
                    it = v.at(TAGS, it.set_tags(c, tags))?;
                    out.push(("set_tags", it.data().clone()));
                }
                if v.changed(LINKS) {
                    it = v.at(LINKS, it.set_resources(c, res))?;
                    out.push(("set_resources", it.data().clone()));
                }
            }
            AnyLentItem::Returned(mut it) => {
                if [TITLE, DESC, WHO, DUE].iter().any(|&i| v.changed(i)) {
                    v.problem(None, "undo the return before changing these details");
                    return None;
                }
                if v.changed(TAGS) {
                    it = v.at(TAGS, it.set_tags(c, tags))?;
                    out.push(("set_tags", it.data().clone()));
                }
                if v.changed(LINKS) {
                    it = v.at(LINKS, it.set_resources(c, res))?;
                    out.push(("set_resources", it.data().clone()));
                }
            }
        }
        let id: Id = before.meta.id;
        Some(save_steps!(before, out, id, save_lent_item))
    }))
}
