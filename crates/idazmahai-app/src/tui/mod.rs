//! The terminal UI.
//!
//! - [`app`]: the state machine (keys in, state and [`app::Effect`]s out).
//! - [`screen`]: what a module screen provides; [`modules`]: the screens themselves.
//! - [`form`] and [`picker`]: edit forms with per-field checks, calendar and list pickers.
//! - [`records`]: trash, restore, purge, archive and history for every record type.
//! - [`view`] and [`style`]: rendering.
//! - [`run`]: owns the terminal (raw mode, `$EDITOR` suspension, clipboard, Save dialog,
//!   auto-lock on idle).

pub mod app;
pub mod form;
pub mod icons;
pub mod modules;
pub mod picker;
pub mod records;
pub mod screen;
pub mod style;
pub mod view;
pub mod weather_chart;

use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event, KeyEventKind};

use app::{App, Effect, Screen};

/// Runs the UI until the user quits. `auto_lock` locks after that much idle time.
pub fn run(mut app: App, editor: &str, auto_lock: Option<Duration>) -> Result<()> {
    let mut terminal = ratatui::init();
    let result = event_loop(&mut terminal, &mut app, editor, auto_lock);
    ratatui::restore();
    result
}

fn event_loop(terminal: &mut DefaultTerminal, app: &mut App, editor: &str, auto_lock: Option<Duration>) -> Result<()> {
    let mut last_input = Instant::now();
    loop {
        terminal.draw(|f| view::draw(f, app))?;
        if !event::poll(Duration::from_millis(250))? {
            app.tick();
            if let Some(limit) = auto_lock
                && matches!(app.screen, Screen::Main)
                && last_input.elapsed() >= limit
            {
                app.lock();
            }
            continue;
        }
        match event::read()? {
            Event::Key(k) if k.kind != KeyEventKind::Release => {
                last_input = Instant::now();
                match app.key(k) {
                    Effect::None => {}
                    Effect::Quit => return Ok(()),
                    Effect::Copy(text) => {
                        let r = crate::secure::copy(&text);
                        app.copied(r);
                    }
                    Effect::SaveDialog(name) => {
                        let r = crate::secure::save_dialog(&name);
                        terminal.clear()?;
                        app.dialog_done(r);
                    }
                    Effect::Editor { name, text } => {
                        ratatui::restore();
                        let edited = edit_in_editor(editor, &name, &text);
                        *terminal = ratatui::init();
                        terminal.clear()?;
                        match edited {
                            Ok(t) => app.editor_done(t),
                            Err(e) => {
                                app.editor_done(None);
                                app.toast(format!("{e:#}"), true);
                            }
                        }
                    }
                }
            }
            Event::Resize(..) => terminal.autoresize()?,
            _ => {}
        }
    }
}

/// Where `$EDITOR` temp files go: `$XDG_RUNTIME_DIR/idazmahai` when set (private, in-memory on
/// most Linux systems), else the system temp dir (`01-ui.md` §8).
fn scratch_dir() -> PathBuf {
    let base = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("idazmahai")
}

/// Writes `text` to a private temp file, runs the editor on it and reads it back.
/// `Ok(None)` = the editor exited non-zero (nothing changes).
pub fn edit_in_editor(editor: &str, name: &str, text: &str) -> Result<Option<String>> {
    let dir = scratch_dir();
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    let path = dir.join(format!("{}-{name}.md", std::process::id()));
    {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&path).with_context(|| format!("writing {}", path.display()))?;
        f.write_all(text.as_bytes())?;
        if !text.is_empty() && !text.ends_with('\n') {
            f.write_all(b"\n")?;
        }
    }
    let mut parts = editor.split_whitespace();
    let program = parts.next().context("no editor configured (set $EDITOR or ui.editor)")?;
    let status = std::process::Command::new(program).args(parts).arg(&path).status();
    let out = match status {
        Ok(s) if s.success() => Some(std::fs::read_to_string(&path)?),
        Ok(_) => None,
        Err(e) => {
            let _ = std::fs::remove_file(&path);
            return Err(e).with_context(|| format!("could not start editor `{program}`"));
        }
    };
    let _ = std::fs::remove_file(&path);
    Ok(out)
}
