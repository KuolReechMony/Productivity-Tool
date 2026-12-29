//! The terminal's state machine: turns one key press into calls on the [`Workspace`] and, at
//! most, one [`Effect`] for the run loop (quit, `$EDITOR`, clipboard, Save dialog). It adds only
//! what a terminal needs: the command line, prompts, confirmations and overlays. Nothing here
//! touches the terminal, so every flow is testable with a fake clock and a temp database.

use std::ops::{Deref, DerefMut};
use std::path::PathBuf;
use std::time::Duration;

use idazmahai_core::Id;
use idazmahai_core::settings::Module;
use idazmahai_core::time::Clock;
use idazmahai_engine::action::Action;
use idazmahai_engine::data::Db;
use idazmahai_engine::form::{Field, Form, Kind, Opt, date_mode};
use idazmahai_engine::picker::{Picker, Row};
use idazmahai_engine::screen::{Ask, Flow};
use idazmahai_engine::secret::{expand_home, qr_squares};
use idazmahai_engine::workspace::{Access, Next, RecoverWith, Workspace, check_password_pair, check_username};
use idazmahai_vault::Vault;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use secrecy::{ExposeSecret, SecretString};

use super::keymap;

pub use idazmahai_engine::secret::SecretKind;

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
/// `Esc` or any other key cancels.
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

/// The whole terminal UI state: a [`Workspace`] (which it derefs to) and what is on the screen.
pub struct App {
    ws: Workspace,
    /// Draw Nerd Font glyphs (weather icons); plain Unicode when off.
    pub nerd_font: bool,
    /// Current screen.
    pub screen: Screen,
    /// Login method on the Login screen.
    pub login_method: LoginMethod,
    /// Message under the auth prompt (errors, hints).
    pub auth_message: Option<String>,
    /// The command line, when collecting input.
    pub prompt: Option<Prompt>,
    /// An action waiting for its key to be pressed a second time.
    pub confirm: Option<Confirm>,
    /// Help overlay visible.
    pub help: bool,
    /// `:messages` overlay open (the message history, newest last).
    pub show_messages: bool,
    /// Line-number style.
    pub line_numbers: LineNumbers,
    pending: Option<char>,
    count: Option<usize>,
    secret_to_save: Option<(SecretKind, SecretString)>,
}

impl Deref for App {
    type Target = Workspace;
    fn deref(&self) -> &Workspace {
        &self.ws
    }
}

impl DerefMut for App {
    fn deref_mut(&mut self) -> &mut Workspace {
        &mut self.ws
    }
}

impl App {
    /// Opens the app on `db`: Setup on first run, otherwise Login.
    pub fn new(db: Db, vault: Vault, line_numbers: LineNumbers) -> anyhow::Result<Self> {
        let mut app = Self {
            ws: Workspace::new(db, vault)?,
            nerd_font: false,
            screen: Screen::Login,
            login_method: LoginMethod::Password,
            auth_message: None,
            prompt: None,
            confirm: None,
            help: false,
            show_messages: false,
            line_numbers,
            pending: None,
            count: None,
            secret_to_save: None,
        };
        if app.access() == Access::Setup {
            app.screen = Screen::Setup;
            app.ask("username", false, Purpose::SetupUser);
        } else {
            app.show_login();
        }
        Ok(app)
    }

    fn ask(&mut self, label: &str, masked: bool, purpose: Purpose) {
        self.prompt = Some(Prompt { label: label.into(), buf: String::new(), masked, purpose, picker: None, hint: "" });
    }

    fn ask_typed(&mut self, label: &str, prefill: String, purpose: Purpose, kind: Kind, opts: Vec<Opt>) {
        let mut f = Field::new("", kind).opts(opts);
        if !prefill.is_empty() {
            f = f.saved(Some(prefill.clone()));
        }
        let picker = Picker::for_field(&f, self.clock().now_civil());
        let buf = if matches!(picker, Some(Picker::List(_))) { String::new() } else { prefill };
        self.prompt = Some(Prompt { label: label.into(), buf, masked: false, purpose, picker, hint: hint(kind) });
    }

    /// Locks the app and shows the login screen. An open form is kept.
    pub fn lock(&mut self) {
        if self.ws.lock() {
            self.help = false;
            self.show_login();
        }
    }

    fn show_login(&mut self) {
        self.screen = Screen::Login;
        self.login_method = LoginMethod::Password;
        self.ask("password", true, Purpose::LoginPass);
    }

    /// After a login or a password reset.
    fn show_main(&mut self) {
        self.screen = Screen::Main;
        self.auth_message = None;
        self.prompt = None;
    }

    /// Back to the login screen, saying why.
    fn refuse_login(&mut self, why: String) {
        self.auth_message = Some(why);
        self.show_login();
    }

    /// Goes to the module with window key `k` (`1`…`9`, `0`, `a`).
    pub fn goto_key(&mut self, k: char) {
        if let Some(i) = self.modules.iter().position(|m| keymap::window(m.module) == k) {
            self.goto(i);
        }
    }

    /// Uses Nerd Font glyphs (from `ui.nerd_font`; off by default, which draws plain Unicode).
    pub fn set_nerd_font(&mut self, on: bool) {
        self.nerd_font = on;
    }

    /// Expires the toast and picks up background sync results (called on idle ticks).
    pub fn tick(&mut self) {
        self.poll_sync();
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
                        return Effect::SaveDialog(kind.file_name().into());
                    }
                    KeyCode::Enter => {
                        self.secret_to_save = None;
                        self.screen = Screen::Main;
                        self.reload();
                    }
                    _ => {}
                }
                Effect::None
            }
            Screen::Totp { .. } => {
                if k.code == KeyCode::Esc {
                    self.cancel_two_factor();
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
                if self.help || self.show_messages {
                    self.help = false;
                    self.show_messages = false;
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
                    ('g', 'g') => self.select_row(0),
                    ('g', c) => self.goto_key(c),
                    ('z', 'A') => {
                        let on = !self.show_archived;
                        self.set_show_archived(on);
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
            KeyCode::Char(']') => {
                let next = (self.sub() + 1) % self.module().views.len();
                self.set_sub(next);
            }
            KeyCode::Char('[') => {
                let n = self.module().views.len();
                let prev = (self.sub() + n - 1) % n;
                self.set_sub(prev);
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
            KeyCode::Char('o') => {
                if let Some((col, asc)) = self.sort {
                    self.set_sort(Some((col, !asc)));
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
            KeyCode::Char('O') if self.sort.is_some() => self.set_sort(None),
            KeyCode::Char('f') => {
                let mut opts = vec![Opt::new("", "(everything)")];
                opts.extend(self.statuses().into_iter().map(|s| Opt::new(s.clone(), s)));
                self.ask_typed("show", String::new(), Purpose::Filter, Kind::Choice, opts);
            }
            KeyCode::Enter => self.act(Action::Open),
            KeyCode::Esc => {
                self.details = false;
                self.clear_filters();
            }
            // `e` is "edit" unless the view uses it for something else (Integrations: on/off).
            KeyCode::Char('e') => {
                let a = keymap::action(&self.actions(), 'e').unwrap_or(Action::Edit);
                self.act(a)
            }
            KeyCode::Char('n') => self.act(Action::New),
            KeyCode::Char('d') if self.view().lifecycle() => self.act(Action::Trash),
            KeyCode::Char('u') => self.act(Action::UndoTrash),
            KeyCode::Char('y') => {
                if let Some(t) = self.selected().map(|i| i.title.clone()) {
                    return Effect::Copy(t);
                }
            }
            KeyCode::Char(c) => {
                if let Some(a) = keymap::action(&self.actions(), c) {
                    self.act(a);
                }
            }
            _ => {}
        }
        Effect::None
    }

    /// Runs an action and asks whatever it needs answered.
    fn act(&mut self, a: Action) {
        let next = self.run(a);
        self.follow(next);
        if a == Action::Trash
            && let Some((m, false, _)) = self.toast.as_mut()
        {
            m.push_str(" · [u] undo");
        }
    }

    fn follow(&mut self, next: Next) {
        match next {
            Next::Done => {}
            Next::Ask(q, item) => self.raise(q, item),
            Next::Flow(f) => self.flow(f),
        }
    }

    fn raise(&mut self, q: Ask, item: Option<Id>) {
        let masked = q.masked;
        self.ask_typed(&q.label, q.prefill, Purpose::Ask(q.tag, item), q.kind, q.opts);
        if let Some(p) = self.prompt.as_mut() {
            p.masked = masked;
        }
    }

    // ─────────────────────────── forms ───────────────────────────

    fn form_key(&mut self, k: KeyEvent) -> Effect {
        let now = self.clock().now_civil();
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
                let mode = date_mode(&f.fields, f.sel, now);
                let picker = Picker::for_field_in(fl, now, mode);
                let buf = if matches!(picker, Some(Picker::List(_))) {
                    String::new()
                } else {
                    fl.value().unwrap_or_default().to_string()
                };
                let (label, hint) = (fl.label.to_lowercase(), hint(fl.kind));
                self.prompt = Some(Prompt { label, buf, masked: false, purpose: Purpose::Field, picker, hint });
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
                    self.stage("");
                }
            }
            KeyCode::Char('u') => self.edit_form(Form::undo_field),
            KeyCode::Char('U') => self.edit_form(Form::undo_all),
            KeyCode::Char('w') => {
                self.save();
            }
            KeyCode::Char('q') => self.quit_form(false),
            KeyCode::Esc if !f.dirty() => self.discard(),
            KeyCode::Char(':') => self.ask(":", false, Purpose::Command),
            KeyCode::Char('?') => self.help = true,
            KeyCode::Char('L') => self.lock(),
            _ => {}
        }
        Effect::None
    }

    fn edit_form(&mut self, change: fn(&mut Form, &dyn Clock)) {
        if let Some(mut f) = self.form.take() {
            change(&mut f, self.clock());
            self.form = Some(f);
        }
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
        match (text, self.form.as_ref()) {
            (Some(t), Some(f)) => {
                if Some(t.trim_end()) != f.fields[f.sel].value().map(str::trim_end) {
                    self.stage(t.trim_end());
                }
            }
            (None, _) => self.toast("the editor exited with an error: nothing changed", true),
            _ => {}
        }
    }

    fn run_confirm(&mut self, a: ConfirmAction) -> Effect {
        match a {
            ConfirmAction::Discard(then_quit) => {
                self.discard();
                if then_quit {
                    return Effect::Quit;
                }
                self.toast("changes discarded", false);
            }
            ConfirmAction::Purge(rec, id, title) => self.purge(rec, id, &title),
        }
        Effect::None
    }

    fn quit_form(&mut self, then_quit: bool) {
        if self.unsaved() {
            self.confirm = Some(Confirm {
                key: 'q',
                question: "unsaved changes:".into(),
                yes: "discard",
                no: "keep editing",
                action: ConfirmAction::Discard(then_quit),
            });
        } else {
            self.discard();
        }
    }

    // ───────────────────────────── prompt ─────────────────────────────

    fn prompt_key(&mut self, k: KeyEvent) -> Effect {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let shift = k.modifiers.contains(KeyModifiers::SHIFT);
        let today = self.clock().now_civil().date();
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
                    Purpose::Search => self.set_search(""),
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
                let saved = self.ws.form.as_ref().and_then(|f| f.fields[f.sel].saved.clone());
                p.buf = saved.unwrap_or_default();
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
        let now = self.clock().now_civil();
        let Some(p) = self.prompt.as_mut() else { return };
        if let Some(pk) = p.picker.as_mut() {
            pk.sync_from_text(&p.buf, now);
        }
        if matches!(p.purpose, Purpose::Search) {
            let text = p.buf.clone();
            self.set_search(&text);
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
            Purpose::Search => self.set_search(&text),
            Purpose::SetupUser => match check_username(&text) {
                Err(why) => {
                    self.auth_message = Some(why);
                    self.ask("username", false, Purpose::SetupUser);
                }
                Ok(()) => {
                    self.auth_message = None;
                    self.ask("password", true, Purpose::SetupPass(text.trim().to_string()));
                }
            },
            Purpose::SetupPass(user) => match check_password_pair(&secret(), None) {
                Err(why) => {
                    self.auth_message = Some(why);
                    self.ask("password", true, Purpose::SetupPass(user));
                }
                Ok(()) => {
                    self.auth_message = None;
                    self.ask("password again", true, Purpose::SetupConfirm(user, secret()))
                }
            },
            Purpose::SetupConfirm(user, pass) => match check_password_pair(&pass, Some(&secret())) {
                Err(why) => {
                    self.auth_message = Some(why);
                    self.ask("password", true, Purpose::SetupPass(user));
                }
                Ok(()) => match self.setup(&user, &pass, &secret()) {
                    Ok(phrase) => {
                        self.auth_message = None;
                        self.screen = Screen::Secret(SecretKind::RecoveryKey, phrase);
                    }
                    Err(e) => {
                        self.auth_message = Some(e);
                        self.ask("username", false, Purpose::SetupUser);
                    }
                },
            },
            Purpose::LoginPass => {
                if self.needs_code {
                    self.ask("authenticator code", true, Purpose::LoginCode(secret()));
                } else {
                    self.try_unlock(&secret(), None);
                }
            }
            Purpose::LoginCode(pass) => self.try_unlock(&pass, Some(&text)),
            Purpose::RecoverSecret => self.ask("new password", true, Purpose::RecoverNew(secret())),
            Purpose::RecoverNew(s) => match check_password_pair(&secret(), None) {
                Err(why) => {
                    self.auth_message = Some(why);
                    self.ask("new password", true, Purpose::RecoverNew(s));
                }
                Ok(()) => self.ask("new password again", true, Purpose::RecoverConfirm(s, secret())),
            },
            Purpose::RecoverConfirm(s, new) => {
                if let Err(why) = check_password_pair(&new, Some(&secret())) {
                    self.auth_message = Some(why);
                    self.ask("new password", true, Purpose::RecoverNew(s));
                    return Effect::None;
                }
                let with = match self.login_method {
                    LoginMethod::RecoveryCode => RecoverWith::Code,
                    _ => RecoverWith::Key,
                };
                match self.recover(with, &s, &new, &secret()) {
                    Ok(()) => {
                        self.show_main();
                        self.toast("password reset ✓", false);
                    }
                    Err(e) => self.refuse_login(e),
                }
            }
            Purpose::PasswdOld => self.ask("new password", true, Purpose::PasswdNew(secret())),
            Purpose::PasswdNew(old) => match check_password_pair(&secret(), None) {
                Err(why) => self.toast(why, true),
                Ok(()) => self.ask("new password again", true, Purpose::PasswdConfirm(old, secret())),
            },
            Purpose::PasswdConfirm(old, new) => match check_password_pair(&new, Some(&secret())) {
                Err(why) => self.toast(why, true),
                Ok(()) if self.needs_code => {
                    self.ask("authenticator code", true, Purpose::PasswdCode(old, new));
                }
                Ok(()) => self.passwd(&old, &new, None),
            },
            Purpose::PasswdCode(old, new) => self.passwd(&old, &new, Some(&text)),
            Purpose::TotpConfirm => match self.confirm_two_factor(&text) {
                Ok(codes) => {
                    self.screen = Screen::Secret(SecretKind::RecoveryCodes, codes);
                    self.toast("two-factor is on ✓", false);
                }
                Err(e) => {
                    self.toast(format!("{e}: start again with [t]"), true);
                    self.screen = Screen::Main;
                }
            },
            Purpose::TotpOffPass => self.ask("authenticator code", true, Purpose::TotpOffCode(secret())),
            Purpose::TotpOffCode(pass) => match self.disable_two_factor(&pass, &text) {
                Ok(()) => self.toast("two-factor is off", false),
                Err(e) => self.toast(e, true),
            },
            Purpose::CodesCode => {
                let r = self.new_recovery_codes(&text);
                self.show_secret(SecretKind::RecoveryCodes, r);
            }
            Purpose::KeyPass => {
                if self.needs_code {
                    self.ask("authenticator code", true, Purpose::KeyCode(secret()));
                } else {
                    let r = self.new_recovery_key(&secret(), None);
                    self.show_secret(SecretKind::RecoveryKey, r);
                }
            }
            Purpose::KeyCode(pass) => {
                let r = self.new_recovery_key(&pass, Some(&text));
                self.show_secret(SecretKind::RecoveryKey, r);
            }
            Purpose::SavePath => self.save_secret_to(expand_home(text.trim())),
            Purpose::Field => self.stage(&text),
            Purpose::Ask(tag, id) => {
                let next = self.answer(tag, id, &text);
                self.follow(next);
            }
            Purpose::Sort => {
                if let Ok(i) = text.parse::<usize>() {
                    self.set_sort(Some((i, true)));
                }
            }
            Purpose::Filter => self.set_status_filter((!text.is_empty()).then_some(text)),
        }
        Effect::None
    }

    /// The "+ create" row of a picker: makes the record, adds it to the options and selects it.
    fn create_from_picker(&mut self, mut p: Prompt, text: &str) {
        let opt = match self.create_option(text) {
            Ok(o) => o,
            Err(e) => {
                self.toast(e, true);
                self.prompt = Some(p);
                return;
            }
        };
        let key = opt.key.clone();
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
        self.stage(&key);
        self.toast(format!("created \"{text}\""), false);
    }

    fn try_unlock(&mut self, pass: &SecretString, code: Option<&str>) {
        match self.unlock(pass, code) {
            Ok(()) => self.show_main(),
            Err(e) => self.refuse_login(e),
        }
    }

    fn passwd(&mut self, old: &SecretString, new: &SecretString, code: Option<&str>) {
        // The repetition was checked when it was typed.
        match self.change_password(old, new, new, code) {
            Ok(()) => self.toast("password changed ✓", false),
            Err(e) => self.toast(e, true),
        }
    }

    fn show_secret(&mut self, kind: SecretKind, r: Result<SecretString, String>) {
        match r {
            Ok(s) => self.screen = Screen::Secret(kind, s),
            Err(e) => self.toast(e, true),
        }
    }

    /// Starts collecting what a flow needs.
    fn flow(&mut self, f: Flow) {
        match f {
            Flow::ChangePassword => self.ask("current password", true, Purpose::PasswdOld),
            Flow::EnableTwoFactor => match self.begin_two_factor() {
                Ok(t) => {
                    self.screen = Screen::Totp { qr: qr_rows(t.uri.expose_secret()), base32: t.base32 };
                    self.ask("6-digit code from the app", false, Purpose::TotpConfirm);
                }
                Err(e) => self.toast(e, true),
            },
            Flow::DisableTwoFactor => self.ask("password", true, Purpose::TotpOffPass),
            Flow::NewRecoveryCodes => self.ask("authenticator code", true, Purpose::CodesCode),
            Flow::NewRecoveryKey => self.ask("password", true, Purpose::KeyPass),
            Flow::Purge(rec, id, title) => {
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
                let kind = self.secret_to_save.as_ref().map_or(SecretKind::RecoveryKey, |s| s.0);
                suggested.push(kind.file_name());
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
        match self.ws.save_secret(*kind, s, &path) {
            Ok(()) => self.toast(format!("saved to {}", path.display()), false),
            Err(e) => self.toast(e, true),
        }
    }

    // ──────────────────────────── commands ────────────────────────────

    fn command(&mut self, cmd: &str) -> Effect {
        let (name, arg) = cmd.split_once(' ').map_or((cmd, ""), |(a, b)| (a, b.trim()));
        match name {
            "" => {}
            "q" | "quit" => {
                if self.unsaved() {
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
            "sync" => self.sync_now(None),
            "feeds" if arg == "check" => self.check_feeds(),
            "help" | "h" => self.help = true,
            "messages" | "mes" => self.show_messages = true,
            "new" => {
                if let Some(i) = self
                    .modules
                    .iter()
                    .position(|m| !arg.is_empty() && m.name.to_lowercase().starts_with(&arg.to_lowercase()))
                {
                    self.goto(i);
                }
                self.act(Action::New);
            }
            "trash" => self.act(Action::Trash),
            "archive" => self.act(Action::Archive),
            "unarchive" => self.act(Action::Unarchive),
            "restore" => {
                self.goto_module(Module::Account);
                if self.module().module == Module::Account
                    && let Some(v) = self.module().views.iter().position(|v| v.name() == "Trash")
                {
                    self.set_sub(v);
                }
            }
            "passwd" | "password" => self.flow(Flow::ChangePassword),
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

    /// The current view's own keys for the selected row: `(key, action)`.
    pub fn own_keys(&self) -> Vec<(&'static str, &'static str)> {
        self.actions().into_iter().map(|(a, label)| (keymap::key(a), label)).collect()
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
        let own = self.own_keys();
        let has = |k: &str| own.iter().any(|(x, _)| *x == k);
        let mut v = vec![];
        // The generic record keys, on views of records, unless the view uses the key itself.
        if self.view().lifecycle() && !self.view().paged() {
            if !has("n") {
                v.push(("n", "new"));
            }
            if !self.rows.is_empty() && !has("e") {
                v.push(("e", "edit"));
            }
        }
        if self.view().paged() {
            v.extend([("h", "prev day"), ("l", "next day")]);
        }
        v.extend(own);
        if self.view().lifecycle() && !self.rows.is_empty() {
            v.push(("d", "trash"));
        }
        v.push(("?", "help"));
        v
    }
}

/// What to type for a value, shown on the command line.
fn hint(kind: Kind) -> &'static str {
    if kind.multiline() { "text (E opens $EDITOR)" } else { kind.hint() }
}

/// The QR code of `data` as rows of half-block characters (two squares per row), with a
/// quiet zone. Light squares are drawn as blocks so the code scans on dark terminals.
pub fn qr_rows(data: &str) -> Vec<String> {
    let Some(squares) = qr_squares(data) else {
        return vec!["(QR code unavailable: type the text secret instead)".into()];
    };
    let w = squares.len() as isize;
    let dark = |x: isize, y: isize| x >= 0 && y >= 0 && x < w && y < w && squares[y as usize][x as usize];
    let q = 2;
    (-q..w + q)
        .step_by(2)
        .map(|y| {
            (-q..w + q)
                .map(|x| match (!dark(x, y), !dark(x, y + 1)) {
                    (true, true) => '█',
                    (true, false) => '▀',
                    (false, true) => '▄',
                    (false, false) => ' ',
                })
                .collect()
        })
        .collect()
}
