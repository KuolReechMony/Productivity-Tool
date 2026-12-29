//! The command palette (Ctrl+K): every action, tab and module, by name.

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Entity, Subscription, Window, div, px};
use idazmahai_engine::action::Action;

use crate::keys;
use crate::shell::{Overlay, Shell, modal};
use crate::theme::*;
use crate::widgets::*;

/// Rows shown at once.
const ROWS: usize = 12;

/// What a row of the palette does.
#[derive(Clone, Copy)]
enum Do {
    Run(Action),
    Tab(usize),
    Module(usize),
    Settings,
    Lock,
}

/// The open palette.
pub struct Palette {
    input: Entity<InputState>,
    cursor: usize,
    _changes: Subscription,
}

impl Palette {
    /// An empty palette, with the keys.
    pub fn new(window: &mut Window, cx: &mut Context<Shell>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Type a command, tab or module"));
        input.update(cx, |i, cx| i.focus(window, cx));
        let changes = cx.subscribe_in(&input, window, |s, _, e: &InputEvent, _, cx| {
            if let (InputEvent::Change, Some(Overlay::Palette(p))) = (e, s.overlay.as_mut()) {
                p.cursor = 0;
                cx.notify();
            }
        });
        Self { input, cursor: 0, _changes: changes }
    }
}

impl Shell {
    fn commands(&self, filter: &str) -> Vec<(String, String, Do)> {
        let ws = &self.ws;
        let mut v: Vec<(String, String, Do)> = vec![];
        if !self.settings && !self.app.open && ws.form.is_none() {
            let mut actions = vec![(Action::New, "new"), (Action::Edit, "edit")];
            if ws.view().lifecycle() {
                let archived = ws.selected().is_some_and(|i| i.archived);
                actions.push(if archived {
                    (Action::Unarchive, "take out of the archive")
                } else {
                    (Action::Archive, "archive")
                });
                actions.push((Action::Trash, "move to the trash"));
            } else {
                actions.clear();
            }
            for (a, l) in ws.actions().into_iter().chain(actions) {
                if !v.iter().any(|(_, _, d)| matches!(d, Do::Run(b) if *b == a)) {
                    v.push((sentence(l), keys::shown(keys::key(a)), Do::Run(a)));
                }
            }
        }
        v.push(("Lock".into(), "Ctrl+L".into(), Do::Lock));
        v.push(("App settings".into(), "g ,".into(), Do::Settings));
        let title = self.ui().title();
        let tabs = ws.module().views.iter().map(|x| x.name()).chain(["Settings"]);
        v.extend(tabs.enumerate().map(|(i, n)| (format!("{title}: {n}"), String::new(), Do::Tab(i))));
        for (i, m) in ws.modules.iter().enumerate() {
            v.push((crate::modules::ui(m.module).title().into(), format!("g {}", keys::go(m.module)), Do::Module(i)));
        }
        let f = filter.trim().to_lowercase();
        v.retain(|(n, _, _)| n.to_lowercase().contains(&f));
        v
    }

    fn found(&self, cx: &Context<Self>) -> (Vec<(String, String, Do)>, usize) {
        let Some(Overlay::Palette(p)) = &self.overlay else { return (vec![], 0) };
        (self.commands(&p.input.read(cx).value()), p.cursor)
    }

    /// Keys while the palette is open. True if used; the rest is typed.
    pub fn palette_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let (found, at) = self.found(cx);
        let n = found.len();
        let Some(Overlay::Palette(p)) = self.overlay.as_mut() else { return false };
        match key {
            "escape" | "ctrl-k" => self.close_palette(window, cx),
            "down" => p.cursor = (at + 1).min(n.saturating_sub(1)),
            "up" => p.cursor = at.saturating_sub(1),
            "enter" => {
                if let Some((_, _, what)) = found.get(at) {
                    self.command(*what, window, cx);
                }
            }
            _ => return false,
        }
        true
    }

    fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay = None;
        self.opened(window, cx);
    }

    fn command(&mut self, what: Do, window: &mut Window, cx: &mut Context<Self>) {
        self.close_palette(window, cx);
        match what {
            Do::Run(a) => self.run(a, window, cx),
            Do::Tab(i) => self.open_tab(i, window, cx),
            Do::Module(i) => self.open_module(i, window, cx),
            Do::Settings => self.open_app_settings(window, cx),
            Do::Lock => self.lock(false, window, cx),
        }
        cx.notify();
    }

    /// The palette, over the screen.
    pub fn palette_box(&self, cx: &mut Context<Self>) -> AnyElement {
        let (found, at) = self.found(cx);
        let Some(Overlay::Palette(p)) = &self.overlay else { return div().into_any_element() };
        let from = at.saturating_sub(ROWS - 1);
        let rows = found.into_iter().enumerate().skip(from).take(ROWS).map(|(i, (name, key, what))| {
            div()
                .id(("command", i))
                .flex()
                .items_center()
                .justify_between()
                .h(ROW)
                .px_4()
                .cursor_pointer()
                .map(|d| if i == at { d.bg(selected()) } else { d.hover(|s| s.bg(raised())) })
                .child(name)
                .when(!key.is_empty(), |d| d.child(keycap(key)))
                .on_click(cx.listener(move |s, _, window, cx| s.command(what, window, cx)))
        });
        modal(
            div()
                .w(px(560.))
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .h(px(44.))
                        .border_b_1()
                        .border_color(line())
                        .child(icon("search", 16., dim()))
                        .child(Input::new(&p.input).appearance(false)),
                )
                .children(rows),
        )
    }
}
