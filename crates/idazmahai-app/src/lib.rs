//! The `idazmahai` application: everything between the domain/store crates and the terminal.
//!
//! - [`paths`] and [`config`]: where data lives and the user's `config.toml`.
//! - [`clock`]: the real [`idazmahai_core::Clock`] (system time, system time zone).
//! - [`input`]: parsing what the user types on the command line (dates, durations).
//! - [`account`]: first-run setup, unlock and lock, always saving the account record (P-01).
//! - [`data`]: a synchronous facade over the async store for the UI.
//! - [`tui`]: the terminal UI (state machine + rendering).
//! - [`secure`]: copying or saving recovery secrets.
//! - [`cli`]: the `doctor` and `backup` subcommands.

#![warn(missing_docs)]

pub mod account;
pub mod cli;
pub mod clock;
pub mod config;
pub mod data;
pub mod feeds;
pub mod input;
pub mod paths;
pub mod secure;
pub mod tui;
