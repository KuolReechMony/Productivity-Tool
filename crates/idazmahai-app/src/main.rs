//! `idazmahai` — the binary. See `idazmahai --help`.

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use idazmahai_app::tui;
use idazmahai_app::tui::app::{App, LineNumbers};
use idazmahai_core::Clock;
use idazmahai_engine::clock::SystemClock;
use idazmahai_engine::config::Config;
use idazmahai_engine::data::Db;
use idazmahai_engine::maintenance;
use idazmahai_engine::paths::Paths;
use idazmahai_vault::Vault;

const HELP: &str = "\
idazmahai — a keyboard-driven terminal productivity app

USAGE:
    idazmahai [--data-dir DIR] [COMMAND]

COMMANDS:
    (none)      open the app (first run creates your account)
    doctor      show where files live and check the database
    backup      write a snapshot of the database to <data dir>/backups

OPTIONS:
    --data-dir DIR   use DIR for the database (also: IDAZMAHAI_DATA_DIR, or [data] dir in config.toml)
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
        eprintln!("idazmahai: {e:#}");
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
                println!("idazmahai {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "--data-dir" => data_dir = Some(args.next().context("--data-dir needs a folder")?.into()),
            s if s.starts_with("--data-dir=") => data_dir = Some(s["--data-dir=".len()..].into()),
            "doctor" => cmd = Cmd::Doctor,
            "backup" => cmd = Cmd::Backup,
            other => bail!("unknown argument `{other}` (see idazmahai --help)"),
        }
    }

    let platform = Paths::platform()?;
    let config = Config::load(&platform.config_file())?;
    let env_dir = std::env::var_os("IDAZMAHAI_DATA_DIR").filter(|v| !v.is_empty()).map(PathBuf::from);
    let paths = Paths::resolve(data_dir.as_deref(), env_dir.as_deref(), config.data_dir().as_deref())?;
    let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());

    match cmd {
        Cmd::Doctor => {
            print!("{}", maintenance::doctor(&paths, &config, clock)?);
            Ok(())
        }
        Cmd::Backup => {
            let p = maintenance::backup(&paths, &config, clock)?;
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
            app.set_nerd_font(config.nerd_font(std::env::var("TERM").ok().as_deref()));
            tui::run(app, &config.editor(), config.auto_lock())
        }
    }
}
