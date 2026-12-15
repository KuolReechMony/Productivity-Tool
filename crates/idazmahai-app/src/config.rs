//! `config.toml` (`design/03-architecture.md` §7). Every key is optional; missing keys and a
//! missing file mean the defaults.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Deserialize;

/// The whole config file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// `[ui]`.
    pub ui: Ui,
    /// `[security]`.
    pub security: Security,
    /// `[data]`.
    pub data: Data,
}

/// `[ui]` settings.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Ui {
    /// Theme name (only `default-dark` in v0).
    pub theme: String,
    /// `auto`, `true` or `false`: Nerd Font glyphs (weather icons) or plain Unicode. `auto` uses
    /// them everywhere except the Linux text console (`TERM=linux`), which can't draw them.
    pub nerd_font: String,
    /// `relative`, `absolute` or `none`.
    pub line_numbers: String,
    /// Editor for long text; empty = `$VISUAL`, `$EDITOR`, `nvim`, `vi`.
    pub editor: String,
}

impl Default for Ui {
    fn default() -> Self {
        Self {
            theme: "default-dark".into(),
            nerd_font: "auto".into(),
            line_numbers: "relative".into(),
            editor: String::new(),
        }
    }
}

/// `[security]` settings.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Security {
    /// Lock after this much idle time (`15m`, `1h`, `0` = never).
    pub auto_lock_after: String,
    /// Keep the unlocked key in the OS keychain (not supported in v0; must stay `false`).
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

    /// Whether to draw Nerd Font glyphs; `term` is `$TERM`.
    pub fn nerd_font(&self, term: Option<&str>) -> bool {
        match self.ui.nerd_font.trim().to_ascii_lowercase().as_str() {
            "true" | "yes" | "on" => true,
            "false" | "no" | "off" => false,
            _ => term != Some("linux"),
        }
    }

    /// The editor command for long text.
    pub fn editor(&self) -> String {
        if !self.ui.editor.trim().is_empty() {
            return self.ui.editor.trim().to_string();
        }
        for var in ["VISUAL", "EDITOR"] {
            if let Ok(v) = std::env::var(var)
                && !v.trim().is_empty()
            {
                return v;
            }
        }
        if which("nvim") {
            "nvim".into()
        } else if cfg!(windows) {
            "notepad".into()
        } else {
            "vi".into()
        }
    }
}

fn which(cmd: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|paths| {
        std::env::split_paths(&paths).any(|d| d.join(cmd).is_file() || d.join(format!("{cmd}.exe")).is_file())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nerd_font_auto_is_off_only_on_the_linux_console() {
        let auto = Config::parse("").unwrap();
        assert!(auto.nerd_font(Some("xterm-256color")));
        assert!(auto.nerd_font(None));
        assert!(!auto.nerd_font(Some("linux")));
        assert!(!Config::parse("[ui]\nnerd_font = \"false\"").unwrap().nerd_font(Some("xterm")));
        assert!(Config::parse("[ui]\nnerd_font = \"true\"").unwrap().nerd_font(Some("linux")));
    }
}
