//! The modules' views. [`all`] lists them in order.

pub mod account;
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
pub mod stat_defs;
pub mod tasks;
pub mod trash;
pub mod usage;
pub mod weather;
pub mod wikis;

use crate::screen::ModuleDef;
use idazmahai_core::settings::Module;

/// Every module in order.
pub fn all() -> Vec<ModuleDef> {
    let m = |module, name, icon, views| ModuleDef { module, name, icon, views };
    // Every module except Notifications ends with its Stats sub-view.
    let s = |mut views: Vec<Box<dyn crate::screen::View>>, defs: crate::stats::Defs| {
        views.push(Box::new(crate::stats::Stats::new(defs)));
        views
    };
    vec![
        m(Module::Notifications, "Notify", "!", notifications::views()),
        m(Module::Tasks, "Tasks", "✓", s(tasks::views(), stat_defs::tasks)),
        m(Module::Events, "Events", "◷", s(events::views(), stat_defs::events)),
        m(Module::Finance, "Money", "$", s(finance::views(), stat_defs::finance)),
        m(Module::Career, "Career", "◆", s(career::views(), stat_defs::career)),
        m(Module::College, "School", "Δ", s(college::views(), stat_defs::college)),
        m(Module::Nutrition, "Food", "◉", s(nutrition::views(), stat_defs::nutrition)),
        m(Module::Wikis, "Wikis", "§", s(wikis::views(), stat_defs::wikis)),
        m(Module::Checklists, "Lists", "≡", s(checklists::views(), stat_defs::checklists)),
        m(Module::Inventory, "Items", "■", s(inventory::views(), stat_defs::inventory)),
        m(Module::Feeds, "Feeds", "≈", s(feeds::views(), stat_defs::feeds)),
        m(Module::Account, "Me", "⚙", s(account::views(), stat_defs::account)),
    ]
}
