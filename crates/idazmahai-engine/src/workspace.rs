//! The state behind the screens, and everything that can be done with it. A [`Workspace`] knows
//! nothing about keys, prompts or drawing: an interface reads its fields to show them, and calls
//! its methods when the user does something.
//!
//! - **Access:** [`Workspace::setup`], [`Workspace::unlock`], [`Workspace::lock`],
//!   [`Workspace::recover`], and the password and two-factor methods.
//! - **Lists:** [`Workspace::goto`] and [`Workspace::set_sub`] choose one; search, status filter
//!   and sort narrow it.
//! - **Actions:** [`Workspace::run`] runs an [`Action`] on the selected record. If it has a
//!   question, it returns [`Next::Ask`]; give the answer to [`Workspace::answer`].
//! - **Forms:** [`Workspace::form`] is the open one; [`Workspace::save`] checks and writes it.
//! - **Messages:** results and errors go to [`Workspace::toast`] and [`Workspace::messages`].

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use idazmahai_core::auth::LOCKOUT_AFTER;
use idazmahai_core::settings::Module;
use idazmahai_core::time::{Clock, Date, SignedDuration, Timestamp};
use idazmahai_core::{DomainResult, Id};
use idazmahai_vault::{DataKey, TotpEnrollment, Vault, check_new_password, check_recovery_key};
use secrecy::{ExposeSecret, SecretString};

use crate::account::Account;
use crate::action::Action;
use crate::columns::Columns;
use crate::data::Db;
use crate::feeds::call::{Net, Source};
use crate::feeds::http::{Http, Ureq};
use crate::feeds::jobs::{self, Outcome};
use crate::feeds::worker::{FilmSearch, Worker};
use crate::form::{Form, Opt, Out, plain};
use crate::modules::{self, weather};
use crate::options::{self, Allowed, Choice, Options};
use crate::records::{self, Op};
use crate::remote::Alert;
use crate::remote::client::{self, Through};
use crate::screen::{Act, Ask, Ctx, Flow, Item, Key, ModuleDef, Peek, Secret, View, store_msg};
use crate::secret::{SecretKind, write_secret};
use crate::stats::Side;

/// How long [`Action::UndoTrash`] can undo a trash.
pub const UNDO_WINDOW: Duration = Duration::from_secs(30);
/// How long a peek at a secret stays open without input.
pub const PEEK_WINDOW: SignedDuration = SignedDuration::from_secs(15);
/// Why films can't be searched by title.
const NO_FILM_SEARCH: &str =
    "to search by title add an OMDb key (Me → Integrations); or paste an IMDb id like tt0111161";
/// How many history entries of the selected record are loaded.
const HISTORY: i64 = 6;

/// Who can see what right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// First run: there is no account yet.
    Setup,
    /// Locked: nothing may be shown until the user logs in.
    Locked,
    /// Unlocked.
    Open,
}

/// What the interface must do after an action.
#[derive(Debug)]
pub enum Next {
    /// Nothing: the workspace is up to date.
    Done,
    /// Ask this question, then call [`Workspace::answer`] with its tag, this record and the text.
    Ask(Ask, Option<Id>),
    /// Collect what the flow needs, then call its method.
    Flow(Flow),
}

/// Which recovery secret resets a forgotten password.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoverWith {
    /// The 24-word recovery key.
    Key,
    /// One recovery code (only with two-factor on).
    Code,
}

/// What an authenticator app needs to enrol.
#[derive(Debug)]
pub struct TwoFactorSetup {
    /// The `otpauth://` address, for a QR code (see [`crate::secret::qr_squares`]).
    pub uri: SecretString,
    /// The secret in base32, for typing in.
    pub base32: SecretString,
}

#[derive(Debug, Clone)]
struct Undo {
    record: &'static str,
    id: Id,
    title: String,
    at: Instant,
}

/// The state behind the screens.
pub struct Workspace {
    db: Db,
    clock: Arc<dyn Clock>,
    vault: Vault,
    key: Option<DataKey>,
    has_account: bool,
    /// Network access (provider searches), set while unlocked.
    net: Option<Net>,
    /// The HTTP transport (replaced by recorded responses in tests).
    http: Arc<dyn Http>,
    /// The background sync worker, while unlocked (only when enabled).
    worker: Option<Worker>,
    background_sync: bool,
    enrollment: Option<TotpEnrollment>,
    /// How many items Notifications lists, as of the last reload.
    pub left: usize,
    /// Two-factor is on: logging in and changing secrets needs a code.
    pub needs_code: bool,
    /// Username, once known.
    pub username: String,
    /// Every module, in order.
    pub modules: Vec<ModuleDef>,
    /// Index of the current module.
    pub cur: usize,
    subs: Vec<usize>,
    all_rows: Vec<Item>,
    /// Rows after search, status filter and sort.
    pub rows: Vec<Item>,
    /// Selected row.
    pub cursor: usize,
    /// The selected record's details are open.
    pub details: bool,
    /// Recent change-log actions of the selected record: `(action, µs)`.
    pub history: Vec<(String, i64)>,
    /// The open edit form.
    pub form: Option<Form>,
    /// Search text.
    pub search: String,
    /// Status filter.
    pub status_filter: Option<String>,
    /// Sort column and whether it is ascending; `None` = the view's own order.
    pub sort: Option<(usize, bool)>,
    /// Show archived records.
    pub show_archived: bool,
    /// The latest message, whether it is an error, and when it came.
    pub toast: Option<(String, bool, Instant)>,
    /// Alerts from the server that nobody has shown yet.
    pub alerts: Vec<Alert>,
    /// All messages of this session.
    pub messages: Vec<String>,
    undo: Option<Undo>,
    /// The open secret and the last input since.
    peek: Option<(Peek, Timestamp)>,
    /// Which columns each table shows.
    pub columns: Columns,
    /// The other choices of each module's settings.
    pub options: Options,
    /// The option whose new value is being asked for.
    changing: Option<&'static str>,
    /// Why the current list couldn't be loaded, if it couldn't.
    pub load_error: Option<String>,
}

/// A vault result in plain words: storage errors and refusals alike.
fn flat<T>(r: anyhow::Result<DomainResult<T>>) -> Result<T, String> {
    match r {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(e)) => Err(plain(&e)),
        Err(e) => Err(format!("{e:#}")),
    }
}

/// Checks a username being chosen.
pub fn check_username(name: &str) -> Result<(), String> {
    if name.trim().is_empty() { Err("the username can't be empty".into()) } else { Ok(()) }
}

/// Checks a password being chosen and, once typed, its repetition.
pub fn check_password_pair(new: &SecretString, again: Option<&SecretString>) -> Result<(), String> {
    check_new_password(new).map_err(|e| plain(&e))?;
    match again {
        Some(a) if a.expose_secret() != new.expose_secret() => Err("the passwords don't match: try again".into()),
        _ => Ok(()),
    }
}

/// Checks a recovery key as it is typed, and returns how many of its 24 words there are.
pub fn check_recovery_words(words: &SecretString) -> Result<usize, String> {
    check_recovery_key(words).map_err(|e| match e {
        idazmahai_core::DomainError::Invalid { message, .. } => message,
        e => plain(&e),
    })
}

/// How logging in stands after failed tries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoginTries {
    /// Tries left before the next wait (at least 1).
    pub left: u16,
    /// A try has failed since the last login.
    pub failed: bool,
    /// Nothing can be tried for this many more seconds (0: go ahead).
    pub wait: i64,
}

impl Workspace {
    /// Opens the workspace on `db`, locked (or waiting for setup on the first run).
    pub fn new(db: Db, vault: Vault) -> anyhow::Result<Self> {
        let clock = db.store().clock_arc();
        let modules = modules::all();
        let account = db.block_on(Account::new(db.store(), vault).load())?;
        Ok(Self {
            clock,
            vault,
            key: None,
            has_account: account.is_some(),
            net: None,
            http: Arc::new(Ureq::new()),
            worker: None,
            background_sync: false,
            enrollment: None,
            left: 0,
            needs_code: account.as_ref().is_some_and(|a| a.totp.is_some()),
            username: account.map(|a| a.username.as_str().to_string()).unwrap_or_default(),
            subs: vec![0; modules.len()],
            modules,
            cur: 0,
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
            toast: None,
            alerts: Vec::new(),
            messages: vec![],
            undo: None,
            peek: None,
            columns: Columns::default(),
            options: Options::default(),
            changing: None,
            load_error: None,
            db,
        })
    }

    fn account(&self) -> Account<'_> {
        Account::new(self.db.store(), self.vault)
    }

    /// What views need to read and write.
    pub fn cx(&self) -> Ctx<'_> {
        Ctx {
            db: &self.db,
            clock: &*self.clock,
            net: self.net.as_ref(),
            options: &self.options,
            worker: self.worker.as_ref(),
        }
    }

    /// The database.
    pub fn db(&self) -> &Db {
        &self.db
    }

    /// The clock.
    pub fn clock(&self) -> &dyn Clock {
        &*self.clock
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

    /// The actions the current view offers for the selected row, with their labels.
    /// A secret's actions are offered only while it is open ([`Workspace::peek`]).
    pub fn actions(&self) -> Vec<(Action, &'static str)> {
        let secret = self.selected().and_then(|i| self.view().secret(i));
        match self.peeked() {
            Some(p) if secret == Some(p.secret) => p.actions.clone(),
            _ => self.view().actions_for(self.selected()),
        }
    }

    /// Shows a message (and keeps it in [`Workspace::messages`]).
    pub fn toast(&mut self, msg: impl Into<String>, error: bool) {
        let m = msg.into();
        self.messages.push(if error { format!("✗ {m}") } else { m.clone() });
        self.toast = Some((m, error, Instant::now()));
    }

    // ───────────────────────────── access ─────────────────────────────

    /// Whether there is an account, and whether it is unlocked.
    pub fn access(&self) -> Access {
        match (self.has_account, &self.key) {
            (false, _) => Access::Setup,
            (true, None) => Access::Locked,
            (true, Some(_)) => Access::Open,
        }
    }

    /// How many tries are left, or how long to wait. Resetting the password waits too.
    pub fn login_tries(&self) -> LoginTries {
        let auth = self.db.block_on(self.account().load()).ok().flatten();
        let (failed, until) = auth.map_or((0, None), |a| (a.failed_attempts, a.locked_until));
        let now = self.clock.now();
        LoginTries {
            left: LOCKOUT_AFTER.saturating_sub(failed).max(1),
            failed: failed > 0,
            wait: until.filter(|u| *u > now).map_or(0, |u| (u.as_millisecond() - now.as_millisecond() + 999) / 1000),
        }
    }

    /// True once unlocked.
    pub fn unlocked(&self) -> bool {
        self.key.is_some()
    }

    /// First run: creates the account and unlocks. Returns the 24-word recovery key, to be shown
    /// once.
    pub fn setup(&mut self, user: &str, pass: &SecretString, again: &SecretString) -> Result<SecretString, String> {
        let user = user.trim();
        check_username(user)?;
        check_password_pair(pass, Some(again))?;
        let (phrase, key) = self.db.block_on(self.account().setup(user, pass)).map_err(|e| format!("{e:#}"))?;
        self.username = user.to_string();
        self.has_account = true;
        self.key = Some(key);
        self.start_feeds();
        self.reload();
        Ok(phrase)
    }

    /// Unlocks with the password and, with two-factor on, a code. Failures are counted and
    /// lead to a waiting time.
    pub fn unlock(&mut self, pass: &SecretString, code: Option<&str>) -> Result<(), String> {
        let key = flat(self.db.block_on(self.account().unlock(pass, code)))?;
        self.unlocked_with(key);
        Ok(())
    }

    /// Forgotten password: sets a new one with a recovery secret, and unlocks.
    pub fn recover(
        &mut self,
        with: RecoverWith,
        secret: &SecretString,
        new: &SecretString,
        again: &SecretString,
    ) -> Result<(), String> {
        check_password_pair(new, Some(again))?;
        let acc = self.account();
        let r = match with {
            RecoverWith::Code => self.db.block_on(acc.reset_with_recovery_code(secret.expose_secret().trim(), new)),
            RecoverWith::Key => self.db.block_on(acc.reset_with_recovery_key(secret, new)),
        };
        let key = flat(r)?;
        self.unlocked_with(key);
        Ok(())
    }

    fn unlocked_with(&mut self, key: DataKey) {
        self.key = Some(key);
        self.open_default_tabs();
        self.start_feeds();
        // Series instances due by now (G2); errors are shown but don't get in the way.
        if let Err(e) = self.db.write(async |tx| tx.generate_all().await) {
            self.toast(store_msg(&e), true);
        }
        self.reload();
    }

    /// Locks: forgets the data key and stops the background sync. An open form is kept, and the
    /// loaded rows stay in memory, so show nothing while [`Workspace::access`] isn't
    /// [`Access::Open`]. Returns false if it was locked already.
    pub fn lock(&mut self) -> bool {
        if self.key.is_none() {
            return false;
        }
        self.key = None;
        self.net = None;
        self.worker = None;
        self.enrollment = None;
        self.peek = None;
        true
    }

    // ───────────────────────────── secrets ─────────────────────────────

    /// Shows the state and actions of one secret on the Security list, and closes any other. It
    /// closes by itself after [`PEEK_WINDOW`] without input, on leaving the list and on lock.
    /// The same as [`Action::Open`] on its row.
    pub fn peek(&mut self, secret: Secret) -> Result<(), String> {
        self.peek = None;
        if !self.unlocked() {
            return Err("unlock first".into());
        }
        let Some(i) = self.rows.iter().position(|r| self.view().secret(r) == Some(secret)) else {
            return Err("open Me → Security first".into());
        };
        self.select_row(i);
        let p = modules::account::peek(&self.cx(), secret).map_err(|e| store_msg(&e))?;
        self.peek = p.map(|p| (p, self.clock.now()));
        Ok(())
    }

    /// The open secret, or `None` if there is none or its time is up. Ask at least once a second
    /// while one is showing, so that it disappears on time.
    pub fn peeked(&self) -> Option<&Peek> {
        let (p, since) = self.peek.as_ref()?;
        let idle = self.clock.now().duration_since(*since);
        (self.unlocked() && !idle.is_negative() && idle < PEEK_WINDOW).then_some(p)
    }

    /// There was input: the open secret stays for another [`PEEK_WINDOW`].
    pub fn keep_peek(&mut self) {
        let open = self.peeked().is_some();
        let now = self.clock.now();
        match &mut self.peek {
            Some((_, since)) if open => *since = now,
            p => *p = None,
        }
    }

    /// Hides the open secret.
    pub fn close_peek(&mut self) {
        self.peek = None;
    }

    /// Something about the secrets changed: an open one shows its new state.
    fn refresh_peek(&mut self) {
        if let Some(s) = self.peeked().map(|p| p.secret) {
            let p = modules::account::peek(&self.cx(), s).ok().flatten();
            self.peek = p.map(|p| (p, self.clock.now()));
        }
    }

    /// Changes the password (with a code when two-factor is on).
    pub fn change_password(
        &mut self,
        old: &SecretString,
        new: &SecretString,
        again: &SecretString,
        code: Option<&str>,
    ) -> Result<(), String> {
        check_password_pair(new, Some(again))?;
        flat(self.db.block_on(self.account().change_password(old, new, code)))?;
        self.reload();
        self.refresh_peek();
        Ok(())
    }

    /// Whether `flow` makes sense now; if not, why (two-factor already on, …).
    pub fn check_flow(&self, flow: &Flow) -> Result<(), String> {
        match flow {
            Flow::EnableTwoFactor if self.needs_code => Err("two-factor is already on".into()),
            Flow::DisableTwoFactor if !self.needs_code => Err("two-factor is already off".into()),
            Flow::NewRecoveryCodes if !self.needs_code => {
                Err("recovery codes come with two-factor: turn it on first".into())
            }
            _ => Ok(()),
        }
    }

    /// Starts turning two-factor on: what to scan or type into an authenticator app. Nothing is
    /// stored until [`Workspace::confirm_two_factor`].
    pub fn begin_two_factor(&mut self) -> Result<TwoFactorSetup, String> {
        self.check_flow(&Flow::EnableTwoFactor)?;
        let key = self.key.as_ref().ok_or("unlock first")?;
        let en = flat(self.db.block_on(self.account().begin_totp(key)))?;
        let copy = |s: &SecretString| SecretString::from(s.expose_secret().to_string());
        let out = TwoFactorSetup { uri: copy(&en.uri), base32: copy(&en.base32) };
        self.enrollment = Some(en);
        Ok(out)
    }

    /// Finishes turning two-factor on with a first code from the app. Returns the recovery
    /// codes, one per line, to be shown once. After a wrong code, try again with the next one.
    pub fn confirm_two_factor(&mut self, code: &str) -> Result<SecretString, String> {
        let en = self.enrollment.as_ref().ok_or("start turning on two-factor first")?;
        let key = self.key.as_ref().ok_or("unlock first")?;
        let codes = flat(self.db.block_on(self.account().confirm_totp(key, en, code.trim())))?;
        self.enrollment = None;
        self.needs_code = true;
        self.reload();
        self.refresh_peek();
        Ok(lines(&codes))
    }

    /// Gives up turning two-factor on.
    pub fn cancel_two_factor(&mut self) {
        self.enrollment = None;
    }

    /// Turns two-factor off.
    pub fn disable_two_factor(&mut self, pass: &SecretString, code: &str) -> Result<(), String> {
        self.check_flow(&Flow::DisableTwoFactor)?;
        flat(self.db.block_on(self.account().disable_totp(pass, code.trim())))?;
        self.needs_code = false;
        self.reload();
        self.refresh_peek();
        Ok(())
    }

    /// Replaces the recovery codes; needs an authenticator code. Returns them, one per line, to
    /// be shown once.
    pub fn new_recovery_codes(&mut self, code: &str) -> Result<SecretString, String> {
        self.check_flow(&Flow::NewRecoveryCodes)?;
        let key = self.key.as_ref().ok_or("unlock first")?;
        let codes = flat(self.db.block_on(self.account().new_recovery_codes(key, code.trim())))?;
        self.refresh_peek();
        Ok(lines(&codes))
    }

    /// Replaces the 24-word recovery key and returns it, to be shown once.
    pub fn new_recovery_key(&mut self, pass: &SecretString, code: Option<&str>) -> Result<SecretString, String> {
        let phrase = flat(self.db.block_on(self.account().new_recovery_key(pass, code)))?;
        self.refresh_peek();
        Ok(phrase)
    }

    /// Saves a recovery secret to a new private file.
    pub fn save_secret(&self, kind: SecretKind, secret: &SecretString, path: &Path) -> Result<(), String> {
        write_secret(path, &kind.file_text(&self.username, secret.expose_secret()))
            .map_err(|e| format!("could not save to {}: {e}", path.display()))
    }

    // ────────────────────────────── lists ──────────────────────────────

    /// Reloads the current list, keeping the selection on the same record when possible.
    pub fn reload(&mut self) {
        self.left = modules::notifications::pending(&self.cx()).map_or(0, |v| v.len());
        let keep = self.selected().map(|i| i.id);
        let r = self.view().load(&self.cx(), self.show_archived);
        (self.all_rows, self.load_error) = match r {
            Ok(v) => (v, None),
            Err(e) => {
                let m = store_msg(&e);
                self.toast(m.clone(), true);
                (vec![], Some(m))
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

    /// Selects the row of record `id`, if it is listed.
    pub fn select(&mut self, id: Id) {
        if let Some(i) = self.rows.iter().position(|r| r.id == id) {
            self.select_row(i);
        }
    }

    /// Selects row `i` (the last one if there are fewer).
    pub fn select_row(&mut self, i: usize) {
        self.cursor = i.min(self.rows.len().saturating_sub(1));
        self.load_history();
    }

    /// Moves the selection by `delta` rows, stopping at the ends.
    pub fn move_cursor(&mut self, delta: isize) {
        if !self.rows.is_empty() {
            self.select_row((self.cursor as isize).saturating_add(delta).max(0) as usize);
        }
    }

    fn load_history(&mut self) {
        self.history = match self.selected() {
            Some(it) if !it.record.is_empty() => {
                let (rec, id) = (it.record, it.id);
                self.db.read(async |c| records::history(c, rec, id, HISTORY).await).unwrap_or_default()
            }
            _ => vec![],
        };
    }

    /// Switches to the module at `idx`. Refused while a form is open.
    pub fn goto(&mut self, idx: usize) {
        if self.form.is_some() {
            self.toast("finish the form first: save or discard it", true);
            return;
        }
        self.cur = idx;
        self.reset_list();
    }

    /// Switches to `module`. Refused while a form is open.
    pub fn goto_module(&mut self, module: Module) {
        if let Some(i) = self.modules.iter().position(|m| m.module == module) {
            self.goto(i);
        }
    }

    /// Opens record `id` in sub-view `view` of `module`, selected, with its details showing.
    pub fn open_record(&mut self, module: Module, view: &str, id: Id) {
        self.goto_module(module);
        if self.module().module != module {
            return;
        }
        if let Some(v) = self.module().views.iter().position(|v| v.name() == view) {
            self.set_sub(v);
        }
        self.select(id);
        self.details = self.selected().is_some_and(|i| i.id == id);
    }

    fn reset_list(&mut self) {
        self.peek = None;
        self.cursor = 0;
        self.details = false;
        self.search.clear();
        self.status_filter = None;
        self.sort = self.default_sort();
        self.reload();
    }

    /// Shows sub-view `s` of the current module.
    pub fn set_sub(&mut self, s: usize) {
        let n = self.module().views.len();
        self.subs[self.cur] = s.min(n - 1);
        self.reset_list();
    }

    /// Shows only rows whose title or cells contain `text` (empty = all).
    pub fn set_search(&mut self, text: &str) {
        self.search = text.to_string();
        self.cursor = 0;
        self.refilter();
    }

    /// The statuses in the list, for a filter menu.
    pub fn statuses(&self) -> Vec<String> {
        let mut st: Vec<String> = self.all_rows.iter().map(|i| i.status.clone()).filter(|s| !s.is_empty()).collect();
        st.sort();
        st.dedup();
        st
    }

    /// Shows only rows with this status (`None` = all).
    pub fn set_status_filter(&mut self, status: Option<String>) {
        self.status_filter = status;
        self.cursor = 0;
        self.refilter();
    }

    /// The name of the table of view `v` of the current module in [`Workspace::columns`].
    pub fn table_name(&self, v: usize) -> String {
        format!("{}/{}", self.module().name, self.module().views[v].rows_name())
    }

    /// The columns to show in the current table, as indexes into [`View::columns`].
    pub fn shown_columns(&self) -> Vec<usize> {
        let table = self.table_name(self.sub());
        let cols = self.view().columns();
        (0..cols.len()).filter(|&i| self.columns.shown(&table, &cols[i])).collect()
    }

    /// Shows or hides column `col` in the tables of view `v` of the current module.
    pub fn show_column(&mut self, v: usize, col: usize, on: bool) {
        let table = self.table_name(v);
        let c = self.module().views[v].columns()[col];
        if let Err(e) = self.columns.set(&table, &c, on) {
            self.toast(format!("{e:#}"), true);
        }
    }

    // ───────────────────────────── settings ─────────────────────────────

    /// The current module's options, in order.
    pub fn choices(&self) -> Vec<Choice> {
        options::of(self.module())
    }

    /// The value of one of the current module's options.
    pub fn choice_value(&self, c: &Choice) -> String {
        self.options.value(self.module().module, c, &*self.clock)
    }

    /// Changes one of the current module's options: flips a switch, or asks for the new value.
    pub fn change_choice(&mut self, key: &str) -> Next {
        let Some(c) = self.choices().into_iter().find(|c| c.key == key) else { return Next::Done };
        let now = self.choice_value(&c);
        if matches!(c.allowed, Allowed::Switch(_)) {
            self.set_choice(&c, if now == "yes" { "no" } else { "yes" });
            return Next::Done;
        }
        self.changing = Some(c.key);
        Next::Ask(c.ask(&now), None)
    }

    /// Asks which saved place the forecast is for. The answer also fetches its weather.
    pub fn ask_weather_place(&mut self) -> Next {
        let a = weather::ask_place(&self.cx());
        self.apply(a, None)
    }

    /// Makes the forecast be for the place with this id, and fetches its weather.
    fn use_weather_place(&mut self, id: &str) -> Next {
        let a = id.parse::<uuid::Uuid>().map_or(Act::Unhandled, |id| weather::use_place(&self.cx(), Id(id)));
        let ok = matches!(a, Act::Ok(_));
        let next = self.apply(a, None);
        if ok {
            self.sync_now(Some(Source::Weather));
        }
        next
    }

    fn answer_option(&mut self, text: &str) {
        let Some(c) = self.choices().into_iter().find(|c| Some(c.key) == self.changing) else { return };
        match c.problem(text, &*self.clock) {
            Some(m) => self.toast(m, true),
            None => self.set_choice(&c, text),
        }
    }

    fn set_choice(&mut self, c: &Choice, value: &str) {
        let m = self.module().module;
        match self.options.set(m, c, value) {
            Ok(()) => self.toast(format!("✓ {} changed", c.name.to_lowercase()), false),
            Err(e) => self.toast(format!("{e:#}"), true),
        }
        if c.key == options::SORT {
            self.sort = self.default_sort();
        }
        if let Some(w) = &self.worker {
            w.set_options(&self.options);
        }
        self.reload();
    }

    /// Every module starts on the tab chosen in its settings.
    fn open_default_tabs(&mut self) {
        for (i, m) in self.modules.iter().enumerate() {
            let tab = self.options.get(m.module, options::TAB);
            if let Some(v) = tab.and_then(|t| m.views.iter().position(|v| v.name() == t)) {
                self.subs[i] = v;
            }
        }
        self.sort = self.default_sort();
    }

    fn default_sort(&self) -> Option<(usize, bool)> {
        let name = self.options.get(self.module().module, options::SORT)?;
        let v = self.view();
        if v.side_list() || v.paged() {
            return None;
        }
        v.columns().iter().position(|c| c.name == name).map(|i| (i, true))
    }

    /// Clears search and status filter.
    pub fn clear_filters(&mut self) {
        if !self.search.is_empty() || self.status_filter.is_some() {
            self.search.clear();
            self.status_filter = None;
            self.refilter();
        }
    }

    /// Sorts by a column `(index, ascending)`, or in the view's own order (`None`). Empty cells
    /// come last either way.
    pub fn set_sort(&mut self, sort: Option<(usize, bool)>) {
        self.sort = sort;
        if sort.is_some() { self.refilter() } else { self.reload() }
    }

    /// Shows or hides archived records.
    pub fn set_show_archived(&mut self, on: bool) {
        self.show_archived = on;
        self.toast(if on { "showing archived records" } else { "hiding archived records" }, false);
        self.reload();
    }

    // ───────────────────────────── actions ─────────────────────────────

    /// Runs an action on the selected record. Results and refusals go to [`Workspace::toast`].
    pub fn run(&mut self, action: Action) -> Next {
        let it = self.selected().cloned();
        match action {
            Action::New => return self.open_new(),
            Action::Edit => self.open_edit(),
            Action::Open => {
                if let Some(it) = it {
                    match self.view().enter(&self.cx(), &it) {
                        Act::Unhandled => self.details = true,
                        a => return self.apply(a, Some(it.id)),
                    }
                }
            }
            Action::Trash => self.lifecycle(Op::Trash),
            Action::Archive => self.lifecycle(Op::Archive),
            Action::Unarchive => self.lifecycle(Op::Unarchive),
            Action::UndoTrash => self.undo_trash(),
            Action::ToggleUnits => {
                if let Some(c) = self.choices().into_iter().find(|c| c.key == weather::UNIT) {
                    let other = if self.choice_value(&c) == "°F" { "°C" } else { "°F" };
                    self.set_choice(&c, other);
                }
            }
            _ => {
                if let Some(s) = it.as_ref().and_then(|i| self.view().secret(i)) {
                    if self.peeked().is_none_or(|p| p.secret != s) {
                        self.toast(format!("open \"{}\" first", s.name()), true);
                        return Next::Done;
                    }
                    self.keep_peek();
                }
                let a = self.view().act(&self.cx(), action, it.as_ref());
                return self.apply(a, it.map(|i| i.id));
            }
        }
        Next::Done
    }

    /// The answer to a question from [`Next::Ask`], about record `item`. There may be another
    /// question after it.
    pub fn answer(&mut self, tag: &'static str, item: Option<Id>, text: &str) -> Next {
        if tag == options::TAG {
            self.answer_option(text);
            return Next::Done;
        }
        if tag == weather::PLACE {
            return self.use_weather_place(text);
        }
        let it = item.and_then(|id| self.rows.iter().find(|r| r.id == id).cloned());
        let a = self.view().answer(&self.cx(), tag, it.as_ref(), text);
        self.apply(a, item)
    }

    /// Carries out what a view returned.
    fn apply(&mut self, a: Act, item: Option<Id>) -> Next {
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
            Act::Ask(q) => return Next::Ask(q, item),
            Act::Sub(s) => self.set_sub(s),
            Act::Sync(only) => self.sync_now(only),
            Act::Open { module, view, id } => self.open_record(module, view, id),
            Act::Peek(s) => {
                if let Err(m) = self.peek(s) {
                    self.toast(m, true);
                }
            }
            Act::Flow(f) => match self.check_flow(&f) {
                Ok(()) => return Next::Flow(f),
                Err(m) => self.toast(m, true),
            },
        }
        Next::Done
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

    fn open_new(&mut self) -> Next {
        match self.view().new_form(&self.cx()) {
            Ok(Some(f)) => {
                self.form = Some(f);
                self.details = false;
            }
            Ok(None) => {
                let it = self.selected().cloned();
                let a = self.view().act(&self.cx(), Action::New, it.as_ref());
                if matches!(a, Act::Unhandled) {
                    self.toast("nothing to create here", true);
                } else {
                    return self.apply(a, it.map(|i| i.id));
                }
            }
            Err(e) => self.toast(store_msg(&e), true),
        }
        Next::Done
    }

    fn lifecycle(&mut self, op: Op) {
        if !self.view().lifecycle() {
            self.toast("not available here", true);
            return;
        }
        let Some(it) = self.selected().cloned() else { return };
        if it.record.is_empty() {
            return;
        }
        let r = self.db.write(async |tx| records::apply(tx, op, it.record, it.id).await);
        match (r, op) {
            (Ok(()), Op::Trash) => {
                self.toast(format!("trashed \"{}\"", it.title), false);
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

    /// Deletes a trashed record and its history forever. Confirm with the user first.
    pub fn purge(&mut self, record: &'static str, id: Id, title: &str) {
        match self.db.write(async |tx| records::apply(tx, Op::Purge, record, id).await) {
            Ok(()) => {
                self.toast(format!("deleted \"{title}\" forever"), false);
                self.reload();
            }
            Err(e) => self.toast(store_msg(&e), true),
        }
    }

    // ────────────────────────────── form ──────────────────────────────

    /// Stages a value for the selected field of the open form and reports its first problem.
    pub fn stage(&mut self, value: &str) {
        let clock = self.clock.clone();
        let problem = self.form.as_mut().and_then(|f| {
            f.stage(value, &*clock);
            let m = f.field_problems(f.sel).next().map(String::from)?;
            Some(format!("{}: {m}", f.fields[f.sel].label))
        });
        if let Some(m) = problem {
            self.toast(m, true);
        }
    }

    /// Stages `value` in field `i` of the open form as it is typed. What is wrong is in
    /// [`Form::problems`]; no message is shown.
    pub fn type_into(&mut self, i: usize, value: &str) {
        if let Some(f) = self.form.as_mut() {
            f.sel = i;
            f.stage(value, &*self.clock);
        }
    }

    /// Checks the open form again with the current time and writes it in one transaction.
    /// Returns false, with the reason in [`Workspace::toast`], if it can't be saved.
    pub fn save(&mut self) -> bool {
        let Some(f) = &self.form else { return false };
        let is_new = f.is_new;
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
                let note = id.filter(|_| is_new).and_then(|id| self.view().created(&self.cx(), id));
                self.toast(note.map_or("✓ saved".into(), |n| format!("✓ saved ({n})")), false);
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

    /// True if closing the form would lose something: confirm with the user first.
    pub fn unsaved(&self) -> bool {
        self.form.as_ref().is_some_and(Form::dirty)
    }

    /// Closes the form without saving.
    pub fn discard(&mut self) {
        self.form = None;
    }

    /// Creates a tag, place, contact or link from `text` for the selected field of the form, and
    /// adds it to the field's options. Stage it to select it.
    pub fn create_option(&mut self, text: &str) -> Result<Opt, String> {
        let kind = self
            .form
            .as_ref()
            .and_then(|f| f.fields.get(f.sel))
            .and_then(|f| f.creates)
            .ok_or("nothing can be created here")?;
        let opt = modules::account::quick_create(&self.cx(), kind, text)?;
        if let Some(f) = self.form.as_mut() {
            f.fields[f.sel].opts.push(opt.clone());
        }
        Ok(opt)
    }

    // ──────────────────────────── statistics ────────────────────────────

    /// The two compared periods of the current Stats view, as typed.
    pub fn periods(&self) -> Option<[String; 2]> {
        self.view().stats().map(|s| s.periods())
    }

    /// Why `text` can't be period `side` for the statistics shown (the picked ones, or the
    /// selected one); `None` if it can. Call it while the user types.
    pub fn check_period(&self, side: Side, text: &str) -> Option<String> {
        self.view().stats()?.check(side, text, self.selected(), &*self.clock).err()
    }

    /// Sets one of the two periods: a preset ([`crate::stats::PRESETS`]), any other period
    /// word, or `2026-01-01..2026-03-31`.
    pub fn set_period(&mut self, side: Side, text: &str) -> Result<(), String> {
        let s = self.view().stats().ok_or("open a Stats view first")?;
        s.set(side, text, self.selected(), &*self.clock)?;
        self.reload();
        Ok(())
    }

    /// Why `day` can't be picked while choosing period `side` in a calendar; `None` if it can.
    /// `start` is the first day once that is chosen, and `day` is then the last one.
    pub fn period_day_problem(&self, side: Side, start: Option<Date>, day: Date) -> Option<String> {
        self.view().stats()?.day_problem(side, start, day, self.selected(), &*self.clock)
    }

    // ───────────────────────────── the calendar ─────────────────────────────

    /// Shows the week of `day` in the Calendar, or the current week.
    pub fn show_week(&mut self, day: Option<Date>) {
        let Some(w) = self.view().week() else { return };
        w.show(day);
        self.cursor = 0;
        self.details = false;
        self.reload();
    }

    /// How often `action` was done to the selected record, by its change log.
    pub fn times(&self, action: &str) -> i64 {
        let Some(it) = self.selected() else { return 0 };
        self.db.read(async |c| records::times(c, it.record, it.id, action).await).unwrap_or(0)
    }

    // ────────────────────────────── feeds ──────────────────────────────

    /// What a title search needs, to run it on another thread; or why films can't be searched.
    pub fn film_search(&self) -> Result<FilmSearch, String> {
        match self.net.as_ref().filter(|_| jobs::ready(&self.db, Source::Films)) {
            Some(net) => Ok(FilmSearch::new(&self.db, self.clock.clone(), net)),
            None => Err(NO_FILM_SEARCH.into()),
        }
    }

    /// Looks films up by title, for a form field with
    /// [`film_search`](crate::form::Field::film_search). Stage a hit's `imdb_id`. It waits for the
    /// provider: a window uses [`Workspace::film_search`] instead.
    pub fn search_films(&self, title: &str) -> Result<Vec<crate::feeds::omdb::Hit>, String> {
        match self.net.as_ref().filter(|_| jobs::ready(&self.db, Source::Films)) {
            Some(net) => jobs::search_films(&self.db, net, title.trim()),
            None => Err(NO_FILM_SEARCH.into()),
        }
    }

    /// Sets which episodes of season `season` of the series `id` were watched.
    pub fn set_episodes(&mut self, id: Id, season: u16, watched: &[u16]) -> Result<(), String> {
        crate::modules::feeds::set_episodes(&self.cx(), id, season, watched)?;
        self.reload();
        Ok(())
    }

    /// Sets up the integrations, lists and jobs (first run), network access and, when
    /// enabled, the background sync worker. Called once the data key is known.
    fn start_feeds(&mut self) {
        let Some(key) = self.key.clone() else { return };
        if let Err(e) = jobs::seed(&self.db) {
            self.toast(format!("feeds setup: {e}"), true);
        }
        let shared = client::shared(&self.db, &key);
        self.net = Some(Net::new(Arc::new(Through::new(self.http.clone(), shared.clone())), key.clone()));
        if self.background_sync {
            let path = self.db.path().to_path_buf();
            let (clock, http, options) = (self.clock.clone(), self.http.clone(), self.options.clone());
            self.worker = Some(Worker::start(path, clock, http, key, options, shared));
        }
    }

    /// Runs syncs in a background thread while unlocked. Takes effect at the next unlock.
    pub fn set_background_sync(&mut self, on: bool) {
        self.background_sync = on;
    }

    /// Replaces the HTTP transport (tests use recorded responses).
    pub fn set_http(&mut self, http: Arc<dyn Http>) {
        self.http = http.clone();
        if let Some(key) = &self.key {
            self.net = Some(Net::new(http, key.clone()));
        }
    }

    /// Syncs one feed (`Some`) or every feed that is set up (`None`): in the background if the
    /// worker runs, else right away.
    pub fn sync_now(&mut self, only: Option<Source>) {
        if let Some(w) = &self.worker {
            w.run(only);
            self.toast("syncing in the background…", false);
            return;
        }
        let Some(net) = &self.net else { return };
        let runs = jobs::run_all(&self.db, net, only);
        self.report_runs(&runs, true);
        self.reload();
    }

    fn report_runs(&mut self, runs: &[(String, Outcome)], manual: bool) {
        let errors: Vec<String> =
            runs.iter().filter_map(|(j, o)| o.as_ref().err().map(|e| format!("{j}: {e}"))).collect();
        for (j, o) in runs {
            self.messages.push(match o {
                Ok(m) => format!("{j}: {m}"),
                Err(e) => format!("✗ {j}: {e}"),
            });
        }
        // Background runs only go to the message history (and each integration shows its jobs'
        // last outcome), so one feed's trouble doesn't interrupt whatever you are doing.
        if !manual {
            return;
        }
        if let Some(first) = errors.first() {
            let more =
                if errors.len() > 1 { format!(" (+{} more, see messages)", errors.len() - 1) } else { String::new() };
            self.toast(format!("{first}{more}"), true);
        } else {
            let summary: Vec<String> = runs.iter().filter_map(|(_, o)| o.as_ref().ok().cloned()).collect();
            self.toast(if summary.is_empty() { "nothing to sync".into() } else { summary.join(" · ") }, false);
        }
    }

    /// Picks up background sync results; call it now and then (a few times a second is plenty).
    /// The list is reloaded unless a form is open.
    pub fn poll_sync(&mut self) {
        let reports = self.worker.as_ref().map(|w| w.poll()).unwrap_or_default();
        if reports.is_empty() {
            return;
        }
        for r in &reports {
            self.report_runs(&r.runs, r.manual);
            if let Some(t) = &r.trouble {
                self.messages.push(format!("✗ {t}"));
            }
        }
        self.alerts.extend(reports.into_iter().flat_map(|r| r.alerts));
        if self.form.is_none() {
            self.reload();
        }
    }

    /// Calls every endpoint once and saves the raw replies next to the database, for when a
    /// provider's replies don't parse. The outcome of each call goes to the message history.
    pub fn check_feeds(&mut self) {
        let Some(net) = &self.net else { return };
        let dir = self.db.path().parent().map(|p| p.join("feeds-check")).unwrap_or_default();
        let results = jobs::check(&self.db, net, &dir);
        let bad = results.iter().filter(|(_, r)| r.is_err()).count();
        self.messages.extend(results.iter().map(|(name, r)| match r {
            Ok(m) => format!("{name}: {m}"),
            Err(e) => format!("✗ {name}: {e}"),
        }));
        self.toast(
            format!(
                "feeds check: {} ok, {bad} failed; replies in {} (see messages)",
                results.len() - bad,
                dir.display()
            ),
            bad > 0,
        );
    }
}

fn lines(codes: &[SecretString]) -> SecretString {
    SecretString::from(codes.iter().map(|c| c.expose_secret()).collect::<Vec<_>>().join("\n"))
}
