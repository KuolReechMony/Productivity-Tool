//! School.

use super::ModuleUi;

/// School, on top of the shared layout.
pub struct Ui;

impl ModuleUi for Ui {
    fn icon(&self) -> &'static str {
        "school"
    }
    fn title(&self) -> &'static str {
        "School"
    }
}
