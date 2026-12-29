//! Food that is bought ready-made: how much one purchase is, what is at home and when that
//! expires.

use idazmahai_core::nutrition::{Grocery, Purchase};
use idazmahai_core::time::Clock;
use idazmahai_core::{DomainResult, Id};
use idazmahai_store::StoreResult;
use rust_decimal::Decimal;

use super::amount;
use crate::action::Action;
use crate::form::{Creates, Field, Form, Kind, Out, Vals, save};
use crate::limits::{At, Limits};
use crate::modules::common::*;
use crate::save_steps;
use crate::screen::*;

/// How many days before it expires food is "expiring soon".
const SOON_DAYS: i32 = 3;
/// The tag of the question that Buy asks.
const EXPIRES: &str = "expires";

/// The groceries list.
pub struct Groceries;

/// How much was bought: `500 g`, `1 loaf`, `2`.
fn much(quantity: &Decimal, unit: Option<&str>) -> String {
    format!("{} {}", amount(quantity), unit.unwrap_or_default()).trim_end().to_string()
}

/// How much one purchase is and when it expires, coloured by how near that is.
pub fn purchase(p: &Purchase, c: &dyn Clock) -> (String, String, Tone) {
    let much = much(&p.quantity, p.unit.as_ref().map(|u| u.as_str()));
    let Some(e) = p.expires_on else { return (much, "doesn't expire".into(), Tone::Dim) };
    let tone = match (e - c.today()).get_days() {
        n if n < 0 => Tone::Error,
        n if n <= SOON_DAYS => Tone::Warn,
        _ => Tone::Fg,
    };
    (much, if p.expired(c) { format!("expired {e}") } else { format!("expires {e}") }, tone)
}

fn item(g: &Grocery, n: &Names, c: &dyn Clock) -> Item {
    let next = g.next_to_use().map(|i| &g.purchases[i]);
    let tone = next.map_or(Tone::Dim, |p| if p.expires_on.is_none() { Tone::Fg } else { purchase(p, c).2 });
    let status = match (next, tone) {
        (None, _) => "None at home",
        (_, Tone::Error) => "Expired",
        (_, Tone::Warn) => "Expiring soon",
        _ => "At home",
    };
    let much = much(&g.quantity, g.unit.as_ref().map(|u| u.as_str()));
    let at_home = g.at_home().count();
    let left: u32 = g.at_home().map(|p| u32::from(p.servings)).sum();
    let last = g.purchases.last().map(|p| p.bought_on);
    let expires = g.expires_next().map(|e| match (e - c.today()).get_days() {
        n if n < 0 => format!("Expired ({e})"),
        0 => "Today".into(),
        1 => "Tomorrow".into(),
        n if n <= SOON_DAYS => format!("In {n} days"),
        _ => e.to_string(),
    });
    let expires = expires.or(next.map(|_| "Doesn't expire".into()));
    let mut d = vec![Detail::Heading(g.title.as_str().into()), Detail::Gap];
    d.push(Detail::Kv("Status".into(), status.into(), tone));
    d.push(kv("Quantity", much.clone()));
    d.push(kv("Servings", g.servings.to_string()));
    d.push(kv("At home", at_home.to_string()));
    d.push(kv("Servings at home", left.to_string()));
    d.extend(g.expires_next().map(|e| Detail::Kv("Expires".into(), e.to_string(), tone)));
    d.extend(last.map(|l| kv("Last bought", l.to_string())));
    d.push(kv("Times bought", g.purchases.len().to_string()));
    d.push(n.attached("Tags", &g.tags));
    let number = |n: usize| Cell::keyed(n.to_string(), Key::Num(n as f64)).dim();
    Item {
        id: g.meta.id,
        record: "Grocery",
        glyph: (if at_home == 0 { "○" } else { "●" }, tone),
        cells: vec![
            Cell::text(g.title.as_str()),
            Cell::text(much).dim(),
            number(g.servings.into()),
            number(at_home),
            Cell::keyed(expires.unwrap_or_default(), g.expires_next().map_or(Key::None, date_key))
                .tone(if g.expires_next().is_some() { tone } else { Tone::Dim }),
            Cell::text(n.list(&g.tags)).dim(),
            number(left as usize),
            Cell::keyed(last.map(|l| l.to_string()).unwrap_or_default(), last.map_or(Key::None, date_key)).dim(),
            number(g.purchases.len()),
            when(c, Some(g.meta.created_at)),
        ],
        status: status.into(),
        title: g.title.as_str().into(),
        details: d,
        archived: g.meta.archived_at.is_some(),
    }
}

impl View for Groceries {
    fn name(&self) -> &'static str {
        "Groceries"
    }
    fn columns(&self) -> Vec<Col> {
        vec![
            always("Title", W::Flex(16)).about("What you buy. No two groceries have the same title."),
            on("Quantity", W::Fixed(12)).about("How much you buy at a time."),
            on("Servings", W::Fixed(8)).number().about("How many servings that is."),
            on("At home", W::Fixed(8)).number().about("How many you bought and haven't used up."),
            always("Expires", W::Fixed(20)).about(
                "When the first of those at home expires: amber in the last 3 days, red after. What expires first comes first.",
            ),
            on("Tags", W::Fixed(16)).about("The tags on it."),
            off("Servings at home", W::Fixed(16)).number().about("How many servings those at home had when you bought them."),
            off("Last bought", W::Fixed(11)).number().about("The last day you bought it."),
            off("Times bought", W::Fixed(12)).number().about("How often you bought it."),
            off("Created", W::Fixed(16)).number().about("When it was added."),
        ]
    }
    fn load(&self, cx: &Ctx<'_>, archived: bool) -> StoreResult<Vec<Item>> {
        let n = Names::load(cx)?;
        let mut v: Vec<Grocery> = all(cx, archived)?;
        // Expiring soonest first, then what doesn't expire, then what isn't at home.
        v.sort_by_key(|g| {
            let e = g.expires_next();
            (g.next_to_use().is_none(), e.is_none(), e, g.title.as_str().to_lowercase())
        });
        Ok(v.iter().map(|g| item(g, &n, cx.clock)).collect())
    }
    fn actions(&self) -> Vec<(Action, &'static str)> {
        vec![
            (Action::Buy, "buy"),
            (Action::UseUp, "used up"),
            (Action::UndoBuy, "undo last purchase"),
            (Action::UndoUseUp, "undo used up"),
        ]
    }
    fn actions_for(&self, it: Option<&Item>) -> Vec<(Action, &'static str)> {
        let count = |name: &str| {
            it?.details.iter().find_map(|d| match d {
                Detail::Kv(k, v, _) if k == name => v.parse::<usize>().ok(),
                _ => None,
            })
        };
        let (bought, at_home) = (count("Times bought"), count("At home"));
        let fits = |a: Action| match a {
            Action::UseUp => at_home != Some(0),
            Action::UndoBuy => bought != Some(0),
            Action::UndoUseUp => it.is_none() || bought > at_home,
            _ => true,
        };
        self.actions().into_iter().filter(|(a, _)| fits(*a)).collect()
    }
    fn empty(&self) -> &'static str {
        "no groceries yet"
    }
    fn new_form(&self, cx: &Ctx<'_>) -> StoreResult<Option<Form>> {
        form(cx, None).map(Some)
    }
    fn edit_form(&self, cx: &Ctx<'_>, it: &Item) -> StoreResult<Option<Form>> {
        form(cx, get::<Grocery>(cx, it.id)?).map(Some)
    }
    fn act(&self, cx: &Ctx<'_>, action: Action, it: Option<&Item>) -> Act {
        let Some(it) = it else { return Act::Unhandled };
        let c = cx.clock;
        match action {
            Action::Buy => Act::Ask(
                Ask::new("bought: when does it expire?", Kind::Date, EXPIRES)
                    .button("Buy")
                    .hint("empty if it doesn't expire")
                    .limits(Limits::any().from(At::Today, "that day is already over")),
            ),
            Action::UseUp => change(cx, it.id, "use_up", "used up", |g| g.try_use_up(c)),
            Action::UndoBuy => change(cx, it.id, "undo_buy", "last purchase taken back", |g| g.try_undo_buy(c)),
            Action::UndoUseUp => change(cx, it.id, "undo_use_up", "at home again", |g| g.try_undo_use_up(c)),
            _ => Act::Unhandled,
        }
    }
    fn answer(&self, cx: &Ctx<'_>, tag: &'static str, it: Option<&Item>, text: &str) -> Act {
        let (Some(it), EXPIRES) = (it, tag) else { return Act::Unhandled };
        let c = cx.clock;
        let expires = match text.trim() {
            "" => None,
            t => match crate::input::parse_date(t, c.now_civil()) {
                Ok(d) => Some(d),
                Err(e) => return Act::Err(e.to_string()),
            },
        };
        let done = expires.map_or("bought".into(), |e| format!("bought, expires {e}"));
        change(cx, it.id, "buy", &done, |g| g.try_buy(c, expires))
    }
}

/// Changes the grocery `id` with `f`, logged as `action`; `done` says so.
fn change(
    cx: &Ctx<'_>,
    id: Id,
    action: &'static str,
    done: &str,
    f: impl FnOnce(Grocery) -> DomainResult<Grocery>,
) -> Act {
    let Ok(Some(before)) = get::<Grocery>(cx, id) else { return Act::Unhandled };
    match f(before.clone()) {
        Ok(after) => Act::from(cx.db.write(async |tx| tx.save_grocery(action, &before, &after).await), done),
        Err(e) => Act::Err(crate::form::plain(&e)),
    }
}

const TITLE: usize = 0;
const QUANTITY: usize = 1;
const UNIT: usize = 2;
/// The field with the servings of one purchase.
pub const SERVINGS: usize = 3;
const TAGS: usize = 4;

fn form(cx: &Ctx<'_>, g: Option<Grocery>) -> StoreResult<Form> {
    let taken = Taken::load(cx, "SELECT id, title, trashed_at IS NOT NULL FROM groceries")?;
    let saved = |f: fn(&Grocery) -> Option<String>| g.as_ref().and_then(f);
    let mut f = Form::new(
        g.as_ref().map_or("New grocery".into(), |g| format!("Edit grocery — {}", g.title.as_str())),
        "grocery",
        g.is_none(),
    )
    .field(Field::new("Title", Kind::Text).req().saved(saved(|g| Some(g.title.as_str().into()))))
    .field(Field::new("Quantity", Kind::Decimal).req().saved(saved(|g| Some(g.quantity.normalize().to_string()))))
    .field(Field::new("Unit", Kind::Text).saved(saved(|g| g.unit.as_ref().map(|u| u.as_str().into()))))
    .field(Field::new("Servings", Kind::Int).req().saved(saved(|g| Some(g.servings.to_string()))))
    .field(Field::new("Tags", Kind::Multi).opts(tag_opts(cx)?).creates(Creates::Tag).saved(saved(|g| keys(&g.tags))));
    if g.is_none() {
        for i in [QUANTITY, SERVINGS] {
            f.fields[i] = f.fields[i].clone().prefill("1");
        }
    }
    Ok(f.rules(&[("GR1", QUANTITY), ("GR2", TITLE)]).plan(cx.clock, move |v| plan(v, g.as_ref(), &taken)))
}

fn plan(v: &mut Vals<'_>, g: Option<&Grocery>, taken: &Taken) -> Option<Out> {
    let c = v.clock;
    let title = v.text(TITLE);
    if let Some(m) = title.as_ref().and_then(|t| taken.problem(t.as_str(), g.map(|g| g.meta.id), "a grocery")) {
        v.problem(Some(TITLE), m);
    }
    let quantity = v.decimal(QUANTITY);
    if quantity.is_some_and(|q| q <= Decimal::ZERO) {
        v.problem(Some(QUANTITY), "must be more than 0");
    }
    let unit = v.text(UNIT);
    let servings = v.int(SERVINGS, 1, 99);
    let tags = refs(v.ids(TAGS));
    v.stop()?;
    let (title, quantity, servings) = (title?, quantity?, servings? as u8);
    let Some(g) = g else {
        let mut n = v.ok(None, Grocery::try_new(c, title, quantity, unit, servings))?;
        if !tags.is_empty() {
            n = v.at(TAGS, n.set_tags(c, tags))?;
        }
        let id = n.meta.id;
        return Some(save(move |tx| {
            Box::pin(async move {
                tx.create_grocery(&n).await?;
                Ok(Some(id))
            })
        }));
    };
    let mut cur = g.clone();
    let mut out = vec![];
    if [TITLE, QUANTITY, UNIT, SERVINGS].iter().any(|&i| v.changed(i)) {
        cur = v.ok(None, cur.try_update(c, title, quantity, unit, servings))?;
        out.push(("update_details", cur.clone()));
    }
    if v.changed(TAGS) {
        cur = v.at(TAGS, cur.set_tags(c, tags))?;
        out.push(("set_tags", cur.clone()));
    }
    Some(save_steps!(g.clone(), out, g.meta.id, save_grocery))
}
