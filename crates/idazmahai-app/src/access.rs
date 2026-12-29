//! Everything before the app is open: sign up, the recovery key, log in, two-factor, waiting
//! after too many tries, and resetting a forgotten password. One card in the middle of the
//! window; nothing else is shown.

use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, ClipboardItem, Context, Div, Entity, Focusable, FontWeight, SharedString, Subscription, Window, div, px,
};
use idazmahai_engine::screen::Tone;
use idazmahai_engine::secret::SecretKind;
use idazmahai_engine::workspace::{
    Access, LoginTries, RecoverWith, Workspace, check_password_pair, check_recovery_words, check_username,
};
use secrecy::{ExposeSecret, SecretString};

use crate::shell::{Shell, status_bar};
use crate::theme::*;
use crate::widgets::*;

/// What the card shows.
enum Stage {
    SignUp,
    /// A new recovery key or codes, shown this once.
    Secret {
        kind: SecretKind,
        secret: SecretString,
        /// "I have saved it" is ticked.
        saved: bool,
        /// What copying or saving did.
        note: Option<(String, bool)>,
    },
    Login {
        /// The app locked itself.
        idle: bool,
    },
    /// The code that goes with the password.
    TwoFactor,
    /// Reset, step 1: the recovery key or a recovery code.
    Prove(RecoverWith),
    /// Reset, step 2: the new password.
    NewPassword(RecoverWith),
}

/// What an input is for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum What {
    User,
    Password,
    Again,
    Code,
    RecoveryCode,
}

impl What {
    fn label(self) -> &'static str {
        match self {
            What::User => "Username",
            What::Password => "Password",
            What::Again => "Confirm password",
            What::Code => "Code",
            What::RecoveryCode => "Recovery code",
        }
    }
    fn hidden(self) -> bool {
        matches!(self, What::Password | What::Again)
    }
}

/// The card and its inputs.
pub struct Gate {
    stage: Stage,
    lines: Vec<(What, Entity<InputState>)>,
    /// The 24 words being typed.
    words: Entity<TextareaState>,
    /// The password being read (only one at a time).
    revealed: Option<What>,
    /// What the last try said.
    refused: Option<String>,
    tries: LoginTries,
    /// The input with the keys, as last drawn.
    at: Option<What>,
    _changes: Vec<Subscription>,
}

impl Gate {
    /// The card for the workspace as it is: sign up on the first run, else log in.
    pub fn new(ws: &Workspace, window: &mut Window, cx: &mut Context<Shell>) -> Self {
        let words = cx.new(|cx| TextareaState::new(window, cx).placeholder("24 words, with spaces between them"));
        let mut g = Self {
            stage: if ws.access() == Access::Setup { Stage::SignUp } else { Stage::Login { idle: false } },
            lines: vec![],
            words,
            revealed: None,
            refused: None,
            tries: ws.login_tries(),
            at: None,
            _changes: vec![],
        };
        g.clear(window, cx);
        g
    }

    /// Fresh, empty inputs for the stage, so that no secret stays in one that isn't shown.
    fn clear(&mut self, window: &mut Window, cx: &mut Context<Shell>) {
        let what: &[What] = match self.stage {
            Stage::SignUp => &[What::User, What::Password, What::Again],
            Stage::Login { .. } => &[What::Password],
            Stage::TwoFactor => &[What::Code],
            Stage::Prove(RecoverWith::Code) => &[What::RecoveryCode],
            Stage::NewPassword(_) => &[What::Password, What::Again],
            Stage::Prove(RecoverWith::Key) | Stage::Secret { .. } => &[],
        };
        self.revealed = None;
        self._changes.clear();
        self.lines = what
            .iter()
            .map(|w| {
                let i = cx.new(|cx| InputState::new(window, cx).masked(w.hidden()));
                self._changes.push(cx.subscribe(&i, |s, _, e: &InputEvent, cx| {
                    if matches!(e, InputEvent::Change) {
                        s.gate.refused = None;
                        cx.notify();
                    }
                }));
                (*w, i)
            })
            .collect();
        let sub = cx.subscribe(&self.words, |s, _, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) {
                s.gate.refused = None;
                cx.notify();
            }
        });
        self._changes.push(sub);
        self.focus(0, window, cx);
    }

    /// Whether an input belongs to this step, and isn't only kept from the one before.
    fn shows(&self, w: What) -> bool {
        match self.stage {
            Stage::TwoFactor => w == What::Code,
            Stage::NewPassword(_) => w != What::RecoveryCode,
            _ => true,
        }
    }

    fn focus(&self, i: usize, window: &mut Window, cx: &mut Context<Shell>) {
        if let Some((_, l)) = self.lines.get(i) {
            l.update(cx, |l, cx| l.focus(window, cx));
        } else if matches!(self.stage, Stage::Prove(RecoverWith::Key)) {
            self.words.update(cx, |w, cx| w.focus(window, cx));
        } else {
            window.blur(cx);
        }
    }

    /// The app was locked: ask for the password.
    pub fn locked(&mut self, ws: &Workspace, idle: bool, window: &mut Window, cx: &mut Context<Shell>) {
        self.stage = Stage::Login { idle };
        self.refused = None;
        self.tries = ws.login_tries();
        self.clear(window, cx);
    }

    /// Shows a new recovery secret, once. The app comes back when the user says it is saved.
    pub fn show_secret(
        &mut self,
        kind: SecretKind,
        secret: SecretString,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) {
        self.stage = Stage::Secret { kind, secret, saved: false, note: None };
        self.clear(window, cx);
    }

    /// A recovery secret is on the screen, though the app is unlocked.
    pub fn showing_key(&self) -> bool {
        matches!(self.stage, Stage::Secret { .. })
    }

    /// Keeps the countdown going.
    pub fn tick(&mut self, ws: &Workspace) {
        if self.tries.wait > 0 {
            self.tries = ws.login_tries();
        }
    }

    fn value(&self, w: What, cx: &Context<Shell>) -> SecretString {
        let v = self.lines.iter().find(|(x, _)| *x == w).map(|(_, l)| l.read(cx).value().to_string());
        SecretString::from(v.unwrap_or_default())
    }

    fn typed_words(&self, cx: &Context<Shell>) -> SecretString {
        SecretString::from(self.words.read(cx).value().to_string())
    }

    /// What is wrong with an input as it stands; nothing for an empty one.
    fn problem(&self, w: What, cx: &Context<Shell>) -> Option<String> {
        let v = self.value(w, cx);
        if v.expose_secret().is_empty() {
            return None;
        }
        let new = matches!(self.stage, Stage::SignUp | Stage::NewPassword(_));
        match w {
            What::User => check_username(v.expose_secret()).err(),
            What::Password if new => {
                check_password_pair(&v, None).err().map(|m| m.trim_start_matches("password: ").to_string())
            }
            What::Again if new && v.expose_secret() != self.value(What::Password, cx).expose_secret() => {
                Some("the passwords don't match".into())
            }
            What::Code => code_problem(v.expose_secret(), true),
            _ => None,
        }
    }

    /// Everything is filled in and nothing is wrong.
    fn ready(&self, cx: &Context<Shell>) -> bool {
        if self.tries.wait > 0 {
            return false;
        }
        match &self.stage {
            Stage::Secret { saved, .. } => *saved,
            Stage::Prove(RecoverWith::Key) => check_recovery_words(&self.typed_words(cx)) == Ok(24),
            Stage::TwoFactor => code_ready(self.value(What::Code, cx).expose_secret(), true),
            _ => self
                .lines
                .iter()
                .all(|(w, _)| !self.value(*w, cx).expose_secret().trim().is_empty() && self.problem(*w, cx).is_none()),
        }
    }
}

/// What is wrong with a typed code. With `recovery`, a recovery code will do as well.
pub(crate) fn code_problem(text: &str, recovery: bool) -> Option<String> {
    let t = text.trim();
    let digits = t.chars().all(|c| c.is_ascii_digit());
    let fits = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == ' ';
    match recovery {
        _ if digits && t.len() <= 6 => None,
        false => Some("a code is six digits".into()),
        true if t.chars().all(fits) && letters(t) <= RECOVERY_CODE => None,
        true => Some("a code is six digits, or one of your recovery codes".into()),
    }
}

/// Whether a typed code is all there.
pub(crate) fn code_ready(text: &str, recovery: bool) -> bool {
    let t = text.trim();
    let six = t.len() == 6 && t.chars().all(|c| c.is_ascii_digit());
    code_problem(t, recovery).is_none() && (six || recovery && letters(t) == RECOVERY_CODE)
}

/// Letters and digits in a recovery code.
const RECOVERY_CODE: usize = 10;

fn letters(t: &str) -> usize {
    t.chars().filter(char::is_ascii_alphanumeric).count()
}

impl Shell {
    /// Keys while the app isn't open. True if used; the rest is typed.
    pub fn gate_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let g = &mut self.gate;
        let at = g.lines.iter().position(|(_, l)| l.focus_handle(cx).is_focused(window)).unwrap_or(0);
        // What was typed a step before is kept behind the inputs that show.
        let n = g.lines.iter().filter(|(w, _)| g.shows(*w)).count().max(1);
        if let Stage::Secret { saved, .. } = &mut g.stage {
            match key {
                "c" => self.copy_secret(cx),
                "s" => self.save_secret(window, cx),
                "space" => *saved = !*saved,
                "enter" => self.gate_next(window, cx),
                _ => {}
            }
            cx.notify();
            return true;
        }
        match key {
            "tab" => g.focus((at + 1) % n, window, cx),
            "shift-tab" => g.focus((at + n - 1) % n, window, cx),
            "enter" if at + 1 < n => g.focus(at + 1, window, cx),
            "enter" => self.gate_next(window, cx),
            "alt-r" => {
                if let Some((w, _)) = g.lines.get(at) {
                    let w = *w;
                    self.reveal(w, window, cx);
                }
            }
            "alt-f" if matches!(g.stage, Stage::Login { .. }) => self.forgot(window, cx),
            "alt-m" => self.other_proof(window, cx),
            "escape" if matches!(g.stage, Stage::TwoFactor | Stage::Prove(_) | Stage::NewPassword(_)) => {
                self.back_to_login(window, cx);
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    fn reveal(&mut self, w: What, window: &mut Window, cx: &mut Context<Self>) {
        if !w.hidden() {
            return;
        }
        let g = &mut self.gate;
        g.revealed = if g.revealed == Some(w) { None } else { Some(w) };
        for (x, l) in &g.lines {
            let hide = x.hidden() && g.revealed != Some(*x);
            l.update(cx, |l, cx| l.set_masked(hide, window, cx));
        }
    }

    fn back_to_login(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.gate.words.update(cx, |w, cx| w.set_value("", window, cx));
        self.gate.locked(&self.ws, false, window, cx);
        cx.notify();
    }

    fn forgot(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.gate.tries.wait == 0 {
            self.prove_with(RecoverWith::Key, window, cx);
        }
    }

    fn prove_with(&mut self, with: RecoverWith, window: &mut Window, cx: &mut Context<Self>) {
        self.gate.stage = Stage::Prove(with);
        self.gate.refused = None;
        self.gate.clear(window, cx);
        cx.notify();
    }

    /// Switches between the recovery key and a code, which there only are with two-factor on.
    fn other_proof(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.gate.stage {
            Stage::Prove(RecoverWith::Key) if self.ws.needs_code => self.prove_with(RecoverWith::Code, window, cx),
            Stage::Prove(RecoverWith::Code) => self.prove_with(RecoverWith::Key, window, cx),
            _ => {}
        }
    }

    fn copy_secret(&mut self, cx: &mut Context<Self>) {
        if let Stage::Secret { secret, note, .. } = &mut self.gate.stage {
            cx.write_to_clipboard(ClipboardItem::new_string(secret.expose_secret().to_string()));
            *note = Some(("Copied. Clear the clipboard once you have saved it.".into(), false));
            cx.notify();
        }
    }

    fn save_secret(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Stage::Secret { kind, .. } = &self.gate.stage else { return };
        let home = idazmahai_engine::secret::expand_home("~/");
        let chosen = cx.prompt_for_new_path(&home, Some(kind.file_name()));
        cx.spawn_in(window, async move |this, cx| {
            let path = chosen.await;
            let _ = this.update(cx, |s, cx| {
                let Stage::Secret { kind, secret, note, .. } = &mut s.gate.stage else { return };
                let path = match path {
                    Ok(Ok(Some(p))) => p,
                    Ok(Ok(None)) => return,
                    // No file dialog on this desktop: save it in the home folder.
                    _ => home.join(kind.file_name()),
                };
                *note = Some(match s.ws.save_secret(*kind, secret, &path) {
                    Ok(()) => (format!("Saved to {}", path.display()), false),
                    Err(m) => (sentence(&m), true),
                });
                cx.notify();
            });
        })
        .detach();
    }

    /// The card's main button.
    fn gate_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.gate.ready(cx) || self.busy.is_some() {
            return;
        }
        let pass = self.gate.value(What::Password, cx);
        match self.gate.stage {
            Stage::Secret { .. } => {
                self.gate.locked(&self.ws, false, window, cx);
                self.opened(window, cx);
            }
            Stage::SignUp => {
                let (user, again) = (self.gate.value(What::User, cx), self.gate.value(What::Again, cx));
                self.slowly("Creating your account…", window, cx, move |s, window, cx| {
                    match s.ws.setup(user.expose_secret(), &pass, &again) {
                        Ok(words) => s.gate.show_secret(SecretKind::RecoveryKey, words, window, cx),
                        Err(m) => s.gate.refused = Some(m),
                    }
                });
            }
            Stage::Login { .. } if self.ws.needs_code => {
                // Checked together with the code, so that neither alone says it was right.
                let old = self.gate.lines[0].clone();
                self.gate.stage = Stage::TwoFactor;
                self.gate.clear(window, cx);
                self.gate.lines.push(old);
            }
            Stage::Login { .. } | Stage::TwoFactor => {
                let code = self.gate.value(What::Code, cx);
                self.slowly("Checking…", window, cx, move |s, window, cx| {
                    let code = s.ws.needs_code.then(|| code.expose_secret().trim().to_string());
                    let r = s.ws.unlock(&pass, code.as_deref());
                    s.gate.locked(&s.ws, false, window, cx);
                    match r {
                        Ok(()) => s.opened(window, cx),
                        Err(_) if s.gate.tries.wait > 0 => {}
                        Err(m) => {
                            let n = s.gate.tries.left;
                            let m = if s.ws.needs_code { m } else { m.replace(" or code", "") };
                            let tries = if n == 1 { "1 try".into() } else { format!("{n} tries") };
                            s.gate.refused = Some(format!("{m}. {tries} left before a short wait."));
                        }
                    }
                });
            }
            Stage::Prove(with) => {
                // The new password is asked for before the proof is checked: both go together.
                let old = self.gate.lines.first().cloned();
                self.gate.stage = Stage::NewPassword(with);
                self.gate.clear(window, cx);
                self.gate.lines.extend(old);
            }
            Stage::NewPassword(with) => {
                let again = self.gate.value(What::Again, cx);
                let proof = match with {
                    RecoverWith::Key => self.gate.typed_words(cx),
                    RecoverWith::Code => self.gate.value(What::RecoveryCode, cx),
                };
                self.slowly("Setting the new password…", window, cx, move |s, window, cx| {
                    match s.ws.recover(with, &proof, &pass, &again) {
                        Ok(()) => {
                            s.back_to_login(window, cx);
                            s.opened(window, cx);
                            s.ws.toast("password changed", false);
                        }
                        Err(m) => {
                            s.gate.tries = s.ws.login_tries();
                            if s.gate.tries.wait > 0 {
                                s.back_to_login(window, cx);
                            } else {
                                s.prove_with(with, window, cx);
                                s.gate.refused = Some(m);
                            }
                        }
                    }
                });
            }
        }
        cx.notify();
    }

    // ───────────────────────────── drawing ─────────────────────────────

    fn gate_line(&self, w: What, input: &Entity<InputState>, cx: &mut Context<Self>) -> Div {
        let g = &self.gate;
        let waiting = g.tries.wait > 0;
        let refused = g.refused.clone().filter(|_| !matches!(g.stage, Stage::SignUp | Stage::NewPassword(_)));
        let problem = g.problem(w, cx).or(refused);
        let label = match (&g.stage, w) {
            (Stage::NewPassword(_), What::Password) => "New password",
            _ => w.label(),
        };
        let shown = g.revealed == Some(w);
        let on = g.at == Some(w);
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().text_size(px(12.)).font_weight(FontWeight::MEDIUM).child(label))
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(ROW)
                    .rounded(px(4.))
                    .border_1()
                    .font_family(MONO)
                    .map(|d| match &problem {
                        Some(_) => d.border_color(error()).bg(error_bg()),
                        None if on => d.border_color(accent()).bg(raised()),
                        None => d.border_color(line()).bg(raised()),
                    })
                    .child(Input::new(input).appearance(false).disabled(waiting))
                    .when(w.hidden() && !waiting, |d| {
                        d.child(
                            div()
                                .id(("reveal", w as usize))
                                .flex_none()
                                .px_2()
                                .cursor_pointer()
                                .child(icon(if shown { "visibility_off" } else { "visibility" }, 16., dim()))
                                .on_click(cx.listener(move |s, _, window, cx| {
                                    s.reveal(w, window, cx);
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .children(problem.map(|m| div().text_size(px(12.)).text_color(error()).child(sentence(&m))))
    }

    /// The card's inputs. The ones kept from the step before aren't shown.
    fn gate_lines(&self, cx: &mut Context<Self>) -> Vec<Div> {
        let shown: Vec<_> = self.gate.lines.iter().filter(|(w, _)| self.gate.shows(*w)).cloned().collect();
        shown.iter().map(|(w, i)| self.gate_line(*w, i, cx)).collect()
    }

    fn gate_button(&self, label: &'static str, cx: &mut Context<Self>) -> AnyElement {
        let on = self.gate.ready(cx) && self.busy.is_none();
        let label: SharedString = self.busy.map_or(label.into(), SharedString::from);
        let b = button("next", label, "↵", if on { Btn::Main } else { Btn::Off });
        if on { b.on_click(cx.listener(|s, _, window, cx| s.gate_next(window, cx))) } else { b }.into_any_element()
    }

    fn secret_grid(&self) -> Div {
        let Stage::Secret { secret, kind, .. } = &self.gate.stage else { return div() };
        let parts: Vec<String> = secret.expose_secret().split_whitespace().map(String::from).collect();
        let columns = if *kind == SecretKind::RecoveryKey { 4 } else { 2 };
        div().grid().grid_cols(columns).gap(px(6.)).children(parts.into_iter().enumerate().map(|(i, w)| {
            div()
                .flex()
                .gap_3()
                .px_2()
                .py(px(6.))
                .rounded(px(4.))
                .bg(raised())
                .border_1()
                .border_color(line())
                .font_family(MONO)
                .text_size(px(12.))
                .child(div().text_color(faint()).child(format!("{:02}", i + 1)))
                .child(w)
        }))
    }

    /// The card for the current stage, in the middle of the window.
    pub fn gate_screen(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let at = self.gate.lines.iter().find(|(_, l)| l.focus_handle(cx).is_focused(window));
        self.gate.at = at.map(|(w, _)| *w);
        let g = &self.gate;
        let wait = format!("{:02}:{:02}", g.tries.wait / 60, g.tries.wait % 60);
        let waiting = g.tries.wait > 0;
        let link = |id: &'static str, text: &'static str, on: bool| {
            div()
                .id(id)
                .text_size(px(12.))
                .text_color(if on { accent() } else { faint() })
                .when(on, |d| d.cursor_pointer().hover(|s| s.opacity(0.8)))
                .child(text)
        };
        let title = |t: &str, about: &str| {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .pb_3()
                .border_b_1()
                .border_color(line())
                .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(t.to_string()))
                .child(div().text_size(px(12.)).text_color(dim()).child(about.to_string()))
        };
        let foot = || div().flex().items_center().justify_between().gap_3().pt_3().border_t_1().border_color(line());
        let account = |state: AnyElement| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .pb_3()
                .border_b_1()
                .border_color(line())
                .child(
                    div()
                        .child(div().text_size(px(12.)).text_color(dim()).child("Account"))
                        .child(div().font_family(MONO).child(self.ws.username.clone())),
                )
                .child(state)
        };
        let mut note = String::new();
        let mut hints: Vec<(&str, &str)> = vec![("tab", "next"), ("alt-r", "reveal"), ("enter", "continue")];
        let mut width = 420.;
        let card = div().flex().flex_col().gap_4().p_6().rounded(px(4.)).bg(panel()).border_1().border_color(line());
        let card = match &g.stage {
            Stage::SignUp => {
                note.push_str("Local vault");
                let refused = g.refused.clone();
                card.child(title("Create account", "Your account lives only on this computer."))
                    .children(self.gate_lines(cx))
                    .child(
                        foot()
                            .child(div().text_size(px(12.)).text_color(error()).children(refused.map(|m| sentence(&m))))
                            .child(self.gate_button("Create account", cx)),
                    )
            }
            Stage::Secret { kind, saved, note: did, .. } => {
                width = 620.;
                hints = vec![("c", "copy"), ("s", "save"), ("space", "confirm"), ("enter", "continue")];
                note.push_str("Shown once");
                let (name, warning) = match kind {
                    SecretKind::RecoveryKey => (
                        "Save your recovery key",
                        "This is shown once. Without it, a forgotten password can't be reset.",
                    ),
                    SecretKind::RecoveryCodes => {
                        ("Save your recovery codes", "These are shown once. Each code works one time.")
                    }
                };
                let (saved, did) = (*saved, did.clone());
                let mine = if *kind == SecretKind::RecoveryKey { "my recovery key" } else { "my recovery codes" };
                card.child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(name))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .p_2()
                            .rounded(px(4.))
                            .border_1()
                            .border_color(fade(warn(), 0.6))
                            .text_size(px(12.))
                            .text_color(warn())
                            .child(icon("warning", 16., warn()))
                            .child(warning),
                    )
                    .child(self.secret_grid())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                button("copy", "Copy", "c", Btn::Plain)
                                    .on_click(cx.listener(|s, _, _, cx| s.copy_secret(cx))),
                            )
                            .child(
                                button("save-file", "Save to file", "s", Btn::Plain)
                                    .on_click(cx.listener(|s, _, window, cx| s.save_secret(window, cx))),
                            )
                            .children(did.map(|(m, bad)| {
                                div().text_size(px(12.)).text_color(if bad { error() } else { ok() }).child(m)
                            })),
                    )
                    .child(
                        foot()
                            .child(
                                div()
                                    .id("saved")
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .cursor_pointer()
                                    .child(if saved {
                                        icon("check_box", 18., accent())
                                    } else {
                                        icon("check_box_outline_blank", 18., dim())
                                    })
                                    .child(format!("I have saved {mine}"))
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        if let Stage::Secret { saved, .. } = &mut s.gate.stage {
                                            *saved = !*saved;
                                            cx.notify();
                                        }
                                    })),
                            )
                            .child(self.gate_button("Continue", cx)),
                    )
            }
            Stage::Login { idle } => {
                hints = vec![("enter", "unlock"), ("alt-r", "reveal"), ("alt-f", "forgot password")];
                note.push_str(match (waiting, idle) {
                    (true, _) => "Temporarily locked",
                    (_, true) => "Locked after a while without input",
                    _ => "Locked",
                });
                let state = if waiting {
                    badge(format!("Try again in {wait}"), Tone::Warn).into_any_element()
                } else {
                    icon("lock", 16., dim()).into_any_element()
                };
                card.child(account(state))
                    .when(waiting, |d| {
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_3()
                                .p_3()
                                .rounded(px(4.))
                                .border_1()
                                .border_color(fade(warn(), 0.6))
                                .child(icon("timer", 18., warn()))
                                .child(
                                    div().child("Too many failed attempts").child(
                                        div()
                                            .font_family(MONO)
                                            .text_size(px(12.))
                                            .text_color(warn())
                                            .child(format!("Try again in {wait}")),
                                    ),
                                ),
                        )
                    })
                    .children(self.gate_lines(cx))
                    .child(
                        foot()
                            .child(
                                link("forgot", "Forgot password?", !waiting)
                                    .on_click(cx.listener(|s, _, window, cx| s.forgot(window, cx))),
                            )
                            .child(self.gate_button("Unlock", cx)),
                    )
            }
            Stage::TwoFactor => {
                hints = vec![("enter", "unlock"), ("escape", "back")];
                note.push_str("Two-factor");
                card.child(title("Two-factor code", "The six digits from your authenticator app, or a recovery code."))
                    .children(self.gate_lines(cx))
                    .child(
                        foot()
                            .child(
                                link("back", "Back to log in", true)
                                    .on_click(cx.listener(|s, _, window, cx| s.back_to_login(window, cx))),
                            )
                            .child(self.gate_button("Unlock", cx)),
                    )
            }
            Stage::Prove(with) => {
                note.push_str("Reset password · Step 1 of 2");
                hints = vec![("enter", "continue"), ("escape", "back")];
                let with = *with;
                let choice = self.ws.needs_code.then(|| {
                    hints.insert(0, ("alt-m", "other method"));
                    let half = |id: &'static str, text: &'static str, on: bool| {
                        div()
                            .id(id)
                            .flex_1()
                            .py(px(5.))
                            .flex()
                            .justify_center()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .cursor_pointer()
                            .map(|d| if on { d.bg(accent()).text_color(bg()) } else { d.text_color(dim()) })
                            .child(text)
                    };
                    div()
                        .flex()
                        .rounded(px(4.))
                        .border_1()
                        .border_color(line())
                        .overflow_hidden()
                        .child(
                            half("by-key", "Recovery key", with == RecoverWith::Key)
                                .on_click(cx.listener(|s, _, window, cx| s.prove_with(RecoverWith::Key, window, cx))),
                        )
                        .child(
                            half("by-code", "Recovery code", with == RecoverWith::Code)
                                .on_click(cx.listener(|s, _, window, cx| s.prove_with(RecoverWith::Code, window, cx))),
                        )
                });
                let words = (with == RecoverWith::Key).then(|| {
                    let checked = check_recovery_words(&g.typed_words(cx));
                    let count = g.typed_words(cx).expose_secret().split_whitespace().count();
                    let problem = checked.err().or(g.refused.clone());
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .text_size(px(12.))
                        .child(
                            div()
                                .flex()
                                .justify_between()
                                .child(div().font_weight(FontWeight::MEDIUM).child("24-word recovery key"))
                                .child(div().font_family(MONO).text_color(dim()).child(format!("{count} of 24 words"))),
                        )
                        .child(
                            div()
                                .rounded(px(4.))
                                .border_1()
                                .font_family(MONO)
                                .map(|d| match &problem {
                                    Some(_) => d.border_color(error()).bg(error_bg()),
                                    None => d.border_color(accent()).bg(raised()),
                                })
                                .child(Textarea::new(&g.words).appearance(false).h(px(96.))),
                        )
                        .children(problem.map(|m| div().text_color(error()).child(sentence(&m))))
                });
                card.child(title("Prove it's you", "Use what you saved when you made your account."))
                    .children(choice)
                    .children(words)
                    .children(self.gate_lines(cx))
                    .child(
                        foot()
                            .child(
                                link("back", "Back to log in", true)
                                    .on_click(cx.listener(|s, _, window, cx| s.back_to_login(window, cx))),
                            )
                            .child(self.gate_button("Continue", cx)),
                    )
            }
            Stage::NewPassword(_) => {
                note.push_str("Reset password · Step 2 of 2");
                hints.push(("escape", "back"));
                card.child(title("Choose a new password", "It replaces the old one as soon as you continue."))
                    .children(self.gate_lines(cx))
                    .child(
                        foot()
                            .child(
                                link("back", "Back to log in", true)
                                    .on_click(cx.listener(|s, _, window, cx| s.back_to_login(window, cx))),
                            )
                            .child(self.gate_button("Set password", cx)),
                    )
            }
        };
        let color = if waiting { warn() } else { dim() };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div().flex_1().flex().items_center().justify_center().child(
                    div()
                        .w(px(width))
                        .flex()
                        .flex_col()
                        .gap_3()
                        .child(
                            div()
                                .flex()
                                .items_end()
                                .justify_between()
                                .px_1()
                                .child(
                                    div()
                                        .text_size(px(20.))
                                        .line_height(px(26.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child("Idazmahai"),
                                )
                                .child(div().font_family(MONO).text_size(px(12.)).text_color(color).child(note)),
                        )
                        .child(card),
                ),
            )
            .child(status_bar("Idazmahai · Local-only storage".into(), dim(), &hints))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recovery_code_stands_in_for_the_phone() {
        assert!(code_ready(" 123456 ", false) && code_ready("123456", true));
        assert!(!code_ready("12345", true) && code_problem("12345", true).is_none());
        assert!(code_ready("abcde-fg234", true) && !code_ready("abcde-fg234", false));
        assert!(code_problem("12a", false).is_some() && code_problem("abcde-fg2345", true).is_some());
    }
}
