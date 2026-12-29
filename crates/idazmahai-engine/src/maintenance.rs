//! Looking after the database: a health report (`doctor`) and snapshots (`backup`).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result};
use idazmahai_core::Clock;

use crate::config::Config;
use crate::data::Db;
use crate::paths::Paths;

/// `idazmahai doctor`: where things live, whether the database is healthy, and what's in it.
/// Returns the report text; the database is opened (and migrated) if it exists.
pub fn doctor(paths: &Paths, config: &Config, clock: Arc<dyn Clock>) -> Result<String> {
    let mut out = String::new();
    let line = |out: &mut String, k: &str, v: String| out.push_str(&format!("{k:<14} {v}\n"));
    line(&mut out, "version", env!("CARGO_PKG_VERSION").to_string());
    line(&mut out, "config file", describe(&paths.config_file()));
    line(&mut out, "data dir", describe(&paths.data_dir));
    line(&mut out, "database", describe(&paths.db()));
    line(&mut out, "backups", format!("{} (keep {})", describe(&paths.backups()), config.data.backups_keep));
    line(&mut out, "editor", config.editor());
    line(&mut out, "auto-lock", config.security.auto_lock_after.clone());
    line(&mut out, "time zone", clock.tz().iana_name().unwrap_or("fixed offset").to_string());
    if !paths.db().exists() {
        out.push_str("\nNo database yet: run `idazmahai` to create your account.\n");
        return Ok(out);
    }
    let db = Db::open(&paths.db(), clock)?;
    let (integrity, fk, migrations, stats) = db.block_on(async {
        let mut c = db.store().read().await?;
        let integrity: String = sqlx::query_scalar("PRAGMA integrity_check").fetch_one(&mut *c).await?;
        let fk: Vec<(String,)> =
            sqlx::query_as("SELECT \"table\" FROM pragma_foreign_key_check").fetch_all(&mut *c).await?;
        let migrations: i64 =
            sqlx::query_scalar("SELECT count(*) FROM _sqlx_migrations WHERE success = 1").fetch_one(&mut *c).await?;
        let stats = idazmahai_store::queries::stats(&mut c).await?;
        anyhow::Ok((integrity, fk, migrations, stats))
    })?;
    out.push('\n');
    line(&mut out, "integrity", integrity);
    line(&mut out, "foreign keys", if fk.is_empty() { "ok".into() } else { format!("{} violation(s)", fk.len()) });
    line(&mut out, "migrations", format!("{migrations} applied"));
    line(&mut out, "records", stats.iter().map(|(k, n)| format!("{k} {n}")).collect::<Vec<_>>().join(", "));
    Ok(out)
}

fn describe(p: &Path) -> String {
    let state = if p.exists() { "" } else { "  (missing)" };
    format!("{}{state}", p.display())
}

/// `idazmahai backup`: a consistent copy of the database via `VACUUM INTO`, named by date and time,
/// then removes the oldest backups beyond `data.backups_keep`. Returns the new file's path.
pub fn backup(paths: &Paths, config: &Config, clock: Arc<dyn Clock>) -> Result<PathBuf> {
    anyhow::ensure!(paths.db().exists(), "no database at {}", paths.db().display());
    let dir = paths.backups();
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    let stamp = clock.now().to_zoned(clock.tz()).strftime("%Y-%m-%d_%H%M%S").to_string();
    let target = dir.join(format!("idazmahai-{stamp}.db"));
    anyhow::ensure!(!target.exists(), "{} already exists", target.display());
    let db = Db::open(&paths.db(), clock)?;
    let t = target.to_string_lossy().to_string();
    db.block_on(async {
        let mut c = db.store().read().await?;
        sqlx::query("VACUUM INTO ?").bind(&t).execute(&mut *c).await?;
        anyhow::Ok(())
    })?;
    prune(&dir, config.data.backups_keep as usize)?;
    Ok(target)
}

/// Keeps the newest `keep` `idazmahai-*.db` files in `dir` (names sort by time).
fn prune(dir: &Path, keep: usize) -> Result<()> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("idazmahai-") && n.ends_with(".db"))
        })
        .collect();
    files.sort();
    let excess = files.len().saturating_sub(keep.max(1));
    for f in &files[..excess] {
        std::fs::remove_file(f).with_context(|| format!("removing old backup {}", f.display()))?;
    }
    Ok(())
}
