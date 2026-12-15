//! User settings (core spec §9) and modes (§13.2).

use serde::{Deserialize, Serialize};

use crate::meta::{Meta, edit_record};
use crate::rules::{Checks, DomainError, DomainResult};
use crate::tasks::TzName;
use crate::time::{Clock, Timestamp};
use crate::types::{Availability, NonEmptyString, Range};
use crate::{impl_record, str_enum};

// ───────────── UserSettings ─────────────

/// A temporary change to the base settings, e.g. travelling in another time zone.
/// The period is half-open: it covers `min <= at < max`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingsOverride {
    /// When the override applies (half-open, see the type docs); periods must not overlap (**US2**).
    pub period: Range<Timestamp>,
    /// Time zone to use instead of the base one.
    pub home_tz: Option<TzName>,
    /// Active hours to use instead of the base ones.
    pub active_hours: Option<Availability>,
}

impl SettingsOverride {
    /// Whether the override applies at `at` (half-open period).
    fn covers(&self, at: Timestamp) -> bool {
        *self.period.min() <= at && at < *self.period.max()
    }
}

/// Singleton record (**US3**: never trashed or purged; the store enforces it).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserSettings {
    /// Record header.
    pub meta: Meta,
    /// When Idazmahai was first started (analytics baseline); not after `meta.created_at` (**US1**).
    pub app_started_at: Timestamp,
    /// The user's base time zone (see [`UserSettings::effective_settings`]).
    pub home_tz: TzName,
    /// When the user is normally active (opening-hours syntax).
    pub active_hours: Availability,
    /// Temporary overrides, sorted by start; each changes something and none overlap (**US2**).
    pub overrides: Vec<SettingsOverride>,
}
impl_record!(UserSettings, "UserSettings");

impl UserSettings {
    /// First run: `app_started_at` is now (**US1**).
    pub fn first_run(clock: &dyn Clock, home_tz: TzName, active_hours: Availability) -> DomainResult<Self> {
        let meta = Meta::new(clock);
        let v = Self { app_started_at: meta.created_at, meta, home_tz, active_hours, overrides: vec![] };
        v.validate(clock)?;
        Ok(v)
    }

    /// **US1**, **US2**, **US3** plus **L1**/**L2**.
    pub fn validate(&self, clock: &dyn Clock) -> DomainResult<()> {
        let mut c = Checks::new();
        c.extend(self.meta.validate(clock.now()));
        c.require(self.app_started_at <= self.meta.created_at, "US1", || "app start must not be after creation".into());
        c.require(self.meta.archived_at.is_none() && self.meta.trashed_at.is_none(), "US3", || {
            "user settings can't be archived or trashed".into()
        });
        for (i, o) in self.overrides.iter().enumerate() {
            c.require(o.home_tz.is_some() || o.active_hours.is_some(), "US2", || {
                format!("override {i} must change at least one setting")
            });
            for p in &self.overrides[i + 1..] {
                let overlap = o.period.min() < p.period.max() && p.period.min() < o.period.max();
                c.require(!overlap, "US2", || "override periods must not overlap".into());
            }
        }
        c.finish()
    }

    /// Applies `f`, then bumps `updated_at` and re-validates; only on an Active record (**L3**, **L9**).
    fn edit(self, clock: &dyn Clock, f: impl FnOnce(&mut Self) -> DomainResult<()>) -> DomainResult<Self> {
        edit_record(self, clock, Self::validate, f)
    }
    /// Changes the base time zone.
    pub fn set_home_tz(self, clock: &dyn Clock, tz: TzName) -> DomainResult<Self> {
        self.edit(clock, |v| {
            v.home_tz = tz;
            Ok(())
        })
    }
    /// Changes the base active hours.
    pub fn set_active_hours(self, clock: &dyn Clock, a: Availability) -> DomainResult<Self> {
        self.edit(clock, |v| {
            v.active_hours = a;
            Ok(())
        })
    }
    /// Kept sorted by period start.
    pub fn try_add_override(self, clock: &dyn Clock, o: SettingsOverride) -> DomainResult<Self> {
        self.edit(clock, |v| {
            v.overrides.push(o);
            v.overrides.sort_by_key(|o| *o.period.min());
            Ok(())
        })
    }
    /// Removes the override at `index` (`Invalid` if out of range).
    pub fn try_remove_override(self, clock: &dyn Clock, index: usize) -> DomainResult<Self> {
        self.edit(clock, |v| {
            if index >= v.overrides.len() {
                return Err(DomainError::invalid("override index", index.to_string()));
            }
            v.overrides.remove(index);
            Ok(())
        })
    }
    /// The override covering `at` fills in its fields; the rest come from the base settings.
    pub fn effective_settings(&self, at: Timestamp) -> (TzName, Availability) {
        let o = self.overrides.iter().find(|o| o.covers(at));
        (
            o.and_then(|o| o.home_tz.clone()).unwrap_or_else(|| self.home_tz.clone()),
            o.and_then(|o| o.active_hours.clone()).unwrap_or_else(|| self.active_hours.clone()),
        )
    }
}

// ───────────── Mode ─────────────

str_enum! {
    /// A top-level area of the app that a [`Mode`] can enable.
    pub enum Module {
        /// Tasks module.
        Tasks,
        /// Events module.
        Events,
        /// Finance module.
        Finance,
        /// Career module.
        Career,
        /// College module.
        College,
        /// Nutrition module.
        Nutrition,
        /// Wikis module.
        Wikis,
        /// Checklists module.
        Checklists,
        /// Inventory module.
        Inventory,
        /// Feeds: weather, soccer, F1, films (not implemented yet).
        Feeds,
        /// Account, settings and modes (always enabled, **MD2**).
        Account,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// A named set of enabled modules (core spec §13.2). Exactly one mode is active (**MD1**, store).
pub struct Mode {
    /// Record header.
    pub meta: Meta,
    /// Display name (`Work`, `Study`, …).
    pub name: NonEmptyString,
    /// Modules shown in this mode; always includes Account (**MD2**), no repeats (**MD3**).
    pub modules: Vec<Module>,
    /// When true, background jobs of modules not in `modules` are paused (**MD5**).
    pub pause_jobs_of_disabled: bool,
    /// Changed only by the store's `activate_mode` (**MD1**).
    pub is_active: bool,
    /// Position in the mode switcher.
    pub sort_order: u8,
}
impl_record!(Mode, "Mode");

impl Mode {
    /// A new, inactive mode that pauses jobs of disabled modules.
    pub fn try_new(
        clock: &dyn Clock,
        name: NonEmptyString,
        modules: Vec<Module>,
        sort_order: u8,
    ) -> DomainResult<Self> {
        let v =
            Self { meta: Meta::new(clock), name, modules, pause_jobs_of_disabled: true, is_active: false, sort_order };
        v.validate(clock)?;
        Ok(v)
    }

    /// **MD2**, **MD3** (modules part), **MD1** (an active mode must be Live).
    pub fn validate(&self, clock: &dyn Clock) -> DomainResult<()> {
        let mut c = Checks::new();
        c.extend(self.meta.validate(clock.now()));
        c.require(self.modules.contains(&Module::Account), "MD2", || "every mode must include Account".into());
        let mut seen = self.modules.clone();
        seen.sort_by_key(|m| m.as_str());
        seen.dedup();
        c.require(seen.len() == self.modules.len(), "MD3", || "modules must not repeat".into());
        c.require(!self.is_active || self.meta.is_live(), "MD1", || "the active mode can't be trashed".into());
        c.finish()
    }

    /// Applies `f`, then bumps `updated_at` and re-validates; only on an Active record (**L3**, **L9**).
    fn edit(self, clock: &dyn Clock, f: impl FnOnce(&mut Self) -> DomainResult<()>) -> DomainResult<Self> {
        edit_record(self, clock, Self::validate, f)
    }
    /// Replaces name, modules and the job-pausing flag.
    pub fn try_update(
        self,
        clock: &dyn Clock,
        name: NonEmptyString,
        modules: Vec<Module>,
        pause_jobs_of_disabled: bool,
    ) -> DomainResult<Self> {
        self.edit(clock, |v| {
            v.name = name;
            v.modules = modules;
            v.pause_jobs_of_disabled = pause_jobs_of_disabled;
            Ok(())
        })
    }
    /// Changes the position in the mode switcher.
    pub fn set_sort_order(self, clock: &dyn Clock, sort_order: u8) -> DomainResult<Self> {
        self.edit(clock, |v| {
            v.sort_order = sort_order;
            Ok(())
        })
    }
    /// Used by the store when switching modes; not a user-facing edit.
    pub fn with_active(self, clock: &dyn Clock, active: bool) -> DomainResult<Self> {
        self.edit(clock, |v| {
            v.is_active = active;
            Ok(())
        })
    }

    /// **MD4**: a disabled module can't be opened (its records still exist and can be referenced).
    pub fn can_open(&self, m: Module) -> bool {
        self.modules.contains(&m)
    }
    /// **MD5**: whether a FetchJob of module `m` runs in this mode.
    pub fn runs_jobs_of(&self, m: Module) -> bool {
        !self.pause_jobs_of_disabled || self.modules.contains(&m)
    }

    /// The modes created on first run (§13.2). The first one is activated by the store.
    pub fn defaults(clock: &dyn Clock) -> Vec<Self> {
        use Module::*;
        let table: [(&str, &[Module]); 4] = [
            ("Work", &[Tasks, Events, Finance, Career, Wikis, Checklists, Inventory, Account]),
            ("Study", &[Tasks, Events, College, Wikis, Checklists, Account]),
            ("Personal", &[Tasks, Events, Finance, Nutrition, Wikis, Checklists, Inventory, Feeds, Account]),
            ("Entertainment", &[Feeds, Wikis, Checklists, Account]),
        ];
        table
            .iter()
            .enumerate()
            .map(|(i, (n, ms))| {
                Self::try_new(clock, NonEmptyString::parse(*n).expect("literal"), ms.to_vec(), i as u8)
                    .expect("default modes are valid")
            })
            .collect()
    }
}
