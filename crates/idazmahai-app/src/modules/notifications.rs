//! Notifications.

use super::ModuleUi;

/// Notifications, on top of the shared layout.
pub struct Ui;

impl ModuleUi for Ui {
    fn icon(&self) -> &'static str {
        "notifications"
    }
    fn title(&self) -> &'static str {
        "Notifications"
    }
}
