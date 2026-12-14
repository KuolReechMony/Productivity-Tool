//! The module screens. [`all`] lists them in rail order with their window numbers
//! (`g1`…`g9`, `g0`; Account is `ga`, pinned at the bottom of the rail).

pub mod account;
pub mod common;
pub mod events;
pub mod tasks;
pub mod wikis;

use termos_core::settings::Module;
use termos_store::StoreResult;

use super::screen::{Col, Ctx, Item, ModuleDef, View, W, col};

/// Every module in rail order.
pub fn all() -> Vec<ModuleDef> {
    let m = |module, key, name, icon, views| ModuleDef { module, key, name, icon, views };
    vec![
        m(Module::Tasks, '1', "Tasks", "✓", tasks::views()),
        m(Module::Events, '2', "Events", "◷", events::views()),
        m(Module::Finance, '3', "Money", "$", placeholder("Money")),
        m(Module::Career, '4', "Career", "◆", placeholder("Career")),
        m(Module::College, '5', "School", "Δ", placeholder("School")),
        m(Module::Nutrition, '6', "Food", "◉", placeholder("Food")),
        m(Module::Wikis, '7', "Wikis", "§", wikis::views()),
        m(Module::Checklists, '8', "Lists", "≡", placeholder("Lists")),
        m(Module::Inventory, '9', "Items", "■", placeholder("Items")),
        m(Module::Feeds, '0', "Feeds", "≈", placeholder("Feeds")),
        m(Module::Account, 'a', "Me", "⚙", account::views()),
    ]
}

/// A screen that isn't built yet.
struct Placeholder(&'static str);

fn placeholder(name: &'static str) -> Vec<Box<dyn View>> {
    vec![Box::new(Placeholder(name))]
}

impl View for Placeholder {
    fn name(&self) -> &'static str {
        self.0
    }
    fn columns(&self) -> Vec<Col> {
        vec![col("", W::Flex(10), 0)]
    }
    fn load(&self, _cx: &Ctx<'_>, _archived: bool) -> StoreResult<Vec<Item>> {
        Ok(vec![])
    }
    fn empty(&self) -> &'static str {
        "this screen is being built"
    }
    fn lifecycle(&self) -> bool {
        false
    }
}
