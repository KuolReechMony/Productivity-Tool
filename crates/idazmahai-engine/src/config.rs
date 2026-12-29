//! `config.toml`. Every key is optional; missing keys and a
//! missing file mean the defaults.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Deserialize;
use serde::de::IgnoredAny;

/// The whole config file.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// `[ui]` held the old terminal app's settings: accepted, so its files still load, and ignored.
    #[serde(rename = "ui")]
    _ui: IgnoredAny,
    /// `[security]`.
    pub security: Security,
    /// `[data]`.
    pub data: Data,
}

/// `[security]` settings.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Security {
    /// Lock after this much idle time (`15m`, `1h`, `0` = never).
    pub auto_lock_after: String,
    /// Keep the unlocked key in the OS keychain (not supported; must stay `false`).
    pub use_keychain: bool,
}

impl Default for Security {
    fn default() -> Self {
        Self { auto_lock_after: "15m".into(), use_keychain: false }
    }
}

/// `[data]` settings.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Data {
    /// Data folder; empty = the platform default.
    pub dir: String,
    /// Backups to keep.
    pub backups_keep: u32,
}

impl Default for Data {
    fn default() -> Self {
        Self { dir: String::new(), backups_keep: 14 }
    }
}

impl Config {
    /// Reads `path`; a missing file gives the defaults.
    pub fn load(path: &Path) -> Result<Self> {
        match std::fs::read_to_string(path) {
            Ok(s) => Self::parse(&s).with_context(|| format!("reading {}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
        }
    }

    /// Parses config text.
    pub fn parse(s: &str) -> Result<Self> {
        Ok(toml::from_str(s)?)
    }

    /// `[data] dir`, if set.
    pub fn data_dir(&self) -> Option<PathBuf> {
        (!self.data.dir.trim().is_empty()).then(|| PathBuf::from(self.data.dir.trim()))
    }

    /// The auto-lock delay, or None for "never".
    pub fn auto_lock(&self) -> Option<std::time::Duration> {
        let s = self.security.auto_lock_after.trim();
        if s.is_empty() || s == "0" {
            return None;
        }
        crate::input::parse_span(s).ok().and_then(|span| {
            let secs = span.total(jiff::Unit::Second).ok()?;
            (secs > 0.0).then(|| std::time::Duration::from_secs_f64(secs))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_keys_mean_the_defaults() {
        let c = Config::parse("").unwrap();
        assert_eq!((c.auto_lock(), c.data_dir()), (Some(std::time::Duration::from_secs(900)), None));
        let c = Config::parse("[security]\nauto_lock_after = \"0\"\n[data]\ndir = \"/x\"\nbackups_keep = 3").unwrap();
        assert_eq!((c.auto_lock(), c.data_dir(), c.data.backups_keep), (None, Some("/x".into()), 3));
        assert!(Config::parse("[data]\nbackup_keep = 3").is_err(), "a misspelt key is reported");
    }

    #[test]
    fn a_config_from_the_terminal_app_still_loads() {
        let c = Config::parse("[ui]\nline_numbers = \"off\"\nnerd_font = \"true\"\n[data]\nbackups_keep = 3").unwrap();
        assert_eq!(c.data.backups_keep, 3);
    }
}
