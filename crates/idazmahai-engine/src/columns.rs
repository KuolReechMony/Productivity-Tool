//! Which columns each table shows: the user's choices, kept in the `[columns]` part of
//! `config.toml`. Only what differs from a column's own [`Show`] is written.
//!
//! ```toml
//! [columns."Tasks/Tasks"]
//! Estimate = false
//! Created = true
//! ```

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::{Context, Result};

use crate::screen::{Col, Show};

/// Column name → shown, for each table.
pub type Tables = BTreeMap<String, BTreeMap<String, bool>>;

/// The choices, and the file they are kept in.
#[derive(Debug, Clone, Default)]
pub struct Columns {
    tables: Tables,
    file: Option<PathBuf>,
}

impl Columns {
    /// Choices read from the config, saved to `file` when they change (`None`: only kept in
    /// memory).
    pub fn new(tables: Tables, file: Option<PathBuf>) -> Self {
        Self { tables, file }
    }

    /// Whether `table` shows `col`.
    pub fn shown(&self, table: &str, col: &Col) -> bool {
        let chosen = self.tables.get(table).and_then(|t| t.get(col.name)).copied();
        match col.show {
            Show::Always => true,
            Show::On => chosen.unwrap_or(true),
            Show::Off => chosen.unwrap_or(false),
        }
    }

    /// Shows or hides `col` in `table`, and saves the choice. A column that is always shown stays.
    pub fn set(&mut self, table: &str, col: &Col, on: bool) -> Result<()> {
        if col.show == Show::Always {
            return Ok(());
        }
        let default = col.show == Show::On;
        let t = self.tables.entry(table.to_string()).or_default();
        if on == default {
            t.remove(col.name);
        } else {
            t.insert(col.name.to_string(), on);
        }
        if t.is_empty() {
            self.tables.remove(table);
        }
        match &self.file {
            Some(f) => crate::config::edit(f, |doc| {
                doc.remove("columns");
                if self.tables.is_empty() {
                    return;
                }
                let mut all = toml_edit::Table::new();
                all.set_implicit(true);
                for (name, cols) in &self.tables {
                    all.insert(name, toml_edit::Item::Table(cols.iter().map(|(k, v)| (k.as_str(), *v)).collect()));
                }
                doc.insert("columns", toml_edit::Item::Table(all));
            })
            .context("could not save the columns"),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::screen::{W, always, off, on};

    #[test]
    fn choices_are_saved_beside_the_rest_of_the_config() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("sub").join("config.toml");
        let (title, tags, made) = (always("Title", W::Flex(9)), on("Tags", W::Fixed(9)), off("Created", W::Fixed(9)));
        let mut c = Columns::new(Tables::new(), Some(file.clone()));
        assert!(c.shown("T/T", &title) && c.shown("T/T", &tags) && !c.shown("T/T", &made));
        c.set("T/T", &title, false).unwrap();
        assert!(c.shown("T/T", &title), "always shown");
        assert!(!file.exists(), "nothing changed");
        c.set("T/T", &tags, false).unwrap();
        std::fs::write(&file, format!("# mine\n[data]\nbackups_keep = 3\n{}", std::fs::read_to_string(&file).unwrap()))
            .unwrap();
        c.set("T/T", &made, true).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.starts_with("# mine"), "comments stay: {text}");
        let read = Config::load(&file).unwrap();
        assert_eq!(read.data.backups_keep, 3);
        let again = Columns::new(read.columns, None);
        assert!(!again.shown("T/T", &tags) && again.shown("T/T", &made));
        assert!(again.shown("T/Other", &tags), "other tables keep theirs");
        c.set("T/T", &made, false).unwrap();
        c.set("T/T", &tags, true).unwrap();
        assert_eq!(Config::load(&file).unwrap().columns, Tables::new());
    }
}
