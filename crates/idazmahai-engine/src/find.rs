//! Finding a record in any module by its title, for the command palette.

use std::collections::HashSet;

use idazmahai_core::Id;
use idazmahai_core::settings::Module;

use crate::workspace::Workspace;

/// A record, and where [`Workspace::open_record`] finds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// Its module.
    pub module: Module,
    /// The first tab that lists it.
    pub view: &'static str,
    /// Its id.
    pub id: Id,
    /// Its title.
    pub title: String,
}

impl Workspace {
    /// Every record that isn't archived or trashed, in the order of the modules and their tabs.
    /// It reads every list, so keep the result while searching.
    pub fn every_record(&self) -> Vec<Found> {
        let cx = self.cx();
        let mut seen = HashSet::new();
        let mut out = vec![];
        if !self.unlocked() {
            return out;
        }
        for m in self.modules.iter().filter(|m| m.module != Module::Notifications) {
            for v in m.views.iter().filter(|v| v.lifecycle() && !v.side_list() && !v.paged()) {
                // A list that can't be read says so when it is opened.
                for i in v.load(&cx, false).unwrap_or_default() {
                    if !i.record.is_empty() && seen.insert(i.id) {
                        out.push(Found { module: m.module, view: v.name(), id: i.id, title: i.title });
                    }
                }
            }
        }
        out
    }
}
