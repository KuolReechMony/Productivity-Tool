//! Wikis.

use super::ModuleUi;

/// Wikis, on top of the shared layout.
pub struct Ui;

impl ModuleUi for Ui {
    fn icon(&self) -> &'static str {
        "menu_book"
    }
    fn title(&self) -> &'static str {
        "Wikis"
    }
}
