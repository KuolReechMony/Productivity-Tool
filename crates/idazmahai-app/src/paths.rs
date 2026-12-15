//! Where the app keeps its files (`design/02-db-schema.md` §1, `03-architecture.md` §7).

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

/// The app's name before v0.3 (spelled out so the rename script leaves it alone).
const LEGACY_NAME: &str = concat!("ter", "mos");

/// Resolved locations of the app's files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    /// Data folder: database, backups.
    pub data_dir: PathBuf,
    /// Config folder: `config.toml`.
    pub config_dir: PathBuf,
}

impl Paths {
    /// Platform defaults: `~/.local/share/idazmahai` + `~/.config/idazmahai` on Linux,
    /// `%APPDATA%\idazmahai\data` + `%APPDATA%\idazmahai\config` on Windows.
    pub fn platform() -> Result<Self> {
        let p = directories::ProjectDirs::from("", "", "idazmahai").context("no home directory found")?;
        Ok(Self { data_dir: p.data_dir().to_path_buf(), config_dir: p.config_dir().to_path_buf() })
    }

    /// Folders from before the app was renamed (v0.2 was called TermOS):
    /// `~/.local/share/termos` + `~/.config/termos` on Linux.
    pub fn legacy() -> Option<Self> {
        let p = directories::ProjectDirs::from("", "", LEGACY_NAME)?;
        Some(Self { data_dir: p.data_dir().to_path_buf(), config_dir: p.config_dir().to_path_buf() })
    }

    /// Moves the files of an install from before the rename into the new folders, once: only
    /// when the new folder does not exist yet and the old one does. The database (and its WAL
    /// files) is renamed to the new file name. Returns what was moved, for one line on stderr.
    pub fn adopt_legacy(&self, legacy: &Self) -> Result<Vec<String>> {
        let mut moved = vec![];
        for (old, new) in [(&legacy.data_dir, &self.data_dir), (&legacy.config_dir, &self.config_dir)] {
            if old == new || !old.is_dir() || new.exists() {
                continue;
            }
            if let Some(parent) = new.parent() {
                std::fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
            }
            std::fs::rename(old, new).with_context(|| format!("moving {} to {}", old.display(), new.display()))?;
            moved.push(format!("{} → {}", old.display(), new.display()));
        }
        self.adopt_legacy_db()?;
        Ok(moved)
    }

    /// Renames a database from before the rename (and its WAL files) in the data folder to the
    /// new file name, unless a new database is already there. Also used for `--data-dir`.
    pub fn adopt_legacy_db(&self) -> Result<()> {
        if self.db().exists() {
            return Ok(());
        }
        for ext in ["", "-wal", "-shm"] {
            let old = self.data_dir.join(format!("{LEGACY_NAME}.db{ext}"));
            if old.exists() {
                let new = self.data_dir.join(format!("idazmahai.db{ext}"));
                std::fs::rename(&old, &new).with_context(|| format!("renaming {}", old.display()))?;
            }
        }
        Ok(())
    }

    /// Resolves the data folder: `--data-dir` beats `IDAZMAHAI_DATA_DIR`, which beats
    /// `[data] dir` in the config, which beats the platform default.
    pub fn resolve(
        cli_data_dir: Option<&Path>,
        env_data_dir: Option<&Path>,
        config_data_dir: Option<&Path>,
    ) -> Result<Self> {
        let mut p = Self::platform()?;
        if let Some(d) = cli_data_dir.or(env_data_dir).or(config_data_dir) {
            p.data_dir = d.to_path_buf();
        }
        Ok(p)
    }

    /// The SQLite database.
    pub fn db(&self) -> PathBuf {
        self.data_dir.join("idazmahai.db")
    }
    /// `VACUUM INTO` snapshots.
    pub fn backups(&self) -> PathBuf {
        self.data_dir.join("backups")
    }
    /// The config file.
    pub fn config_file(&self) -> PathBuf {
        self.config_dir.join("config.toml")
    }

    /// Creates the data folder (mode `0700` on Unix, `03-architecture.md` §6).
    pub fn ensure_data_dir(&self) -> Result<()> {
        std::fs::create_dir_all(&self.data_dir).with_context(|| format!("creating {}", self.data_dir.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&self.data_dir, std::fs::Permissions::from_mode(0o700))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(root: &Path, name: &str) -> Paths {
        Paths { data_dir: root.join("share").join(name), config_dir: root.join("config").join(name) }
    }

    #[test]
    fn an_install_from_before_the_rename_is_moved_once() {
        let root = tempfile::tempdir().unwrap();
        let (old, new) = (at(root.path(), LEGACY_NAME), at(root.path(), "idazmahai"));
        std::fs::create_dir_all(&old.data_dir).unwrap();
        std::fs::create_dir_all(&old.config_dir).unwrap();
        std::fs::write(old.data_dir.join(format!("{LEGACY_NAME}.db")), "db").unwrap();
        std::fs::write(old.data_dir.join(format!("{LEGACY_NAME}.db-wal")), "wal").unwrap();
        std::fs::write(old.config_file(), "[ui]").unwrap();
        assert_eq!(new.adopt_legacy(&old).unwrap().len(), 2);
        assert_eq!(std::fs::read_to_string(new.db()).unwrap(), "db");
        assert!(new.data_dir.join("idazmahai.db-wal").exists());
        assert_eq!(std::fs::read_to_string(new.config_file()).unwrap(), "[ui]");
        assert!(!old.data_dir.exists());
        // An old folder appearing again later is left alone: the new one already exists.
        std::fs::create_dir_all(&old.data_dir).unwrap();
        assert!(new.adopt_legacy(&old).unwrap().is_empty());
        assert!(old.data_dir.exists());
    }

    #[test]
    fn a_new_database_is_never_replaced() {
        let root = tempfile::tempdir().unwrap();
        let p = at(root.path(), "custom");
        std::fs::create_dir_all(&p.data_dir).unwrap();
        std::fs::write(p.db(), "new").unwrap();
        std::fs::write(p.data_dir.join(format!("{LEGACY_NAME}.db")), "old").unwrap();
        p.adopt_legacy_db().unwrap();
        assert_eq!(std::fs::read_to_string(p.db()).unwrap(), "new");
    }
}
