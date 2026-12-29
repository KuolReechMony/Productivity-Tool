//! User settings and the app's modules.

use serde::{Deserialize, Serialize};

use crate::meta::{Meta, edit_record};
use crate::rules::{Checks, DomainError, DomainResult};
use crate::tasks::TzName;
use crate::time::{Clock, Timestamp};
use crate::types::{Availability, Range};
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

// ───────────── Module ─────────────

str_enum! {
    /// A top-level area of the app (a window).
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
        /// Feeds: weather, soccer, F1, films.
        Feeds,
        /// Account and settings.
        Account,
        /// What needs handling across the other modules (computed, never stored).
        Notifications,
    }
}
