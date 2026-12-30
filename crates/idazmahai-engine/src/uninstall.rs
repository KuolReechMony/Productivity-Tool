//! Removing the app (`idazmahai uninstall`), with a choice to keep or delete the settings and the
//! data, each on its own.
//!
//! Only files that the app makes are deleted, and a folder only once it is empty: `[data] dir` can
//! name a folder that holds other things too.

use std::io::{BufRead, ErrorKind, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use sqlx::ConnectOptions;
use sqlx::sqlite::{SqliteConnectOptions, SqliteLockingMode};

use crate::paths::Paths;

/// The files that `install.sh` puts in place. None on Windows, where the app runs from the folder
/// it was unpacked in and `uninstall.cmd` removes it: a running program can't delete itself there.
pub fn installed() -> Vec<PathBuf> {
    let Some(d) = directories::BaseDirs::new().filter(|_| cfg!(not(windows))) else { return vec![] };
    vec![
        d.data_dir().join("applications/idazmahai.desktop"),
        d.data_dir().join("icons/hicolor/scalable/apps/idazmahai.svg"),
        d.home_dir().join(".local/bin/idazmahai"),
    ]
}

/// Asks what to keep, then removes the rest and the files in `program`. `false` if the user
/// changed their mind, and then nothing was removed.
pub fn run(paths: &Paths, program: &[PathBuf], input: &mut dyn BufRead, out: &mut dyn Write) -> Result<bool> {
    if in_use(&paths.db())? {
        bail!("Idazmahai is open. Close it, then uninstall again. Nothing was removed.");
    }
    writeln!(out, "This removes Idazmahai from this computer. Close the app first if it is open.")?;
    writeln!(out, "You choose what happens to your settings and your data. Enter keeps them.\n")?;
    let settings = paths.config_dir.exists();
    let data = paths.data_dir.exists();
    let Some(drop_settings) = ask_delete(settings, "Settings", &paths.config_dir, input, out)? else {
        return cancelled(out);
    };
    let Some(drop_data) = ask_delete(data, "Data, with its backups", &paths.data_dir, input, out)? else {
        return cancelled(out);
    };

    writeln!(out)?;
    for (there, delete, what, dir) in [
        (settings, drop_settings, "settings", &paths.config_dir),
        (data, drop_data, "data and backups", &paths.data_dir),
    ] {
        if there {
            writeln!(out, "  {} {what}: {}", if delete { "DELETE" } else { "keep  " }, dir.display())?;
        }
    }
    let question = if drop_settings || drop_data {
        "Uninstall? What is deleted can't be brought back. [y/N] "
    } else {
        "Uninstall? [y/N] "
    };
    if !matches!(ask(question, input, out)?.as_deref(), Some("y" | "yes")) {
        return cancelled(out);
    }

    // The program goes last, so that this can be run again if something can't be deleted.
    if drop_settings {
        remove_from(&paths.config_dir, |n| matches!(n, "config.toml" | "config.toml.new"), out)?;
    }
    if drop_data {
        remove_data(paths, out)?;
    }
    if cfg!(windows) && (drop_settings || drop_data) {
        // Both default folders are in %APPDATA%\idazmahai. It stays if anything is left in it.
        if let Some(both) = Paths::platform()?.config_dir.parent() {
            let _ = std::fs::remove_dir(both);
        }
    }
    for f in program {
        remove_file(f)?;
    }
    writeln!(out, "\nIdazmahai is uninstalled.")?;
    if data && !drop_data {
        writeln!(out, "Your data is still in {}", paths.data_dir.display())?;
        if paths.data_dir != Paths::platform()?.data_dir {
            writeln!(out, "That isn't the usual folder: to use it again, start the app with --data-dir.")?;
        }
    }
    Ok(true)
}

fn cancelled(out: &mut dyn Write) -> Result<bool> {
    writeln!(out, "\nCancelled. Nothing was removed.")?;
    Ok(false)
}

/// The answer in lower case; `None` at the end of the input.
fn ask(question: &str, input: &mut dyn BufRead, out: &mut dyn Write) -> Result<Option<String>> {
    write!(out, "{question}")?;
    out.flush()?;
    let mut line = String::new();
    Ok((input.read_line(&mut line)? > 0).then(|| line.trim().to_lowercase()))
}

/// Whether to delete `dir`; `None` at the end of the input. Doesn't ask if it isn't there.
fn ask_delete(
    there: bool,
    what: &str,
    dir: &Path,
    input: &mut dyn BufRead,
    out: &mut dyn Write,
) -> Result<Option<bool>> {
    if !there {
        return Ok(Some(false));
    }
    writeln!(out, "{what}: {}", dir.display())?;
    loop {
        match ask("  Keep or delete? [K/d] ", input, out)?.as_deref() {
            None => return Ok(None),
            Some("" | "k" | "keep") => return Ok(Some(false)),
            Some("d" | "delete") => return Ok(Some(true)),
            Some(_) => writeln!(out, "  Type k to keep or d to delete.")?,
        }
    }
}

/// Whether another program, so the app, has the database open. A database that can't be read
/// isn't in the way of uninstalling.
fn in_use(db: &Path) -> Result<bool> {
    if !db.exists() {
        return Ok(false);
    }
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let tried = rt.block_on(async {
        // Whoever has the database open holds a shared lock on it, so an exclusive one fails.
        let mut c = SqliteConnectOptions::new()
            .filename(db)
            .locking_mode(SqliteLockingMode::Exclusive)
            // An app that was just closed lets go of it a moment later.
            .busy_timeout(std::time::Duration::from_secs(1))
            .connect()
            .await?;
        sqlx::query("SELECT count(*) FROM sqlite_schema").execute(&mut c).await?;
        sqlx::Connection::close(c).await
    });
    // The low byte of SQLite's code is the kind of error; 5 is SQLITE_BUSY.
    let code = |e: sqlx::Error| e.as_database_error()?.code()?.parse::<i32>().ok();
    Ok(tried.err().and_then(code).is_some_and(|c| c & 0xff == 5))
}

fn remove_data(paths: &Paths, out: &mut dyn Write) -> Result<()> {
    let dir = &paths.data_dir;
    let hash = |n: &str| n.len() == 16 && n.bytes().all(|b| b.is_ascii_hexdigit());
    remove_from(&dir.join("images"), |n| hash(n.strip_suffix(".part").unwrap_or(n)), out)?;
    remove_from(&dir.join("feeds-check"), |n| n.ends_with(".json"), out)?;
    remove_from(&paths.backups(), |n| n.starts_with("idazmahai-") && n.ends_with(".db"), out)?;
    let database = ["idazmahai.db", "idazmahai.db-wal", "idazmahai.db-shm", "idazmahai.db-journal"];
    remove_from(dir, |n| database.contains(&n), out)
}

/// Deletes the files in `dir` that are `ours`, and `dir` if that empties it.
fn remove_from(dir: &Path, ours: impl Fn(&str) -> bool, out: &mut dyn Write) -> Result<()> {
    let entries = match std::fs::read_dir(dir) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        r => r.with_context(|| format!("reading {}", dir.display()))?,
    };
    let mut left = 0;
    for e in entries {
        let e = e.with_context(|| format!("reading {}", dir.display()))?;
        if !e.file_type()?.is_dir() && e.file_name().to_str().is_some_and(&ours) {
            remove_file(&e.path())?;
        } else {
            left += 1;
        }
    }
    if left > 0 {
        writeln!(out, "Left {}: it holds {left} other file(s) or folder(s).", dir.display())?;
        return Ok(());
    }
    std::fs::remove_dir(dir).with_context(|| format!("deleting {}", dir.display()))
}

fn remove_file(f: &Path) -> Result<()> {
    match std::fs::remove_file(f) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        r => r.with_context(|| format!("deleting {}", f.display())),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use idazmahai_core::time::FakeClock;

    use super::*;
    use crate::data::Db;

    struct Home {
        _dir: tempfile::TempDir,
        paths: Paths,
        program: PathBuf,
    }

    fn open(paths: &Paths) -> Db {
        Db::open(&paths.db(), Arc::new(FakeClock::at("2026-12-14T10:00:00", "UTC"))).unwrap()
    }

    /// An installed app with settings, a database, a backup and a picture.
    fn home() -> Home {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths { data_dir: dir.path().join("data"), config_dir: dir.path().join("config") };
        let program = dir.path().join("idazmahai");
        std::fs::create_dir_all(paths.backups()).unwrap();
        std::fs::create_dir_all(paths.data_dir.join("images")).unwrap();
        std::fs::create_dir_all(&paths.config_dir).unwrap();
        open(&paths).close();
        for f in [
            paths.config_file(),
            paths.backups().join("idazmahai-2026-12-14_100000.db"),
            paths.data_dir.join("images/00ff00ff00ff00ff"),
            program.clone(),
        ] {
            std::fs::write(f, "x").unwrap();
        }
        Home { _dir: dir, paths, program }
    }

    impl Home {
        fn answer(&self, answers: &str) -> (Result<bool>, String) {
            let mut out = vec![];
            let done = run(&self.paths, std::slice::from_ref(&self.program), &mut answers.as_bytes(), &mut out);
            (done, String::from_utf8(out).unwrap())
        }

        /// Whether the settings, the database and the program are there.
        fn there(&self) -> [bool; 3] {
            [self.paths.config_file().exists(), self.paths.db().exists(), self.program.exists()]
        }
    }

    #[test]
    fn settings_and_data_are_each_kept_or_deleted() {
        for (answers, settings, data) in [
            ("k\nk\ny\n", true, true),
            ("\n\nyes\n", true, true),
            ("d\nk\ny\n", false, true),
            ("K\nDelete\nY\n", true, false),
            ("what\nd\nd\ny\n", false, false),
        ] {
            let h = home();
            let (done, out) = h.answer(answers);
            assert!(done.unwrap(), "{answers:?}: {out}");
            assert_eq!(h.there(), [settings, data, false], "{answers:?}: {out}");
            assert_eq!((h.paths.config_dir.exists(), h.paths.data_dir.exists()), (settings, data), "{out}");
            assert_eq!(h.paths.backups().exists(), data, "backups go with the data");
        }
    }

    #[test]
    fn nothing_goes_without_a_yes() {
        for answers in ["", "d\n", "d\nd\n", "d\nd\n\n", "d\nd\nn\n"] {
            let h = home();
            let (done, out) = h.answer(answers);
            assert!(!done.unwrap() && out.contains("Nothing was removed"), "{answers:?}: {out}");
            assert_eq!(h.there(), [true; 3], "{answers:?}");
        }
    }

    #[test]
    fn files_the_app_did_not_make_stay() {
        let h = home();
        let mine = ["thesis.txt", "images/holiday.jpg", "backups/other.db"].map(|f| h.paths.data_dir.join(f));
        for f in &mine {
            std::fs::write(f, "mine").unwrap();
        }
        let (done, out) = h.answer("d\nd\ny\n");
        assert!(done.unwrap() && out.contains("Left "), "{out}");
        assert_eq!(h.there(), [false; 3]);
        assert!(mine.iter().all(|f| f.exists()));
        assert!(!h.paths.data_dir.join("images/00ff00ff00ff00ff").exists());
    }

    #[test]
    fn an_open_app_stops_it_and_a_damaged_database_does_not() {
        let h = home();
        let db = open(&h.paths);
        let (done, _) = h.answer("d\nd\ny\n");
        assert!(done.unwrap_err().to_string().contains("Close it"));
        assert_eq!(h.there(), [true; 3]);
        db.close();
        std::fs::write(h.paths.db(), "not a database, but long enough to look at".repeat(50)).unwrap();
        assert!(h.answer("d\nd\ny\n").0.unwrap());
        assert_eq!(h.there(), [false; 3]);
    }

    #[test]
    fn what_is_not_there_is_not_asked_about() {
        let h = home();
        std::fs::remove_dir_all(&h.paths.config_dir).unwrap();
        std::fs::remove_dir_all(&h.paths.data_dir).unwrap();
        let (done, out) = h.answer("y\n");
        assert!(done.unwrap() && !out.contains("Keep or delete"), "{out}");
        assert!(!h.program.exists());
    }
}
