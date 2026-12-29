//! Lists.

use super::ModuleUi;

/// Lists, on top of the shared layout.
pub struct Ui;

impl ModuleUi for Ui {
    fn icon(&self) -> &'static str {
        "checklist"
    }
    fn title(&self) -> &'static str {
        "Lists"
    }
}
