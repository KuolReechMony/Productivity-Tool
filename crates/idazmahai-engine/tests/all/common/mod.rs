//! The harness of the engine's tests: a workspace on a temp database with a fake clock and the
//! cheap test KDF, driven by actions and values. No keys, no screen.
#![allow(dead_code)]

use std::sync::Arc;

use idazmahai_core::settings::Module;
use idazmahai_core::time::FakeClock;
use idazmahai_core::{Clock, Id};
use idazmahai_engine::action::Action;
use idazmahai_engine::data::Db;
use idazmahai_engine::feeds::http::{Http, Recorded};
use idazmahai_engine::screen::{Ask, Flow};
use idazmahai_engine::workspace::{Access, Next, Workspace};
use idazmahai_vault::{KdfParams, Vault};
use secrecy::{ExposeSecret, SecretString};

pub const PASS: &str = "correct horse";

pub struct T {
    pub ws: Workspace,
    pub clock: Arc<FakeClock>,
    /// The recovery key shown at setup.
    pub phrase: String,
    /// The question waiting for an answer.
    pub asked: Option<(Ask, Option<Id>)>,
    pub dir: tempfile::TempDir,
}

pub fn pw(s: &str) -> SecretString {
    SecretString::from(s.to_string())
}

pub fn vault() -> Vault {
    Vault::with_params(KdfParams::INSECURE_FOR_TESTS)
}

pub fn clock(at: &str, tz: &str) -> Arc<FakeClock> {
    Arc::new(FakeClock::at(at, tz))
}

/// A workspace without an account yet; `prep` fills the database first. No network.
pub fn locked(clock: Arc<FakeClock>, prep: impl FnOnce(&Db)) -> T {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("idazmahai.db"), clock.clone() as Arc<dyn Clock>).unwrap();
    prep(&db);
    let mut ws = Workspace::new(db, vault()).unwrap();
    ws.set_http(Arc::new(Recorded::new()));
    T { ws, clock, phrase: String::new(), asked: None, dir }
}

/// An unlocked workspace at `at`, with data from `prep` and these network replies.
pub fn open_with(clock: Arc<FakeClock>, http: Arc<dyn Http>, prep: impl FnOnce(&Db)) -> T {
    let mut t = locked(clock, prep);
    t.ws.set_http(http);
    t.phrase = t.ws.setup("kuol", &pw(PASS), &pw(PASS)).unwrap().expose_secret().to_string();
    assert_eq!(t.ws.access(), Access::Open);
    t
}

/// An empty, unlocked workspace on Monday 14 December 2026, 10:00.
pub fn fresh() -> T {
    open_with(clock("2026-12-14T10:00:00", "Europe/Berlin"), Arc::new(Recorded::new()), |_| ())
}

impl T {
    /// Goes to `view` of `module`.
    pub fn go(&mut self, module: Module, view: &str) {
        self.ws.goto_module(module);
        let i = self.ws.module().views.iter().position(|v| v.name() == view);
        self.ws.set_sub(i.unwrap_or_else(|| panic!("no {view} in {module:?}")));
        assert_eq!((self.ws.module().module, self.ws.view().name()), (module, view));
    }

    fn follow(&mut self, n: Next) -> Option<Flow> {
        match n {
            Next::Done => None,
            Next::Ask(q, id) => {
                self.asked = Some((q, id));
                None
            }
            Next::Flow(f) => Some(f),
        }
    }

    /// Runs an action on the selected row.
    pub fn act(&mut self, a: Action) -> Option<Flow> {
        assert!(self.asked.is_none(), "unanswered: {:?}", self.asked.as_ref().map(|q| &q.0.label));
        let n = self.ws.run(a);
        self.follow(n)
    }

    /// Answers the open question.
    pub fn answer(&mut self, text: &str) {
        let (q, id) = self.asked.take().unwrap_or_else(|| panic!("nothing asked: {:?}", self.ws.toast));
        let n = self.ws.answer(q.tag, id, text);
        assert!(self.follow(n).is_none());
    }

    /// Answers the open question with what it suggests: the prefilled text or first option.
    pub fn accept(&mut self) {
        let q = &self.asked.as_ref().unwrap_or_else(|| panic!("nothing asked: {:?}", self.ws.toast)).0;
        let text = match q.opts.first() {
            Some(o) if q.prefill.is_empty() => o.key.clone(),
            _ => q.prefill.clone(),
        };
        self.answer(&text);
    }

    /// Runs an action that must succeed without asking anything.
    pub fn done(&mut self, a: Action) {
        self.act(a);
        assert!(self.asked.is_none(), "asked: {:?}", self.asked.as_ref().map(|q| &q.0.label));
        self.ok();
    }

    /// Puts `value` in form field `i`: an option by its label (created if the field can), else
    /// text.
    pub fn set(&mut self, i: usize, value: &str) {
        let f = self.ws.form.as_mut().expect("form");
        f.sel = i;
        let low = value.to_lowercase();
        let found = f.fields[i].opts.iter().find(|o| o.label.to_lowercase().contains(&low)).map(|o| o.key.clone());
        let key = match found {
            Some(k) => k,
            None if f.fields[i].creates.is_some() => self.ws.create_option(value).unwrap().key,
            None => value.to_string(),
        };
        self.ws.stage(&key);
    }

    /// Opens a new form and fills it.
    pub fn new_form(&mut self, values: &[(usize, &str)]) {
        self.act(Action::New);
        assert!(self.ws.form.is_some(), "{:?}", self.ws.toast);
        for (i, v) in values {
            self.set(*i, v);
        }
    }

    /// Saves the open form.
    pub fn save(&mut self) {
        let problems = self.ws.form.as_ref().map(|f| format!("{:?}", f.problems));
        assert!(self.ws.save(), "not saved: {problems:?} / {:?}", self.ws.toast);
        assert!(self.ws.form.is_none());
    }

    /// Creates a record in the current view.
    pub fn create(&mut self, values: &[(usize, &str)]) {
        self.new_form(values);
        self.save();
    }

    /// The last message isn't an error.
    pub fn ok(&self) {
        if let Some((m, err, _)) = &self.ws.toast {
            assert!(!err, "error: {m}");
        }
    }

    /// The last message, which must be an error.
    pub fn refused(&self) -> String {
        let (m, err, _) = self.ws.toast.clone().expect("a message");
        assert!(err, "not an error: {m}");
        m
    }

    pub fn titles(&self) -> Vec<&str> {
        self.ws.rows.iter().map(|r| r.title.as_str()).collect()
    }

    pub fn cell(&self, row: usize, col: usize) -> &str {
        &self.ws.rows[row].cells[col].text
    }

    pub fn select(&mut self, title: &str) {
        let i = self.ws.rows.iter().position(|r| r.title == title);
        self.ws.select_row(i.unwrap_or_else(|| panic!("no row {title}: {:?}", self.titles())));
    }

    pub fn value(&self, i: usize) -> &str {
        self.ws.form.as_ref().expect("form").fields[i].value().unwrap_or_default()
    }
}
