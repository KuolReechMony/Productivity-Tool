//! Feeds.

use super::ModuleUi;

/// Feeds, on top of the shared layout.
pub struct Ui;

impl ModuleUi for Ui {
    fn icon(&self) -> &'static str {
        "rss_feed"
    }
    fn title(&self) -> &'static str {
        "Feeds"
    }
}
