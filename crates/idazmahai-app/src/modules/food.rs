//! Food.

use super::ModuleUi;

/// Food, on top of the shared layout.
pub struct Ui;

impl ModuleUi for Ui {
    fn icon(&self) -> &'static str {
        "restaurant"
    }
    fn title(&self) -> &'static str {
        "Food"
    }
}
