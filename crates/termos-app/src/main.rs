//! `termos` — the binary. See `termos --help`.

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use termos_app::clock::SystemClock;
use termos_app::config::Config;
use termos_app::data::Db;
use termos_app::paths::Paths;
use termos_app::tui::app::{App, LineNumbers};
use termos_app::{cli, tui};
use termos_core::Clock;
use termos_vault::Vault;

const HELP: &str = "\
termos — a keyboard-driven terminal productivity app

USAGE:
    termos [--data-dir DIR] [COMMAND]

COMMANDS:
    (none)      open the app (first run creates your account)
    doctor      show where files live and check the database
    backup      write a snapshot of the database to <data dir>/backups

OPTIONS:
    --data-dir DIR   use DIR for the database (also: TERMOS_DATA_DIR, or [data] dir in config.toml)
    -h, --help       show this help
    -V, --version    show the version

Inside the app press ? for keys, :q to quit.";

enum Cmd {
    Run,
    Doctor,
    Backup,
}

fn main() {
    if let Err(e) = real_main() {
        eprintln!("termos: {e:#}");
        std::process::exit(1);
    }
}

fn real_main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let mut data_dir: Option<PathBuf> = None;
    let mut cmd = Cmd::Run;
    while let Some(a) = args.next() {
        match a.as_str() {
            "-h" | "--help" | "help" => {
                println!("{HELP}");
                return Ok(());
            }
            "-V" | "--version" => {
                println!("termos {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "--data-dir" => data_dir = Some(args.next().context("--data-dir needs a folder")?.into()),
            s if s.starts_with("--data-dir=") => data_dir = Some(s["--data-dir=".len()..].into()),
            "doctor" => cmd = Cmd::Doctor,
            "backup" => cmd = Cmd::Backup,
            other => bail!("unknown argument `{other}` (see termos --help)"),
        }
    }

    let platform = Paths::platform()?;
    let config = Config::load(&platform.config_file())?;
    let env_dir = std::env::var_os("TERMOS_DATA_DIR").filter(|v| !v.is_empty()).map(PathBuf::from);
    let paths = Paths::resolve(data_dir.as_deref(), env_dir.as_deref(), config.data_dir().as_deref())?;
    let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());

    match cmd {
        Cmd::Doctor => {
            print!("{}", cli::doctor(&paths, &config, clock)?);
            Ok(())
        }
        Cmd::Backup => {
            let p = cli::backup(&paths, &config, clock)?;
            println!("backup written: {}", p.display());
            Ok(())
        }
        Cmd::Run => {
            paths.ensure_data_dir()?;
            let db = Db::open(&paths.db(), clock).with_context(|| format!("opening {}", paths.db().display()))?;
            let ln = match config.ui.line_numbers.as_str() {
                "absolute" | "number" => LineNumbers::Absolute,
                "off" | "none" => LineNumbers::Off,
                _ => LineNumbers::Relative,
            };
            let mut app = App::new(db, Vault::new(), ln)?;
            app.set_background_sync(true);
            tui::run(app, &config.editor(), config.auto_lock())
        }
    }
}
