//! `idazmahai-server`: see `docs/SERVER.md`.

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use idazmahai_engine::clock::SystemClock;
use idazmahai_engine::feeds::http::Ureq;
use idazmahai_engine::remote::Alert;
use idazmahai_server::app::App;
use idazmahai_server::{push, saved, web};
use idazmahai_vault::KdfParams;
use secrecy::{ExposeSecret, SecretString};

const HELP: &str = "\
The server that the Idazmahai desktop app and the phone share.

Usage: idazmahai-server [COMMAND] [OPTIONS]

Commands:
  (none)          run the server
  set-password    set the password for logging in; logs every device out
  devices         list the devices that are logged in

Options:
  --data DIR      the server's folder (default: in your data folder)
  --listen ADDR   where to listen (default: 127.0.0.1:8787, only this computer)
  --quiet         don't show alerts on this computer
  --version, --help";

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let (mut command, mut data, mut listen, mut quiet) = (None, None, "127.0.0.1:8787".to_string(), false);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--data" => data = Some(PathBuf::from(args.next().context("--data needs a folder")?)),
            "--listen" => listen = args.next().context("--listen needs an address")?,
            "--quiet" => quiet = true,
            "--help" | "-h" => {
                println!("{HELP}");
                return Ok(());
            }
            "--version" | "-V" => {
                println!("idazmahai-server {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "set-password" | "devices" if command.is_none() => command = Some(a),
            _ => bail!("unknown argument {a}\n\n{HELP}"),
        }
    }
    let dir = match data {
        Some(d) => d,
        None => directories::ProjectDirs::from("", "", "idazmahai-server")
            .context("there is no home folder: use --data")?
            .data_dir()
            .to_path_buf(),
    };
    std::fs::create_dir_all(&dir).with_context(|| format!("can't make {}", dir.display()))?;
    match command.as_deref() {
        Some("set-password") => set_password(&dir),
        Some(_) => devices(&dir),
        None => run(&dir, &listen, quiet),
    }
}

fn set_password(dir: &std::path::Path) -> Result<()> {
    let ask = |what: &str| -> Result<SecretString> { Ok(rpassword::prompt_password(what)?.into()) };
    let password = ask("New password (at least 12 characters): ")?;
    if ask("Again: ")?.expose_secret() != password.expose_secret() {
        bail!("they aren't the same: nothing changed");
    }
    App::set_password(dir, KdfParams::RECOMMENDED, &password)?;
    println!("The password is set. Every device has to log in with it.");
    Ok(())
}

fn devices(dir: &std::path::Path) -> Result<()> {
    let mark = saved::password_mark(dir);
    for d in saved::Saved::read(dir)?.devices.iter().filter(|d| Some(&d.password) == mark.as_ref()) {
        let since = jiff::Timestamp::from_second(d.since)?.to_zoned(jiff::tz::TimeZone::system());
        println!("{}  {:8} {}", since.strftime("%Y-%m-%d %H:%M"), d.kind, d.name);
    }
    Ok(())
}

fn show(a: &Alert) {
    let a = a.clone();
    std::thread::spawn(move || {
        let _ = notify_rust::Notification::new().appname("Idazmahai").summary(&a.title).body(&a.body).show();
    });
}

fn run(dir: &std::path::Path, listen: &str, quiet: bool) -> Result<()> {
    let show: Option<fn(&Alert)> = if quiet { None } else { Some(show) };
    let (app, fetch) = App::open(dir, Arc::new(SystemClock::new()), Arc::new(Ureq::new()), show)?;
    println!("Folder: {}", dir.display());
    if saved::password(dir).is_none() {
        println!("No password is set, so nobody can log in: run idazmahai-server set-password");
    }
    match (app.pushes(), push::settings(dir).is_some()) {
        (true, true) => println!("Alerts reach the phone through Firebase"),
        (false, false) => println!("Without Firebase the phone looks for alerts every 15 minutes"),
        _ => println!("Firebase needs both {} and {}", push::ACCOUNT, push::SETTINGS),
    }
    let (a, b) = (app.clone(), app.clone());
    std::thread::Builder::new().name("sync".into()).spawn(move || {
        if let Err(e) = a.sync_forever(&fetch) {
            eprintln!("the feeds stopped: {e:#}");
        }
    })?;
    std::thread::Builder::new().name("alerts".into()).spawn(move || b.alerts_forever())?;
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    runtime.block_on(async {
        let listener =
            tokio::net::TcpListener::bind(listen).await.with_context(|| format!("can't listen on {listen}"))?;
        println!("Listening on http://{}", listener.local_addr()?);
        // Connections that stay open (the phone's) end with the program.
        tokio::select! {
            r = axum::serve(listener, web::router(app)) => r?,
            _ = stopped() => println!("Stopped"),
        }
        Ok(())
    })
}

/// Waits until the program is asked to stop.
async fn stopped() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut term) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = term.recv() => {}
                _ = tokio::signal::ctrl_c() => {}
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}
