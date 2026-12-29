//! `idazmahai` — the desktop app. See `idazmahai --help`.

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use gpui_kit::prelude::*;
use gpui_kit::{Bounds, TitlebarOptions, WindowBounds, WindowOptions, px, size};
use idazmahai_app::{app_settings::AppSettings, assets, shell::Shell, theme};
use idazmahai_core::Clock;
use idazmahai_engine::clock::SystemClock;
use idazmahai_engine::columns::Columns;
use idazmahai_engine::config::Config;
use idazmahai_engine::data::Db;
use idazmahai_engine::maintenance;
use idazmahai_engine::options::Options;
use idazmahai_engine::paths::Paths;
use idazmahai_engine::workspace::Workspace;
use idazmahai_vault::Vault;

const HELP: &str = "\
idazmahai — a keyboard-first productivity app

USAGE:
    idazmahai [--data-dir DIR] [COMMAND]

COMMANDS:
    (none)      open the app (the first run creates your account)
    doctor      show where files live and check the database
    backup      write a snapshot of the database to <data dir>/backups

OPTIONS:
    --data-dir DIR   use DIR for the database (also: IDAZMAHAI_DATA_DIR, or [data] dir in config.toml)
    -h, --help       show this help
    -V, --version    show the version

Inside the app press ? for the keys.";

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
        Cmd::Doctor => print!("{}", maintenance::doctor(&paths, &config, clock)?),
        Cmd::Backup => println!("backup written: {}", maintenance::backup(&paths, &config, clock)?.display()),
        Cmd::Run => {
            paths.ensure_data_dir()?;
            let db = Db::open(&paths.db(), clock).with_context(|| format!("opening {}", paths.db().display()))?;
            let mut ws = Workspace::new(db, Vault::new())?;
            ws.set_background_sync(true);
            ws.columns = Columns::new(config.columns.clone(), Some(paths.config_file()));
            ws.options = Options::new(config.options.clone(), Some(paths.config_file()));
            open(ws, config, paths);
        }
    }
    Ok(())
}

/// Opens the window and runs until it is closed.
fn open(ws: Workspace, config: Config, paths: Paths) {
    gpui_kit::application().with_assets(assets::Assets).run(move |cx| {
        gpui_kit::init(cx);
        if let Err(e) = assets::load_fonts(cx) {
            eprintln!("idazmahai: could not load the fonts: {e:#}");
        }
        let app = AppSettings::new(config, Some(paths));
        theme::apply(cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(1440.), px(900.)), cx))),
            window_min_size: Some(size(px(960.), px(600.))),
            titlebar: Some(TitlebarOptions { title: Some("Idazmahai".into()), ..Default::default() }),
            app_id: Some("idazmahai".into()),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, move |window, cx| {
            cx.new(|cx| {
                let mut s = Shell::new(ws, app.auto_lock(), window, cx);
                s.app = app;
                s
            })
        })
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
