//! What each module adds to the shared layout. The layout (`shell`) already shows every module:
//! its tabs, table, details, attachments, forms and column settings all come from the engine. A
//! module's file here only says where it differs, by overriding a method of [`ModuleUi`].
//!
//! See `README.md` in this crate for how to change a module's screens.

mod career;
mod events;
mod feeds;
mod food;
mod items;
mod lists;
pub mod me;
mod money;
mod notifications;
mod school;
mod security;
mod tasks;
mod wikis;

use std::rc::Rc;

use gpui_kit::{AnyElement, Context, Window};
use idazmahai_core::settings::Module;
use idazmahai_engine::action::Action;
use idazmahai_engine::form::Form;
use idazmahai_engine::screen::Item;

use crate::form::OwnInput;
use crate::shell::Shell;

/// The share of the width that the right panel usually takes.
pub const DETAILS: f32 = 0.35;
/// A row that a module adds to its Settings tab.
pub struct Setting {
    /// Its name.
    pub name: &'static str,
    /// What it does, in a sentence.
    pub about: &'static str,
    /// What it is now.
    pub value: String,
}

/// How one module differs from the shared layout. Each method returns `None` (or `false`) for
/// "as usual", so a module overrides only what it needs, and can check [`Shell::view_name`] to do it
/// in one tab only.
pub trait ModuleUi {
    /// The module's icon in `assets/icons`, without `.svg`.
    fn icon(&self) -> &'static str;
    /// The module's full name, for the top bar and the rail.
    fn title(&self) -> &'static str;
    /// The main area under the tabs, instead of the table.
    fn main(&self, _shell: &mut Shell, _window: &mut Window, _cx: &mut Context<Shell>) -> Option<AnyElement> {
        None
    }
    /// A bar between the tabs and the table (filters, a unit switch).
    fn toolbar(&self, _shell: &mut Shell, _window: &mut Window, _cx: &mut Context<Shell>) -> Option<AnyElement> {
        None
    }
    /// The whole right panel, whether or not a row is selected (a list of the week's events).
    fn side(&self, _shell: &mut Shell, _window: &mut Window, _cx: &mut Context<Shell>) -> Option<AnyElement> {
        None
    }
    /// The right panel for the selected row, instead of its saved values and history. The
    /// attached lists still open over it.
    fn details(
        &self,
        _shell: &mut Shell,
        _item: &Item,
        _window: &mut Window,
        _cx: &mut Context<Shell>,
    ) -> Option<AnyElement> {
        None
    }
    /// More blocks under the saved values, above the history (a run's steps, a balance).
    fn extra(
        &self,
        _shell: &mut Shell,
        _item: &Item,
        _window: &mut Window,
        _cx: &mut Context<Shell>,
    ) -> Option<AnyElement> {
        None
    }
    /// A panel of the module's own under the main area, instead of the form or a question: asking
    /// for a password, "Delete forever?". While it returns one, [`ModuleUi::bottom_key`] gets
    /// the keys.
    fn bottom(&self, _shell: &mut Shell, _window: &mut Window, _cx: &mut Context<Shell>) -> Option<AnyElement> {
        None
    }
    /// A key, before anything but the lock and the overlays sees it. `None`: no panel is open.
    /// `Some(true)`: used. `Some(false)`: for the panel's input.
    fn bottom_key(
        &self,
        _shell: &mut Shell,
        _key: &str,
        _window: &mut Window,
        _cx: &mut Context<Shell>,
    ) -> Option<bool> {
        None
    }
    /// The app is locking: forget anything secret, typed or shown.
    fn locked(&self) {}
    /// An action, however it was started (key, button, command palette), before the engine runs
    /// it. True if the module does it itself.
    fn run(&self, _shell: &mut Shell, _action: Action, _window: &mut Window, _cx: &mut Context<Shell>) -> bool {
        false
    }
    /// The share of the width that the right panel takes (a page to read needs more).
    fn details_share(&self, _shell: &Shell) -> f32 {
        DETAILS
    }
    /// An input of the module's own for field `i` of `form`, asked for each field when the form
    /// opens.
    fn input(
        &self,
        _form: &Form,
        _i: usize,
        _window: &mut Window,
        _cx: &mut Context<Shell>,
    ) -> Option<Rc<dyn OwnInput>> {
        None
    }
    /// The fields of the open form in an arrangement of the module's own, each from
    /// [`Shell::form_field`]. The title and Save stay around it.
    fn form_body(&self, _shell: &Shell, _cx: &mut Context<Shell>) -> Option<AnyElement> {
        None
    }
    /// The share of the height that the open form always takes. `None`: as much as its fields
    /// need, up to two thirds.
    fn form_share(&self, _shell: &Shell) -> Option<f32> {
        None
    }
    /// Keys to show first in the status bar and in the list of keys, as in [`crate::keys::TABLE`].
    fn hints(&self, _shell: &Shell) -> Vec<(&'static str, &'static str)> {
        vec![]
    }
    /// What the left of the status bar says, instead of the number of rows and the selection.
    fn status(&self, _shell: &Shell) -> Option<String> {
        None
    }
    /// Settings that aren't columns or config values (a saved place), listed under the module's
    /// options. Pressing one calls [`ModuleUi::press_setting`] with its place in the list.
    fn settings(&self, _shell: &Shell) -> Vec<Setting> {
        vec![]
    }
    /// One of [`ModuleUi::settings`] was pressed.
    fn press_setting(&self, _shell: &mut Shell, _i: usize, _window: &mut Window, _cx: &mut Context<Shell>) {}
    /// A key, named as in [`crate::keys::name`], before the table sees it. True if it was used.
    /// Not called while a form, a question or the search has the keys.
    fn key(&self, _shell: &mut Shell, _key: &str, _window: &mut Window, _cx: &mut Context<Shell>) -> bool {
        false
    }
}

/// The interface of a module.
pub fn ui(m: Module) -> Rc<dyn ModuleUi> {
    match m {
        Module::Notifications => Rc::new(notifications::Ui::default()),
        Module::Tasks => Rc::new(tasks::Ui),
        Module::Finance => Rc::new(money::Ui::default()),
        Module::Events => Rc::new(events::Ui::default()),
        Module::Career => Rc::new(career::Ui),
        Module::College => Rc::new(school::Ui),
        Module::Nutrition => Rc::new(food::Ui),
        Module::Wikis => Rc::new(wikis::Ui::default()),
        Module::Checklists => Rc::new(lists::Ui),
        Module::Inventory => Rc::new(items::Ui),
        Module::Feeds => Rc::new(feeds::Ui::default()),
        Module::Account => Rc::new(me::Ui::default()),
    }
}
