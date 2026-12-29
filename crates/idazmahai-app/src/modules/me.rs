//! Me.

use gpui_kit::{AnyElement, Context, Window};
use idazmahai_engine::action::Action;
use idazmahai_engine::screen::Item;

use super::ModuleUi;
use super::security::Security;
use crate::shell::Shell;

/// Me, on top of the shared layout.
#[derive(Default)]
pub struct Ui {
    security: Security,
}

impl ModuleUi for Ui {
    fn icon(&self) -> &'static str {
        "person"
    }
    fn title(&self) -> &'static str {
        "Me"
    }
    fn details(&self, s: &mut Shell, item: &Item, _: &mut Window, cx: &mut Context<Shell>) -> Option<AnyElement> {
        self.security.details(s, item, cx)
    }
    fn bottom(&self, s: &mut Shell, window: &mut Window, cx: &mut Context<Shell>) -> Option<AnyElement> {
        self.security.bottom(s, window, cx)
    }
    fn bottom_key(&self, s: &mut Shell, key: &str, window: &mut Window, cx: &mut Context<Shell>) -> Option<bool> {
        self.security.bottom_key(s, key, window, cx)
    }
    fn locked(&self) {
        self.security.locked();
    }
    fn run(&self, s: &mut Shell, action: Action, window: &mut Window, cx: &mut Context<Shell>) -> bool {
        self.security.run(s, action, window, cx)
    }
}
