//! The server the desktop app and the phone share. It runs on a computer that is always on,
//! listens on that computer only, and is reached from outside through a tunnel (Cloudflare
//! Tunnel) that adds HTTPS.
//!
//! The desktop sends it what is due, the calendar, the film list and the providers' keys. The
//! server fetches the feeds once for everyone, puts together what the phone shows, and sends
//! alerts to the phone, the desktop and its own screen. How to set it up is in `docs/SERVER.md`.
//!
//! - [`app`]: what it knows and does.
//! - [`saved`]: what it keeps besides the feeds' database.
//! - [`cache`]: answers of the providers, so that nobody asks twice.
//! - [`push`]: waking the phone through Firebase.
//! - [`web`]: the requests it answers.

pub mod app;
pub mod cache;
pub mod push;
pub mod saved;
pub mod web;
