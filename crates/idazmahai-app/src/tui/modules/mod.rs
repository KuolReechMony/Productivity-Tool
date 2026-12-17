//! The module screens. [`all`] lists them in rail order with their window keys
//! (`gn` Notifications, `g1`…`g9`, `g0`; Account is `ga`, pinned at the bottom of the rail).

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
pub mod weather;
pub mod wikis;

use super::screen::ModuleDef;
use idazmahai_core::settings::Module;

/// Every module in rail order.
pub fn all() -> Vec<ModuleDef> {
    let m = |module, key, name, icon, views| ModuleDef { module, key, name, icon, views };
    // Every module except Notifications ends with its Stats sub-view.
    let s = |mut views: Vec<Box<dyn super::screen::View>>, defs: super::stats::Defs| {
        views.push(Box::new(super::stats::Stats::new(defs)));
        views
    };
    vec![
        m(Module::Notifications, 'n', "Notify", "!", notifications::views()),
        m(Module::Tasks, '1', "Tasks", "✓", s(tasks::views(), stat_defs::tasks)),
        m(Module::Events, '2', "Events", "◷", s(events::views(), stat_defs::events)),
        m(Module::Finance, '3', "Money", "$", s(finance::views(), stat_defs::finance)),
        m(Module::Career, '4', "Career", "◆", s(career::views(), stat_defs::career)),
        m(Module::College, '5', "School", "Δ", s(college::views(), stat_defs::college)),
        m(Module::Nutrition, '6', "Food", "◉", s(nutrition::views(), stat_defs::nutrition)),
        m(Module::Wikis, '7', "Wikis", "§", s(wikis::views(), stat_defs::wikis)),
        m(Module::Checklists, '8', "Lists", "≡", s(checklists::views(), stat_defs::checklists)),
        m(Module::Inventory, '9', "Items", "■", s(inventory::views(), stat_defs::inventory)),
        m(Module::Feeds, '0', "Feeds", "≈", s(feeds::views(), stat_defs::feeds)),
        m(Module::Account, 'a', "Me", "⚙", s(account::views(), stat_defs::account)),
    ]
}
