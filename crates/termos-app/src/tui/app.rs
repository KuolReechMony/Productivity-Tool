//! The UI state machine. [`App::key`] turns one key press into state changes and, at most, one
//! [`Effect`] for the run loop (quit, or suspend for `$EDITOR`). Nothing here touches the
//! terminal, so the whole flow is testable with a fake clock and a temp database.

use std::sync::Arc;
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use secrecy::{ExposeSecret, SecretString};
use termos_core::Id;
use termos_core::events::{AnyEvent, EventData};
use termos_core::settings::{Mode, Module};
use termos_core::tasks::{AnyTask, OpenTaskState, Task, TaskData};
use termos_core::time::Clock;
use termos_core::wikis::Wiki;
use termos_core::{DomainError, DomainResult};
use termos_store::queries::{EventView, TaskView, TrashItem};
use termos_store::{StoreError, StoreResult, WriteTx};
use termos_vault::{DataKey, Vault};

use super::forms::{EditSession, Plan, domain_lines};
use crate::account::Account;
use crate::data::Db;
use crate::input::{parse_date, parse_datetime};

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
}

/// Which full screen is showing.
#[derive(Debug)]
pub enum Screen {
    /// First run: create the account.
    Setup,
    /// The 24-word recovery key, shown once after setup or a key-based reset.
    RecoveryKey(SecretString),
    /// Locked: log in (or recover).
    Login,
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
    /// Forgotten password: one recovery code, then a new password (two-factor accounts).
    RecoveryCode,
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
    /// `:passwd`: current password.
    PasswdOld,
    /// `:passwd`: new password.
    PasswdNew(SecretString),
    /// `:passwd`: new password again.
    PasswdConfirm(SecretString, SecretString),
    /// `:passwd` with two-factor: authenticator code.
    PasswdCode(SecretString, SecretString),
    /// Editing the selected field of the edit session.
    Field,
    /// Reason for `W` (wait).
    WaitReason(Id),
    /// Next review date for `R` (blank = none).
    NextReview(Id),
    /// Due date of the task created by `O` (reopen as new).
    ReopenDue(Id),
    /// Typed confirmation for purge.
    Purge(&'static str, Id, String),
    /// `y`/`n` before discarding unsaved changes; `true` = then quit.
    Discard(bool),
}

/// The command line while it collects input.
#[derive(Debug)]
pub struct Prompt {
    /// Prompt label (`due date`).
    pub label: String,
    /// What has been typed.
    pub buf: String,
    /// Show `•` instead of the text.
    pub masked: bool,
    /// What happens on `Enter`.
    pub purpose: Purpose,
}

/// List rows of the current module and sub-view.
#[derive(Debug, Clone)]
pub enum Rows {
    /// Tasks.
    Tasks(Vec<TaskData>),
    /// Events.
    Events(Vec<EventData>),
    /// Wiki pages.
    Wikis(Vec<Wiki>),
    /// Account → Profile (label, value).
    Profile(Vec<(String, String)>),
    /// Account → Modes.
    Modes(Vec<Mode>),
    /// Account → Trash.
    Trash(Vec<TrashItem>),
    /// A module that isn't in v0 yet.
    NotYet,
}

impl Rows {
    /// Number of rows.
    pub fn len(&self) -> usize {
        match self {
            Rows::Tasks(v) => v.len(),
            Rows::Events(v) => v.len(),
            Rows::Wikis(v) => v.len(),
            Rows::Profile(v) => v.len(),
            Rows::Modes(v) => v.len(),
            Rows::Trash(v) => v.len(),
            Rows::NotYet => 0,
        }
    }
    /// True if there are no rows.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// Title of row `i`, for search and yank.
    pub fn title(&self, i: usize) -> String {
        match self {
            Rows::Tasks(v) => v[i].title.as_str().into(),
            Rows::Events(v) => v[i].title.as_str().into(),
            Rows::Wikis(v) => v[i].title.as_str().into(),
            Rows::Profile(v) => format!("{} {}", v[i].0, v[i].1),
            Rows::Modes(v) => v[i].name.as_str().into(),
            Rows::Trash(v) => v[i].title.clone(),
            Rows::NotYet => String::new(),
        }
    }
}

/// Every module in rail order, with its key, label and fallback icon (`01-ui.md` §4.1).
pub const RAIL: [(Module, char, &str, &str); 11] = [
    (Module::Tasks, 't', "TSK", "✓"),
    (Module::Events, 'e', "EVT", "◷"),
    (Module::Finance, 'f', "FIN", "$"),
    (Module::Career, 'j', "JOB", "◆"),
    (Module::College, 'c', "EDU", "Δ"),
    (Module::Nutrition, 'n', "FOD", "◉"),
    (Module::Wikis, 'w', "WIK", "§"),
    (Module::Checklists, 'k', "CHK", "≡"),
    (Module::Inventory, 'i', "INV", "■"),
    (Module::Feeds, 'F', "FED", "≈"),
    (Module::Account, 'a', "ACC", "⚙"),
];

/// Sub-view names of a module.
pub fn sub_views(m: Module) -> &'static [&'static str] {
    match m {
        Module::Tasks => &["Open", "Done", "Cancelled", "All"],
        Module::Events => &["Upcoming", "Past", "Cancelled"],
        Module::Account => &["Profile", "Modes", "Trash"],
        _ => &[""],
    }
}

/// Upper-case display name of a module.
pub fn module_name(m: Module) -> String {
    format!("{m:?}").to_uppercase()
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

/// A trash that `u` can still undo.
#[derive(Debug, Clone)]
struct Undo {
    record_type: &'static str,
    id: Id,
    title: String,
    at: Instant,
}

/// The whole UI state.
pub struct App {
    db: Db,
    clock: Arc<dyn Clock>,
    vault: Vault,
    /// Current screen.
    pub screen: Screen,
    /// Login method on the Login screen.
    pub login_method: LoginMethod,
    /// Lines shown in the auth box under the prompt (errors, hints).
    pub auth_message: Option<String>,
    /// Two-factor is enabled for the account.
    pub needs_code: bool,
    /// Username, once known.
    pub username: String,
    key: Option<DataKey>,
    /// The command line, when collecting input.
    pub prompt: Option<Prompt>,
    /// Current module.
    pub module: Module,
    /// Current sub-view index.
    pub sub: usize,
    /// Rows of the current list (after the search filter).
    pub rows: Rows,
    /// Selected row.
    pub cursor: usize,
    /// Right pane shows Details.
    pub details: bool,
    /// The open edit session.
    pub edit: Option<EditSession>,
    /// Live search filter.
    pub filter: String,
    /// Modes (rail order) and the active one.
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
    /// Recent history of the selected record (action, µs) for the Details pane.
    pub history: Vec<(String, i64)>,
    pending_g: bool,
    count: Option<usize>,
    undo: Option<Undo>,
}

impl App {
    /// Opens the app on `db`: Setup on first run, otherwise Login.
    pub fn new(db: Db, vault: Vault, line_numbers: LineNumbers) -> anyhow::Result<Self> {
        let clock: Arc<dyn Clock> = db.store().clock_arc();
        let mut app = Self {
            db,
            clock,
            vault,
            screen: Screen::Login,
            login_method: LoginMethod::Password,
            auth_message: None,
            needs_code: false,
            username: String::new(),
            key: None,
            prompt: None,
            module: Module::Tasks,
            sub: 0,
            rows: Rows::NotYet,
            cursor: 0,
            details: false,
            edit: None,
            filter: String::new(),
            modes: vec![],
            active_mode: None,
            toast: None,
            messages: vec![],
            help: false,
            line_numbers,
            history: vec![],
            pending_g: false,
            count: None,
            undo: None,
        };
        let auth = app.db.block_on(app.account().load())?;
        match auth {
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

    /// The database (tests inspect it).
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

    fn ask(&mut self, label: &str, masked: bool, purpose: Purpose) {
        self.prompt = Some(Prompt { label: label.into(), buf: String::new(), masked, purpose });
    }

    fn ask_with(&mut self, label: &str, buf: String, purpose: Purpose) {
        self.prompt = Some(Prompt { label: label.into(), buf, masked: false, purpose });
    }

    /// Shows a toast (and records it in `:messages`).
    pub fn toast(&mut self, msg: impl Into<String>, error: bool) {
        let m = msg.into();
        self.messages.push(if error { format!("✗ {m}") } else { m.clone() });
        self.toast = Some((m, error, Instant::now()));
    }

    fn fail(&mut self, e: &StoreError) {
        let msg = match e {
            StoreError::Domain(d) => domain_lines(d).join("; "),
            other => other.to_string(),
        };
        self.toast(msg, true);
    }

    /// Locks the app: forgets the data key and shows the login box. An open edit session is
    /// kept and is still there after unlocking (`01-ui.md` §9).
    pub fn lock(&mut self) {
        if self.key.is_none() {
            return;
        }
        self.key = None;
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
        self.screen = Screen::Main;
        self.auth_message = None;
        self.prompt = None;
        // Series instances due by now (G-rules); errors are shown but don't block the UI.
        if let Err(e) = self.db.write(async |tx: &mut WriteTx<'_>| tx.generate_all().await) {
            self.fail(&e);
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
            Err(e) => self.fail(&e),
        }
    }

    /// True if `m` is enabled by the active mode (**MD4**).
    pub fn enabled(&self, m: Module) -> bool {
        m == Module::Account || self.active_mode.as_ref().is_none_or(|a| a.modules.contains(&m))
    }

    /// Reloads the current list, keeping the cursor in range.
    pub fn reload(&mut self) {
        let rows = match self.load_rows() {
            Ok(r) => r,
            Err(e) => {
                self.fail(&e);
                Rows::NotYet
            }
        };
        self.rows = self.apply_filter(rows);
        if self.cursor >= self.rows.len() {
            self.cursor = self.rows.len().saturating_sub(1);
        }
        self.load_history();
    }

    fn load_rows(&self) -> StoreResult<Rows> {
        Ok(match self.module {
            Module::Tasks => Rows::Tasks(
                self.db.tasks([TaskView::Open, TaskView::Done, TaskView::Cancelled, TaskView::All][self.sub])?,
            ),
            Module::Events => {
                Rows::Events(self.db.events([EventView::Upcoming, EventView::Past, EventView::Cancelled][self.sub])?)
            }
            Module::Wikis => Rows::Wikis(self.db.wikis()?),
            Module::Account => match self.sub {
                0 => Rows::Profile(self.profile()?),
                1 => Rows::Modes(self.db.modes()?.0),
                _ => Rows::Trash(self.db.trash()?),
            },
            _ => Rows::NotYet,
        })
    }

    fn profile(&self) -> StoreResult<Vec<(String, String)>> {
        let stats = self.db.block_on(async {
            let mut c = self.db.store().read().await?;
            termos_store::queries::stats(&mut c).await
        })?;
        let mut v = vec![
            ("Username".to_string(), self.username.clone()),
            (
                "Two-factor".to_string(),
                if self.needs_code { "on".into() } else { "off (not configurable in v0)".into() },
            ),
            ("Time zone".to_string(), self.clock.tz().iana_name().unwrap_or("fixed offset").to_string()),
            ("Mode".to_string(), self.active_mode.as_ref().map(|m| m.name.as_str().to_string()).unwrap_or_default()),
        ];
        for (k, n) in stats {
            v.push((format!("{} ", k[..1].to_uppercase()) + &k[1..], n.to_string()));
        }
        v.push(("Password".into(), ":passwd to change".into()));
        Ok(v)
    }

    fn apply_filter(&self, rows: Rows) -> Rows {
        if self.filter.is_empty() {
            return rows;
        }
        let f = self.filter.to_lowercase();
        let keep = |t: &str| t.to_lowercase().contains(&f);
        match rows {
            Rows::Tasks(v) => Rows::Tasks(v.into_iter().filter(|r| keep(r.title.as_str())).collect()),
            Rows::Events(v) => Rows::Events(v.into_iter().filter(|r| keep(r.title.as_str())).collect()),
            Rows::Wikis(v) => Rows::Wikis(v.into_iter().filter(|r| keep(r.title.as_str())).collect()),
            Rows::Trash(v) => Rows::Trash(v.into_iter().filter(|r| keep(&r.title)).collect()),
            Rows::Modes(v) => Rows::Modes(v.into_iter().filter(|r| keep(r.name.as_str())).collect()),
            other => other,
        }
    }

    fn selected_id(&self) -> Option<(&'static str, Id)> {
        if self.rows.is_empty() {
            return None;
        }
        let i = self.cursor;
        Some(match &self.rows {
            Rows::Tasks(v) => ("Task", v[i].meta.id),
            Rows::Events(v) => ("Event", v[i].meta.id),
            Rows::Wikis(v) => ("Wiki", v[i].meta.id),
            Rows::Modes(v) => ("Mode", v[i].meta.id),
            Rows::Trash(v) => (v[i].record_type, v[i].id),
            _ => return None,
        })
    }

    fn load_history(&mut self) {
        self.history = match self.selected_id() {
            Some(("Task", id)) => self.db.history::<TaskData>(id, 6).unwrap_or_default(),
            Some(("Event", id)) => self.db.history::<EventData>(id, 6).unwrap_or_default(),
            Some(("Wiki", id)) => self.db.history::<Wiki>(id, 6).unwrap_or_default(),
            _ => vec![],
        };
    }

    /// Switches module (refused with a toast when the mode disables it, **MD4**).
    pub fn goto(&mut self, m: Module) {
        if !self.enabled(m) {
            let mode = self.active_mode.as_ref().map(|a| a.name.as_str().to_uppercase()).unwrap_or_default();
            self.toast(format!("{} is off in {mode} mode (:mode <name>)", module_name(m).to_lowercase()), true);
            return;
        }
        if self.edit.is_some() {
            self.toast("finish the edit first (w save, q discard)", true);
            return;
        }
        self.module = m;
        self.sub = 0;
        self.cursor = 0;
        self.details = false;
        self.filter.clear();
        self.reload();
    }

    fn move_cursor(&mut self, delta: isize) {
        let n = self.rows.len();
        if n == 0 {
            return;
        }
        self.cursor = (self.cursor as isize + delta).clamp(0, n as isize - 1) as usize;
        self.load_history();
    }

    /// Called after a periodic tick: expires the toast.
    pub fn tick(&mut self) {
        if self.toast.as_ref().is_some_and(|t| t.2.elapsed() > TOAST_FOR) {
            self.toast = None;
        }
    }

    // ─────────────────────────────── keys ───────────────────────────────

    /// Handles one key press.
    pub fn key(&mut self, k: KeyEvent) -> Effect {
        if k.code == KeyCode::Char('c')
            && k.modifiers.contains(KeyModifiers::CONTROL)
            && !matches!(self.screen, Screen::Main)
        {
            return Effect::Quit;
        }
        if self.prompt.is_some() {
            return self.prompt_key(k);
        }
        match self.screen {
            Screen::RecoveryKey(_) => {
                if k.code == KeyCode::Enter {
                    self.screen = Screen::Main;
                    self.reload_modes();
                    self.reload();
                }
                Effect::None
            }
            Screen::Setup | Screen::Login => {
                // Only reachable if the prompt was dismissed; bring it back.
                if matches!(self.screen, Screen::Login) {
                    self.show_login();
                } else {
                    self.ask("username", false, Purpose::SetupUser);
                }
                Effect::None
            }
            Screen::Main => {
                if self.help {
                    self.help = false;
                    return Effect::None;
                }
                if self.edit.is_some() { self.edit_key(k) } else { self.normal_key(k) }
            }
        }
    }

    fn normal_key(&mut self, k: KeyEvent) -> Effect {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        if self.pending_g {
            self.pending_g = false;
            if let KeyCode::Char(c) = k.code {
                if c == 'g' {
                    self.cursor = 0;
                    self.load_history();
                } else if let Some(m) = RAIL.iter().find(|r| r.1 == c) {
                    self.goto(m.0);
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
        let half = 10;
        match k.code {
            KeyCode::Char('d') if ctrl => self.move_cursor(half),
            KeyCode::Char('u') if ctrl => self.move_cursor(-half),
            KeyCode::Char('l') if ctrl => {}
            KeyCode::Char('c') if ctrl => self.toast("type :q to quit", false),
            KeyCode::Char('j') | KeyCode::Down => self.move_cursor(n),
            KeyCode::Char('k') | KeyCode::Up => self.move_cursor(-n),
            KeyCode::Char('g') => self.pending_g = true,
            KeyCode::Char('G') | KeyCode::End => {
                self.cursor = self.rows.len().saturating_sub(1);
                self.load_history();
            }
            KeyCode::Home => {
                self.cursor = 0;
                self.load_history();
            }
            KeyCode::Char(']') => self.cycle_sub(1),
            KeyCode::Char('[') => self.cycle_sub(-1),
            KeyCode::Char(':') => self.ask(":", false, Purpose::Command),
            KeyCode::Char('/') => {
                let f = self.filter.clone();
                self.ask_with("/", f, Purpose::Search)
            }
            KeyCode::Char('?') => self.help = true,
            KeyCode::Char('L') => self.lock(),
            KeyCode::Char('m') => self.goto_sub(Module::Account, 1),
            KeyCode::Enter => self.enter(),
            KeyCode::Esc => {
                self.details = false;
                if !self.filter.is_empty() {
                    self.filter.clear();
                    self.reload();
                }
            }
            KeyCode::Char('e') => self.open_edit(false),
            KeyCode::Char('n') => self.open_edit(true),
            KeyCode::Char('d') => self.trash(),
            KeyCode::Char('u') => self.undo_trash(),
            KeyCode::Char(c) => self.action(c),
            _ => {}
        }
        Effect::None
    }

    fn cycle_sub(&mut self, d: isize) {
        let n = sub_views(self.module).len() as isize;
        if n <= 1 {
            return;
        }
        self.sub = (self.sub as isize + d).rem_euclid(n) as usize;
        self.cursor = 0;
        self.reload();
    }

    fn goto_sub(&mut self, m: Module, sub: usize) {
        self.goto(m);
        if self.module == m {
            self.sub = sub;
            self.reload();
        }
    }

    fn enter(&mut self) {
        if let Rows::Modes(v) = &self.rows
            && let Some(m) = v.get(self.cursor)
        {
            let id = m.meta.id;
            let name = m.name.as_str().to_string();
            match self.db.write(async |tx: &mut WriteTx<'_>| tx.activate_mode(id).await) {
                Ok(_) => {
                    self.toast(format!("mode: {name}"), false);
                    self.reload_modes();
                    self.reload();
                }
                Err(e) => self.fail(&e),
            }
            return;
        }
        if !self.rows.is_empty() {
            self.details = true;
        }
    }

    fn open_edit(&mut self, new: bool) {
        let c = &*self.clock;
        let s = match (self.module, new) {
            (Module::Tasks, true) => EditSession::task(None, c),
            (Module::Events, true) => EditSession::event(None, c),
            (Module::Wikis, true) => EditSession::wiki(None, c),
            (_, true) => return self.toast("nothing to create here in v0", true),
            (_, false) => {
                let r = match self.selected_id() {
                    Some(("Task", id)) => self
                        .db
                        .block_on(async {
                            let mut tx = self.db.store().write().await?;
                            tx.load_task(id).await
                        })
                        .map(|t| EditSession::task(Some(t), c)),
                    Some(("Event", id)) if self.module == Module::Events => self
                        .db
                        .block_on(async {
                            let mut tx = self.db.store().write().await?;
                            tx.load_event(id).await
                        })
                        .map(|e| EditSession::event(Some(e), c)),
                    Some(("Wiki", id)) if self.module == Module::Wikis => match self.db.get::<Wiki>(id) {
                        Ok(Some(w)) => Ok(EditSession::wiki(Some(w), c)),
                        Ok(None) => return,
                        Err(e) => Err(e),
                    },
                    _ => return,
                };
                match r {
                    Ok(s) => s,
                    Err(e) => return self.fail(&e),
                }
            }
        };
        self.edit = Some(s);
        self.details = false;
    }

    // ───────────────────────── list actions ─────────────────────────

    fn action(&mut self, c: char) {
        match (self.module, c) {
            (Module::Tasks, 's') => self.task_do("start", |_, _| unreachable!()),
            (Module::Tasks, 'c') => self.task_do("complete", |t, c| match t {
                AnyTask::InProgress(t) => Ok(t.try_complete(c)?.into_data()),
                AnyTask::Waiting(t) => Ok(t.try_complete(c)?.into_data()),
                other => Err(DomainError::wrong_state(other.status(), "complete")),
            }),
            (Module::Tasks, 'r') => {
                self.task_do("resume", |t, c| Ok(t.into_waiting("resume")?.try_resume(c)?.into_data()))
            }
            (Module::Tasks, 'C') => self.task_do("cancel", |t, c| match t {
                AnyTask::Todo(t) => cancel(t, c),
                AnyTask::InProgress(t) => cancel(t, c),
                AnyTask::Waiting(t) => cancel(t, c),
                other => Err(DomainError::wrong_state(other.status(), "cancel")),
            }),
            (Module::Tasks, 'W') => {
                if let Some(("Task", id)) = self.selected_id() {
                    self.ask("waiting on", false, Purpose::WaitReason(id));
                }
            }
            (Module::Tasks, 'R') => {
                if let Some(("Task", id)) = self.selected_id() {
                    self.ask("next review date (blank = none)", false, Purpose::NextReview(id));
                }
            }
            (Module::Tasks, 'O') => {
                if let Some(("Task", id)) = self.selected_id() {
                    self.ask("due date of the reopened task", false, Purpose::ReopenDue(id));
                }
            }
            (Module::Events, 'a') => self.event_do("mark_attended", |e, c| {
                Ok(e.into_planned("mark attended")?.try_mark_attended(c)?.into_data())
            }),
            (Module::Events, 'A') => self.event_do("unmark_attended", |e, c| {
                Ok(e.into_planned("unmark attended")?.try_unmark_attended(c)?.into_data())
            }),
            (Module::Events, 'C') => {
                self.event_do("cancel", |e, c| Ok(e.into_planned("cancel")?.try_cancel(c)?.into_data()))
            }
            (Module::Events, 'r') => {
                self.event_do("reinstate", |e, c| Ok(e.into_cancelled("reinstate")?.try_reinstate(c)?.into_data()))
            }
            (Module::Account, 'r') if self.sub == 2 => self.restore(),
            (Module::Account, 'D') if self.sub == 2 => {
                if let Rows::Trash(v) = &self.rows
                    && let Some(t) = v.get(self.cursor)
                {
                    let p = Purpose::Purge(t.record_type, t.id, t.title.clone());
                    let label = format!("purge \"{}\" forever? type its title", t.title);
                    self.ask(&label, false, p);
                }
            }
            _ => {}
        }
    }

    /// Loads the selected task, runs `f` and saves the result with `action`.
    fn task_do(&mut self, action: &'static str, f: impl FnOnce(AnyTask, &dyn Clock) -> DomainResult<TaskData>) {
        let Some(("Task", id)) = self.selected_id() else { return };
        let clock = self.clock.clone();
        let r = self.db.write(async |tx: &mut WriteTx<'_>| {
            if action == "start" {
                return tx.start_task(id).await.map(|_| ());
            }
            let t = tx.load_task(id).await?;
            let before = t.data().clone();
            let after = f(t, &*clock)?;
            tx.save_task(action, &before, &after).await
        });
        self.after_action(action, r);
    }

    fn event_do(&mut self, action: &'static str, f: impl FnOnce(AnyEvent, &dyn Clock) -> DomainResult<EventData>) {
        let Some(("Event", id)) = self.selected_id() else { return };
        let clock = self.clock.clone();
        let r = self.db.write(async |tx: &mut WriteTx<'_>| {
            let e = tx.load_event(id).await?;
            let before = e.data().clone();
            let after = f(e, &*clock)?;
            tx.save_event(action, &before, &after).await
        });
        self.after_action(action, r);
    }

    fn after_action(&mut self, action: &str, r: StoreResult<()>) {
        match r {
            Ok(()) => {
                self.toast(format!("✓ {}", action.replace('_', " ")), false);
                self.reload();
            }
            Err(e) => self.fail(&e),
        }
    }

    fn trash(&mut self) {
        let Some((rt, id)) = self.selected_id() else { return };
        if !matches!(rt, "Task" | "Event" | "Wiki") || self.module == Module::Account {
            return;
        }
        let title = self.rows.title(self.cursor);
        let r = self.db.write(async |tx: &mut WriteTx<'_>| match rt {
            "Task" => tx.trash::<TaskData>(id).await.map(|_| ()),
            "Event" => tx.trash::<EventData>(id).await.map(|_| ()),
            _ => tx.trash::<Wiki>(id).await.map(|_| ()),
        });
        match r {
            Ok(()) => {
                self.toast(format!("trashed \"{title}\" · u undo"), false);
                self.undo = Some(Undo { record_type: rt, id, title, at: Instant::now() });
                self.details = false;
                self.reload();
            }
            Err(e) => self.fail(&e),
        }
    }

    fn restore_one(&mut self, rt: &'static str, id: Id) -> StoreResult<()> {
        self.db.write(async |tx: &mut WriteTx<'_>| match rt {
            "Task" => tx.restore::<TaskData>(id).await.map(|_| ()),
            "Event" => tx.restore::<EventData>(id).await.map(|_| ()),
            _ => tx.restore::<Wiki>(id).await.map(|_| ()),
        })
    }

    fn undo_trash(&mut self) {
        match self.undo.take() {
            Some(u) if u.at.elapsed() <= UNDO_WINDOW => match self.restore_one(u.record_type, u.id) {
                Ok(()) => {
                    self.toast(format!("restored \"{}\"", u.title), false);
                    self.reload();
                }
                Err(e) => self.fail(&e),
            },
            Some(_) => self.toast("too late to undo: restore it from Account → Trash", true),
            None => self.toast("nothing to undo", false),
        }
    }

    fn restore(&mut self) {
        let Some((rt, id)) = self.selected_id() else { return };
        let title = self.rows.title(self.cursor);
        match self.restore_one(rt, id) {
            Ok(()) => {
                self.toast(format!("restored \"{title}\""), false);
                self.reload();
            }
            Err(e) => self.fail(&e),
        }
    }

    // ─────────────────────────── edit session ───────────────────────────

    fn edit_key(&mut self, k: KeyEvent) -> Effect {
        let clock = self.clock.clone();
        let Some(s) = self.edit.as_mut() else { return Effect::None };
        match k.code {
            KeyCode::Char('j') | KeyCode::Down | KeyCode::Tab => s.sel = (s.sel + 1).min(s.fields.len() - 1),
            KeyCode::Char('k') | KeyCode::Up | KeyCode::BackTab => s.sel = s.sel.saturating_sub(1),
            KeyCode::Enter | KeyCode::Char('i') => {
                let f = &s.fields[s.sel];
                if f.ty.multiline() && f.value().is_some_and(|v| v.contains('\n')) {
                    return self.editor_for_field();
                }
                let label = f.label.to_lowercase();
                let buf = f.value().unwrap_or_default().to_string();
                self.ask_with(&label, buf, Purpose::Field);
            }
            KeyCode::Char('E') => {
                if s.fields[s.sel].ty.multiline() {
                    return self.editor_for_field();
                }
                self.toast("E edits multi-line fields only", true);
            }
            KeyCode::Char('x') => {
                if s.fields[s.sel].ty.optional() {
                    s.stage("", &*clock);
                } else {
                    self.toast("this field is required", true);
                }
            }
            KeyCode::Char('u') => s.undo_field(&*clock),
            KeyCode::Char('U') => s.undo_all(&*clock),
            KeyCode::Char('w') => {
                self.save();
            }
            KeyCode::Char('q') => self.quit_edit(false),
            KeyCode::Char(':') => self.ask(":", false, Purpose::Command),
            KeyCode::Char('?') => self.help = true,
            KeyCode::Char('L') => self.lock(),
            _ => {}
        }
        Effect::None
    }

    fn editor_for_field(&mut self) -> Effect {
        let Some(s) = &self.edit else { return Effect::None };
        let f = &s.fields[s.sel];
        let kind = match s.target {
            super::forms::Target::Task(_) => "task",
            super::forms::Target::Event(_) => "event",
            super::forms::Target::Wiki(_) => "wiki",
        };
        Effect::Editor {
            name: format!("{kind}-{}", f.label.to_lowercase().replace(' ', "-")),
            text: f.value().unwrap_or_default().to_string(),
        }
    }

    /// Result of `$EDITOR`: `Some(text)` stages it if it changed; `None` (editor failed) does nothing.
    pub fn editor_done(&mut self, text: Option<String>) {
        let clock = self.clock.clone();
        match (text, self.edit.as_mut()) {
            (Some(t), Some(s)) => {
                if Some(t.trim_end()) != s.fields[s.sel].value().map(str::trim_end) {
                    s.stage(t.trim_end(), &*clock);
                }
            }
            (None, _) => self.toast("editor exited with an error: nothing changed", true),
            _ => {}
        }
    }

    fn quit_edit(&mut self, then_quit: bool) {
        if self.edit.as_ref().is_some_and(EditSession::dirty) {
            self.ask("discard unsaved changes? (y/n)", false, Purpose::Discard(then_quit));
        } else {
            self.edit = None;
        }
    }

    /// `w`: runs the plan again with the current time and writes it in one transaction.
    pub fn save(&mut self) -> bool {
        let Some(s) = &self.edit else { return false };
        let plan = match s.plan(&*self.clock) {
            Ok((p, _)) => p,
            Err(lines) => {
                self.toast(format!("not saved: {}", lines.join("; ")), true);
                return false;
            }
        };
        if plan.is_empty() {
            self.edit = None;
            self.toast("no changes", false);
            return true;
        }
        let r = self.db.write(async |tx: &mut WriteTx<'_>| {
            match &plan {
                Plan::NewTask(t) => tx.create_task(t).await?,
                Plan::NewEvent(e) => tx.create_event(e).await?,
                Plan::NewWiki(w) => tx.create_wiki(w).await?,
                Plan::Task(b, steps) => {
                    let mut prev = b;
                    for (a, d) in steps {
                        tx.save_task(a, prev, d).await?;
                        prev = d;
                    }
                }
                Plan::Event(b, steps) => {
                    let mut prev = b;
                    for (a, d) in steps {
                        tx.save_event(a, prev, d).await?;
                        prev = d;
                    }
                }
                Plan::Wiki(b, steps) => {
                    let mut prev = b;
                    for (a, d) in steps {
                        tx.save_wiki(a, prev, d).await?;
                        prev = d;
                    }
                }
            }
            Ok(())
        });
        match r {
            Ok(()) => {
                let new_id = match &plan {
                    Plan::NewTask(t) => Some(t.id()),
                    Plan::NewEvent(e) => Some(e.meta.id),
                    Plan::NewWiki(w) => Some(w.meta.id),
                    _ => None,
                };
                self.edit = None;
                self.toast("✓ saved", false);
                self.reload();
                if let Some(id) = new_id {
                    self.select(id);
                }
                true
            }
            Err(e) => {
                self.fail(&e);
                false
            }
        }
    }

    fn select(&mut self, id: Id) {
        for i in 0..self.rows.len() {
            let rid = match &self.rows {
                Rows::Tasks(v) => v[i].meta.id,
                Rows::Events(v) => v[i].meta.id,
                Rows::Wikis(v) => v[i].meta.id,
                _ => return,
            };
            if rid == id {
                self.cursor = i;
                self.load_history();
                return;
            }
        }
    }

    // ───────────────────────────── prompt ─────────────────────────────

    fn prompt_key(&mut self, k: KeyEvent) -> Effect {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let p = self.prompt.as_mut().expect("prompt");
        match k.code {
            KeyCode::Esc => {
                let p = self.prompt.take().expect("prompt");
                match p.purpose {
                    Purpose::Search => {
                        self.filter.clear();
                        self.reload();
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
                if let Some(s) = &self.edit {
                    p.buf = s.fields[s.sel].saved.clone().unwrap_or_default();
                }
            }
            KeyCode::Char('c') if ctrl => {
                self.prompt = None;
                if !matches!(self.screen, Screen::Main) {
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
        if let Some(Prompt { purpose: Purpose::Search, buf, .. }) = &self.prompt {
            self.filter = buf.clone();
            self.cursor = 0;
            self.reload();
        }
    }

    fn submit(&mut self, p: Prompt) -> Effect {
        let text = p.buf;
        let secret = || SecretString::from(text.clone());
        match p.purpose {
            Purpose::Command => return self.command(text.trim()),
            Purpose::Search => {
                self.filter = text;
                self.reload();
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
                            self.auth_message = None;
                            self.screen = Screen::RecoveryKey(phrase);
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
                            self.auth_message = Some(domain_lines(&e).join("; "));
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
            Purpose::Field => {
                let clock = self.clock.clone();
                if let Some(s) = self.edit.as_mut() {
                    s.stage(&text, &*clock);
                    if let Some(fail) = s.checks.iter().find_map(|c| match c {
                        super::forms::Check::Fail(m) => Some(m.clone()),
                        _ => None,
                    }) {
                        self.toast(fail, true);
                    }
                }
            }
            Purpose::WaitReason(id) => {
                let clock = self.clock.clone();
                let r = self.db.write(async |tx: &mut WriteTx<'_>| {
                    let t = tx.load_task(id).await?;
                    let before = t.data().clone();
                    let reason = termos_core::types::NonEmptyString::parse(text.trim())?;
                    let after = t.into_in_progress("wait")?.try_wait(&*clock, reason)?;
                    tx.save_task("wait", &before, after.data()).await
                });
                self.after_action("wait", r);
            }
            Purpose::NextReview(id) => {
                let next = if text.trim().is_empty() {
                    None
                } else {
                    match parse_date(&text, self.clock.now_civil()) {
                        Ok(d) => Some(d),
                        Err(e) => {
                            self.toast(e.to_string(), true);
                            return Effect::None;
                        }
                    }
                };
                self.task_mark_reviewed(id, next);
            }
            Purpose::ReopenDue(id) => {
                let due =
                    match parse_datetime(&text, self.clock.now_civil(), termos_core::time::Time::constant(17, 0, 0, 0))
                    {
                        Ok(d) => d,
                        Err(e) => {
                            self.toast(e.to_string(), true);
                            return Effect::None;
                        }
                    };
                let clock = self.clock.clone();
                let r = self.db.write(async |tx: &mut WriteTx<'_>| {
                    let new = match tx.load_task(id).await? {
                        AnyTask::Done(t) => t.reopen_as_new(&*clock, due, None)?,
                        AnyTask::Cancelled(t) => t.reopen_as_new(&*clock, due, None)?,
                        other => return Err(DomainError::wrong_state(other.status(), "reopen").into()),
                    };
                    tx.create_task(&new).await
                });
                self.after_action("reopen", r);
            }
            Purpose::Purge(rt, id, title) => {
                if text.trim() != title {
                    self.toast("title didn't match: nothing purged", true);
                } else {
                    let r = self.db.write(async |tx: &mut WriteTx<'_>| match rt {
                        "Task" => tx.purge::<TaskData>(id).await,
                        "Event" => tx.purge::<EventData>(id).await,
                        _ => tx.purge::<Wiki>(id).await,
                    });
                    self.after_action("purge", r);
                }
            }
            Purpose::Discard(then_quit) => {
                if text.trim().eq_ignore_ascii_case("y") {
                    self.edit = None;
                    if then_quit {
                        return Effect::Quit;
                    }
                }
            }
        }
        Effect::None
    }

    fn try_unlock(&mut self, pass: SecretString, code: Option<String>) {
        match self.db.block_on(self.account().unlock(&pass, code.as_deref())) {
            Ok(Ok(key)) => self.unlocked_with(key),
            Ok(Err(e)) => {
                self.auth_message = Some(domain_lines(&e).join("; "));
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
            Ok(Ok(())) => self.toast("password changed ✓", false),
            Ok(Err(e)) => self.toast(domain_lines(&e).join("; "), true),
            Err(e) => self.toast(format!("{e:#}"), true),
        }
    }

    fn task_mark_reviewed(&mut self, id: Id, next: Option<termos_core::time::Date>) {
        let clock = self.clock.clone();
        let r = self.db.write(async |tx: &mut WriteTx<'_>| {
            let t = tx.load_task(id).await?;
            let before = t.data().clone();
            let after = match t {
                AnyTask::Todo(t) => t.try_mark_reviewed(&*clock, next)?.into_data(),
                AnyTask::InProgress(t) => t.try_mark_reviewed(&*clock, next)?.into_data(),
                AnyTask::Waiting(t) => t.try_mark_reviewed(&*clock, next)?.into_data(),
                other => return Err(DomainError::wrong_state(other.status(), "mark reviewed").into()),
            };
            tx.save_task("mark_reviewed", &before, &after).await
        });
        self.after_action("mark_reviewed", r);
    }

    // ──────────────────────────── commands ────────────────────────────

    fn command(&mut self, cmd: &str) -> Effect {
        let (name, arg) = cmd.split_once(' ').map_or((cmd, ""), |(a, b)| (a, b.trim()));
        match name {
            "" => {}
            "q" | "quit" => {
                if self.edit.as_ref().is_some_and(EditSession::dirty) {
                    self.quit_edit(true);
                } else {
                    return Effect::Quit;
                }
            }
            "q!" | "qa!" => return Effect::Quit,
            "w" | "write" => {
                if self.edit.is_some() {
                    self.save();
                } else {
                    self.toast("nothing to save", false);
                }
            }
            "wq" | "x" => {
                if self.edit.is_none() || self.save() {
                    return Effect::Quit;
                }
            }
            "lock" => self.lock(),
            "help" | "h" => self.help = true,
            "messages" | "mes" => {
                let last: Vec<_> = self.messages.iter().rev().take(5).cloned().collect();
                let text = if last.is_empty() { "no messages".to_string() } else { last.join(" · ") };
                self.toast = Some((text, false, Instant::now()));
            }
            "mode" => self.set_mode(arg),
            "new" => {
                if let Some(m) = RAIL.iter().find(|r| {
                    module_name(r.0).eq_ignore_ascii_case(arg)
                        || module_name(r.0).to_lowercase().starts_with(&arg.to_lowercase()) && !arg.is_empty()
                }) {
                    self.goto(m.0);
                }
                self.open_edit(true);
            }
            "trash" => {
                if self.module == Module::Account && self.sub == 2 {
                    self.toast("already in the trash", false)
                } else {
                    self.trash()
                }
            }
            "restore" => self.goto_sub(Module::Account, 2),
            "passwd" | "password" => self.ask("current password", true, Purpose::PasswdOld),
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

    fn set_mode(&mut self, name: &str) {
        let Some(m) = self.modes.iter().find(|m| m.name.as_str().eq_ignore_ascii_case(name)) else {
            let names: Vec<_> = self.modes.iter().map(|m| m.name.as_str().to_lowercase()).collect();
            return self.toast(format!("modes: {}", names.join(", ")), true);
        };
        let id = m.meta.id;
        match self.db.write(async |tx: &mut WriteTx<'_>| tx.activate_mode(id).await) {
            Ok(m) => {
                self.toast(format!("mode: {}", m.name.as_str()), false);
                self.reload_modes();
                if !self.enabled(self.module) {
                    self.module = Module::Account;
                    self.sub = 0;
                }
                self.reload();
            }
            Err(e) => self.fail(&e),
        }
    }

    /// Context hints for the status line.
    pub fn hints(&self) -> &'static str {
        if let Some(p) = &self.prompt {
            return match p.purpose {
                Purpose::Field => "Enter set · Esc cancel · Ctrl-r saved value",
                Purpose::Search => "type to filter · Enter keep · Esc clear",
                Purpose::LoginPass | Purpose::RecoverSecret => "Enter · Tab: forgot password",
                _ => "Enter · Esc cancel",
            };
        }
        if self.edit.is_some() {
            return "j/k field · Enter edit · E $EDITOR · x clear · u/U undo · w save · q discard";
        }
        match self.module {
            Module::Tasks => {
                "n new · e edit · s start · c complete · W wait · r resume · C cancel · R reviewed · O reopen · d trash"
            }
            Module::Events => "n new · e edit · a attended · A unmark · C cancel · r reinstate · d trash",
            Module::Wikis => "n new · e edit · Enter read · d trash",
            Module::Account => match self.sub {
                1 => "Enter activate mode · ]/[ sub-view",
                2 => "r restore · D purge · ]/[ sub-view",
                _ => ":passwd · ]/[ sub-view",
            },
            _ => "g+letter: go to module · ? help",
        }
    }
}

fn cancel<S: OpenTaskState>(t: Task<S>, c: &dyn Clock) -> DomainResult<TaskData> {
    Ok(t.try_cancel(c)?.into_data())
}

/// Minimal password rule for new passwords (the core only requires non-empty).
pub fn password_problem(p: &str) -> Option<&'static str> {
    (p.chars().count() < 8).then_some("use at least 8 characters")
}
