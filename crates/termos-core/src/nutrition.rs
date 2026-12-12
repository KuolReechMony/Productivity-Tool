//! Nutrition (core spec §5): recipes with ingredients and instructions.
//! RE2 (unique titles) is enforced by the store.

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::ids::Ref;
use crate::meta::{Meta, edit_record};
use crate::primitives::{Resource, Tag, check_no_duplicate_refs};
use crate::rules::{Checks, DomainError, DomainResult};
use crate::time::Clock;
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
