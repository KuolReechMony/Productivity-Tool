//! Items.

use super::ModuleUi;

/// Items, on top of the shared layout.
pub struct Ui;

impl ModuleUi for Ui {
    fn icon(&self) -> &'static str {
        "inventory_2"
    }
    fn title(&self) -> &'static str {
        "Items"
    }
}
