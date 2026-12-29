//! Money.

use super::ModuleUi;

/// Money, on top of the shared layout.
pub struct Ui;

impl ModuleUi for Ui {
    fn icon(&self) -> &'static str {
        "payments"
    }
    fn title(&self) -> &'static str {
        "Money"
    }
}
