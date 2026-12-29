//! Events.

use super::ModuleUi;

/// Events, on top of the shared layout.
pub struct Ui;

impl ModuleUi for Ui {
    fn icon(&self) -> &'static str {
        "event"
    }
    fn title(&self) -> &'static str {
        "Events"
    }
}
