//! What a module's Settings tab offers besides its columns: the tab it opens with, how its tables
//! are sorted, and whatever else the module asks for. The choices are kept in the `[options]`
//! part of `config.toml`; only what differs from the default is written.
//!
//! ```toml
//! [options.Events]
//! tab = "Calendar"
//! week_starts = "Sunday"
//! ```
//!
//! A module adds its own in [`of`], and its views read them from [`crate::screen::Ctx::options`].
//! A value that no longer makes sense counts as the default.

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::{Context, Result};
use idazmahai_core::settings::Module;
use idazmahai_core::time::Clock;

use crate::form::{Kind, Opt, check_text};
use crate::modules;
use crate::screen::{Ask, ModuleDef};

/// Option key → value, for each module (by [`ModuleDef::name`]).
pub type Values = BTreeMap<String, BTreeMap<String, String>>;

/// Key of the tab a module opens with after unlocking. Every module has it.
pub const TAB: &str = "tab";
/// Key of the column a module's tables are sorted by at first. Every module has it.
pub const SORT: &str = "sort";
/// The [`SORT`] that leaves each tab in its own order.
pub const OWN_ORDER: &str = "Each tab's own order";
/// The tag of the question that asks for an option's new value.
pub(crate) const TAG: &str = "option";

/// What an option can be.
#[derive(Debug, Clone, PartialEq)]
pub enum Allowed {
    /// On or off; holds the default.
    Switch(bool),
    /// One of these; the first is the default.
    Pick(Vec<String>),
    /// A whole number.
    Number {
        /// Until the user chooses.
        default: i64,
        /// The least it can be.
        min: i64,
        /// The most it can be.
        max: i64,
        /// What it counts (`days`).
        unit: &'static str,
    },
    /// Anything a form field of this kind takes (a currency); empty is the default.
    Typed(Kind),
}

/// One option of a module.
#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    /// Its key in the config.
    pub key: &'static str,
    /// Its name.
    pub name: &'static str,
    /// What it does, in a sentence.
    pub about: &'static str,
    /// The heading it goes under; empty for the usual place at the bottom.
    pub group: &'static str,
    /// What it can be.
    pub allowed: Allowed,
}

impl Choice {
    /// An option at the bottom of the settings.
    pub fn new(key: &'static str, name: &'static str, about: &'static str, allowed: Allowed) -> Self {
        Self { key, name, about, group: "", allowed }
    }
    /// Under its own heading, with others of the same one.
    pub fn under(mut self, group: &'static str) -> Self {
        self.group = group;
        self
    }
    /// The value until the user chooses.
    fn default(&self) -> String {
        match &self.allowed {
            Allowed::Switch(on) => word(*on).into(),
            Allowed::Pick(v) => v.first().cloned().unwrap_or_default(),
            Allowed::Number { default, .. } => default.to_string(),
            Allowed::Typed(_) => String::new(),
        }
    }
    /// What is wrong with `text` as its value.
    pub fn problem(&self, text: &str, clock: &dyn Clock) -> Option<String> {
        match &self.allowed {
            Allowed::Switch(_) => (!matches!(text, "yes" | "no")).then(|| "must be yes or no".into()),
            Allowed::Pick(v) => (!v.iter().any(|x| x == text)).then(|| "pick one from the list".into()),
            Allowed::Number { min, max, .. } => (!text.trim().parse().is_ok_and(|n: i64| (*min..=*max).contains(&n)))
                .then(|| format!("must be a whole number from {min} to {max}")),
            Allowed::Typed(k) => check_text(*k, text, clock),
        }
    }
    /// The question for a new value, starting from `now`.
    pub(crate) fn ask(&self, now: &str) -> Ask {
        let q = |kind| Ask::new(self.name, kind, TAG).prefill(now);
        match &self.allowed {
            Allowed::Switch(_) => q(Kind::Bool),
            Allowed::Pick(v) => q(Kind::Choice).opts(v.iter().map(|x| Opt::new(x, x)).collect()),
            Allowed::Number { .. } => q(Kind::Int),
            Allowed::Typed(k) => q(*k),
        }
    }
}

fn word(on: bool) -> &'static str {
    if on { "yes" } else { "no" }
}

/// The options of a module, in the order they are listed.
pub fn of(m: &ModuleDef) -> Vec<Choice> {
    // A module with options of its own lists them here; the ones every module has come after.
    let mut out = match m.module {
        Module::Finance => modules::finance::options(),
        Module::Notifications => modules::notifications::options(),
        Module::Events => modules::events::options(),
        Module::Nutrition => modules::nutrition::options(),
        Module::Wikis => modules::wikis::options(),
        Module::College => modules::college::options(),
        Module::Feeds => modules::weather::options(),
        _ => vec![],
    };
    let tabs = m.views.iter().map(|v| v.name().to_string()).collect();
    out.push(Choice::new(TAB, "Default tab", "The tab this module opens with after you log in.", Allowed::Pick(tabs)));
    let mut columns = vec![OWN_ORDER.to_string()];
    for v in m.views.iter().filter(|v| !v.side_list() && !v.paged()) {
        for c in v.columns().iter().filter(|c| !c.name.is_empty()) {
            if !columns.iter().any(|x| x == c.name) {
                columns.push(c.name.into());
            }
        }
    }
    if columns.len() > 1 {
        out.push(Choice::new(
            SORT,
            "Default sort",
            "The column its tables are sorted by when you open them. A table without that column keeps its own order.",
            Allowed::Pick(columns),
        ));
    }
    out
}

/// The short name of module `m`, which its choices are kept under.
pub(crate) fn name(m: Module) -> &'static str {
    modules::NAMES.iter().find(|(x, _)| *x == m).map_or("", |(_, n)| n)
}

/// The user's choices, and the file they are kept in.
#[derive(Debug, Clone, Default)]
pub struct Options {
    values: Values,
    file: Option<PathBuf>,
}

impl Options {
    /// Choices read from the config, saved to `file` when they change (`None`: only kept in
    /// memory).
    pub fn new(values: Values, file: Option<PathBuf>) -> Self {
        Self { values, file }
    }

    /// What was chosen for `key` of a module, unchecked. `None`: the default.
    pub fn get(&self, m: Module, key: &str) -> Option<&str> {
        self.values.get(name(m))?.get(key).map(String::as_str)
    }

    /// Whether switch `key` of a module is on.
    pub fn on(&self, m: Module, key: &str, default: bool) -> bool {
        match self.get(m, key) {
            Some("yes") => true,
            Some("no") => false,
            _ => default,
        }
    }

    /// The value of `c` in module `m`: the chosen one, or the default if there is none that is
    /// still allowed.
    pub fn value(&self, m: Module, c: &Choice, clock: &dyn Clock) -> String {
        match self.get(m, c.key) {
            Some(v) if c.problem(v, clock).is_none() => v.to_string(),
            _ => c.default(),
        }
    }

    /// Chooses `value` for `c` in module `m`, and saves it.
    pub fn set(&mut self, m: Module, c: &Choice, value: &str) -> Result<()> {
        let (module, value) = (name(m), value.trim());
        let mine = self.values.entry(module.to_string()).or_default();
        if value == c.default() {
            mine.remove(c.key);
        } else {
            mine.insert(c.key.to_string(), value.to_string());
        }
        if mine.is_empty() {
            self.values.remove(module);
        }
        let Some(f) = &self.file else { return Ok(()) };
        crate::config::edit(f, |doc| {
            doc.remove("options");
            if self.values.is_empty() {
                return;
            }
            let mut all = toml_edit::Table::new();
            all.set_implicit(true);
            for (name, v) in &self.values {
                all.insert(name, toml_edit::Item::Table(v.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect()));
            }
            doc.insert("options", toml_edit::Item::Table(all));
        })
        .context("could not save the setting")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use idazmahai_core::time::FakeClock;

    #[test]
    fn choices_are_saved_and_checked() {
        let clock = FakeClock::at("2026-12-14T10:00:00", "Europe/Berlin");
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config.toml");
        std::fs::write(&file, "# mine\n[data]\nbackups_keep = 3\n").unwrap();
        let all = modules::all();
        let tasks = of(&all[1]);
        let tab = tasks.iter().find(|c| c.key == TAB).unwrap();
        let mut o = Options::new(Values::new(), Some(file.clone()));
        assert_eq!(o.value(Module::Tasks, tab, &clock), "Open");
        o.set(Module::Tasks, tab, "Today").unwrap();
        let c = Config::load(&file).unwrap();
        assert_eq!(c.data.backups_keep, 3);
        assert!(std::fs::read_to_string(&file).unwrap().starts_with("# mine"));
        let mut o = Options::new(c.options, Some(file.clone()));
        assert_eq!(o.value(Module::Tasks, tab, &clock), "Today");
        assert_eq!(o.value(Module::Events, tab, &clock), "Open", "only for that module");
        o.set(Module::Tasks, tab, "Open").unwrap();
        assert_eq!(Config::load(&file).unwrap().options, Values::new(), "the default isn't written");
        let gone = Values::from([("Tasks".into(), BTreeMap::from([(TAB.into(), "Someday".into())]))]);
        assert_eq!(Options::new(gone, None).value(Module::Tasks, tab, &clock), "Open", "a tab that is gone");
    }

    #[test]
    fn numbers_stay_in_their_range() {
        let clock = FakeClock::at("2026-12-14T10:00:00", "Europe/Berlin");
        let c = Choice::new("n", "N", "", Allowed::Number { default: 30, min: 1, max: 365, unit: "days" });
        assert!(c.problem("30", &clock).is_none() && c.problem(" 7 ", &clock).is_none());
        for bad in ["0", "366", "", "x", "1.5"] {
            assert!(c.problem(bad, &clock).is_some(), "{bad}");
        }
    }
}
