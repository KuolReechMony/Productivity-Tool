//! The UI state machine. [`App::key`] turns one key press into state changes and, at most,
//! one [`Effect`] for the run loop (quit, `$EDITOR`, clipboard, Save dialog). Nothing here
//! touches the terminal, so every flow is testable with a fake clock and a temp database.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use idazmahai_core::Id;
use idazmahai_core::settings::{Mode, Module};
use idazmahai_core::time::Clock;
use idazmahai_vault::{DataKey, TotpEnrollment, Vault};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use secrecy::{ExposeSecret, SecretString};

use super::form::{Field, Form, Kind, Opt, Out, plain};
use super::modules;
use super::picker::{Picker, Row};
use super::records::{self, Op};
use super::screen::{Act, AppCmd, Ask, Ctx, Item, Key, ModuleDef, View, store_msg};
use crate::account::Account;
use crate::data::Db;

/// How long `u` can undo a trash.
pub const UNDO_WINDOW: Duration = Duration::from_secs(30);
/// How long a toast stays on the status line.
pub const TOAST_FOR: Duration = Duration::from_secs(4);

/// What the run loop must do after a key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Nothing beyond redrawing.
    None,
    /// Leave the app.
    Quit,
    /// Suspend the UI, edit `text` in `$EDITOR`, then call [`App::editor_done`].
    Editor {
        /// File name hint (`task-description`).
        name: String,
        /// Initial content.
        text: String,
    },
    /// Copy text to the clipboard, then call [`App::copied`].
    Copy(String),
    /// Show the Save dialog with this file name, then call [`App::dialog_done`].
    SaveDialog(String),
}

/// What a secret screen shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretKind {
    /// The 24-word recovery key.
    RecoveryKey,
    /// One-time recovery codes.
    RecoveryCodes,
}

/// Which full screen is showing.
#[derive(Debug)]
pub enum Screen {
    /// First run: create the account.
    Setup,
    /// Locked: log in (or recover).
    Login,
    /// A secret shown once (recovery key or codes), with copy and save.
    Secret(SecretKind, SecretString),
    /// Two-factor enrolment: QR code and the secret in text.
    Totp {
        /// QR code rows (half-block characters).
        qr: Vec<String>,
        /// The secret in base32, for typing into an authenticator.
        base32: SecretString,
    },
    /// The main layout.
    Main,
}

/// How the login screen authenticates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginMethod {
    /// Password (+ authenticator code when two-factor is on).
    Password,
    /// Forgotten password: 24-word recovery key, then a new password.
    RecoveryKey,
    /// Forgotten password: one recovery code, then a new password.
    RecoveryCode,
}

/// A destructive action waiting for confirmation: pressing [`Confirm::key`] again runs it,
/// `Esc` or any other key cancels (`design/01-ui.md` §5.4).
#[derive(Debug, Clone)]
pub struct Confirm {
    /// The key that confirms (the same key that asked).
    pub key: char,
    /// What is about to happen.
    pub question: String,
    /// The confirming verb (`discard`).
    pub yes: &'static str,
    /// What `Esc` does (`keep editing`).
    pub no: &'static str,
    action: ConfirmAction,
}

#[derive(Debug, Clone)]
enum ConfirmAction {
    /// Drop the open form; `true` = then quit.
    Discard(bool),
    /// Purge a trashed record: `(record, id, title)`.
    Purge(&'static str, Id, String),
}

/// What the command line is collecting.
#[derive(Debug)]
pub enum Purpose {
    /// `:` command.
    Command,
    /// `/` search (filters live).
    Search,
    /// First run: username.
    SetupUser,
    /// First run: password.
    SetupPass(String),
    /// First run: password again.
    SetupConfirm(String, SecretString),
    /// Login: password.
    LoginPass,
    /// Login: authenticator code.
    LoginCode(SecretString),
    /// Recovery: the key or code.
    RecoverSecret,
    /// Recovery: new password.
    RecoverNew(SecretString),
    /// Recovery: new password again.
    RecoverConfirm(SecretString, SecretString),
    /// Password change: current password.
    PasswdOld,
    /// Password change: new password.
    PasswdNew(SecretString),
    /// Password change: new password again.
    PasswdConfirm(SecretString, SecretString),
    /// Password change with two-factor: code.
    PasswdCode(SecretString, SecretString),
    /// Two-factor on: first code from the authenticator.
    TotpConfirm,
    /// Two-factor off: password.
    TotpOffPass,
    /// Two-factor off: code.
    TotpOffCode(SecretString),
    /// New recovery codes: authenticator code.
    CodesCode,
    /// New recovery key: password.
    KeyPass,
    /// New recovery key: code.
    KeyCode(SecretString),
    /// Where to save a secret (when there is no Save dialog).
    SavePath,
    /// Editing the selected field of the form.
    Field,
    /// A view's question (`tag`, the row it was asked about).
    Ask(&'static str, Option<Id>),
    /// `o`: sort column.
    Sort,
    /// `f`: status filter.
    Filter,
    /// `m`: mode switcher.
    Mode,
}

/// The command line while it collects input.
#[derive(Debug)]
pub struct Prompt {
    /// Label (`due date`).
    pub label: String,
    /// What has been typed.
    pub buf: String,
    /// Show `•` instead of the text.
    pub masked: bool,
    /// What happens on `Enter`.
    pub purpose: Purpose,
    /// The picker (calendar or list), if the value type has one.
    pub picker: Option<Picker>,
    /// Syntax hint.
    pub hint: &'static str,
}

/// Line-number style (`:set nu|rnu|nonu`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineNumbers {
    /// Relative, with the absolute number on the current row.
    Relative,
    /// Absolute.
    Absolute,
    /// None.
    Off,
}

#[derive(Debug, Clone)]
struct Undo {
    record: &'static str,
    id: Id,
    title: String,
    at: Instant,
}

/// The whole UI state.
pub struct App {
    db: Db,
    clock: Arc<dyn Clock>,
    vault: Vault,
    key: Option<DataKey>,
    /// Network access (provider searches), set while unlocked.
    net: Option<crate::feeds::call::Net>,
    /// The HTTP transport (replaced by recorded responses in tests).
    http: std::sync::Arc<dyn crate::feeds::http::Http>,
    /// The background sync worker, while unlocked (only when enabled).
    worker: Option<crate::feeds::worker::Worker>,
    /// Start the background worker on unlock (the binary turns this on; tests don't).
    background_sync: bool,
    /// Draw Nerd Font glyphs (weather icons); plain Unicode when off.
    nerd_font: bool,
    enrollment: Option<TotpEnrollment>,
    /// Current screen.
    pub screen: Screen,
    /// Login method on the Login screen.
    pub login_method: LoginMethod,
    /// Message under the auth prompt (errors, hints).
    pub auth_message: Option<String>,
    /// Two-factor is enabled for the account.
    pub needs_code: bool,
    /// Username, once known.
    pub username: String,
    /// The command line, when collecting input.
    pub prompt: Option<Prompt>,
    /// An action waiting for its key to be pressed a second time.
    pub confirm: Option<Confirm>,
    /// Every module in rail order.
    pub modules: Vec<ModuleDef>,
    /// Index of the current module.
    pub cur: usize,
    subs: Vec<usize>,
    all_rows: Vec<Item>,
    /// Rows after search, status filter and sort.
    pub rows: Vec<Item>,
    /// Selected row.
    pub cursor: usize,
    /// Right pane shows Details.
    pub details: bool,
    /// Recent change-log actions of the selected record: `(action, µs)`.
    pub history: Vec<(String, i64)>,
    /// The open edit form.
    pub form: Option<Form>,
    /// Live search text.
    pub search: String,
    /// Status filter (`f`).
    pub status_filter: Option<String>,
    /// Sort column and direction (`o`); `None` = the view's own order.
    pub sort: Option<(usize, bool)>,
    /// Show archived records (`zA`).
    pub show_archived: bool,
    /// Modes in rail order.
    pub modes: Vec<Mode>,
    /// The active mode.
    pub active_mode: Option<Mode>,
    /// The current toast and whether it is an error.
    pub toast: Option<(String, bool, Instant)>,
    /// All toasts this session (`:messages`).
    pub messages: Vec<String>,
    /// Help overlay visible.
    pub help: bool,
    /// Line-number style.
    pub line_numbers: LineNumbers,
    pending: Option<char>,
    count: Option<usize>,
    undo: Option<Undo>,
    secret_to_save: Option<(SecretKind, SecretString)>,
}

impl App {
    /// Opens the app on `db`: Setup on first run, otherwise Login.
    pub fn new(db: Db, vault: Vault, line_numbers: LineNumbers) -> anyhow::Result<Self> {
        let clock = db.store().clock_arc();
        let modules = modules::all();
        let subs = vec![0; modules.len()];
        let mut app = Self {
            db,
            clock,
            vault,
            key: None,
            net: None,
            http: std::sync::Arc::new(crate::feeds::http::Ureq::new()),
            worker: None,
            background_sync: false,
            nerd_font: false,
            enrollment: None,
            screen: Screen::Login,
            login_method: LoginMethod::Password,
            auth_message: None,
            needs_code: false,
            username: String::new(),
            prompt: None,
            confirm: None,
            modules,
            cur: 0,
            subs,
            all_rows: vec![],
            rows: vec![],
            cursor: 0,
            details: false,
            history: vec![],
            form: None,
            search: String::new(),
            status_filter: None,
            sort: None,
            show_archived: false,
            modes: vec![],
            active_mode: None,
            toast: None,
            messages: vec![],
            help: false,
            line_numbers,
            pending: None,
            count: None,
            undo: None,
            secret_to_save: None,
        };
        match app.db.block_on(app.account().load())? {
            None => {
                app.screen = Screen::Setup;
                app.ask("username", false, Purpose::SetupUser);
            }
            Some(a) => {
                app.username = a.username.as_str().to_string();
                app.needs_code = a.totp.is_some();
                app.show_login();
            }
        }
        Ok(app)
    }

    fn account(&self) -> Account<'_> {
        Account::new(self.db.store(), self.vault)
    }

    fn cx(&self) -> Ctx<'_> {
        Ctx { db: &self.db, clock: &*self.clock, net: self.net.as_ref(), nerd_font: self.nerd_font }
    }

    /// The database.
    pub fn db(&self) -> &Db {
        &self.db
    }

    /// The clock.
    pub fn clock(&self) -> &dyn Clock {
        &*self.clock
    }

    /// True once unlocked.
    pub fn unlocked(&self) -> bool {
        self.key.is_some()
    }

    /// The current module.
    pub fn module(&self) -> &ModuleDef {
        &self.modules[self.cur]
    }

    /// The current sub-view index.
    pub fn sub(&self) -> usize {
        self.subs[self.cur]
    }

    /// The current sub-view.
    pub fn view(&self) -> &dyn View {
        &*self.modules[self.cur].views[self.subs[self.cur]]
    }

    /// The selected row.
    pub fn selected(&self) -> Option<&Item> {
        self.rows.get(self.cursor)
    }

    fn ask(&mut self, label: &str, masked: bool, purpose: Purpose) {
        self.prompt = Some(Prompt { label: label.into(), buf: String::new(), masked, purpose, picker: None, hint: "" });
    }

    fn ask_typed(&mut self, label: &str, prefill: String, purpose: Purpose, kind: Kind, opts: Vec<Opt>) {
        let mut f = Field::new("", kind).opts(opts);
        if !prefill.is_empty() {
            f = f.saved(Some(prefill.clone()));
        }
        let picker = Picker::for_field(&f, self.clock.now_civil());
        let buf = if matches!(picker, Some(Picker::List(_))) { String::new() } else { prefill };
        self.prompt = Some(Prompt { label: label.into(), buf, masked: false, purpose, picker, hint: kind.hint() });
    }

    /// Shows a toast (and records it in `:messages`).
    pub fn toast(&mut self, msg: impl Into<String>, error: bool) {
        let m = msg.into();
        self.messages.push(if error { format!("✗ {m}") } else { m.clone() });
        self.toast = Some((m, error, Instant::now()));
    }

    /// Locks the app: forgets the data key and shows the login screen. An open form is kept.
    pub fn lock(&mut self) {
        if self.key.is_none() {
            return;
        }
        self.key = None;
        self.net = None;
        self.worker = None;
        self.enrollment = None;
        self.help = false;
        self.show_login();
    }

    fn show_login(&mut self) {
        self.screen = Screen::Login;
        self.login_method = LoginMethod::Password;
        self.ask("password", true, Purpose::LoginPass);
    }

    fn unlocked_with(&mut self, key: DataKey) {
        self.key = Some(key);
        self.start_feeds();
        self.screen = Screen::Main;
        self.auth_message = None;
        self.prompt = None;
        // Series instances due by now (G2); errors are shown but don't block the UI.
        if let Err(e) = self.db.write(async |tx| tx.generate_all().await) {
            self.toast(store_msg(&e), true);
        }
        self.reload_modes();
        self.reload();
    }

    fn reload_modes(&mut self) {
        match self.db.modes() {
            Ok((m, a)) => {
                self.modes = m;
                self.active_mode = a;
            }
            Err(e) => self.toast(store_msg(&e), true),
        }
    }

    /// True if module `m` is enabled by the active mode (**MD4**).
    pub fn enabled(&self, m: Module) -> bool {
        m == Module::Account || self.active_mode.as_ref().is_none_or(|a| a.modules.contains(&m))
    }

    /// Reloads the current list, keeping the selection on the same record when possible.
    pub fn reload(&mut self) {
        let keep = self.selected().map(|i| i.id);
        let r = self.view().load(&self.cx(), self.show_archived);
        self.all_rows = match r {
            Ok(v) => v,
            Err(e) => {
                self.toast(store_msg(&e), true);
                vec![]
            }
        };
        self.refilter();
        if let Some(id) = keep {
            self.select(id);
        }
    }

    /// Re-applies search, status filter and sort to the loaded rows.
    fn refilter(&mut self) {
        let q = self.search.to_lowercase();
        let mut rows: Vec<Item> = self
            .all_rows
            .iter()
            .filter(|i| {
                q.is_empty()
                    || i.title.to_lowercase().contains(&q)
                    || i.cells.iter().any(|c| c.text.to_lowercase().contains(&q))
            })
            .filter(|i| self.status_filter.as_ref().is_none_or(|s| &i.status == s))
            .cloned()
            .collect();
        if let Some((col, asc)) = self.sort {
            rows.sort_by(|a, b| {
                let none = Key::None;
                let x = a.cells.get(col).map_or(&none, |c| &c.key);
                let y = b.cells.get(col).map_or(&none, |c| &c.key);
                match (x, y) {
                    (Key::None, Key::None) => std::cmp::Ordering::Equal,
                    (Key::None, _) => std::cmp::Ordering::Greater,
                    (_, Key::None) => std::cmp::Ordering::Less,
                    _ => {
                        let o = x.partial_cmp(y).unwrap_or(std::cmp::Ordering::Equal);
                        if asc { o } else { o.reverse() }
                    }
                }
            });
        }
        self.rows = rows;
        if self.cursor >= self.rows.len() {
            self.cursor = self.rows.len().saturating_sub(1);
        }
        self.load_history();
    }

    fn select(&mut self, id: Id) {
        if let Some(i) = self.rows.iter().position(|r| r.id == id) {
            self.cursor = i;
            self.load_history();
        }
    }

    fn load_history(&mut self) {
        self.history = match self.selected() {
            Some(it) if !it.record.is_empty() => {
                let (rec, id) = (it.record, it.id);
                self.db.read(async |c| records::history(c, rec, id, 6).await).unwrap_or_default()
            }
            _ => vec![],
        };
    }

    /// Switches module (refused when the active mode disables it, **MD4**).
    pub fn goto(&mut self, idx: usize) {
        let m = self.modules[idx].module;
        if !self.enabled(m) {
            let mode = self.active_mode.as_ref().map(|a| a.name.as_str().to_uppercase()).unwrap_or_default();
            self.toast(format!("{} is off in {mode} mode: [m] switch mode", self.modules[idx].name), true);
            return;
        }
        if self.form.is_some() {
            self.toast("finish the form first: [w] save, [q] discard", true);
            return;
        }
        self.cur = idx;
        self.reset_list();
    }

    /// Goes to the module with window key `k` (`1`…`9`, `0`, `a`).
    pub fn goto_key(&mut self, k: char) {
        if let Some(i) = self.modules.iter().position(|m| m.key == k) {
            self.goto(i);
        }
    }

    fn reset_list(&mut self) {
        self.cursor = 0;
        self.details = false;
        self.search.clear();
        self.status_filter = None;
        self.sort = None;
        self.reload();
    }

    /// Shows sub-view `s` of the current module.
    pub fn set_sub(&mut self, s: usize) {
        let n = self.modules[self.cur].views.len();
        self.subs[self.cur] = s.min(n - 1);
        self.reset_list();
    }

    fn move_cursor(&mut self, delta: isize) {
        let n = self.rows.len();
        if n == 0 {
            return;
        }
        self.cursor = (self.cursor as isize).saturating_add(delta).clamp(0, n as isize - 1) as usize;
        self.load_history();
    }

    /// Sets up the integrations, lists and jobs (first run), network access and, when
    /// enabled, the background sync worker. Called once the data key is known.
    fn start_feeds(&mut self) {
        let Some(key) = self.key.clone() else { return };
        if let Err(e) = crate::feeds::jobs::seed(&self.db) {
            self.toast(format!("feeds setup: {e}"), true);
        }
        self.net = Some(crate::feeds::call::Net::new(self.http.clone(), key.clone()));
        if self.background_sync {
            self.worker = Some(crate::feeds::worker::Worker::start(
                self.db.path().to_path_buf(),
                self.clock.clone(),
                self.http.clone(),
                key.clone(),
            ));
        }
    }

    /// Uses Nerd Font glyphs (from `ui.nerd_font`; off by default, which draws plain Unicode).
    pub fn set_nerd_font(&mut self, on: bool) {
        self.nerd_font = on;
    }

    /// Runs syncs in a background thread while unlocked (the binary turns this on).
    pub fn set_background_sync(&mut self, on: bool) {
        self.background_sync = on;
    }

    /// Replaces the HTTP transport (tests use recorded responses). Takes effect at unlock.
    pub fn set_http(&mut self, http: std::sync::Arc<dyn crate::feeds::http::Http>) {
        self.http = http.clone();
        if let Some(key) = &self.key {
            self.net = Some(crate::feeds::call::Net::new(http, key.clone()));
        }
    }

    /// Runs every Feeds job: in the background if the worker runs, else right away.
    pub fn sync_now(&mut self) {
        if let Some(w) = &self.worker {
            w.run_all();
            self.toast("syncing in the background…", false);
            return;
        }
        let Some(net) = &self.net else { return };
        let runs = crate::feeds::jobs::run_all(&self.db, net);
        self.report_runs(&runs, true);
        self.reload();
    }

    fn report_runs(&mut self, runs: &[(String, crate::feeds::jobs::Outcome)], manual: bool) {
        let errors: Vec<String> =
            runs.iter().filter_map(|(j, o)| o.as_ref().err().map(|e| format!("{j}: {e}"))).collect();
        for (j, o) in runs {
            self.messages.push(match o {
                Ok(m) => format!("{j}: {m}"),
                Err(e) => format!("✗ {j}: {e}"),
            });
        }
        if let Some(first) = errors.first() {
            let more =
                if errors.len() > 1 { format!(" (+{} more, :messages)", errors.len() - 1) } else { String::new() };
            self.toast(format!("{first}{more}"), true);
        } else if manual {
            let summary: Vec<String> = runs.iter().filter_map(|(_, o)| o.as_ref().ok().cloned()).collect();
            self.toast(if summary.is_empty() { "nothing to sync".into() } else { summary.join(" · ") }, false);
        }
    }

    /// Expires the toast and picks up background sync results (called on idle ticks).
    pub fn tick(&mut self) {
        let reports = self.worker.as_ref().map(|w| w.poll()).unwrap_or_default();
        if !reports.is_empty() {
            for r in &reports {
                self.report_runs(&r.runs, r.manual);
            }
            if self.form.is_none() && matches!(self.screen, Screen::Main) {
                self.reload();
            }
        }
        if self.toast.as_ref().is_some_and(|t| t.2.elapsed() > TOAST_FOR) {
            self.toast = None;
        }
    }

    // ─────────────────────────────── keys ───────────────────────────────

    /// Handles one key press.
    pub fn key(&mut self, k: KeyEvent) -> Effect {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && k.code == KeyCode::Char('c') && matches!(self.screen, Screen::Setup | Screen::Login) {
            return Effect::Quit;
        }
        if self.prompt.is_some() {
            return self.prompt_key(k);
        }
        if let Some(c) = self.confirm.take() {
            // The same key again confirms; Esc (or any other key) cancels.
            if k.code == KeyCode::Char(c.key) && !ctrl {
                return self.run_confirm(c.action);
            }
            self.toast(format!("{}: nothing changed", c.no), false);
            return Effect::None;
        }
        match &self.screen {
            Screen::Secret(kind, s) => {
                let (kind, text) = (*kind, s.expose_secret().to_string());
                match k.code {
                    KeyCode::Char('y') => return Effect::Copy(text),
                    KeyCode::Char('s') => {
                        self.secret_to_save = Some((kind, SecretString::from(text)));
                        let name = match kind {
                            SecretKind::RecoveryKey => "idazmahai-recovery-key.txt",
                            SecretKind::RecoveryCodes => "idazmahai-recovery-codes.txt",
                        };
                        return Effect::SaveDialog(name.into());
                    }
                    KeyCode::Enter => {
                        self.secret_to_save = None;
                        self.screen = Screen::Main;
                        self.reload_modes();
                        self.reload();
                    }
                    _ => {}
                }
                Effect::None
            }
            Screen::Totp { .. } => {
                if k.code == KeyCode::Esc {
                    self.enrollment = None;
                    self.screen = Screen::Main;
                } else {
                    self.ask("6-digit code from the app", false, Purpose::TotpConfirm);
                }
                Effect::None
            }
            Screen::Setup => {
                self.ask("username", false, Purpose::SetupUser);
                Effect::None
            }
            Screen::Login => {
                self.show_login();
                Effect::None
            }
            Screen::Main => {
                if self.help {
                    self.help = false;
                    return Effect::None;
                }
                if self.form.is_some() { self.form_key(k) } else { self.normal_key(k) }
            }
        }
    }

    fn normal_key(&mut self, k: KeyEvent) -> Effect {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        if let Some(p) = self.pending.take() {
            if let KeyCode::Char(c) = k.code {
                match (p, c) {
                    ('g', 'g') => {
                        self.cursor = 0;
                        self.load_history();
                    }
                    ('g', c) => self.goto_key(c),
                    ('z', 'A') => {
                        self.show_archived = !self.show_archived;
                        self.toast(
                            if self.show_archived { "showing archived records" } else { "hiding archived records" },
                            false,
                        );
                        self.reload();
                    }
                    _ => {}
                }
            }
            return Effect::None;
        }
        if let KeyCode::Char(c @ '1'..='9') = k.code
            && !ctrl
        {
            self.count = Some(self.count.unwrap_or(0) * 10 + c.to_digit(10).unwrap_or(0) as usize);
            return Effect::None;
        }
        let n = self.count.take().unwrap_or(1) as isize;
        match k.code {
            KeyCode::Char('d') if ctrl => self.move_cursor(10),
            KeyCode::Char('u') if ctrl => self.move_cursor(-10),
            KeyCode::Char('l') if ctrl => {}
            KeyCode::Char('c') if ctrl => self.toast("type :q to quit", false),
            KeyCode::Char('h') | KeyCode::Left if self.view().paged() => self.move_cursor(-n),
            KeyCode::Char('l') | KeyCode::Right if self.view().paged() => self.move_cursor(n),
            KeyCode::Char('j') | KeyCode::Down => self.move_cursor(n),
            KeyCode::Char('k') | KeyCode::Up => self.move_cursor(-n),
            KeyCode::Char('g') => self.pending = Some('g'),
            KeyCode::Char('z') => self.pending = Some('z'),
            KeyCode::Char('G') | KeyCode::End => self.move_cursor(isize::MAX),
            KeyCode::Home => self.move_cursor(isize::MIN),
            KeyCode::Char(']') => self.set_sub((self.sub() + 1) % self.module().views.len()),
            KeyCode::Char('[') => {
                let n = self.module().views.len();
                self.set_sub((self.sub() + n - 1) % n)
            }
            KeyCode::Char(':') => self.ask(":", false, Purpose::Command),
            KeyCode::Char('/') => {
                let s = self.search.clone();
                self.prompt = Some(Prompt {
                    label: "/".into(),
                    buf: s,
                    masked: false,
                    purpose: Purpose::Search,
                    picker: None,
                    hint: "",
                });
            }
            KeyCode::Char('?') => self.help = true,
            KeyCode::Char('L') => self.lock(),
            KeyCode::Char('m') => {
                let opts: Vec<Opt> =
                    self.modes.iter().map(|m| Opt::new(m.meta.id.to_string(), m.name.as_str())).collect();
                self.ask_typed("mode", String::new(), Purpose::Mode, Kind::Choice, opts);
            }
            KeyCode::Char('o') => {
                if let Some((col, asc)) = self.sort {
                    self.sort = Some((col, !asc));
                    self.refilter();
                    return Effect::None;
                }
                let opts: Vec<Opt> = self
                    .view()
                    .columns()
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| !c.name.is_empty())
                    .map(|(i, c)| Opt::new(i.to_string(), c.name.to_lowercase()))
                    .collect();
                self.ask_typed("sort by", String::new(), Purpose::Sort, Kind::Choice, opts);
            }
            KeyCode::Char('O') if self.sort.is_some() => {
                self.sort = None;
                self.reload();
            }
            KeyCode::Char('f') => {
                let mut st: Vec<String> =
                    self.all_rows.iter().map(|i| i.status.clone()).filter(|s| !s.is_empty()).collect();
                st.sort();
                st.dedup();
                let mut opts = vec![Opt::new("", "(everything)")];
                opts.extend(st.into_iter().map(|s| Opt::new(s.clone(), s)));
                self.ask_typed("show", String::new(), Purpose::Filter, Kind::Choice, opts);
            }
            KeyCode::Enter => {
                if let Some(it) = self.selected().cloned() {
                    match self.view().enter(&self.cx(), &it) {
                        Act::Unhandled => self.details = true,
                        a => return self.apply(a, Some(it.id)),
                    }
                }
            }
            KeyCode::Esc => {
                self.details = false;
                if !self.search.is_empty() || self.status_filter.is_some() {
                    self.search.clear();
                    self.status_filter = None;
                    self.refilter();
                }
            }
            KeyCode::Char('e') => self.open_edit(),
            KeyCode::Char('n') => self.open_new(),
            KeyCode::Char('d') if self.view().lifecycle() => self.lifecycle(Op::Trash),
            KeyCode::Char('u') => self.undo_trash(),
            KeyCode::Char('y') => {
                if let Some(t) = self.selected().map(|i| i.title.clone()) {
                    return Effect::Copy(t);
                }
            }
            KeyCode::Char(c) => {
                let it = self.selected().cloned();
                let a = self.view().act(&self.cx(), c, it.as_ref());
                return self.apply(a, it.map(|i| i.id));
            }
            _ => {}
        }
        Effect::None
    }

    /// Carries out what a view returned.
    fn apply(&mut self, a: Act, item: Option<Id>) -> Effect {
        match a {
            Act::Unhandled => {}
            Act::Ok(m) => {
                self.toast(format!("✓ {m}"), false);
                self.reload();
            }
            Act::Err(m) => self.toast(m, true),
            Act::Form(f) => {
                self.form = Some(*f);
                self.details = false;
            }
            Act::Ask(q) => self.raise(q, item),
            Act::Sub(s) => self.set_sub(s),
            Act::App(cmd) => self.app_cmd(cmd),
        }
        Effect::None
    }

    fn raise(&mut self, q: Ask, item: Option<Id>) {
        let masked = q.masked;
        self.ask_typed(&q.label, q.prefill, Purpose::Ask(q.tag, item), q.kind, q.opts);
        if let Some(p) = self.prompt.as_mut() {
            p.masked = masked;
        }
    }

    fn open_edit(&mut self) {
        let Some(it) = self.selected().cloned() else { return };
        match self.view().edit_form(&self.cx(), &it) {
            Ok(Some(f)) => {
                self.form = Some(f);
                self.details = false;
            }
            Ok(None) => {}
            Err(e) => self.toast(store_msg(&e), true),
        }
    }

    fn open_new(&mut self) {
        match self.view().new_form(&self.cx()) {
            Ok(Some(f)) => {
                self.form = Some(f);
                self.details = false;
            }
            Ok(None) => {
                let it = self.selected().cloned();
                let a = self.view().act(&self.cx(), 'n', it.as_ref());
                if matches!(a, Act::Unhandled) {
                    self.toast("nothing to create here", true);
                } else {
                    self.apply(a, it.map(|i| i.id));
                }
            }
            Err(e) => self.toast(store_msg(&e), true),
        }
    }

    fn lifecycle(&mut self, op: Op) {
        let Some(it) = self.selected().cloned() else { return };
        if it.record.is_empty() {
            return;
        }
        let r = self.db.write(async |tx| records::apply(tx, op, it.record, it.id).await);
        match (r, op) {
            (Ok(()), Op::Trash) => {
                self.toast(format!("trashed \"{}\" · [u] undo", it.title), false);
                self.undo = Some(Undo { record: it.record, id: it.id, title: it.title, at: Instant::now() });
                self.details = false;
                self.reload();
            }
            (Ok(()), op) => {
                self.toast(format!("✓ {} \"{}\"", format!("{op:?}d").to_lowercase(), it.title), false);
                self.reload();
            }
            (Err(e), _) => self.toast(store_msg(&e), true),
        }
    }

    fn undo_trash(&mut self) {
        match self.undo.take() {
            Some(u) if u.at.elapsed() <= UNDO_WINDOW => {
                match self.db.write(async |tx| records::apply(tx, Op::Restore, u.record, u.id).await) {
                    Ok(()) => {
                        self.toast(format!("restored \"{}\"", u.title), false);
                        self.reload();
                        self.select(u.id);
                    }
                    Err(e) => self.toast(store_msg(&e), true),
                }
            }
            Some(_) => self.toast("too late to undo: restore it from Me → Trash", true),
            None => self.toast("nothing to undo", false),
        }
    }

    // ─────────────────────────── forms ───────────────────────────

    fn form_key(&mut self, k: KeyEvent) -> Effect {
        let clock = self.clock.clone();
        let Some(f) = self.form.as_mut() else { return Effect::None };
        match k.code {
            KeyCode::Char('j') | KeyCode::Down | KeyCode::Tab => f.move_sel(1),
            KeyCode::Char('k') | KeyCode::Up | KeyCode::BackTab => f.move_sel(-1),
            KeyCode::Enter | KeyCode::Char('i') => {
                let fl = &f.fields[f.sel];
                if fl.read_only {
                    return Effect::None;
                }
                if fl.kind.multiline() && fl.value().is_some_and(|v| v.contains('\n')) {
                    return self.editor_for_field();
                }
                let picker = Picker::for_field(fl, clock.now_civil());
                let buf = if matches!(picker, Some(Picker::List(_))) {
                    String::new()
                } else {
                    fl.value().unwrap_or_default().to_string()
                };
                self.prompt = Some(Prompt {
                    label: fl.label.to_lowercase(),
                    buf,
                    masked: false,
                    purpose: Purpose::Field,
                    picker,
                    hint: fl.kind.hint(),
                });
            }
            KeyCode::Char('E') => {
                if f.fields[f.sel].kind.multiline() {
                    return self.editor_for_field();
                }
                self.toast("[E] edits long text only", true);
            }
            KeyCode::Char('x') => {
                if f.fields[f.sel].required {
                    self.toast("this field is required", true);
                } else {
                    f.stage("", &*clock);
                }
            }
            KeyCode::Char('u') => f.undo_field(&*clock),
            KeyCode::Char('U') => f.undo_all(&*clock),
            KeyCode::Char('w') => {
                self.save();
            }
            KeyCode::Char('q') => self.quit_form(false),
            KeyCode::Esc if !f.dirty() => self.form = None,
            KeyCode::Char(':') => self.ask(":", false, Purpose::Command),
            KeyCode::Char('?') => self.help = true,
            KeyCode::Char('L') => self.lock(),
            _ => {}
        }
        Effect::None
    }

    fn editor_for_field(&mut self) -> Effect {
        let Some(f) = &self.form else { return Effect::None };
        let fl = &f.fields[f.sel];
        Effect::Editor {
            name: format!("{}-{}", f.record, fl.label.to_lowercase().replace(' ', "-")),
            text: fl.value().unwrap_or_default().to_string(),
        }
    }

    /// Result of `$EDITOR`: `Some(text)` stages it if it changed; `None` (editor failed) does nothing.
    pub fn editor_done(&mut self, text: Option<String>) {
        let clock = self.clock.clone();
        match (text, self.form.as_mut()) {
            (Some(t), Some(f)) => {
                if Some(t.trim_end()) != f.fields[f.sel].value().map(str::trim_end) {
                    f.stage(t.trim_end(), &*clock);
                }
            }
            (None, _) => self.toast("the editor exited with an error: nothing changed", true),
            _ => {}
        }
    }

    fn run_confirm(&mut self, a: ConfirmAction) -> Effect {
        match a {
            ConfirmAction::Discard(then_quit) => {
                self.form = None;
                if then_quit {
                    return Effect::Quit;
                }
                self.toast("changes discarded", false);
            }
            ConfirmAction::Purge(rec, id, title) => {
                match self.db.write(async |tx| records::apply(tx, Op::Purge, rec, id).await) {
                    Ok(()) => {
                        self.toast(format!("deleted \"{title}\" forever"), false);
                        self.reload();
                    }
                    Err(e) => self.toast(store_msg(&e), true),
                }
            }
        }
        Effect::None
    }

    fn quit_form(&mut self, then_quit: bool) {
        if self.form.as_ref().is_some_and(Form::dirty) {
            self.confirm = Some(Confirm {
                key: 'q',
                question: "unsaved changes:".into(),
                yes: "discard",
                no: "keep editing",
                action: ConfirmAction::Discard(then_quit),
            });
        } else {
            self.form = None;
        }
    }

    /// `w`: runs the plan again with the current time and writes it in one transaction.
    pub fn save(&mut self) -> bool {
        let Some(f) = &self.form else { return false };
        let (out, problems, _) = f.run(&*self.clock);
        let save = match out {
            Some(Out::Save(s)) => s,
            Some(Out::NoChange) => {
                self.form = None;
                self.toast("no changes", false);
                return true;
            }
            None => {
                let first = problems.first().map(|p| match p.field {
                    Some(i) => format!("{}: {}", f.fields[i].label, p.message),
                    None => p.message.clone(),
                });
                self.toast(format!("not saved — {}", first.unwrap_or_default()), true);
                return false;
            }
        };
        match self.db.write(async |tx| save(tx).await) {
            Ok(id) => {
                self.form = None;
                self.toast("✓ saved", false);
                self.reload();
                if let Some(id) = id {
                    self.select(id);
                }
                true
            }
            Err(e) => {
                self.toast(store_msg(&e), true);
                false
            }
        }
    }

    // ───────────────────────────── prompt ─────────────────────────────

    fn prompt_key(&mut self, k: KeyEvent) -> Effect {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let shift = k.modifiers.contains(KeyModifiers::SHIFT);
        let today = self.clock.now_civil().date();
        let p = self.prompt.as_mut().expect("prompt");
        if let Some(pk) = p.picker.as_mut() {
            let handled = match (pk, k.code) {
                (Picker::Calendar(c), KeyCode::Left) if shift => {
                    c.shift_minutes(-60);
                    true
                }
                (Picker::Calendar(c), KeyCode::Right) if shift => {
                    c.shift_minutes(60);
                    true
                }
                (Picker::Calendar(c), KeyCode::Up) if shift => {
                    c.shift_minutes(15);
                    true
                }
                (Picker::Calendar(c), KeyCode::Down) if shift => {
                    c.shift_minutes(-15);
                    true
                }
                (Picker::Calendar(c), code @ (KeyCode::Left | KeyCode::Right | KeyCode::Up | KeyCode::Down)) => {
                    c.shift_days(match code {
                        KeyCode::Left => -1,
                        KeyCode::Right => 1,
                        KeyCode::Up => -7,
                        _ => 7,
                    });
                    true
                }
                (Picker::Calendar(c), KeyCode::PageUp) => {
                    c.shift_months(-1);
                    true
                }
                (Picker::Calendar(c), KeyCode::PageDown) => {
                    c.shift_months(1);
                    true
                }
                (Picker::Calendar(c), KeyCode::Home) => {
                    c.cursor = today;
                    true
                }
                (Picker::List(l), KeyCode::Up) => {
                    l.move_cursor(-1);
                    return Effect::None;
                }
                (Picker::List(l), KeyCode::Down) => {
                    l.move_cursor(1);
                    return Effect::None;
                }
                (Picker::List(l), KeyCode::Char(' ')) if l.multi => {
                    l.toggle();
                    return Effect::None;
                }
                _ => false,
            };
            if handled {
                if let Some(Picker::Calendar(c)) = &p.picker {
                    p.buf = c.text();
                }
                return Effect::None;
            }
        }
        match k.code {
            KeyCode::Esc => {
                let p = self.prompt.take().expect("prompt");
                match p.purpose {
                    Purpose::Search => {
                        self.search.clear();
                        self.refilter();
                    }
                    Purpose::LoginPass
                    | Purpose::LoginCode(_)
                    | Purpose::RecoverSecret
                    | Purpose::RecoverNew(_)
                    | Purpose::RecoverConfirm(..) => self.show_login(),
                    Purpose::SetupUser | Purpose::SetupPass(_) | Purpose::SetupConfirm(..) => {
                        self.ask("username", false, Purpose::SetupUser)
                    }
                    _ => {}
                }
            }
            KeyCode::Tab if matches!(p.purpose, Purpose::LoginPass | Purpose::RecoverSecret) => {
                self.login_method = match self.login_method {
                    LoginMethod::Password => LoginMethod::RecoveryKey,
                    LoginMethod::RecoveryKey if self.needs_code => LoginMethod::RecoveryCode,
                    _ => LoginMethod::Password,
                };
                self.auth_message = None;
                match self.login_method {
                    LoginMethod::Password => self.ask("password", true, Purpose::LoginPass),
                    LoginMethod::RecoveryKey => self.ask("recovery key (24 words)", true, Purpose::RecoverSecret),
                    LoginMethod::RecoveryCode => self.ask("recovery code", true, Purpose::RecoverSecret),
                }
            }
            KeyCode::Enter => {
                let p = self.prompt.take().expect("prompt");
                return self.submit(p);
            }
            KeyCode::Backspace => {
                p.buf.pop();
                self.prompt_changed();
            }
            KeyCode::Char('u') if ctrl => {
                p.buf.clear();
                self.prompt_changed();
            }
            KeyCode::Char('w') if ctrl => {
                let t = p.buf.trim_end().len();
                let cut = p.buf[..t].rfind(' ').map_or(0, |i| i + 1);
                p.buf.truncate(cut);
                self.prompt_changed();
            }
            KeyCode::Char('r') if ctrl && matches!(p.purpose, Purpose::Field) => {
                if let Some(f) = &self.form {
                    p.buf = f.fields[f.sel].saved.clone().unwrap_or_default();
                }
                self.prompt_changed();
            }
            KeyCode::Char('c') if ctrl => {
                self.prompt = None;
                if matches!(self.screen, Screen::Setup | Screen::Login) {
                    return Effect::Quit;
                }
            }
            KeyCode::Char(c) => {
                p.buf.push(c);
                self.prompt_changed();
            }
            _ => {}
        }
        Effect::None
    }

    fn prompt_changed(&mut self) {
        let now = self.clock.now_civil();
        let Some(p) = self.prompt.as_mut() else { return };
        if let Some(pk) = p.picker.as_mut() {
            pk.sync_from_text(&p.buf, now);
        }
        if matches!(p.purpose, Purpose::Search) {
            self.search = p.buf.clone();
            self.cursor = 0;
            self.refilter();
        }
    }

    /// What a prompt submits: for list pickers the chosen key(s), else the text.
    /// `Err(Some(text))` = the "+ create" row; `Err(None)` = nothing matches.
    fn prompt_value(p: &Prompt) -> Result<String, Option<String>> {
        match &p.picker {
            Some(Picker::List(l)) if l.multi => match l.current() {
                Some(Row::Create(t)) => Err(Some(t)),
                _ => Ok(l.selected.join(",")),
            },
            Some(Picker::List(l)) => match l.current() {
                Some(Row::Opt(i)) => Ok(l.opts[i].key.clone()),
                Some(Row::Create(t)) => Err(Some(t)),
                None if p.buf.trim().is_empty() => Ok(String::new()),
                None => Err(None),
            },
            _ => Ok(p.buf.clone()),
        }
    }

    fn submit(&mut self, p: Prompt) -> Effect {
        let text = match Self::prompt_value(&p) {
            Ok(v) => v,
            Err(Some(t)) => {
                self.create_from_picker(p, &t);
                return Effect::None;
            }
            Err(None) => {
                self.toast(format!("nothing matches \"{}\"", p.buf.trim()), true);
                self.prompt = Some(p);
                return Effect::None;
            }
        };
        let secret = || SecretString::from(text.clone());
        match p.purpose {
            Purpose::Command => return self.command(text.trim()),
            Purpose::Search => {
                self.search = text;
                self.refilter();
            }
            Purpose::SetupUser => {
                if text.trim().is_empty() {
                    self.auth_message = Some("the username can't be empty".into());
                    self.ask("username", false, Purpose::SetupUser);
                } else {
                    self.auth_message = None;
                    self.ask("password", true, Purpose::SetupPass(text.trim().to_string()));
                }
            }
            Purpose::SetupPass(user) => match password_problem(&text) {
                Some(why) => {
                    self.auth_message = Some(why.into());
                    self.ask("password", true, Purpose::SetupPass(user));
                }
                None => {
                    self.auth_message = None;
                    self.ask("password again", true, Purpose::SetupConfirm(user, secret()))
                }
            },
            Purpose::SetupConfirm(user, pass) => {
                if pass.expose_secret() != text {
                    self.auth_message = Some("the passwords don't match: try again".into());
                    self.ask("password", true, Purpose::SetupPass(user));
                } else {
                    match self.db.block_on(self.account().setup(&user, &pass)) {
                        Ok((phrase, key)) => {
                            self.username = user;
                            self.key = Some(key);
                            self.start_feeds();
                            self.auth_message = None;
                            self.screen = Screen::Secret(SecretKind::RecoveryKey, phrase);
                        }
                        Err(e) => {
                            self.auth_message = Some(format!("{e:#}"));
                            self.ask("username", false, Purpose::SetupUser);
                        }
                    }
                }
            }
            Purpose::LoginPass => {
                if self.needs_code {
                    self.ask("authenticator code", true, Purpose::LoginCode(secret()));
                } else {
                    self.try_unlock(secret(), None);
                }
            }
            Purpose::LoginCode(pass) => self.try_unlock(pass, Some(text)),
            Purpose::RecoverSecret => self.ask("new password", true, Purpose::RecoverNew(secret())),
            Purpose::RecoverNew(s) => match password_problem(&text) {
                Some(why) => {
                    self.auth_message = Some(why.into());
                    self.ask("new password", true, Purpose::RecoverNew(s));
                }
                None => self.ask("new password again", true, Purpose::RecoverConfirm(s, secret())),
            },
            Purpose::RecoverConfirm(s, new) => {
                if new.expose_secret() != text {
                    self.auth_message = Some("the passwords don't match: try again".into());
                    self.ask("new password", true, Purpose::RecoverNew(s));
                } else {
                    let acc = self.account();
                    let r = match self.login_method {
                        LoginMethod::RecoveryCode => {
                            self.db.block_on(acc.reset_with_recovery_code(s.expose_secret().trim(), &new))
                        }
                        _ => self.db.block_on(acc.reset_with_recovery_key(&s, &new)),
                    };
                    match r {
                        Ok(Ok(key)) => {
                            self.unlocked_with(key);
                            self.toast("password reset ✓", false);
                        }
                        Ok(Err(e)) => {
                            self.auth_message = Some(plain(&e));
                            self.show_login();
                        }
                        Err(e) => {
                            self.auth_message = Some(format!("{e:#}"));
                            self.show_login();
                        }
                    }
                }
            }
            Purpose::PasswdOld => self.ask("new password", true, Purpose::PasswdNew(secret())),
            Purpose::PasswdNew(old) => match password_problem(&text) {
                Some(why) => self.toast(why, true),
                None => self.ask("new password again", true, Purpose::PasswdConfirm(old, secret())),
            },
            Purpose::PasswdConfirm(old, new) => {
                if new.expose_secret() != text {
                    self.toast("the passwords don't match", true);
                } else if self.needs_code {
                    self.ask("authenticator code", true, Purpose::PasswdCode(old, new));
                } else {
                    self.change_password(old, new, None);
                }
            }
            Purpose::PasswdCode(old, new) => self.change_password(old, new, Some(text)),
            Purpose::TotpConfirm => self.totp_confirm(&text),
            Purpose::TotpOffPass => self.ask("authenticator code", true, Purpose::TotpOffCode(secret())),
            Purpose::TotpOffCode(pass) => match self.db.block_on(self.account().disable_totp(&pass, text.trim())) {
                Ok(Ok(())) => {
                    self.needs_code = false;
                    self.toast("two-factor is off", false);
                    self.reload();
                }
                Ok(Err(e)) => self.toast(plain(&e), true),
                Err(e) => self.toast(format!("{e:#}"), true),
            },
            Purpose::CodesCode => {
                let r = match &self.key {
                    Some(key) => self.db.block_on(self.account().new_recovery_codes(key, text.trim())),
                    None => return Effect::None,
                };
                match r {
                    Ok(Ok(codes)) => self.show_codes(codes),
                    Ok(Err(e)) => self.toast(plain(&e), true),
                    Err(e) => self.toast(format!("{e:#}"), true),
                }
            }
            Purpose::KeyPass => {
                if self.needs_code {
                    self.ask("authenticator code", true, Purpose::KeyCode(secret()));
                } else {
                    self.new_recovery_key(secret(), None);
                }
            }
            Purpose::KeyCode(pass) => self.new_recovery_key(pass, Some(text)),
            Purpose::SavePath => self.save_secret_to(crate::secure::expand_home(text.trim())),
            Purpose::Field => {
                let clock = self.clock.clone();
                let problem = self.form.as_mut().and_then(|f| {
                    f.stage(&text, &*clock);
                    let m = f.field_problems(f.sel).next().map(String::from)?;
                    Some(format!("{}: {m}", f.fields[f.sel].label))
                });
                if let Some(m) = problem {
                    self.toast(m, true);
                }
            }
            Purpose::Ask(tag, id) => {
                let it = id.and_then(|id| self.rows.iter().find(|r| r.id == id).cloned());
                let a = self.view().answer(&self.cx(), tag, it.as_ref(), &text);
                return self.apply(a, id);
            }
            Purpose::Sort => {
                if let Ok(i) = text.parse::<usize>() {
                    self.sort = Some((i, true));
                    self.refilter();
                }
            }
            Purpose::Filter => {
                self.status_filter = (!text.is_empty()).then_some(text);
                self.cursor = 0;
                self.refilter();
            }
            Purpose::Mode => {
                if let Ok(u) = text.parse::<uuid::Uuid>() {
                    self.activate_mode(Id(u));
                }
            }
        }
        Effect::None
    }

    /// The "+ create" row of a picker: makes the record, adds it to the options and selects it.
    fn create_from_picker(&mut self, mut p: Prompt, text: &str) {
        let Some(kind) = self.form.as_ref().and_then(|f| f.fields[f.sel].creates) else {
            self.prompt = Some(p);
            return;
        };
        match modules::account::quick_create(&self.cx(), kind, text) {
            Ok(opt) => {
                let key = opt.key.clone();
                if let Some(f) = self.form.as_mut() {
                    f.fields[f.sel].opts.push(opt.clone());
                }
                if let Some(Picker::List(l)) = p.picker.as_mut() {
                    l.opts.push(opt);
                    if l.multi {
                        l.selected.push(key);
                        l.filter.clear();
                        l.cursor = 0;
                        p.buf.clear();
                        self.prompt = Some(p);
                        self.toast(format!("created \"{text}\": [Enter] to finish"), false);
                        return;
                    }
                }
                let clock = self.clock.clone();
                if let Some(f) = self.form.as_mut() {
                    f.stage(&key, &*clock);
                }
                self.toast(format!("created \"{text}\""), false);
            }
            Err(e) => {
                self.toast(e, true);
                self.prompt = Some(p);
            }
        }
    }

    fn try_unlock(&mut self, pass: SecretString, code: Option<String>) {
        match self.db.block_on(self.account().unlock(&pass, code.as_deref())) {
            Ok(Ok(key)) => self.unlocked_with(key),
            Ok(Err(e)) => {
                self.auth_message = Some(plain(&e));
                self.show_login();
            }
            Err(e) => {
                self.auth_message = Some(format!("{e:#}"));
                self.show_login();
            }
        }
    }

    fn change_password(&mut self, old: SecretString, new: SecretString, code: Option<String>) {
        match self.db.block_on(self.account().change_password(&old, &new, code.as_deref())) {
            Ok(Ok(())) => {
                self.toast("password changed ✓", false);
                self.reload();
            }
            Ok(Err(e)) => self.toast(plain(&e), true),
            Err(e) => self.toast(format!("{e:#}"), true),
        }
    }

    fn new_recovery_key(&mut self, pass: SecretString, code: Option<String>) {
        match self.db.block_on(self.account().new_recovery_key(&pass, code.as_deref())) {
            Ok(Ok(phrase)) => self.screen = Screen::Secret(SecretKind::RecoveryKey, phrase),
            Ok(Err(e)) => self.toast(plain(&e), true),
            Err(e) => self.toast(format!("{e:#}"), true),
        }
    }

    fn show_codes(&mut self, codes: Vec<SecretString>) {
        let text = codes.iter().map(|c| c.expose_secret().to_string()).collect::<Vec<_>>().join("\n");
        self.screen = Screen::Secret(SecretKind::RecoveryCodes, SecretString::from(text));
    }

    fn totp_confirm(&mut self, code: &str) {
        let Some(en) = self.enrollment.take() else { return };
        let r = match &self.key {
            Some(key) => self.db.block_on(self.account().confirm_totp(key, en, code.trim())),
            None => return,
        };
        match r {
            Ok(Ok(codes)) => {
                self.needs_code = true;
                self.show_codes(codes);
                self.toast("two-factor is on ✓", false);
            }
            Ok(Err(e)) => {
                self.toast(format!("{}: start again with [t]", plain(&e)), true);
                self.screen = Screen::Main;
            }
            Err(e) => {
                self.toast(format!("{e:#}"), true);
                self.screen = Screen::Main;
            }
        }
    }

    fn app_cmd(&mut self, cmd: AppCmd) {
        match cmd {
            AppCmd::Passwd => self.ask("current password", true, Purpose::PasswdOld),
            AppCmd::EnableTotp => {
                let r = match &self.key {
                    Some(key) => self.db.block_on(self.account().begin_totp(key)),
                    None => return,
                };
                match r {
                    Ok(Ok(en)) => {
                        let qr = qr_rows(en.uri.expose_secret());
                        let base32 = SecretString::from(en.base32.expose_secret().to_string());
                        self.enrollment = Some(en);
                        self.screen = Screen::Totp { qr, base32 };
                        self.ask("6-digit code from the app", false, Purpose::TotpConfirm);
                    }
                    Ok(Err(_)) => self.toast("two-factor is already on", true),
                    Err(e) => self.toast(format!("{e:#}"), true),
                }
            }
            AppCmd::DisableTotp => {
                if self.needs_code {
                    self.ask("password", true, Purpose::TotpOffPass);
                } else {
                    self.toast("two-factor is already off", true);
                }
            }
            AppCmd::RecoveryCodes => {
                if self.needs_code {
                    self.ask("authenticator code", true, Purpose::CodesCode);
                } else {
                    self.toast("recovery codes come with two-factor: turn it on with [t]", true);
                }
            }
            AppCmd::RecoveryKey => self.ask("password", true, Purpose::KeyPass),
            AppCmd::ActivateMode(id) => self.activate_mode(id),
            AppCmd::Sync => self.sync_now(),
            AppCmd::Purge(rec, id, title) => {
                self.confirm = Some(Confirm {
                    key: 'D',
                    question: format!("delete \"{title}\" forever?"),
                    yes: "delete",
                    no: "cancel",
                    action: ConfirmAction::Purge(rec, id, title),
                });
            }
        }
    }

    fn activate_mode(&mut self, id: Id) {
        match self.db.write(async |tx| tx.activate_mode(id).await) {
            Ok(m) => {
                self.toast(format!("mode: {}", m.name.as_str()), false);
                self.reload_modes();
                if !self.enabled(self.module().module) {
                    self.cur = self.modules.iter().position(|m| m.module == Module::Account).unwrap_or(0);
                    self.subs[self.cur] = 0;
                }
                self.reload();
            }
            Err(e) => self.toast(store_msg(&e), true),
        }
    }

    /// Result of a clipboard copy.
    pub fn copied(&mut self, r: Result<&'static str, String>) {
        match r {
            Ok(m) => {
                let warn = if matches!(self.screen, Screen::Secret(..)) { " — clear it after pasting" } else { "" };
                self.toast(format!("{m}{warn}"), false)
            }
            Err(e) => self.toast(e, true),
        }
    }

    /// Result of the Save dialog: a path, cancelled (`Ok(None)`), or no dialog available
    /// (`Err`), in which case the path is asked on the command line.
    pub fn dialog_done(&mut self, r: Result<Option<PathBuf>, String>) {
        match r {
            Ok(Some(p)) => self.save_secret_to(p),
            Ok(None) => self.toast("not saved", false),
            Err(why) => {
                self.toast(format!("{why}: type where to save it"), false);
                let mut suggested =
                    directories::UserDirs::new().map(|u| u.home_dir().to_path_buf()).unwrap_or_default();
                suggested.push(match self.secret_to_save.as_ref().map(|s| s.0) {
                    Some(SecretKind::RecoveryCodes) => "idazmahai-recovery-codes.txt",
                    _ => "idazmahai-recovery-key.txt",
                });
                self.prompt = Some(Prompt {
                    label: "save to".into(),
                    buf: suggested.display().to_string(),
                    masked: false,
                    purpose: Purpose::SavePath,
                    picker: None,
                    hint: "a file path that doesn't exist yet",
                });
            }
        }
    }

    fn save_secret_to(&mut self, path: PathBuf) {
        let Some((kind, s)) = &self.secret_to_save else { return };
        let header = match kind {
            SecretKind::RecoveryKey => {
                "Idazmahai recovery key. Keep it offline: anyone with these words can reset your password."
            }
            SecretKind::RecoveryCodes => "Idazmahai recovery codes. Each works once. Keep them offline.",
        };
        let body = format!("{header}\nAccount: {}\n\n{}", self.username, s.expose_secret());
        match crate::secure::write_secret(&path, &body) {
            Ok(()) => self.toast(format!("saved to {}", path.display()), false),
            Err(e) => self.toast(format!("could not save to {}: {e}", path.display()), true),
        }
    }

    // ──────────────────────────── commands ────────────────────────────

    fn command(&mut self, cmd: &str) -> Effect {
        let (name, arg) = cmd.split_once(' ').map_or((cmd, ""), |(a, b)| (a, b.trim()));
        match name {
            "" => {}
            "q" | "quit" => {
                if self.form.as_ref().is_some_and(Form::dirty) {
                    self.quit_form(true);
                } else {
                    return Effect::Quit;
                }
            }
            "q!" | "qa!" => return Effect::Quit,
            "w" | "write" => {
                if self.form.is_some() {
                    self.save();
                } else {
                    self.toast("nothing to save", false);
                }
            }
            "wq" | "x" => {
                if self.form.is_none() || self.save() {
                    return Effect::Quit;
                }
            }
            "lock" => self.lock(),
            "sync" => self.sync_now(),
            "feeds" if arg == "check" => {
                let Some(net) = &self.net else { return Effect::None };
                let dir = self.db.path().parent().map(|p| p.join("feeds-check")).unwrap_or_default();
                let results = crate::feeds::jobs::check(&self.db, net, &dir);
                let mut bad = 0;
                for (name, r) in &results {
                    match r {
                        Ok(m) => self.messages.push(format!("{name}: {m}")),
                        Err(e) => {
                            bad += 1;
                            self.messages.push(format!("✗ {name}: {e}"));
                        }
                    }
                }
                self.toast(
                    format!(
                        "feeds check: {} ok, {bad} failed; replies in {} (:messages)",
                        results.len() - bad,
                        dir.display()
                    ),
                    bad > 0,
                );
            }
            "help" | "h" => self.help = true,
            "messages" | "mes" => {
                let last: Vec<_> = self.messages.iter().rev().take(5).cloned().collect();
                let text = if last.is_empty() { "no messages".to_string() } else { last.join(" · ") };
                self.toast = Some((text, false, Instant::now()));
            }
            "mode" => match self.modes.iter().find(|m| m.name.as_str().eq_ignore_ascii_case(arg)) {
                Some(m) => self.activate_mode(m.meta.id),
                None => {
                    let names: Vec<_> = self.modes.iter().map(|m| m.name.as_str().to_lowercase()).collect();
                    self.toast(format!("modes: {}", names.join(", ")), true);
                }
            },
            "new" => {
                if let Some(i) = self
                    .modules
                    .iter()
                    .position(|m| !arg.is_empty() && m.name.to_lowercase().starts_with(&arg.to_lowercase()))
                {
                    self.goto(i);
                }
                self.open_new();
            }
            "trash" | "archive" | "unarchive" if !self.view().lifecycle() => self.toast("not available here", true),
            "trash" => self.lifecycle(Op::Trash),
            "archive" => self.lifecycle(Op::Archive),
            "unarchive" => self.lifecycle(Op::Unarchive),
            "restore" => {
                if let Some(i) = self.modules.iter().position(|m| m.module == Module::Account) {
                    self.goto(i);
                    self.set_sub(self.module().views.len() - 1);
                }
            }
            "passwd" | "password" => self.app_cmd(AppCmd::Passwd),
            "set" => match arg {
                "nu" | "number" => self.line_numbers = LineNumbers::Absolute,
                "rnu" | "relativenumber" => self.line_numbers = LineNumbers::Relative,
                "nonu" | "nonumber" => self.line_numbers = LineNumbers::Off,
                _ => self.toast(format!("unknown option: {arg}"), true),
            },
            other => self.toast(format!("not a command: {other}"), true),
        }
        Effect::None
    }

    /// Key hints for the status line: `(key, action)`.
    pub fn hints(&self) -> Vec<(&'static str, &'static str)> {
        if let Some(p) = &self.prompt {
            let mut v = match &p.picker {
                Some(Picker::Calendar(c)) if c.time.is_some() => {
                    vec![("←→↑↓", "day/week"), ("PgUp/PgDn", "month"), ("Shift+arrows", "time"), ("Home", "today")]
                }
                Some(Picker::Calendar(_)) => vec![("←→↑↓", "day/week"), ("PgUp/PgDn", "month"), ("Home", "today")],
                Some(Picker::List(l)) if l.multi => vec![("↑↓", "move"), ("Space", "toggle")],
                Some(Picker::List(_)) => vec![("↑↓", "move")],
                None => vec![],
            };
            v.extend(match p.purpose {
                Purpose::Search => vec![("Enter", "keep"), ("Esc", "clear")],
                Purpose::LoginPass | Purpose::RecoverSecret => vec![("Enter", "unlock"), ("Tab", "forgot password")],
                Purpose::Field => vec![("Enter", "set"), ("Esc", "cancel"), ("Ctrl-r", "saved value")],
                _ => vec![("Enter", "ok"), ("Esc", "cancel")],
            });
            return v;
        }
        if self.form.is_some() {
            return vec![
                ("j/k", "field"),
                ("Enter", "edit"),
                ("E", "$EDITOR"),
                ("x", "clear"),
                ("u/U", "undo"),
                ("w", "save"),
                ("q", "discard"),
            ];
        }
        let mut v = vec![];
        if !self.view().paged() {
            v.push(("n", "new"));
            if !self.rows.is_empty() {
                v.push(("e", "edit"));
            }
        }
        v.extend(self.view().keys());
        if self.view().lifecycle() && !self.rows.is_empty() {
            v.push(("d", "trash"));
        }
        v.push(("?", "help"));
        v
    }
}

/// The QR code of `data` as rows of half-block characters (two modules per row), with a
/// quiet zone. Light modules are drawn as blocks so the code scans on dark terminals.
pub fn qr_rows(data: &str) -> Vec<String> {
    let Ok(code) = qrcode::QrCode::new(data.as_bytes()) else {
        return vec!["(QR code unavailable: type the text secret instead)".into()];
    };
    let w = code.width() as isize;
    let colors = code.to_colors();
    let dark =
        |x: isize, y: isize| x >= 0 && y >= 0 && x < w && y < w && colors[(y * w + x) as usize] == qrcode::Color::Dark;
    let q = 2;
    let mut rows = vec![];
    let mut y = -q;
    while y < w + q {
        let s: String = (-q..w + q)
            .map(|x| match (!dark(x, y), !dark(x, y + 1)) {
                (true, true) => '█',
                (true, false) => '▀',
                (false, true) => '▄',
                (false, false) => ' ',
            })
            .collect();
        rows.push(s);
        y += 2;
    }
    rows
}

/// Minimal rule for new passwords (the core only requires non-empty).
pub fn password_problem(p: &str) -> Option<&'static str> {
    (p.chars().count() < 8).then_some("use at least 8 characters")
}
