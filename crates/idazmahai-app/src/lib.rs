//! The Idazmahai desktop app: drawing and keys, on top of `idazmahai_engine`. Checks, lists,
//! forms and messages belong to the engine; nothing here decides what is allowed.
//!
//! - [`shell`]: the window, which key goes where, and the frame around every screen.
//! - [`access`]: sign up, log in, reset, the recovery key.
//! - [`table`], [`details`], [`form`], [`column_settings`]: the parts of a module's screen.
//! - [`inputs`]: inputs for a form that several modules use: rows of text, a number with steps.
//! - [`stats`]: a module's Stats tab.
//! - [`app_settings`]: what affects the whole app.
//! - [`modules`]: where a module differs from the shared screen.
//! - [`keys`], [`palette`]: keys and commands. [`theme`], [`widgets`], [`assets`]: how it looks.

#![warn(missing_docs)]

pub mod access;
pub mod alerts;
pub mod app_settings;
pub mod assets;
pub mod column_settings;
pub mod details;
pub mod form;
pub mod inputs;
pub mod keys;
pub mod modules;
pub mod palette;
pub mod shell;
pub mod states;
pub mod stats;
pub mod table;
pub mod theme;
pub mod widgets;
pub mod window;
