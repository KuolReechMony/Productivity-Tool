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
pub mod notifications;
pub mod nutrition;
pub mod tasks;
pub mod weather;
pub mod wikis;

use super::screen::ModuleDef;
use idazmahai_core::settings::Module;

/// Every module in rail order.
pub fn all() -> Vec<ModuleDef> {
    let m = |module, key, name, icon, views| ModuleDef { module, key, name, icon, views };
    vec![
        m(Module::Notifications, 'n', "Notify", "!", notifications::views()),
        m(Module::Tasks, '1', "Tasks", "✓", tasks::views()),
        m(Module::Events, '2', "Events", "◷", events::views()),
        m(Module::Finance, '3', "Money", "$", finance::views()),
        m(Module::Career, '4', "Career", "◆", career::views()),
        m(Module::College, '5', "School", "Δ", college::views()),
        m(Module::Nutrition, '6', "Food", "◉", nutrition::views()),
        m(Module::Wikis, '7', "Wikis", "§", wikis::views()),
        m(Module::Checklists, '8', "Lists", "≡", checklists::views()),
        m(Module::Inventory, '9', "Items", "■", inventory::views()),
        m(Module::Feeds, '0', "Feeds", "≈", feeds::views()),
        m(Module::Account, 'a', "Me", "⚙", account::views()),
    ]
}
