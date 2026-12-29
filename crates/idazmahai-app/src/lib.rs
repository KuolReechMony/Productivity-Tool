//! The `idazmahai` terminal app: drawing and keys on top of [`idazmahai_engine`], which holds
//! everything else.
//!
//! - [`tui`]: the terminal UI (key handling + rendering).
//! - [`secure`]: the clipboard and the system's Save dialog.

#![warn(missing_docs)]

pub mod secure;
pub mod tui;
