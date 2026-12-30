//! Everything Idazmahai does apart from showing it: no drawing, no key handling.
//! An interface owns a [`workspace::Workspace`], shows what is in it, and turns keys, clicks
//! and typing into calls on it.
//!
//! - [`workspace`]: the state behind the screens: login, the open list, search and sort, the
//!   open form, trash and undo, syncing.
//! - [`action`]: what the user can do, by name.
//! - [`screen`]: what a module's view provides; [`modules`]: the views themselves.
//! - [`form`] and [`picker`]: edit forms with a check per field, calendar and list pickers.
//! - [`limits`]: which dates a field may hold, and why not the others.
//! - [`columns`]: which columns each table shows.
//! - [`stats`], [`charts`] and [`icon`]: statistics, and what drawings and icons stand for.
//! - [`records`]: trash, restore, purge, archive and history for every record type.
//! - [`account`] and [`secret`]: setup, unlock, recovery, and handing out recovery secrets.
//! - [`feeds`]: soccer, F1, films and weather, and the background sync.
//! - [`data`]: a synchronous facade over the async store.
//! - [`remote`]: the server that the phone and the other computers share.
//! - [`hours`]: opening hours as a plain week.
//! - [`input`]: parsing typed dates, durations and periods.
//! - [`columns`] and [`options`]: what the user chose in each module's settings.
//! - [`find`]: every record by title.
//! - [`paths`], [`config`], [`clock`]: where data lives, `config.toml`, the system clock.
//! - [`maintenance`]: the database check (`doctor`) and backups; [`uninstall`]: removing the app.

#![warn(missing_docs)]

pub mod account;
pub mod action;
pub mod charts;
pub mod clock;
pub mod columns;
pub mod config;
pub mod data;
pub mod feeds;
pub mod find;
pub mod form;
pub mod hours;
pub mod icon;
pub mod input;
pub mod limits;
pub mod maintenance;
pub mod modules;
pub mod options;
pub mod paths;
pub mod picker;
pub mod records;
pub mod remote;
pub mod screen;
pub mod secret;
pub mod stats;
pub mod uninstall;
pub mod workspace;
