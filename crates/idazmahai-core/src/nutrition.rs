//! Nutrition: recipes with ingredients and instructions, and food that is bought ready-made.
//! RE2 and GR2 (unique titles) are enforced by the store.

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::ids::Ref;
use crate::meta::{Meta, edit_record};
use crate::primitives::{Resource, Tag, check_no_duplicate_refs};
use crate::rules::{Checks, DomainError, DomainResult};
use crate::time::{Clock, Date};
use crate::types::NonEmptyString;
use crate::{impl_record, setters};

/// A value object inside a recipe (no id).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ingredient {
    /// Ingredient name; unique case-insensitively within a recipe (**RE3**).
    pub name: NonEmptyString,
    /// Amount, positive when given (**IN1**).
    pub quantity: Option<Decimal>,
    /// Unit of `quantity` (`g`, `cup`, …); only allowed with a quantity (**IN1**).
    pub unit: Option<NonEmptyString>,
    /// The recipe works without it.
    pub is_optional: bool,
}

impl Ingredient {
    /// **IN1**: quantity > 0 when given; a unit needs a quantity.
    pub fn new(
        name: NonEmptyString,
        quantity: Option<Decimal>,
        unit: Option<NonEmptyString>,
        is_optional: bool,
    ) -> DomainResult<Self> {
        let v = Self { name, quantity, unit, is_optional };
        v.validate()?;
        Ok(v)
    }
    /// Checks **IN1**.
    pub fn validate(&self) -> DomainResult<()> {
        let mut c = Checks::new();
        c.require(self.quantity.is_none_or(|q| q > Decimal::ZERO), "IN1", || "quantity must be > 0".into());
        c.require(self.unit.is_none() || self.quantity.is_some(), "IN1", || "a unit needs a quantity".into());
        c.finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// A recipe. Title unique (**RE2**, store).
pub struct Recipe {
    /// Record header.
    pub meta: Meta,
    /// Title; unique case-insensitively (**RE2**).
    pub title: NonEmptyString,
    /// Short description.
    pub description: NonEmptyString,
    /// Preparation time in minutes.
    pub prep_time_mins: u32,
    /// Cooking time in minutes.
    pub cook_time_mins: u32,
    /// How many servings the quantities make; at least 1 (**RE1**).
    pub servings: u8,
    /// Ingredients; at least one, names unique (**RE1**, **RE3**).
    pub ingredients: Vec<Ingredient>,
    /// Instruction steps in order; at least one (**RE1**).
    pub instructions: Vec<NonEmptyString>,
    /// Linked resources (no duplicates, **TG2**).
    pub resources: Vec<Ref<Resource>>,
    /// Tags (no duplicates, **TG2**).
    pub tags: Vec<Ref<Tag>>,
}
impl_record!(Recipe, "Recipe");

impl Recipe {
    #[allow(clippy::too_many_arguments)]
    /// A new recipe; checks **RE1**, **RE3**, **IN1**.
    pub fn try_new(
        clock: &dyn Clock,
        title: NonEmptyString,
        description: NonEmptyString,
        prep_time_mins: u32,
        cook_time_mins: u32,
        servings: u8,
        ingredients: Vec<Ingredient>,
        instructions: Vec<NonEmptyString>,
    ) -> DomainResult<Self> {
        let v = Self {
            meta: Meta::new(clock),
            title,
            description,
            prep_time_mins,
            cook_time_mins,
            servings,
            ingredients,
            instructions,
            resources: vec![],
            tags: vec![],
        };
        v.validate(clock)?;
        Ok(v)
    }

    /// **RE1**, **RE3**, **IN1**, TG2.
    pub fn validate(&self, clock: &dyn Clock) -> DomainResult<()> {
        let mut c = Checks::new();
        c.extend(self.meta.validate(clock.now()));
        c.require(self.servings >= 1, "RE1", || "servings must be >= 1".into());
        c.require(!self.ingredients.is_empty(), "RE1", || "a recipe needs ingredients".into());
        c.require(!self.instructions.is_empty(), "RE1", || "a recipe needs instructions".into());
        let mut names = std::collections::HashSet::new();
        for i in &self.ingredients {
            c.extend(i.validate());
            c.require(names.insert(i.name.as_str().to_lowercase()), "RE3", || {
                format!("duplicate ingredient {}", i.name)
            });
        }
        c.extend(check_no_duplicate_refs("TG2", &self.resources));
        c.extend(check_no_duplicate_refs("TG2", &self.tags));
        c.finish()
    }

    /// Applies `f`, then bumps `updated_at` and re-validates; only on an Active record (**L3**, **L9**).
    fn edit(self, clock: &dyn Clock, f: impl FnOnce(&mut Self) -> DomainResult<()>) -> DomainResult<Self> {
        edit_record(self, clock, Self::validate, f)
    }

    /// Replaces title, description, prep/cook times and servings in one edit.
    pub fn try_update_meta(
        self,
        clock: &dyn Clock,
        title: NonEmptyString,
        description: NonEmptyString,
        prep: u32,
        cook: u32,
        servings: u8,
    ) -> DomainResult<Self> {
        self.edit(clock, |v| {
            v.title = title;
            v.description = description;
            v.prep_time_mins = prep;
            v.cook_time_mins = cook;
            v.servings = servings;
            Ok(())
        })
    }
    /// Appends an ingredient (**RE3**, **IN1**).
    pub fn try_add_ingredient(self, clock: &dyn Clock, i: Ingredient) -> DomainResult<Self> {
        self.edit(clock, |v| {
            v.ingredients.push(i);
            Ok(())
        })
    }
    /// Replaces the ingredient at `index` (`Invalid` if out of range).
    pub fn try_update_ingredient(self, clock: &dyn Clock, index: usize, i: Ingredient) -> DomainResult<Self> {
        self.edit(clock, |v| {
            let slot = v
                .ingredients
                .get_mut(index)
                .ok_or_else(|| DomainError::invalid("ingredient index", index.to_string()))?;
            *slot = i;
            Ok(())
        })
    }
    /// Removes the ingredient at `index` (`Invalid` if out of range; **RE1** keeps at least one).
    pub fn try_remove_ingredient(self, clock: &dyn Clock, index: usize) -> DomainResult<Self> {
        self.edit(clock, |v| {
            if index >= v.ingredients.len() {
                return Err(DomainError::invalid("ingredient index", index.to_string()));
            }
            v.ingredients.remove(index);
            Ok(())
        })
    }
    setters! {
        try_set_instructions => instructions: Vec<NonEmptyString>,
        set_resources => resources: Vec<Ref<Resource>>,
        set_tags => tags: Vec<Ref<Tag>>,
    }

    /// View only (not persisted): quantities scaled to `servings`.
    pub fn scaled(&self, servings: u8) -> Recipe {
        let mut r = self.clone();
        if servings == 0 || self.servings == 0 {
            return r;
        }
        let factor = Decimal::from(servings) / Decimal::from(self.servings);
        for i in &mut r.ingredients {
            i.quantity = i.quantity.map(|q| (q * factor).normalize());
        }
        r.servings = servings;
        r
    }
}

/// Payload of a `log_cooked` change-log entry (cooking-frequency insight; no record update).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CookedLog {
    /// When it was cooked (wall-clock time in the effective tz); not in the future (**RE4**).
    pub on: crate::time::DateTime,
    /// How many servings were made (≥ 1, **RE1**).
    pub servings: u8,
}

impl CookedLog {
    /// Checks **RE1** (servings ≥ 1) and **RE4** (not in the future).
    pub fn new(clock: &dyn Clock, on: crate::time::DateTime, servings: u8) -> DomainResult<Self> {
        if servings == 0 {
            return Err(DomainError::rule("RE1", "servings must be >= 1"));
        }
        if crate::time::instant(on, &clock.tz()) > clock.now() {
            return Err(DomainError::rule("RE4", "cooked time can't be in the future"));
        }
        Ok(Self { on, servings })
    }
}

// ───────────── Grocery ─────────────

/// One time a grocery was bought (a value object, no id). Quantity, unit and servings are those
/// of that day: editing the grocery later doesn't change them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Purchase {
    /// The day it was bought.
    pub bought_on: Date,
    /// The last day it is good, not before `bought_on` (**GR3**); `None` if it doesn't expire.
    pub expires_on: Option<Date>,
    /// The day it was finished, not before `bought_on` (**GR3**); `None` while it is at home.
    pub used_up_on: Option<Date>,
    /// How much was bought (**GR1**).
    pub quantity: Decimal,
    /// Unit of `quantity`.
    pub unit: Option<NonEmptyString>,
    /// How many servings that is (**GR1**).
    pub servings: u8,
}

impl Purchase {
    /// Whether some of it is left.
    pub fn at_home(&self) -> bool {
        self.used_up_on.is_none()
    }
    /// Whether its last good day is over.
    pub fn expired(&self, clock: &dyn Clock) -> bool {
        self.expires_on.is_some_and(|e| e < clock.today())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// Food that is bought ready-made, such as bread. Title unique (**GR2**, store).
pub struct Grocery {
    /// Record header.
    pub meta: Meta,
    /// Title; unique case-insensitively (**GR2**).
    pub title: NonEmptyString,
    /// How much one purchase is; positive (**GR1**).
    pub quantity: Decimal,
    /// Unit of `quantity` (`g`, `loaf`, …).
    pub unit: Option<NonEmptyString>,
    /// How many servings one purchase has; at least 1 (**GR1**).
    pub servings: u8,
    /// Every time it was bought, in that order.
    pub purchases: Vec<Purchase>,
    /// Tags (no duplicates, **TG2**).
    pub tags: Vec<Ref<Tag>>,
}
impl_record!(Grocery, "Grocery");

impl Grocery {
    /// A new grocery, not bought yet; checks **GR1**.
    pub fn try_new(
        clock: &dyn Clock,
        title: NonEmptyString,
        quantity: Decimal,
        unit: Option<NonEmptyString>,
        servings: u8,
    ) -> DomainResult<Self> {
        let v = Self { meta: Meta::new(clock), title, quantity, unit, servings, purchases: vec![], tags: vec![] };
        v.validate(clock)?;
        Ok(v)
    }

    /// **GR1**, **GR3**, TG2.
    pub fn validate(&self, clock: &dyn Clock) -> DomainResult<()> {
        let mut c = Checks::new();
        c.extend(self.meta.validate(clock.now()));
        let amounts = self.purchases.iter().map(|p| (p.quantity, p.servings));
        for (quantity, servings) in amounts.chain([(self.quantity, self.servings)]) {
            c.require(quantity > Decimal::ZERO, "GR1", || "quantity must be > 0".into());
            c.require(servings >= 1, "GR1", || "servings must be >= 1".into());
        }
        for p in &self.purchases {
            c.require(p.expires_on.is_none_or(|e| e >= p.bought_on), "GR3", || {
                "it can't expire before the day it was bought".into()
            });
            c.require(p.used_up_on.is_none_or(|u| u >= p.bought_on), "GR3", || {
                "it can't be used up before the day it was bought".into()
            });
        }
        c.extend(check_no_duplicate_refs("TG2", &self.tags));
        c.finish()
    }

    /// Applies `f`, then bumps `updated_at` and re-validates; only on an Active record (**L3**, **L9**).
    fn edit(self, clock: &dyn Clock, f: impl FnOnce(&mut Self) -> DomainResult<()>) -> DomainResult<Self> {
        edit_record(self, clock, Self::validate, f)
    }

    /// Replaces title, quantity, unit and servings in one edit. Past purchases keep theirs.
    pub fn try_update(
        self,
        clock: &dyn Clock,
        title: NonEmptyString,
        quantity: Decimal,
        unit: Option<NonEmptyString>,
        servings: u8,
    ) -> DomainResult<Self> {
        self.edit(clock, |v| {
            v.title = title;
            v.quantity = quantity;
            v.unit = unit;
            v.servings = servings;
            Ok(())
        })
    }
    setters! {
        set_tags => tags: Vec<Ref<Tag>>,
    }

    /// Bought today, good until the end of `expires_on` (**GR3**).
    pub fn try_buy(self, clock: &dyn Clock, expires_on: Option<Date>) -> DomainResult<Self> {
        self.edit(clock, |v| {
            v.purchases.push(Purchase {
                bought_on: clock.today(),
                expires_on,
                used_up_on: None,
                quantity: v.quantity,
                unit: v.unit.clone(),
                servings: v.servings,
            });
            Ok(())
        })
    }
    /// Takes the last purchase back.
    pub fn try_undo_buy(self, clock: &dyn Clock) -> DomainResult<Self> {
        self.edit(clock, |v| match v.purchases.pop() {
            Some(_) => Ok(()),
            None => Err(DomainError::wrong_state("NotBought", "undo a purchase")),
        })
    }
    /// The purchase that [`Grocery::next_to_use`] names is finished today.
    pub fn try_use_up(self, clock: &dyn Clock) -> DomainResult<Self> {
        self.edit(clock, |v| {
            let Some(i) = v.next_to_use() else {
                return Err(DomainError::wrong_state("NoneAtHome", "use it up"));
            };
            let p = &mut v.purchases[i];
            // Bought in a time zone where the day was already later.
            p.used_up_on = Some(clock.today().max(p.bought_on));
            Ok(())
        })
    }
    /// What was finished last is at home again.
    pub fn try_undo_use_up(self, clock: &dyn Clock) -> DomainResult<Self> {
        self.edit(clock, |v| {
            let last = v.purchases.iter_mut().filter(|p| !p.at_home());
            let Some(p) = last.max_by_key(|p| (p.used_up_on, p.expires_on.is_none(), p.expires_on)) else {
                return Err(DomainError::wrong_state("NotUsedUp", "undo \"used up\""));
            };
            p.used_up_on = None;
            Ok(())
        })
    }

    /// The purchases that aren't finished.
    pub fn at_home(&self) -> impl Iterator<Item = &Purchase> {
        self.purchases.iter().filter(|p| p.at_home())
    }
    /// Which purchase to finish first: of those at home the one that expires soonest, those that
    /// don't expire last, and the oldest of equals.
    pub fn next_to_use(&self) -> Option<usize> {
        let open = self.purchases.iter().enumerate().filter(|(_, p)| p.at_home());
        open.min_by_key(|(i, p)| (p.expires_on.is_none(), p.expires_on, *i)).map(|(i, _)| i)
    }
    /// The first last good day of what is at home.
    pub fn expires_next(&self) -> Option<Date> {
        self.next_to_use().and_then(|i| self.purchases[i].expires_on)
    }
}
