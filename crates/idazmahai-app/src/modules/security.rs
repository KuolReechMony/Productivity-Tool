//! Me → Security. The list is names only; opening one shows its state and what can be done with it
//! on the right, for a while. Changing something asks for the password or a code in a panel under
//! the list. New recovery secrets are shown once, by [`crate::access::Gate::show_secret`].

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Bounds, ClipboardItem, Context, Div, Entity, Focusable, FontWeight, Subscription, Window, canvas, div,
    fill, point, px, size, white,
};
use idazmahai_engine::action::Action;
use idazmahai_engine::screen::{Flow, Item, Secret, Tone};
use idazmahai_engine::secret::{SecretKind, qr_squares};
use idazmahai_engine::workspace::check_password_pair;
use secrecy::{ExposeSecret, SecretString};

use crate::access::{code_problem, code_ready};
use crate::keys;
use crate::shell::Shell;
use crate::theme::*;
use crate::widgets::*;

/// What an input is for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum What {
    Current,
    New,
    Again,
    Code,
}

impl What {
    fn label(self) -> &'static str {
        match self {
            What::Current => "Current password",
            What::New => "New password",
            What::Again => "Confirm new password",
            What::Code => "Code from your authenticator app",
        }
    }
    fn hidden(self) -> bool {
        self != What::Code
    }
}

/// One thing being changed.
struct Panel {
    flow: Flow,
    lines: Vec<(What, Entity<InputState>)>,
    /// The password being read (only one at a time).
    revealed: Option<What>,
    refused: Option<String>,
    /// Turning two-factor on: the QR code and the same secret as text.
    setup: Option<(Vec<Vec<bool>>, SecretString)>,
    _changes: Vec<Subscription>,
}

impl Panel {
    fn value(&self, w: What, cx: &Context<Shell>) -> SecretString {
        let v = self.lines.iter().find(|(x, _)| *x == w).map(|(_, l)| l.read(cx).value().to_string());
        SecretString::from(v.unwrap_or_default())
    }

    /// The code, if one is asked for.
    fn code(&self, cx: &Context<Shell>) -> Option<String> {
        let asked = self.lines.iter().any(|(w, _)| *w == What::Code);
        asked.then(|| self.value(What::Code, cx).expose_secret().trim().to_string())
    }

    /// A recovery code will do instead of one from the phone.
    fn recovery(&self) -> bool {
        !matches!(self.flow, Flow::EnableTwoFactor | Flow::NewRecoveryCodes)
    }

    /// What is wrong with an input as it stands; nothing for an empty one.
    fn problem(&self, w: What, cx: &Context<Shell>) -> Option<String> {
        let v = self.value(w, cx);
        let text = v.expose_secret();
        if text.is_empty() {
            return None;
        }
        match w {
            What::New => check_password_pair(&v, None).err().map(|m| m.trim_start_matches("password: ").to_string()),
            What::Again if text != self.value(What::New, cx).expose_secret() => {
                Some("the passwords don't match".into())
            }
            What::Code => code_problem(text, self.recovery()),
            _ => None,
        }
    }

    fn ready(&self, cx: &Context<Shell>) -> bool {
        self.lines.iter().all(|(w, _)| {
            let filled = match w {
                What::Code => code_ready(self.value(*w, cx).expose_secret(), self.recovery()),
                _ => !self.value(*w, cx).expose_secret().is_empty(),
            };
            filled && self.problem(*w, cx).is_none()
        })
    }

    fn focus(&self, i: usize, window: &mut Window, cx: &mut Context<Shell>) {
        if let Some((_, l)) = self.lines.get(i) {
            l.update(cx, |l, cx| l.focus(window, cx));
        }
    }

    /// The panel's name, what it does, and its button.
    fn texts(&self) -> (&'static str, &'static str, &'static str) {
        match self.flow {
            Flow::ChangePassword => ("Change password", "It replaces the old one at once.", "Change password"),
            Flow::EnableTwoFactor => ("Turn on two-factor", "", "Turn on"),
            Flow::DisableTwoFactor => (
                "Turn off two-factor",
                "Your password alone will open the app, and the recovery codes stop working.",
                "Turn off",
            ),
            Flow::NewRecoveryCodes => {
                ("Make new recovery codes", "The old ones stop working. The new ones are shown once.", "Make new codes")
            }
            Flow::NewRecoveryKey => {
                ("Make a new recovery key", "The old one stops working. The new one is shown once.", "Make new key")
            }
            Flow::Purge(..) => ("", "", ""),
        }
    }
}

/// What each secret is for, in the right panel.
fn about(s: Secret) -> &'static str {
    match s {
        Secret::Password => "Opens the app. It is never stored, so nobody can look it up, only reset it.",
        Secret::TwoFactor => {
            "Asks for a six-digit code from an app on your phone as well as the password. Turning it on also makes \
             recovery codes."
        }
        Secret::RecoveryCodes => {
            "Each one resets a forgotten password once, or stands in for a lost phone. They were shown when they were \
             made and can't be shown again, only replaced."
        }
        Secret::RecoveryKey => {
            "24 words that reset a forgotten password. They were shown when they were made and can't be shown again, \
             only replaced."
        }
    }
}

/// The Security tab's own state.
#[derive(Clone, Default)]
pub struct Security {
    panel: Rc<RefCell<Option<Panel>>>,
}

impl Security {
    fn refuse(&self, why: Option<String>) {
        if let Some(p) = self.panel.borrow_mut().as_mut() {
            p.refused = why;
        }
    }

    /// Forgets what was typed.
    pub fn locked(&self) {
        *self.panel.borrow_mut() = None;
    }

    /// Opens the panel for an action that needs one.
    pub fn run(&self, s: &mut Shell, action: Action, window: &mut Window, cx: &mut Context<Shell>) -> bool {
        use What::*;
        let flow = match action {
            Action::ChangePassword => Flow::ChangePassword,
            Action::EnableTwoFactor => Flow::EnableTwoFactor,
            Action::DisableTwoFactor => Flow::DisableTwoFactor,
            Action::NewRecoveryCodes => Flow::NewRecoveryCodes,
            Action::NewRecoveryKey => Flow::NewRecoveryKey,
            _ => return false,
        };
        // The engine first: it refuses what isn't open or doesn't make sense now.
        if !matches!(s.ws.run(action), idazmahai_engine::workspace::Next::Flow(_)) {
            return true;
        }
        if let Err(m) = s.ws.check_flow(&flow) {
            s.ws.toast(m, true);
            return true;
        }
        let setup = if flow == Flow::EnableTwoFactor {
            match s.ws.begin_two_factor() {
                Ok(t) => Some((qr_squares(t.uri.expose_secret()).unwrap_or_default(), t.base32)),
                Err(m) => {
                    s.ws.toast(m, true);
                    return true;
                }
            }
        } else {
            None
        };
        let mut what = match flow {
            Flow::ChangePassword => vec![Current, New, Again],
            Flow::DisableTwoFactor | Flow::NewRecoveryKey => vec![Current],
            _ => vec![Code],
        };
        if s.ws.needs_code && !what.contains(&Code) {
            what.push(Code);
        }
        let mut changes = vec![];
        let lines = what
            .into_iter()
            .map(|w| {
                let i = cx.new(|cx| InputState::new(window, cx).masked(w.hidden()));
                let me = self.clone();
                changes.push(cx.subscribe(&i, move |_, _, e: &InputEvent, cx| {
                    if matches!(e, InputEvent::Change) {
                        me.refuse(None);
                    }
                    cx.notify();
                }));
                (w, i)
            })
            .collect();
        let p = Panel { flow, lines, revealed: None, refused: None, setup, _changes: changes };
        p.focus(0, window, cx);
        *self.panel.borrow_mut() = Some(p);
        true
    }

    /// Keys while the panel is open.
    pub fn bottom_key(&self, s: &mut Shell, key: &str, window: &mut Window, cx: &mut Context<Shell>) -> Option<bool> {
        let slot = self.panel.borrow();
        let p = slot.as_ref()?;
        let n = p.lines.len();
        let at = p.lines.iter().position(|(_, l)| l.focus_handle(cx).is_focused(window)).unwrap_or(0);
        match key {
            "tab" => p.focus((at + 1) % n, window, cx),
            "shift-tab" => p.focus((at + n - 1) % n, window, cx),
            "enter" if at + 1 < n => p.focus(at + 1, window, cx),
            "enter" | "ctrl-s" => {
                drop(slot);
                self.submit(s, window, cx);
            }
            "alt-r" => {
                let w = p.lines[at].0;
                drop(slot);
                self.reveal(w, window, cx);
            }
            "alt-c" if p.setup.is_some() => self.copy_setup(s, cx),
            "escape" => {
                drop(slot);
                self.close(s, window, cx);
            }
            _ => return Some(false),
        }
        cx.notify();
        Some(true)
    }

    fn reveal(&self, w: What, window: &mut Window, cx: &mut Context<Shell>) {
        if let Some(p) = self.panel.borrow_mut().as_mut().filter(|_| w.hidden()) {
            p.revealed = if p.revealed == Some(w) { None } else { Some(w) };
            for (x, l) in &p.lines {
                let hide = x.hidden() && p.revealed != Some(*x);
                l.update(cx, |l, cx| l.set_masked(hide, window, cx));
            }
        }
    }

    fn copy_setup(&self, s: &mut Shell, cx: &mut Context<Shell>) {
        if let Some((_, text)) = self.panel.borrow().as_ref().and_then(|p| p.setup.as_ref()) {
            cx.write_to_clipboard(ClipboardItem::new_string(text.expose_secret().to_string()));
            s.ws.toast("copied: clear the clipboard once it is in the app", false);
            cx.notify();
        }
    }

    fn close(&self, s: &mut Shell, window: &mut Window, cx: &mut Context<Shell>) {
        self.locked();
        s.ws.cancel_two_factor();
        s.focus.focus(window, cx);
        cx.notify();
    }

    fn submit(&self, s: &mut Shell, window: &mut Window, cx: &mut Context<Shell>) {
        let slot = self.panel.borrow();
        let Some(p) = slot.as_ref().filter(|p| p.ready(cx)) else { return };
        let (flow, code) = (p.flow.clone(), p.code(cx));
        let (old, new, again) = (p.value(What::Current, cx), p.value(What::New, cx), p.value(What::Again, cx));
        let me = self.clone();
        s.slowly("Checking…", window, cx, move |s, window, cx| {
            let code = code.as_deref();
            let typed = code.unwrap_or_default();
            let done = |text: &'static str| (text, None);
            let secret = |kind| move |x| ("", Some((kind, x)));
            let r = match flow {
                Flow::ChangePassword => {
                    s.ws.change_password(&old, &new, &again, code).map(|()| done("password changed"))
                }
                Flow::DisableTwoFactor => s.ws.disable_two_factor(&old, typed).map(|()| done("two-factor is off")),
                Flow::EnableTwoFactor => s.ws.confirm_two_factor(typed).map(secret(SecretKind::RecoveryCodes)),
                Flow::NewRecoveryCodes => s.ws.new_recovery_codes(typed).map(secret(SecretKind::RecoveryCodes)),
                Flow::NewRecoveryKey => s.ws.new_recovery_key(&old, code).map(secret(SecretKind::RecoveryKey)),
                Flow::Purge(..) => return,
            };
            match r {
                Ok((text, secret)) => {
                    me.locked();
                    s.focus.focus(window, cx);
                    match secret {
                        Some((kind, x)) => s.gate.show_secret(kind, x, window, cx),
                        None => s.ws.toast(text, false),
                    }
                }
                Err(m) => me.refuse(Some(m)),
            }
        });
    }

    // ───────────────────────────── drawing ─────────────────────────────

    /// The panel under the list.
    pub fn bottom(&self, s: &Shell, window: &Window, cx: &mut Context<Shell>) -> Option<AnyElement> {
        let slot = self.panel.borrow();
        let p = slot.as_ref()?;
        let (title, about, go) = p.texts();
        let ready = p.ready(cx) && s.busy.is_none();
        let main = button("security-go", s.busy.unwrap_or(go), "↵", if ready { Btn::Main } else { Btn::Off });
        let inputs: Vec<Div> = p.lines.iter().map(|(w, l)| line_input(self, p, *w, l, window, cx)).collect();
        let body = match &p.setup {
            None => div().flex().gap_3().children(inputs.into_iter().map(|i| i.flex_1().min_w_0())),
            Some((squares, text)) => {
                let step = |n: &'static str, what: &'static str| {
                    div()
                        .flex()
                        .gap_2()
                        .child(div().font_family(MONO).text_color(accent()).child(n))
                        .child(div().font_weight(FontWeight::MEDIUM).child(what))
                };
                div().flex().gap_6().child(qr(squares.clone())).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(step("1", "Scan the code with an authenticator app, or type this into it"))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .px_2()
                                        .py(px(4.))
                                        .rounded(px(4.))
                                        .border_1()
                                        .border_color(line())
                                        .bg(raised())
                                        .font_family(MONO)
                                        .text_size(px(12.))
                                        .child(in_fours(text.expose_secret())),
                                )
                                .child(button("copy-setup", "Copy", "Alt+C", Btn::Plain).on_click({
                                    let me = self.clone();
                                    cx.listener(move |s, _, _, cx| me.copy_setup(s, cx))
                                })),
                        )
                        .child(div().h_1())
                        .child(step("2", "Enter the six digits it shows"))
                        .children(inputs.into_iter().map(|i| i.w(px(240.))))
                        .child(div().h_1())
                        .child(step("3", "Save the 10 recovery codes you get next").text_color(dim())),
                )
            }
        };
        Some(
            div()
                .flex_none()
                .flex()
                .flex_col()
                .gap_3()
                .px_4()
                .py_3()
                .bg(bar())
                .border_t_1()
                .border_color(line())
                .child(
                    div()
                        .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(title))
                        .when(!about.is_empty(), |d| d.child(div().text_color(dim()).child(about))),
                )
                .child(body)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(12.))
                                .text_color(error())
                                .children(p.refused.as_ref().map(|m| sentence(m))),
                        )
                        .child(button("security-cancel", "Cancel", "Esc", Btn::Plain).on_click({
                            let me = self.clone();
                            cx.listener(move |s, _, window, cx| me.close(s, window, cx))
                        }))
                        .child(if ready {
                            {
                                let me = self.clone();
                                main.on_click(cx.listener(move |s, _, window, cx| me.submit(s, window, cx)))
                            }
                        } else {
                            main
                        }),
                )
                .into_any_element(),
        )
    }

    /// The right panel: what the secret is for, and only while it is open its state.
    pub fn details(&self, s: &mut Shell, item: &Item, cx: &mut Context<Shell>) -> Option<AnyElement> {
        let secret = s.ws.view().secret(item)?;
        let open = s.ws.peeked().filter(|p| p.secret == secret).cloned();
        let actions = match &open {
            Some(p) => p.actions.clone(),
            None => vec![(Action::Open, "peek")],
        };
        let first = open.is_none();
        Some(
            div()
                .size_full()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .px_4()
                        .py_3()
                        .border_b_1()
                        .border_color(line())
                        .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(secret.name()))
                        .child(div().flex().gap_1().children(actions.into_iter().enumerate().map(
                            |(i, (a, label))| {
                                let look = match a {
                                    Action::DisableTwoFactor => Btn::Danger,
                                    _ if first => Btn::Main,
                                    _ => Btn::Plain,
                                };
                                button(("secret-action", i), sentence(label), &keys::shown(keys::key(a)), look)
                                    .on_click(cx.listener(move |s, _, window, cx| s.run(a, window, cx)))
                            },
                        ))),
                )
                .child(
                    div().p_4().flex().flex_col().gap_4().child(div().text_color(dim()).child(about(secret))).child(
                        match open {
                            Some(p) => div()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .children(p.lines.into_iter().map(|(k, v)| {
                                    div()
                                        .flex()
                                        .justify_between()
                                        .px_3()
                                        .py_2()
                                        .rounded(px(4.))
                                        .border_1()
                                        .border_color(line())
                                        .bg(raised())
                                        .child(div().text_color(dim()).child(k))
                                        .child(
                                            div()
                                                .font_family(MONO)
                                                .text_size(px(12.))
                                                .text_color(tone(Tone::Fg))
                                                .child(v),
                                        )
                                }))
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(faint())
                                        .child("Hides itself after 15 seconds without input."),
                                ),
                            None => div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .text_color(faint())
                                .child(icon("visibility_off", 16., faint()))
                                .child("Hidden until you peek."),
                        },
                    ),
                )
                .into_any_element(),
        )
    }
}

fn line_input(
    me: &Security,
    p: &Panel,
    w: What,
    l: &Entity<InputState>,
    window: &Window,
    cx: &mut Context<Shell>,
) -> Div {
    let problem = p.problem(w, cx);
    let on = l.focus_handle(cx).is_focused(window);
    let shown = p.revealed == Some(w);
    let me = me.clone();
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(div().text_size(px(12.)).font_weight(FontWeight::MEDIUM).child(w.label()))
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
                .child(Input::new(l).appearance(false))
                .when(w.hidden(), |d| {
                    d.child(
                        div()
                            .id(("reveal", w as usize))
                            .flex_none()
                            .px_2()
                            .cursor_pointer()
                            .child(icon(if shown { "visibility_off" } else { "visibility" }, 16., dim()))
                            .on_click(cx.listener(move |_, _, window, cx| {
                                me.reveal(w, window, cx);
                                cx.notify();
                            })),
                    )
                }),
        )
        .children(problem.map(|m| div().text_size(px(12.)).text_color(error()).child(sentence(&m))))
}

/// `ABCDEFGH` as `ABCD EFGH`, to type it more easily.
fn in_fours(s: &str) -> String {
    s.chars().collect::<Vec<_>>().chunks(4).map(|c| c.iter().collect::<String>()).collect::<Vec<_>>().join(" ")
}

/// A QR code with the light border that scanners need.
fn qr(squares: Vec<Vec<bool>>) -> Div {
    const DOT: f32 = 4.;
    let side = DOT * (squares.len() + 8) as f32;
    div().flex_none().size(px(side)).rounded(px(4.)).bg(white()).child(
        canvas(
            |_, _, _| (),
            move |b, (), window, _| {
                for (y, row) in squares.iter().enumerate() {
                    for (x, _) in row.iter().enumerate().filter(|(_, dark)| **dark) {
                        let at = b.origin + point(px(DOT * (x + 4) as f32), px(DOT * (y + 4) as f32));
                        window.paint_quad(fill(Bounds::new(at, size(px(DOT), px(DOT))), gpui_kit::black()));
                    }
                }
            },
        )
        .size_full(),
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_setup_secret_is_typed_in_fours() {
        assert_eq!(super::in_fours("ABCDEFGHIJ"), "ABCD EFGH IJ");
    }
}
