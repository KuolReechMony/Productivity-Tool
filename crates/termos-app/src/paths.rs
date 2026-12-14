//! Where the app keeps its files (`design/02-db-schema.md` §1, `03-architecture.md` §7).

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

/// Resolved locations of the app's files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    /// Data folder: database, backups.
    pub data_dir: PathBuf,
    /// Config folder: `config.toml`.
    pub config_dir: PathBuf,
}

impl Paths {
    /// Platform defaults: `~/.local/share/termos` + `~/.config/termos` on Linux,
    /// `%APPDATA%\termos\data` + `%APPDATA%\termos\config` on Windows.
    pub fn platform() -> Result<Self> {
        let p = directories::ProjectDirs::from("", "", "termos").context("no home directory found")?;
        Ok(Self { data_dir: p.data_dir().to_path_buf(), config_dir: p.config_dir().to_path_buf() })
    }

    /// Resolves the data folder: `--data-dir` beats `TERMOS_DATA_DIR`, which beats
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
        self.data_dir.join("termos.db")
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
