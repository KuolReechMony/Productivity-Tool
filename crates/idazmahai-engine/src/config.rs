//! `config.toml`. Every key is optional; missing keys and a
//! missing file mean the defaults.

use std::collections::BTreeMap;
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
    /// `[app]`: how the desktop app looks.
    pub app: App,
    /// Keys the user chose, by the name of the action.
    pub keys: BTreeMap<String, String>,
    /// Columns switched on or off, per table (see [`crate::columns`]).
    pub columns: crate::columns::Tables,
    /// The other choices of each module's settings (see [`crate::options`]).
    pub options: crate::options::Values,
}

/// `[app]` settings. The interface says which words it knows; it ignores any other.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct App {
    /// Colours.
    pub theme: String,
    /// Height of a table's rows.
    pub row_height: String,
    /// Size of the text.
    pub text_size: String,
    /// Numbers beside a table's rows.
    pub row_numbers: String,
    /// How dates are written.
    pub dates: String,
    /// Modules left out of the rail, by name.
    pub hidden: Vec<String>,
}

/// `[security]` settings.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Security {
    /// Lock after this much idle time (`15m`, `1h`, `0` = never).
    pub auto_lock_after: String,
    /// Lock when the computer has been asleep.
    pub lock_after_sleep: bool,
    /// Keep the unlocked key in the OS keychain (not supported; must stay `false`).
    pub use_keychain: bool,
}

impl Default for Security {
    fn default() -> Self {
        Self { auto_lock_after: "15m".into(), lock_after_sleep: true, use_keychain: false }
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

/// What is wrong with `text` as the time without input after which the app locks.
pub fn check_lock_after(text: &str) -> Result<(), String> {
    let secs = crate::input::parse_span(text.trim())
        .map_err(|e| e.to_string())
        .and_then(|s| s.total(jiff::Unit::Second).map_err(|e| e.to_string()))?;
    match secs {
        s if s < 60. => Err("must be at least 1m".into()),
        s if s > 86400. => Err("must be at most 24h".into()),
        _ => Ok(()),
    }
}

/// What is wrong with `text` as the number of backups to keep.
pub fn check_backups_keep(text: &str) -> Result<u32, String> {
    match text.trim().parse() {
        Ok(n @ 1..=999) => Ok(n),
        _ => Err("must be a whole number from 1 to 999".into()),
    }
}

/// Changes the config file at `path`, keeping its comments and everything `change` leaves alone.
/// The file is replaced in one step, so a crash can't leave half of it.
pub fn edit(path: &Path, change: impl FnOnce(&mut toml_edit::DocumentMut)) -> Result<()> {
    let old = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    };
    let mut doc: toml_edit::DocumentMut = old.parse().with_context(|| format!("reading {}", path.display()))?;
    change(&mut doc);
    let new = doc.to_string();
    if new == old {
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    let tmp = path.with_extension("toml.new");
    std::fs::write(&tmp, new).with_context(|| format!("writing {}", tmp.display()))?;
    std::fs::rename(&tmp, path).with_context(|| format!("writing {}", path.display()))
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
        assert!(check_lock_after("15m").is_ok() && check_lock_after("1h").is_ok());
        assert!(check_lock_after("10s").is_err() && check_lock_after("2d").is_err() && check_lock_after("x").is_err());
        assert!(check_backups_keep("14") == Ok(14) && check_backups_keep("0").is_err());
        assert!(Config::parse("[data]\nbackup_keep = 3").is_err(), "a misspelt key is reported");
    }

    #[test]
    fn a_config_from_the_terminal_app_still_loads() {
        let c = Config::parse("[ui]\nline_numbers = \"off\"\nnerd_font = \"true\"\n[data]\nbackups_keep = 3").unwrap();
        assert_eq!(c.data.backups_keep, 3);
    }
}
