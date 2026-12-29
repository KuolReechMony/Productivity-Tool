//! Food / Nutrition: recipes. Details show ingredients and numbered
//! instructions; the servings can be scaled (view only), and cooking a recipe is logged.

use std::cell::Cell as Scale;
use std::str::FromStr;

use idazmahai_core::DomainResult;
use idazmahai_core::nutrition::{CookedLog, Ingredient, Recipe};
use idazmahai_core::types::NonEmptyString;
use idazmahai_store::StoreResult;
use rust_decimal::Decimal;

use super::common::*;
use crate::action::Action;
use crate::form::{Creates, Field, Form, Kind, Out, Vals, save};
use crate::limits::{At, Limits};
use crate::save_steps;
use crate::screen::*;

/// The recipes list.
pub struct Recipes {
    /// Servings shown in Details (0 = the recipe's own).
    scale: Scale<u8>,
}

/// The Food sub-views.
pub fn views() -> Vec<Box<dyn View>> {
    vec![Box::new(Recipes { scale: Scale::new(0) })]
}

/// Units recognised when reading an ingredient line.
const UNITS: &[&str] = &[
    "g", "kg", "mg", "ml", "l", "dl", "cl", "tsp", "tbsp", "cup", "cups", "oz", "lb", "pinch", "pinches", "clove",
    "cloves", "can", "cans", "slice", "slices", "pc", "pcs", "bunch", "handful", "sprig", "sprigs", "stick", "sticks",
];

/// One ingredient as a line: `200 g flour`, `2 eggs`, `salt (optional)`.
pub fn ingredient_line(i: &Ingredient) -> String {
    let mut s = String::new();
    if let Some(q) = i.quantity {
        s.push_str(&q.normalize().to_string());
        s.push(' ');
    }
    if let Some(u) = &i.unit {
        s.push_str(u.as_str());
        s.push(' ');
    }
    s.push_str(i.name.as_str());
    if i.is_optional {
        s.push_str(" (optional)");
    }
    s
}

/// Reads an ingredient line (see [`ingredient_line`]).
pub fn parse_ingredient(line: &str) -> Result<Ingredient, String> {
    let mut rest = line.trim();
    let optional = rest.to_lowercase().ends_with("(optional)");
    if optional {
        rest = rest[..rest.len() - "(optional)".len()].trim_end();
    }
    let mut words: Vec<&str> = rest.split_whitespace().collect();
    let mut qty = None;
    let mut unit = None;
    if let Some(first) = words.first()
        && let Ok(q) = Decimal::from_str(&first.replace(',', "."))
    {
        qty = Some(q);
        words.remove(0);
        if words.len() > 1 && UNITS.contains(&words[0].to_lowercase().as_str()) {
            unit = Some(NonEmptyString::parse(words.remove(0)).map_err(|e| crate::form::plain(&e))?);
        }
    }
    let name = NonEmptyString::parse(words.join(" ")).map_err(|_| format!("\"{line}\": no ingredient name"))?;
    Ingredient::new(name, qty, unit, optional).map_err(|e| format!("\"{line}\": {}", crate::form::plain(&e)))
}

fn mins(m: u32) -> String {
    if m >= 60 { format!("{}h{:02}", m / 60, m % 60) } else { format!("{m}m") }
}

fn item(r: &Recipe, n: &Names, scale: u8, last_cooked: Option<String>) -> Item {
    let shown = if scale == 0 { r.clone() } else { r.scaled(scale) };
    let mut d =
        vec![Detail::Heading(r.title.as_str().into()), Detail::Gap, Detail::Text(r.description.as_str().into())];
    d.push(Detail::Gap);
    d.push(kv("Prep / cook", format!("{} + {}", mins(r.prep_time_mins), mins(r.cook_time_mins))));
    let serves = if scale == 0 || scale == r.servings {
        r.servings.to_string()
    } else {
        format!("{scale} (recipe: {})", r.servings)
    };
    d.push(Detail::Kv("Serves".into(), serves, if scale == 0 { Tone::Fg } else { Tone::Accent }));
    if let Some(l) = &last_cooked {
        d.push(kv("Last cooked", l.clone()));
    }
    d.extend(ref_details(n, &r.tags, &r.resources));
    d.push(Detail::Gap);
    d.push(Detail::Heading("Ingredients".into()));
    d.push(Detail::Text(
        shown.ingredients.iter().map(|i| format!("• {}", ingredient_line(i))).collect::<Vec<_>>().join("\n"),
    ));
    if !r.instructions.is_empty() {
        d.push(Detail::Gap);
        d.push(Detail::Heading("Instructions".into()));
        let steps: Vec<String> =
            r.instructions.iter().enumerate().map(|(i, s)| format!("{}. {}", i + 1, s.as_str())).collect();
        d.push(Detail::Text(steps.join("\n")));
    }
    let total = r.prep_time_mins + r.cook_time_mins;
    Item {
        id: r.meta.id,
        record: "Recipe",
        glyph: ("◉", Tone::Fg),
        cells: vec![
            Cell::text(r.title.as_str()),
            Cell::keyed(mins(total), Key::Num(total as f64)).dim(),
            Cell::keyed(r.servings.to_string(), Key::Num(r.servings as f64)).dim(),
            Cell::text(n.list(&r.tags)).dim(),
            Cell::text(last_cooked.unwrap_or_default()).dim(),
        ],
        status: "Recipe".into(),
        title: r.title.as_str().into(),
        details: d,
        archived: r.meta.archived_at.is_some(),
    }
}

impl View for Recipes {
    fn name(&self) -> &'static str {
        "Recipes"
    }
    fn columns(&self) -> Vec<Col> {
        vec![
            col("TITLE", W::Flex(16), 0),
            col("TIME", W::Fixed(7), 0),
            col("SERVES", W::Fixed(6), 50),
            col("TAGS", W::Fixed(16), 80),
            col("LAST COOKED", W::Fixed(16), 110),
        ]
    }
    fn load(&self, cx: &Ctx<'_>, archived: bool) -> StoreResult<Vec<Item>> {
        let n = Names::load(cx)?;
        let mut v: Vec<Recipe> = all(cx, archived)?;
        v.sort_by_key(|r| r.title.as_str().to_lowercase());
        let cooked = last_cooked(cx)?;
        Ok(v.iter().map(|r| item(r, &n, self.scale.get(), cooked.get(&r.meta.id).map(|t| ts(cx.clock, *t)))).collect())
    }
    fn actions(&self) -> Vec<(Action, &'static str)> {
        vec![
            (Action::MoreServings, "more servings"),
            (Action::FewerServings, "fewer"),
            (Action::ResetServings, "as written"),
            (Action::LogCooked, "cooked it"),
        ]
    }
    fn empty(&self) -> &'static str {
        "no recipes yet"
    }
    fn new_form(&self, cx: &Ctx<'_>) -> StoreResult<Option<Form>> {
        form(cx, None).map(Some)
    }
    fn edit_form(&self, cx: &Ctx<'_>, it: &Item) -> StoreResult<Option<Form>> {
        form(cx, get::<Recipe>(cx, it.id)?).map(Some)
    }
    fn act(&self, cx: &Ctx<'_>, action: Action, it: Option<&Item>) -> Act {
        let Some(it) = it else { return Act::Unhandled };
        let Ok(Some(r)) = get::<Recipe>(cx, it.id) else { return Act::Unhandled };
        let cur = if self.scale.get() == 0 { r.servings } else { self.scale.get() };
        match action {
            Action::MoreServings => {
                self.scale.set(cur.saturating_add(1).min(99));
                Act::Ok(format!("serves {}", self.scale.get()))
            }
            Action::FewerServings => {
                self.scale.set(cur.saturating_sub(1).max(1));
                Act::Ok(format!("serves {}", self.scale.get()))
            }
            Action::ResetServings => {
                self.scale.set(0);
                Act::Ok(format!("serves {} (as written)", r.servings))
            }
            Action::LogCooked => Act::Ask(
                Ask::new("cooked when", Kind::DateTime, "cooked")
                    .prefill(dt(cx.clock.now_civil()))
                    .limits(Limits::any().not_future(At::Now)),
            ),
            _ => Act::Unhandled,
        }
    }
    fn answer(&self, cx: &Ctx<'_>, tag: &'static str, it: Option<&Item>, text: &str) -> Act {
        let (Some(it), "cooked") = (it, tag) else { return Act::Unhandled };
        let c = cx.clock;
        let on = match crate::input::parse_datetime(
            text,
            c.now_civil(),
            idazmahai_core::time::Time::constant(19, 0, 0, 0),
        ) {
            Ok(d) => d,
            Err(e) => return Act::Err(e.to_string()),
        };
        let Ok(Some(r)) = get::<Recipe>(cx, it.id) else { return Act::Unhandled };
        let servings = if self.scale.get() == 0 { r.servings } else { self.scale.get() };
        let entry = match CookedLog::new(c, on, servings) {
            Ok(e) => e,
            Err(e) => return Act::Err(crate::form::plain(&e)),
        };
        let id = it.id;
        Act::from(cx.db.write(async |tx| tx.log_cooked(id, &entry).await), "logged as cooked")
    }
}

/// When each recipe was last cooked (from the change log).
fn last_cooked(
    cx: &Ctx<'_>,
) -> StoreResult<std::collections::HashMap<idazmahai_core::Id, idazmahai_core::time::Timestamp>> {
    let rows: Vec<(uuid::Uuid, i64)> = cx.db.read(async |c| {
        Ok(sqlx::query_as(
            "SELECT record_id, max(at) FROM change_log WHERE record_type = 'Recipe' AND action = 'log_cooked' GROUP BY record_id",
        )
        .fetch_all(c)
        .await?)
    })?;
    Ok(rows
        .into_iter()
        .filter_map(|(id, at)| {
            idazmahai_core::time::Timestamp::from_microsecond(at).ok().map(|t| (idazmahai_core::Id(id), t))
        })
        .collect())
}

const TITLE: usize = 0;
const DESC: usize = 1;
const PREP: usize = 2;
const COOK: usize = 3;
const SERVES: usize = 4;
const INGR: usize = 5;
const STEPS: usize = 6;
const TAGS: usize = 7;
const RES: usize = 8;

fn lines(s: Option<&str>) -> Vec<&str> {
    s.unwrap_or("").lines().map(str::trim).filter(|l| !l.is_empty()).collect()
}

fn form(cx: &Ctx<'_>, r: Option<Recipe>) -> StoreResult<Form> {
    let g = |f: fn(&Recipe) -> Option<String>| r.as_ref().and_then(f);
    let f = Form::new(
        r.as_ref().map_or("New recipe".into(), |r| format!("Edit recipe — {}", r.title.as_str())),
        "recipe",
        r.is_none(),
    )
    .field(Field::new("Title", Kind::Text).req().saved(g(|r| Some(r.title.as_str().into()))))
    .field(Field::new("Description", Kind::Long).req().saved(g(|r| Some(r.description.as_str().into()))))
    .field(Field::new("Prep (min)", Kind::Int).req().saved(g(|r| Some(r.prep_time_mins.to_string()))))
    .field(Field::new("Cook (min)", Kind::Int).req().saved(g(|r| Some(r.cook_time_mins.to_string()))))
    .field(Field::new("Servings", Kind::Int).req().saved(g(|r| Some(r.servings.to_string()))))
    .field(
        Field::new("Ingredients", Kind::Long)
            .req()
            .saved(g(|r| Some(r.ingredients.iter().map(ingredient_line).collect::<Vec<_>>().join("\n")))),
    )
    .field(Field::new("Instructions", Kind::Long).saved(g(|r| {
        Some(r.instructions.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("\n")).filter(|s| !s.is_empty())
    })))
    .field(Field::new("Tags", Kind::Multi).opts(tag_opts(cx)?).creates(Creates::Tag).saved(g(|r| keys(&r.tags))))
    .field(
        Field::new("Resources", Kind::Multi)
            .opts(resource_opts(cx)?)
            .creates(Creates::Resource)
            .saved(g(|r| keys(&r.resources))),
    );
    let f = if r.is_none() {
        let mut f = f;
        f.fields[PREP] = f.fields[PREP].clone().prefill("10");
        f.fields[COOK] = f.fields[COOK].clone().prefill("20");
        f.fields[SERVES] = f.fields[SERVES].clone().prefill("2");
        f
    } else {
        f
    };
    Ok(f.rules(&[("RE1", SERVES), ("RE3", INGR), ("IN1", INGR)]).plan(cx.clock, move |v| plan(v, r.as_ref())))
}

fn plan(v: &mut Vals<'_>, r: Option<&Recipe>) -> Option<Out> {
    let c = v.clock;
    let title = v.text(TITLE);
    let desc = v.text(DESC);
    let prep = v.int(PREP, 0, 24 * 60);
    let cook = v.int(COOK, 0, 7 * 24 * 60);
    let serves = v.int(SERVES, 1, 99);
    let mut ingredients = vec![];
    for l in lines(v.raw(INGR)) {
        match parse_ingredient(l) {
            Ok(i) => ingredients.push(i),
            Err(e) => v.problem(Some(INGR), e),
        }
    }
    let mut steps = vec![];
    for l in lines(v.raw(STEPS)) {
        if let Ok(s) = NonEmptyString::parse(l) {
            steps.push(s);
        }
    }
    let (tags, res) = (refs(v.ids(TAGS)), refs(v.ids(RES)));
    v.stop()?;
    let (title, desc, prep, cook, serves) = (title?, desc?, prep? as u32, cook? as u32, serves? as u8);
    let Some(r) = r else {
        let mut n = v.ok(None, Recipe::try_new(c, title, desc, prep, cook, serves, ingredients, steps))?;
        if !tags.is_empty() {
            n = v.at(TAGS, n.set_tags(c, tags))?;
        }
        if !res.is_empty() {
            n = v.at(RES, n.set_resources(c, res))?;
        }
        let id = n.meta.id;
        return Some(save(move |tx| {
            Box::pin(async move {
                tx.create_recipe(&n).await?;
                Ok(Some(id))
            })
        }));
    };
    let mut cur = r.clone();
    let mut out = vec![];
    if [TITLE, DESC, PREP, COOK, SERVES].iter().any(|&i| v.changed(i)) {
        cur = v.ok(None, cur.try_update_meta(c, title, desc, prep, cook, serves))?;
        out.push(("update_meta", cur.clone()));
    }
    if v.changed(INGR) {
        cur = v.at(INGR, replace_ingredients(cur, c, ingredients, &mut out))?;
    }
    if v.changed(STEPS) {
        cur = v.at(STEPS, cur.try_set_instructions(c, steps))?;
        out.push(("set_instructions", cur.clone()));
    }
    if v.changed(TAGS) {
        cur = v.at(TAGS, cur.set_tags(c, tags))?;
        out.push(("set_tags", cur.clone()));
    }
    if v.changed(RES) {
        cur = v.at(RES, cur.set_resources(c, res))?;
        out.push(("set_resources", cur.clone()));
    }
    Some(save_steps!(r.clone(), out, r.meta.id, save_recipe))
}

/// Turns the ingredient list into `new` with update/add/remove calls, position by position.
fn replace_ingredients(
    mut cur: Recipe,
    c: &dyn idazmahai_core::time::Clock,
    new: Vec<Ingredient>,
    out: &mut Vec<(&'static str, Recipe)>,
) -> DomainResult<Recipe> {
    // Grow first so RE3 (at least one ingredient) never fails in between.
    let old_len = cur.ingredients.len();
    for (i, ing) in new.iter().enumerate() {
        if i < old_len {
            if cur.ingredients[i] != *ing {
                cur = cur.try_update_ingredient(c, i, ing.clone())?;
                out.push(("update_ingredient", cur.clone()));
            }
        } else {
            cur = cur.try_add_ingredient(c, ing.clone())?;
            out.push(("add_ingredient", cur.clone()));
        }
    }
    while cur.ingredients.len() > new.len() {
        let last = cur.ingredients.len() - 1;
        cur = cur.try_remove_ingredient(c, last)?;
        out.push(("remove_ingredient", cur.clone()));
    }
    Ok(cur)
}
