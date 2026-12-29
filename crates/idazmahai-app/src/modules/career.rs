//! Career.

use super::ModuleUi;

/// Career, on top of the shared layout.
pub struct Ui;

impl ModuleUi for Ui {
    fn icon(&self) -> &'static str {
        "work"
    }
    fn title(&self) -> &'static str {
        "Career"
    }
}
