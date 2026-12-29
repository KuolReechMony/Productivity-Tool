//! Food / Nutrition: recipes. Details show ingredients and numbered
//! instructions; the servings can be scaled (view only), and cooking a recipe is logged.
//! Food that is bought ready-made is in [`groceries`].

use std::cell::Cell as Scale;
use std::collections::HashMap;
use std::str::FromStr;

use idazmahai_core::nutrition::{CookedLog, Ingredient, Recipe};
use idazmahai_core::settings::Module;
use idazmahai_core::time::DateTime;
use idazmahai_core::types::NonEmptyString;
use idazmahai_core::{DomainResult, Id};
use idazmahai_store::StoreResult;
use rust_decimal::Decimal;

use super::common::*;
use crate::action::Action;
use crate::form::{Creates, Field, Form, Kind, Out, Vals, save};
use crate::limits::{At, Limits};
use crate::options::{Allowed, Choice};
use crate::save_steps;
use crate::screen::*;

pub mod groceries;

/// The recipes list.
pub struct Recipes {
    /// The recipe shown for another number of servings than its own, and that number.
    scale: Scale<Option<(Id, u8)>>,
}

impl Recipes {
    fn servings(&self, r: &Recipe) -> u8 {
        self.scale.get().filter(|(id, _)| *id == r.meta.id).map_or(r.servings, |x| x.1)
    }
}

/// The Food sub-views.
pub fn views() -> Vec<Box<dyn View>> {
    vec![Box::new(Recipes { scale: Scale::new(None) }), Box::new(groceries::Groceries)]
}

/// Key of the option for the servings of a new recipe.
const DEFAULT_SERVINGS: &str = "servings";

/// The options of Food.
pub fn options() -> Vec<Choice> {
    let allowed = Allowed::Number { default: 2, min: 1, max: 99, unit: "servings" };
    vec![Choice::new(DEFAULT_SERVINGS, "Default servings", "How many servings a new recipe starts with.", allowed)]
}

/// Units recognised when reading an ingredient line.
const UNITS: &[&str] = &[
    "g", "kg", "mg", "ml", "l", "dl", "cl", "tsp", "tbsp", "cup", "cups", "oz", "lb", "pinch", "pinches", "clove",
    "cloves", "can", "cans", "slice", "slices", "pc", "pcs", "bunch", "handful", "sprig", "sprigs", "stick", "sticks",
];

/// An amount as a cook reads it: at most two decimals.
fn amount(q: &Decimal) -> String {
    q.round_dp(2).normalize().to_string()
}

/// How much of an ingredient: `200 g`, `2`, or nothing.
pub fn quantity(i: &Ingredient) -> String {
    let unit = i.unit.as_ref().map(|u| u.as_str()).unwrap_or_default();
    format!("{} {unit}", i.quantity.as_ref().map(amount).unwrap_or_default()).trim().to_string()
}

/// One ingredient as a line: `200 g flour`, `2 eggs`, `salt (optional)`.
pub fn ingredient_line(i: &Ingredient) -> String {
    let optional = if i.is_optional { " (optional)" } else { "" };
    format!("{} {}{optional}", quantity(i), i.name.as_str()).trim().to_string()
}

/// One ingredient as a form keeps it: quantity, unit, name and `optional`, with tabs between.
pub fn ingredient_row(i: &Ingredient) -> String {
    let q = i.quantity.map(|q| q.normalize().to_string()).unwrap_or_default();
    let unit = i.unit.as_ref().map(|u| u.as_str()).unwrap_or_default();
    format!("{q}\t{unit}\t{}\t{}", i.name.as_str(), if i.is_optional { "optional" } else { "" })
}

/// Reads an ingredient, either in columns (see [`ingredient_row`]) or as it is written in a
/// recipe (see [`ingredient_line`]).
pub fn parse_ingredient(line: &str) -> Result<Ingredient, String> {
    if line.contains('\t') {
        let mut cols = line.split('\t').map(str::trim);
        let mut next = || cols.next().unwrap_or_default();
        let (qty, unit, name, optional) = (next(), next(), next(), next());
        let qty = match qty.replace(',', ".") {
            q if q.is_empty() => None,
            q => Some(Decimal::from_str(&q).map_err(|_| format!("\"{qty}\" isn't a quantity"))?),
        };
        let unit = (!unit.is_empty()).then(|| NonEmptyString::parse(unit)).transpose();
        let unit = unit.map_err(|e| crate::form::plain(&e))?;
        let name = NonEmptyString::parse(name).map_err(|_| "name the ingredient".to_string())?;
        return Ingredient::new(name, qty, unit, !optional.is_empty()).map_err(|e| crate::form::plain(&e));
    }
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

/// Minutes as `45m` or `1h05`.
pub fn mins(m: u32) -> String {
    if m >= 60 { format!("{}h{:02}", m / 60, m % 60) } else { format!("{m}m") }
}

fn item(r: &Recipe, n: &Names, serves: u8, cooked: Option<&Cooked>, c: &dyn idazmahai_core::time::Clock) -> Item {
    let shown = if serves == r.servings { r.clone() } else { r.scaled(serves) };
    let times = cooked.map_or(0, |c| c.times);
    let last = cooked.map(|c| c.last);
    let mut d =
        vec![Detail::Heading(r.title.as_str().into()), Detail::Gap, Detail::Text(r.description.as_str().into())];
    let total = r.prep_time_mins + r.cook_time_mins;
    d.push(kv("Prep", mins(r.prep_time_mins)));
    d.push(kv("Cook", mins(r.cook_time_mins)));
    d.push(kv("Total", mins(total)));
    d.push(if serves == r.servings {
        kv("Serves", serves.to_string())
    } else {
        Detail::Kv("Serves".into(), format!("{serves} (recipe: {})", r.servings), Tone::Accent)
    });
    d.push(kv("Times cooked", times.to_string()));
    d.extend(last.map(|l| kv("Last cooked", dt(l))));
    d.extend(ref_details(n, &r.tags, &r.resources));
    d.push(Detail::Gap);
    d.push(Detail::Heading("Ingredients".into()));
    d.push(Detail::Text(
        shown.ingredients.iter().map(|i| format!("• {}", ingredient_line(i))).collect::<Vec<_>>().join("\n"),
    ));
    if !r.instructions.is_empty() {
        d.push(Detail::Gap);
        d.push(Detail::Heading("Steps".into()));
        let steps: Vec<String> =
            r.instructions.iter().enumerate().map(|(i, s)| format!("{}. {}", i + 1, s.as_str())).collect();
        d.push(Detail::Text(steps.join("\n")));
    }
    let number = |n: u32, text: String| Cell::keyed(text, Key::Num(f64::from(n))).dim();
    let count = |n: usize| number(n as u32, n.to_string());
    Item {
        id: r.meta.id,
        record: "Recipe",
        glyph: ("◉", Tone::Fg),
        cells: vec![
            Cell::text(r.title.as_str()),
            number(total, mins(total)),
            number(r.servings.into(), r.servings.to_string()),
            Cell::text(n.list(&r.tags)).dim(),
            Cell::keyed(last.map(|d| d.date().to_string()).unwrap_or_default(), last.map_or(Key::None, dt_key)).dim(),
            number(r.prep_time_mins, mins(r.prep_time_mins)),
            number(r.cook_time_mins, mins(r.cook_time_mins)),
            count(r.ingredients.len()),
            count(times),
            when(c, Some(r.meta.created_at)),
        ],
        status: String::new(),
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
            always("Title", W::Flex(16)).about("The recipe's title. No two recipes have the same one."),
            always("Time", W::Fixed(7)).number().about("Preparation and cooking time together."),
            on("Serves", W::Fixed(6)).number().about("How many servings the recipe makes as written."),
            on("Tags", W::Fixed(16)).about("The tags on the recipe."),
            on("Last cooked", W::Fixed(11))
                .number()
                .about("The last day you marked it as cooked. The latest comes first."),
            off("Prep time", W::Fixed(9)).number().about("How long the preparation takes."),
            off("Cook time", W::Fixed(9)).number().about("How long it cooks."),
            off("Ingredients", W::Fixed(11)).number().about("How many ingredients it needs, with the optional ones."),
            off("Times cooked", W::Fixed(12)).number().about("How often you marked it as cooked."),
            off("Created", W::Fixed(16)).number().about("When the recipe was added."),
        ]
    }
    fn load(&self, cx: &Ctx<'_>, archived: bool) -> StoreResult<Vec<Item>> {
        let n = Names::load(cx)?;
        let mut v: Vec<Recipe> = all(cx, archived)?;
        let cooked = cooked(cx)?;
        // The one cooked last first; those never cooked at the end.
        v.sort_by_key(|r| (std::cmp::Reverse(cooked.get(&r.meta.id).map(|c| c.last)), r.title.as_str().to_lowercase()));
        Ok(v.iter().map(|r| item(r, &n, self.servings(r), cooked.get(&r.meta.id), cx.clock)).collect())
    }
    fn actions(&self) -> Vec<(Action, &'static str)> {
        vec![
            (Action::LogCooked, "cooked it"),
            (Action::MoreServings, "more servings"),
            (Action::FewerServings, "fewer servings"),
            (Action::ResetServings, "servings as written"),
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
        let cur = self.servings(&r);
        let show = |n: u8| {
            self.scale.set(Some((it.id, n)));
            Act::Ok(format!("quantities for {n}"))
        };
        match action {
            Action::MoreServings => show(cur.saturating_add(1).min(99)),
            Action::FewerServings => show(cur.saturating_sub(1).max(1)),
            Action::ResetServings => show(r.servings),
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
        let servings = self.servings(&r);
        let entry = match CookedLog::new(c, on, servings) {
            Ok(e) => e,
            Err(e) => return Act::Err(crate::form::plain(&e)),
        };
        let id = it.id;
        Act::from(cx.db.write(async |tx| tx.log_cooked(id, &entry).await), "logged as cooked")
    }
}

/// How often a recipe was cooked.
struct Cooked {
    last: DateTime,
    times: usize,
}

/// How often each recipe was cooked, and when last (from the change log).
fn cooked(cx: &Ctx<'_>) -> StoreResult<HashMap<Id, Cooked>> {
    let rows: Vec<(uuid::Uuid, String, i64)> = cx.db.read(async |c| {
        Ok(sqlx::query_as(
            "SELECT record_id, max(json_extract(after, '$.on')), count(*) FROM change_log \
             WHERE record_type = 'Recipe' AND action = 'log_cooked' AND after IS NOT NULL GROUP BY record_id",
        )
        .fetch_all(c)
        .await?)
    })?;
    Ok(rows
        .into_iter()
        .filter_map(|(id, on, n)| Some((Id(id), Cooked { last: on.parse().ok()?, times: n as usize })))
        .collect())
}

const TITLE: usize = 0;
const DESC: usize = 1;
const PREP: usize = 2;
const COOK: usize = 3;
const SERVES: usize = 4;
const TAGS: usize = 5;
const RES: usize = 6;
/// The field with the ingredients, one per line as [`ingredient_row`]s.
pub const INGR: usize = 7;
/// The field with the steps, one per line.
pub const STEPS: usize = 8;

/// The lines with something on them. Spaces at the ends stay: a line can start with empty columns.
fn lines(s: Option<&str>) -> Vec<&str> {
    s.unwrap_or("").lines().filter(|l| !l.trim().is_empty()).collect()
}

fn form(cx: &Ctx<'_>, r: Option<Recipe>) -> StoreResult<Form> {
    let taken = Taken::load(cx, "SELECT id, title, trashed_at IS NOT NULL FROM recipes")?;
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
    .field(Field::new("Tags", Kind::Multi).opts(tag_opts(cx)?).creates(Creates::Tag).saved(g(|r| keys(&r.tags))))
    .field(
        Field::new("Links", Kind::Multi)
            .opts(resource_opts(cx)?)
            .creates(Creates::Resource)
            .saved(g(|r| keys(&r.resources))),
    )
    .field(
        Field::new("Ingredients", Kind::Long)
            .saved(g(|r| Some(r.ingredients.iter().map(ingredient_row).collect::<Vec<_>>().join("\n")))),
    )
    .field(
        Field::new("Steps", Kind::Long)
            .saved(g(|r| Some(r.instructions.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("\n")))),
    );
    let f = if r.is_none() {
        let mut f = f;
        f.fields[PREP] = f.fields[PREP].clone().prefill("10");
        f.fields[COOK] = f.fields[COOK].clone().prefill("20");
        let own = options()
            .iter()
            .find(|c| c.key == DEFAULT_SERVINGS)
            .map(|c| cx.options.value(Module::Nutrition, c, cx.clock));
        f.fields[SERVES] = f.fields[SERVES].clone().prefill(own.unwrap_or_default());
        f
    } else {
        f
    };
    Ok(f.rules(&[("RE1", SERVES), ("RE3", INGR), ("IN1", INGR)]).plan(cx.clock, move |v| plan(v, r.as_ref(), &taken)))
}

fn plan(v: &mut Vals<'_>, r: Option<&Recipe>, taken: &Taken) -> Option<Out> {
    let c = v.clock;
    let title = v.text(TITLE);
    if let Some(m) = title.as_ref().and_then(|t| taken.problem(t.as_str(), r.map(|r| r.meta.id), "a recipe")) {
        v.problem(Some(TITLE), m);
    }
    let desc = v.text(DESC);
    let prep = v.int(PREP, 0, 24 * 60);
    let cook = v.int(COOK, 0, 7 * 24 * 60);
    let serves = v.int(SERVES, 1, 99);
    // As typed: an ingredient without a quantity starts with an empty column.
    let text = v.markdown(INGR);
    let mut ingredients = vec![];
    for l in lines(text.as_ref().map(|t| t.as_str())) {
        match parse_ingredient(l) {
            Ok(i) => ingredients.push(i),
            Err(e) => v.problem(Some(INGR), e),
        }
    }
    if lines(text.as_ref().map(|t| t.as_str())).is_empty() {
        v.problem(Some(INGR), "add at least one ingredient");
    }
    let mut names = std::collections::HashSet::new();
    if let Some(i) = ingredients.iter().find(|i| !names.insert(i.name.as_str().to_lowercase())) {
        v.problem(Some(INGR), format!("{} is listed twice", i.name.as_str()));
    }
    let mut steps = vec![];
    for l in lines(v.raw(STEPS)) {
        if let Ok(s) = NonEmptyString::parse(l) {
            steps.push(s);
        }
    }
    if steps.is_empty() {
        v.problem(Some(STEPS), "add at least one step");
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
