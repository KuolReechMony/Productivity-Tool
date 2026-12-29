//! Me: the profile, the tags, places, contacts and links that every form picks from, the data
//! providers, and the trash.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::text::TextView;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, ClipboardItem, Context, Div, ElementId, Entity, FontWeight, SharedString, Subscription, Window, div, px,
};
use idazmahai_core::Id;
use idazmahai_engine::action::Action;
use idazmahai_engine::hours;
use idazmahai_engine::modules::{account, integrations};
use idazmahai_engine::screen::{Detail, Item, Tone};
use idazmahai_engine::workspace::{Access, Next};
use secrecy::SecretString;

use super::ModuleUi;
use super::security::Security;
use crate::keys;
use crate::shell::Shell;
use crate::theme::*;
use crate::widgets::*;

/// How long the end of a key stays in view without input, as on the Security tab.
const PEEK: Duration = Duration::from_secs(15);

/// Me, on top of the shared layout.
#[derive(Default)]
pub struct Ui {
    security: Security,
    state: Rc<RefCell<State>>,
}

#[derive(Default)]
struct State {
    /// The panel under the table.
    panel: Option<Panel>,
    /// The provider whose key ending is in view, and the last input since.
    peek: Option<(Id, Instant)>,
    /// The provider being called.
    testing: Option<Id>,
}

enum Panel {
    /// A provider's new API key.
    Key(KeyForm),
    /// Something that can't be taken back.
    Sure(Sure),
}

struct KeyForm {
    id: Id,
    /// Where the server is, if this is about the server.
    address: Option<Entity<InputState>>,
    input: Entity<InputState>,
    /// The key can be read.
    shown: bool,
    problem: Option<String>,
    _changes: Vec<Subscription>,
}

#[derive(Clone)]
enum Sure {
    /// Delete a trashed record: its type, id and title.
    Purge(&'static str, Id, String),
    /// Revoke a provider's key, or disconnect from the server: its id and name.
    Revoke(Id, String),
}

impl Sure {
    fn action(&self) -> Action {
        match self {
            Sure::Purge(..) => Action::DeleteForever,
            Sure::Revoke(..) => Action::RevokeKey,
        }
    }
    /// The tab it belongs to.
    fn view(&self) -> &'static str {
        match self {
            Sure::Purge(..) => "Trash",
            Sure::Revoke(..) => "Integrations",
        }
    }
    fn question(&self) -> String {
        let key = keys::shown(keys::key(self.action()));
        match self {
            Sure::Purge(_, _, title) => format!("Delete \"{title}\" forever? Press {key} again to confirm."),
            Sure::Revoke(integrations::SERVER, _) => {
                format!("Disconnect from the server? This computer stops sending it updates. Press {key} to confirm.")
            }
            Sure::Revoke(_, name) => {
                format!("Revoke the key of {name}? You would have to enter it again. Press {key} to confirm.")
            }
        }
    }
}

impl Panel {
    fn view(&self) -> &'static str {
        match self {
            Panel::Key(_) => "Integrations",
            Panel::Sure(s) => s.view(),
        }
    }
}

impl ModuleUi for Ui {
    fn icon(&self) -> &'static str {
        "person"
    }
    fn title(&self) -> &'static str {
        "Me"
    }

    fn main(&self, shell: &mut Shell, _: &mut Window, cx: &mut Context<Shell>) -> Option<AnyElement> {
        (shell.view_name() == "Profile").then(|| profile(shell, cx))
    }

    fn toolbar(&self, shell: &mut Shell, _: &mut Window, cx: &mut Context<Shell>) -> Option<AnyElement> {
        toolbar(shell, cx)
    }

    fn details(&self, shell: &mut Shell, item: &Item, _: &mut Window, cx: &mut Context<Shell>) -> Option<AnyElement> {
        match shell.view_name() {
            "Profile" => Some(counts(shell)),
            "Tags" | "Places" | "Contacts" | "Links" | "Trash" => Some(record(shell, item, cx)),
            "Integrations" => Some(self.provider(shell, item, cx)),
            _ => self.security.details(shell, item, cx),
        }
    }

    fn run(&self, shell: &mut Shell, action: Action, window: &mut Window, cx: &mut Context<Shell>) -> bool {
        if self.security.run(shell, action, window, cx) {
            return true;
        }
        let Some(item) = shell.ws.selected().cloned() else { return false };
        match (shell.view_name(), action) {
            ("Links", Action::Open) => {
                if let Some(l) = saved(&item, "Link") {
                    cx.open_url(&l);
                }
            }
            ("Integrations", Action::Open) => {
                let mut s = self.state.borrow_mut();
                s.peek =
                    if s.peek.is_some_and(|(id, _)| id == item.id) { None } else { Some((item.id, Instant::now())) };
            }
            ("Integrations", Action::SetKey) if needs_key(&item) => self.ask_key(shell, item.id, window, cx),
            ("Integrations", Action::RevokeKey) if saved(&item, "Key").as_deref() == Some("Saved") => {
                self.state.borrow_mut().panel = Some(Panel::Sure(Sure::Revoke(item.id, item.title)));
            }
            ("Integrations", Action::TestKey) => self.test(shell, item.id, window, cx),
            ("Trash", Action::DeleteForever) => {
                self.state.borrow_mut().panel = Some(Panel::Sure(Sure::Purge(item.record, item.id, item.title)));
            }
            _ => return false,
        }
        true
    }

    fn key(&self, shell: &mut Shell, key: &str, _: &mut Window, cx: &mut Context<Shell>) -> bool {
        if let Some((_, since)) = &mut self.state.borrow_mut().peek
            && since.elapsed() < PEEK
        {
            *since = Instant::now();
        }
        let what = match (shell.view_name(), key) {
            ("Contacts", "y") => "E-mail",
            ("Contacts", "c") => "Phone",
            ("Links", "y") => "Link",
            _ => return false,
        };
        copy(shell, what, cx);
        true
    }

    fn bottom(&self, shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>) -> Option<AnyElement> {
        if let Some(open) = self.security.bottom(shell, window, cx) {
            return Some(open);
        }
        let mut s = self.state.borrow_mut();
        // A click can leave the tab while a panel is open.
        s.panel.take_if(|p| p.view() != shell.view_name());
        let testing = s.testing.is_some();
        match s.panel.as_ref()? {
            Panel::Key(k) => Some(self.key_panel(k, testing, shell, cx)),
            Panel::Sure(q) => Some(self.sure_panel(q, cx)),
        }
    }

    fn bottom_key(&self, shell: &mut Shell, key: &str, window: &mut Window, cx: &mut Context<Shell>) -> Option<bool> {
        if let Some(used) = self.security.bottom_key(shell, key, window, cx) {
            return Some(used);
        }
        let sure = match self.state.borrow().panel.as_ref().filter(|p| p.view() == shell.view_name())? {
            Panel::Key(_) => None,
            Panel::Sure(q) => Some(q.clone()),
        };
        match (sure, key) {
            (_, "escape") => self.close(shell, window, cx),
            (Some(q), k) => {
                if k == keys::key(q.action()) {
                    self.confirmed(shell, window, cx);
                }
            }
            (None, "enter") if self.to_password(window, cx) => {}
            (None, "ctrl-s" | "ctrl-enter" | "enter") => self.save_key(shell, window, cx),
            (None, "alt-r") => self.reveal(window, cx),
            _ => return Some(false),
        }
        cx.notify();
        Some(true)
    }

    fn locked(&self) {
        self.security.locked();
        let mut s = self.state.borrow_mut();
        (s.panel, s.peek) = (None, None);
    }
}

// ───────────────────────────── API keys ─────────────────────────────

impl Ui {
    /// For a button of one of the panels, which outlives the borrow of the module.
    fn of(state: Rc<RefCell<State>>) -> Self {
        Self { state, ..Self::default() }
    }

    fn close(&self, shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>) {
        self.state.borrow_mut().panel = None;
        shell.focus.focus(window, cx);
        cx.notify();
    }

    fn ask_key(&self, shell: &Shell, id: Id, window: &mut Window, cx: &mut Context<Shell>) {
        let input = cx.new(|cx| InputState::new(window, cx).masked(true));
        let address = (id == integrations::SERVER).then(|| {
            let now = idazmahai_engine::remote::client::connected(shell.ws.cx().db).unwrap_or_default();
            cx.new(|cx| InputState::new(window, cx).placeholder("https://home.example.com").default_value(now))
        });
        let _changes = std::iter::once(&input)
            .chain(&address)
            .map(|field| {
                let state = Rc::downgrade(&self.state);
                cx.subscribe_in(field, window, move |_, _, e: &InputEvent, _, cx| {
                    if matches!(e, InputEvent::Change)
                        && let Some(s) = state.upgrade()
                        && let Some(Panel::Key(k)) = &mut s.borrow_mut().panel
                    {
                        k.problem = None;
                        cx.notify();
                    }
                })
            })
            .collect();
        address.as_ref().unwrap_or(&input).update(cx, |i, cx| i.focus(window, cx));
        let form = KeyForm { id, address, input, shown: false, problem: None, _changes };
        self.state.borrow_mut().panel = Some(Panel::Key(form));
    }

    /// Goes from the server's address on to its password, if that is still empty.
    fn to_password(&self, window: &mut Window, cx: &mut Context<Shell>) -> bool {
        let s = self.state.borrow();
        let Some(Panel::Key(k)) = &s.panel else { return false };
        let go = k.address.is_some() && k.input.read(cx).value().is_empty();
        if go {
            k.input.update(cx, |i, cx| i.focus(window, cx));
        }
        go
    }

    fn reveal(&self, window: &mut Window, cx: &mut Context<Shell>) {
        if let Some(Panel::Key(k)) = &mut self.state.borrow_mut().panel {
            k.shown = !k.shown;
            let hide = !k.shown;
            k.input.update(cx, |i, cx| i.set_masked(hide, window, cx));
        }
    }

    /// Saves the typed key and tests it. The panel closes once the provider accepts it.
    fn save_key(&self, shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>) {
        let (id, address, key) = match &self.state.borrow() {
            s if s.testing.is_some() => return,
            s => match &s.panel {
                Some(Panel::Key(k)) => (
                    k.id,
                    k.address.as_ref().map(|a| a.read(cx).value()),
                    SecretString::from(k.input.read(cx).value().trim().to_string()),
                ),
                _ => return,
            },
        };
        if let Some(address) = address {
            match integrations::Check::connect(&shell.ws.cx(), &address, key) {
                Ok(check) => self.call(id, check, window, cx),
                Err(m) => self.problem(m),
            }
            return;
        }
        match integrations::save_key(&shell.ws.cx(), id, &key) {
            Ok(()) => {
                shell.ws.reload();
                self.test(shell, id, window, cx);
            }
            Err(m) => self.problem(m),
        }
    }

    fn problem(&self, m: String) {
        if let Some(Panel::Key(k)) = &mut self.state.borrow_mut().panel {
            k.problem = Some(m);
        }
    }

    /// Calls the provider on another thread, and says how it went.
    fn test(&self, shell: &mut Shell, id: Id, window: &mut Window, cx: &mut Context<Shell>) {
        if self.state.borrow().testing.is_some() {
            return;
        }
        let check = match integrations::Check::new(&shell.ws.cx(), id) {
            Ok(c) => c,
            Err(m) => return shell.ws.toast(m, true),
        };
        self.call(id, check, window, cx);
    }

    fn call(&self, id: Id, check: integrations::Check, window: &mut Window, cx: &mut Context<Shell>) {
        self.state.borrow_mut().testing = Some(id);
        let state = self.state.clone();
        let result = cx.background_executor().spawn(async move { check.run() });
        cx.spawn_in(window, async move |this, cx| {
            let r = result.await;
            let _ = this.update_in(cx, |shell, window, cx| {
                state.borrow_mut().testing = None;
                // Locked meanwhile: nothing may be shown, and the next load has the outcome.
                if shell.ws.access() != Access::Open {
                    return;
                }
                let typing = matches!(&state.borrow().panel, Some(Panel::Key(k)) if k.id == id);
                match r {
                    Ok(m) => {
                        shell.ws.toast(m, false);
                        if typing {
                            state.borrow_mut().panel = None;
                            shell.focus.focus(window, cx);
                        }
                    }
                    Err(m) => {
                        let refused = m.contains("key was rejected");
                        let m = if refused { "The provider refused this key".into() } else { m };
                        match &mut state.borrow_mut().panel {
                            Some(Panel::Key(k)) if typing && (refused || k.address.is_some()) => k.problem = Some(m),
                            Some(Panel::Key(k)) if typing => {
                                k.problem = Some(format!("The key is saved, but the test failed: {m}"));
                            }
                            _ => shell.ws.toast(m, true),
                        }
                    }
                }
                if shell.ws.form.is_none() {
                    shell.ws.reload();
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn key_panel(&self, k: &KeyForm, testing: bool, shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
        let name = shell.ws.rows.iter().find(|r| r.id == k.id).map(|r| r.title.clone()).unwrap_or_default();
        let empty = k.input.read(cx).value().trim().is_empty();
        let (a, b, c) = (self.state.clone(), self.state.clone(), self.state.clone());
        let save = button(
            "save-key",
            match (testing, &k.address) {
                (true, None) => "Testing…",
                (true, Some(_)) => "Connecting…",
                (false, None) => "Save and test",
                (false, Some(_)) => "Connect",
            },
            "Ctrl+S",
            if testing || empty { Btn::Off } else { Btn::Main },
        );
        let edge = if k.problem.is_some() { error() } else { accent() };
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap_2()
            .px_4()
            .py_3()
            .bg(bar())
            .border_t_1()
            .border_color(line())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(if k.address.is_some() { name } else { format!("Set key · {name}") }),
                    )
                    .child(
                        button("close-key", "Cancel", "Esc", Btn::Plain)
                            .on_click(cx.listener(move |s, _, w, cx| Ui::of(a.clone()).close(s, w, cx))),
                    )
                    .child(if testing || empty {
                        save
                    } else {
                        save.on_click(cx.listener(move |s, _, w, cx| {
                            Ui::of(b.clone()).save_key(s, w, cx);
                            cx.notify();
                        }))
                    }),
            )
            .children(k.address.as_ref().map(|a| {
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().text_size(px(12.)).font_weight(FontWeight::MEDIUM).child("Address"))
                    .child(field_box(edge, k.problem.is_some()).child(Input::new(a).appearance(false)))
            }))
            .child(div().text_size(px(12.)).font_weight(FontWeight::MEDIUM).child(if k.address.is_some() {
                "Password"
            } else {
                "API key"
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(field_box(edge, k.problem.is_some()).child(Input::new(&k.input).appearance(false)))
                    .child(button("show-key", if k.shown { "Hide" } else { "Show" }, "Alt+R", Btn::Plain).on_click(
                        cx.listener(move |_, _, w, cx| {
                            Ui::of(c.clone()).reveal(w, cx);
                            cx.notify();
                        }),
                    )),
            )
            .child(div().text_size(px(12.)).map(|d| match &k.problem {
                Some(m) => d.text_color(error()).child(sentence(m)),
                None if k.address.is_some() => d.text_color(dim()).child(
                    "The password you set on the server. It isn't kept here: this computer gets a login of its own.",
                ),
                None => d.text_color(dim()).child("Kept encrypted. It can be replaced, but not shown again."),
            }))
            .into_any_element()
    }

    // ───────────────────────────── confirming ─────────────────────────────

    fn confirmed(&self, shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>) {
        let panel = self.state.borrow_mut().panel.take();
        shell.focus.focus(window, cx);
        match panel {
            Some(Panel::Sure(Sure::Purge(record, id, title))) => shell.ws.purge(record, id, &title),
            Some(Panel::Sure(Sure::Revoke(id, _))) => {
                // The one asked about, even if a click has selected another since.
                shell.ws.select(id);
                if shell.ws.selected().is_some_and(|i| i.id == id) {
                    let next = shell.ws.run(Action::RevokeKey);
                    debug_assert!(matches!(next, Next::Done));
                }
            }
            _ => {}
        }
        cx.notify();
    }

    fn sure_panel(&self, q: &Sure, cx: &mut Context<Shell>) -> AnyElement {
        let (a, b) = (self.state.clone(), self.state.clone());
        let key = keys::shown(keys::key(q.action()));
        let yes = match q {
            Sure::Purge(..) => "Delete forever",
            Sure::Revoke(integrations::SERVER, _) => "Disconnect",
            Sure::Revoke(..) => "Revoke key",
        };
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap_2()
            .px_4()
            .py_2()
            .bg(error_bg())
            .border_t_1()
            .border_color(fade(error(), 0.6))
            .child(div().flex_1().min_w_0().text_color(error()).child(q.question()))
            .child(
                button("not-sure", "Cancel", "Esc", Btn::Plain)
                    .on_click(cx.listener(move |s, _, w, cx| Ui::of(a.clone()).close(s, w, cx))),
            )
            .child(
                button("sure", yes, &key, Btn::Danger)
                    .on_click(cx.listener(move |s, _, w, cx| Ui::of(b.clone()).confirmed(s, w, cx))),
            )
            .into_any_element()
    }

    /// The right panel of a provider: its saved values, the end of its key on request, its jobs.
    fn provider(&self, shell: &Shell, item: &Item, cx: &mut Context<Shell>) -> AnyElement {
        let state = self.state.borrow();
        let open = state.peek.is_some_and(|(id, since)| id == item.id && since.elapsed() < PEEK);
        let has_key = saved(item, "Key").as_deref() == Some("Saved") && item.id != integrations::SERVER;
        let ending = (open && has_key).then(|| integrations::key_ending(&shell.ws.cx(), item.id)).flatten();
        let values = item.details.iter().filter_map(|d| match d {
            Detail::Kv(k, _, _) if k == "Key" && has_key => {
                let label = if ending.is_some() { "Hide" } else { "Show ending" };
                let text = ending.clone().unwrap_or_else(|| "Saved".into());
                let peek = button("peek-key", label, "↵", Btn::Plain)
                    .on_click(cx.listener(|s, _, w, cx| s.run(Action::Open, w, cx)));
                Some(line_of(k, text, Tone::Fg).child(peek))
            }
            Detail::Kv(k, v, t) => Some(line_of(k, v.clone(), *t)),
            _ => None,
        });
        let jobs = integrations::sync_jobs(&shell.ws.cx(), item.id);
        let testing = state.testing == Some(item.id);
        let status = if testing { badge("Testing…", Tone::Accent) } else { badge(item.status.clone(), item.glyph.1) };
        panel_of(
            shell,
            head(&item.title).child(status),
            vec![
                card(values),
                section(
                    "Sync jobs",
                    card(jobs.into_iter().map(|j| {
                        let tone = if j.failing { Tone::Error } else { Tone::Ok };
                        let (at, how) = j.last.unwrap_or_else(|| (String::new(), "Not run yet".into()));
                        let tone = if at.is_empty() { Tone::Dim } else { tone };
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .px_3()
                            .py(px(6.))
                            .child(pair(&j.name, false, &sentence(&how), tone))
                            .when(!at.is_empty(), |d| d.child(pair("Last run", true, &at, Tone::Dim)))
                            .child(pair("Next run", true, j.next.as_deref().unwrap_or("Not planned"), Tone::Dim))
                    })),
                ),
            ],
        )
    }
}

/// The box around an input of the key panel.
fn field_box(edge: gpui_kit::Rgba, bad: bool) -> Div {
    div()
        .flex()
        .items_center()
        .w(px(400.))
        .min_h(px(30.))
        .rounded(px(4.))
        .border_1()
        .border_color(edge)
        .bg(if bad { error_bg() } else { raised() })
        .font_family(MONO)
}

fn needs_key(item: &Item) -> bool {
    saved(item, "Key").as_deref() != Some("Not needed")
}

// ───────────────────────────── the list side ─────────────────────────────

/// How many rows there are, and what can be done, over the table.
fn toolbar(shell: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let (one, many) = match shell.view_name() {
        "Profile" => ("", ""),
        "Tags" => ("tag", "tags"),
        "Places" => ("place", "places"),
        "Contacts" => ("contact", "contacts"),
        "Links" => ("link", "links"),
        "Integrations" => ("integration", "integrations"),
        "Trash" => ("item in the trash", "items in the trash"),
        _ => return None,
    };
    let any = !shell.ws.rows.is_empty();
    let mut actions = match shell.view_name() {
        "Tags" | "Places" | "Contacts" | "Links" => vec![(Action::New, "new")],
        _ if any => shell.ws.actions(),
        _ => vec![],
    };
    // What the selected row can't do now.
    if let Some(i) = shell.ws.selected().filter(|_| shell.view_name() == "Integrations") {
        let key = saved(i, "Key").unwrap_or_default();
        actions.retain(|(a, _)| match a {
            Action::SetKey => key != "Not needed",
            Action::RevokeKey => key == "Saved",
            Action::ToggleIntegration | Action::Sync => i.id != integrations::SERVER,
            Action::TestKey => i.id != integrations::SERVER || key == "Saved",
            _ => true,
        });
        if i.id == integrations::SERVER {
            for (a, label) in &mut actions {
                match a {
                    Action::SetKey => *label = "connect",
                    Action::RevokeKey => *label = "disconnect",
                    _ => {}
                }
            }
        }
    }
    let n = shell.ws.rows.len();
    let left = if many.is_empty() {
        div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child("Account profile")
    } else {
        let what = if n == 1 { one } else { many };
        div().font_family(MONO).text_size(px(12.)).text_color(dim()).child(format!("{n} {what}"))
    };
    Some(
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .h(px(40.))
            .px_4()
            .bg(bar())
            .border_b_1()
            .border_color(line())
            .child(left)
            .child(div().flex().gap_1().children(actions.into_iter().enumerate().map(|(i, (a, label))| {
                let look = match a {
                    Action::DeleteForever | Action::RevokeKey => Btn::Danger,
                    _ if i == 0 => Btn::Main,
                    _ => Btn::Plain,
                };
                button(("me-action", i), sentence(label), &keys::shown(keys::key(a)), look)
                    .on_click(cx.listener(move |s, _, window, cx| s.run(a, window, cx)))
            })))
            .into_any_element(),
    )
}

/// The profile as labels and values, with the active hours as a week.
fn profile(shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
    let ws = &shell.ws;
    let rows = ws.rows.iter().enumerate().map(|(i, it)| {
        let (label, value) = (it.cells[0].text.clone(), it.cells[1].text.clone());
        let week = (label == "Active hours").then(|| week(&value)).flatten();
        div()
            .id(("profile", i))
            .flex()
            .flex_none()
            .items_start()
            .px_4()
            .py(px(7.))
            .border_b_1()
            .border_color(line())
            .when(i == ws.cursor, |d| d.bg(selected()))
            .child(div().w(px(200.)).flex_none().text_size(px(12.)).text_color(dim()).child(label))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().font_family(MONO).text_size(px(12.)).child(dates(&value)))
                    .children(week),
            )
            .on_click(cx.listener(move |s, _, _, cx| s.select(i, cx)))
    });
    div().id("profile-rows").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().children(rows).into_any_element()
}

/// The days that `text` (opening hours) covers, each with its hours. Nothing if it can't be read
/// or isn't the same every week.
pub fn week(text: &str) -> Option<Div> {
    let days = hours::week(text)?;
    Some(div().flex().gap_1().children(hours::DAYS.iter().zip(days).map(|(name, spans)| {
        let on = !spans.is_empty();
        div()
            .flex_1()
            .min_w_0()
            .max_w(px(92.))
            .flex()
            .flex_col()
            .items_center()
            .py_1()
            .rounded(px(4.))
            .border_1()
            .font_family(MONO)
            .text_size(px(11.))
            .line_height(px(15.))
            .map(|d| match on {
                true => d.bg(fade(accent(), 0.15)).border_color(fade(accent(), 0.5)).text_color(accent()),
                false => d.bg(raised()).border_color(line()).text_color(faint()),
            })
            .child(*name)
            .children(match on {
                // One time per line: a day is too narrow for "09:00-18:00".
                true => spans.iter().flat_map(|s| s.split_inclusive('-')).map(str::to_string).collect(),
                false => vec!["—".to_string()],
            })
    })))
}

// ───────────────────────────── the right panel ─────────────────────────────

/// How many records there are, for the profile.
fn counts(shell: &Shell) -> AnyElement {
    let all = account::counts(&shell.ws.cx()).unwrap_or_default();
    let total: i64 = all.iter().map(|x| x.1).sum();
    let number = |n: i64| div().font_family(MONO).text_size(px(12.)).child(n.to_string());
    panel_of(
        shell,
        head("Your records"),
        vec![
            card(all.into_iter().map(|(k, n)| {
                div()
                    .flex()
                    .justify_between()
                    .px_3()
                    .py(px(7.))
                    .text_color(if n > 0 { fg() } else { faint() })
                    .child(k)
                    .child(number(n))
            })),
            card([div()
                .flex()
                .items_center()
                .justify_between()
                .px_3()
                .py_3()
                .child(div().text_color(dim()).child("In all"))
                .child(number(total).text_size(px(28.)).line_height(px(32.)).text_color(accent()))]),
        ],
    )
}

/// A tag, place, contact, link or trashed record: saved values, texts, and what goes with it.
fn record(shell: &Shell, item: &Item, cx: &mut Context<Shell>) -> AnyElement {
    let view = shell.view_name();
    let trash = view == "Trash";
    let copies = |label: &str| match (view, label) {
        ("Contacts", "E-mail") => Some(("E-mail", "y")),
        ("Contacts", "Phone") => Some(("Phone", "c")),
        ("Links", "Link") => Some(("Link", "y")),
        _ => None,
    };
    let values: Vec<Div> = item
        .details
        .iter()
        .filter_map(|d| match d {
            Detail::Kv(k, v, t) => Some(line_of(k, v.clone(), *t).children(copies(k).map(|(what, key)| {
                button(SharedString::from(format!("copy-{what}")), "Copy", key, Btn::Plain)
                    .on_click(cx.listener(move |s, _, _, cx| copy(s, what, cx)))
            }))),
            _ => None,
        })
        .collect();
    let reachable = saved(item, "Reachable").and_then(|h| week(&h));
    let texts = item.details.iter().enumerate().filter_map(|(i, d)| match d {
        Detail::Heading(h) => Some(heading(h.clone()).into_any_element()),
        Detail::Markdown(m) => {
            Some(TextView::markdown(ElementId::from(("saved-text", i)), m.clone()).selectable(true).into_any_element())
        }
        _ => None,
    });
    let texts: Vec<AnyElement> = texts.collect();
    let state = (!item.status.is_empty())
        .then(|| badge(item.status.clone(), if item.glyph.1 == Tone::Error { Tone::Error } else { Tone::Dim }));
    let own = if trash { vec![] } else { shell.ws.actions() };
    let edit = (!trash && !item.archived).then_some((Action::Edit, "edit"));
    let open = (view == "Links").then_some((Action::Open, "open"));
    let actions = open.into_iter().chain(own).chain(edit).enumerate().map(|(i, (a, label))| {
        button(("me-row", i), sentence(label), &keys::shown(keys::key(a)), Btn::Plain)
            .on_click(cx.listener(move |s, _, window, cx| s.run(a, window, cx)))
    });
    let top = head(&item.title)
        .children(state)
        .when(item.archived, |d| d.child(badge("Archived", Tone::Dim)))
        .children(actions);
    let mut parts = vec![card(values)];
    parts.extend(reachable);
    if !texts.is_empty() {
        parts.push(div().flex().flex_col().gap_2().children(texts));
    }
    parts.extend(attached(shell, if trash { "Attached" } else { "Used by" }, cx));
    panel_of(shell, top, parts)
}

/// One row for each kind of attached thing, with its count. Press it, or its number, for the list.
fn attached(shell: &Shell, title: &'static str, cx: &mut Context<Shell>) -> Option<Div> {
    let all = shell.attachments();
    if all.is_empty() {
        return None;
    }
    let rows = all.into_iter().enumerate().map(|(i, (kind, list))| {
        let any = !list.is_empty();
        div()
            .id(("used", i))
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .py(px(6.))
            .when(any, |d| d.cursor_pointer().hover(|s| s.bg(raised())))
            .text_color(if any { fg() } else { faint() })
            .child(div().w(px(12.)).font_family(MONO).text_size(px(11.)).text_color(faint()).children(
                // The table has keys for the first nine.
                (i < 9).then(|| (i + 1).to_string()),
            ))
            .child(div().flex_1().child(kind))
            .child(
                div()
                    .font_family(MONO)
                    .text_size(px(12.))
                    .px_2()
                    .rounded(px(4.))
                    .border_1()
                    .border_color(if any { line() } else { fade(line(), 0.) })
                    .when(any, |d| d.bg(raised()).text_color(accent()))
                    .child(list.len().to_string()),
            )
            .on_click(cx.listener(move |s, _, _, cx| s.open_attached(kind, cx)))
    });
    Some(section(title, card(rows)))
}

/// The saved value called `label`.
fn saved(item: &Item, label: &str) -> Option<String> {
    item.details.iter().find_map(|d| match d {
        Detail::Kv(k, v, _) if k == label => Some(v.clone()),
        _ => None,
    })
}

/// Copies a saved value of the selected record.
fn copy(shell: &mut Shell, label: &str, cx: &mut Context<Shell>) {
    let value = shell.ws.selected().and_then(|i| saved(i, label));
    match value {
        Some(v) => {
            cx.write_to_clipboard(ClipboardItem::new_string(v));
            shell.ws.toast(format!("{label} copied"), false);
        }
        None => shell.ws.toast(format!("no {} to copy", label.to_lowercase()), true),
    }
    cx.notify();
}

/// The bar at the top of the panel: the title, then what is added to it.
fn head(title: &str) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap_2()
        .min_h(px(40.))
        .px_4()
        .py_1()
        .bg(bar())
        .border_b_1()
        .border_color(line())
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(15.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title.to_string()),
        )
}

/// The panel: its bar, then `parts` and the history, which scroll.
fn panel_of(shell: &Shell, head: Div, parts: Vec<Div>) -> AnyElement {
    div()
        .size_full()
        .flex()
        .flex_col()
        .child(head)
        .child(
            div()
                .id("me-details")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&shell.details_scroll)
                .p_4()
                .flex()
                .flex_col()
                .gap_4()
                .children(parts)
                .children(shell.history()),
        )
        .into_any_element()
}

fn section(title: &'static str, body: Div) -> Div {
    div().flex().flex_col().gap_2().child(heading(title)).child(body)
}

/// Rows with a line between them, in a box.
fn card<E: IntoElement>(rows: impl IntoIterator<Item = E>) -> Div {
    div().flex().flex_col().rounded(px(4.)).border_1().border_color(line()).children(
        rows.into_iter().enumerate().map(|(i, r)| div().when(i > 0, |d| d.border_t_1().border_color(line())).child(r)),
    )
}

/// A label and its saved value, in a [`card`].
fn line_of(label: &str, value: String, t: Tone) -> Div {
    div()
        .flex()
        .items_center()
        .gap_3()
        .min_h(ROW)
        .px_3()
        .py_1()
        .text_size(px(12.))
        .child(div().w(px(120.)).flex_none().text_color(dim()).child(label.to_string()))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(tone(t))
                .when(is_figure(&value) || value.starts_with("****"), |d| d.font_family(MONO))
                .child(dates(&value)),
        )
}

/// A label on the left and a figure on the right.
fn pair(label: &str, small: bool, value: &str, t: Tone) -> Div {
    div()
        .flex()
        .justify_between()
        .gap_3()
        .child(div().flex_none().when(small, |d| d.text_size(px(12.)).text_color(dim())).child(label.to_string()))
        .child(div().min_w_0().truncate().font_family(MONO).text_size(px(12.)).text_color(tone(t)).child(dates(value)))
}
