//! Me.

use super::ModuleUi;

/// Me, on top of the shared layout.
pub struct Ui;

impl ModuleUi for Ui {
    fn icon(&self) -> &'static str {
        "person"
    }
    fn title(&self) -> &'static str {
        "Me"
    }
}
