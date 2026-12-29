//! The modules' views. [`all`] lists them in order.

pub mod account;
pub mod agenda;
pub mod career;
pub mod checklists;
pub mod college;
pub mod common;
pub mod events;
pub mod feeds;
pub mod finance;
pub mod following;
pub mod integrations;
pub mod inventory;
pub mod match_view;
pub mod notifications;
pub mod nutrition;
pub mod recurring;
pub mod schedule;
pub mod stat_defs;
pub mod tasks;
pub mod trash;
pub mod usage;
pub mod weather;
pub mod wikis;

use crate::screen::ModuleDef;
use idazmahai_core::settings::Module;

/// The modules' short names, in order.
pub const NAMES: [(Module, &str); 12] = [
    (Module::Notifications, "Notify"),
    (Module::Tasks, "Tasks"),
    (Module::Events, "Events"),
    (Module::Finance, "Money"),
    (Module::Career, "Career"),
    (Module::College, "School"),
    (Module::Nutrition, "Food"),
    (Module::Wikis, "Wikis"),
    (Module::Checklists, "Lists"),
    (Module::Inventory, "Items"),
    (Module::Feeds, "Feeds"),
    (Module::Account, "Me"),
];

/// Every module in order.
pub fn all() -> Vec<ModuleDef> {
    let m = |module, icon, views| ModuleDef { module, name: crate::options::name(module), icon, views };
    // Every module except Notifications ends with its Stats sub-view.
    let s = |mut views: Vec<Box<dyn crate::screen::View>>, defs: crate::stats::Defs| {
        views.push(Box::new(crate::stats::Stats::new(defs)));
        views
    };
    vec![
        m(Module::Notifications, "!", notifications::views()),
        m(Module::Tasks, "✓", s(tasks::views(), stat_defs::tasks)),
        m(Module::Events, "◷", s(events::views(), stat_defs::events)),
        m(Module::Finance, "$", s(finance::views(), stat_defs::finance)),
        m(Module::Career, "◆", s(career::views(), stat_defs::career)),
        m(Module::College, "Δ", s(college::views(), stat_defs::college)),
        m(Module::Nutrition, "◉", s(nutrition::views(), stat_defs::nutrition)),
        m(Module::Wikis, "§", s(wikis::views(), stat_defs::wikis)),
        m(Module::Checklists, "≡", s(checklists::views(), stat_defs::checklists)),
        m(Module::Inventory, "■", s(inventory::views(), stat_defs::inventory)),
        m(Module::Feeds, "≈", s(feeds::views(), stat_defs::feeds)),
        m(Module::Account, "⚙", s(account::views(), stat_defs::account)),
    ]
}
