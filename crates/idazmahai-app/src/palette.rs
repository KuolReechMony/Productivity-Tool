//! The command palette (Ctrl+K): every action, tab, module and record, by name.

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Entity, Subscription, Window, div, px};
use idazmahai_engine::action::Action;
use idazmahai_engine::find::Found;
use idazmahai_engine::workspace::Workspace;

use crate::keys;
use crate::shell::{Overlay, Shell, modal};
use crate::theme::*;
use crate::widgets::*;

/// Rows shown at once.
const ROWS: usize = 12;

/// The most records it finds at once.
const RECORDS: usize = 30;

/// What a row of the palette does.
#[derive(Clone, Copy)]
enum Do {
    Run(Action),
    Tab(usize),
    Module(usize),
    Settings,
    Lock,
    Sync,
    /// Opens the record at this place in [`Palette::records`].
    Record(usize),
}

/// The open palette.
pub struct Palette {
    input: Entity<InputState>,
    cursor: usize,
    /// Every record, read when the palette opened.
    records: Vec<Found>,
    _changes: Subscription,
}

impl Palette {
    /// An empty palette, with the keys.
    pub fn new(ws: &Workspace, window: &mut Window, cx: &mut Context<Shell>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Type a command, tab, module or record"));
        input.update(cx, |i, cx| i.focus(window, cx));
        let changes = cx.subscribe_in(&input, window, |s, _, e: &InputEvent, _, cx| {
            if let (InputEvent::Change, Some(Overlay::Palette(p))) = (e, s.overlay.as_mut()) {
                p.cursor = 0;
                cx.notify();
            }
        });
        Self { input, cursor: 0, records: ws.every_record(), _changes: changes }
    }
}

/// One row of the palette.
struct Command {
    /// The heading it is under.
    group: &'static str,
    icon: &'static str,
    name: String,
    key: String,
    what: Do,
}

/// Whether `text` has every word of `filter`, in any order.
fn matches(text: &str, filter: &str) -> bool {
    let text = text.to_lowercase();
    filter.split_whitespace().all(|w| text.contains(&w.to_lowercase()))
}

impl Shell {
    fn commands(&self, filter: &str, records: &[Found]) -> Vec<Command> {
        let ws = &self.ws;
        let mut v: Vec<Command> = vec![];
        let mut add = |group, icon, name: String, key: String, what| {
            if matches(&name, filter) {
                v.push(Command { group, icon, name, key, what });
            }
        };
        if !self.settings && !self.app.open && ws.form.is_none() {
            let mut actions = ws.actions();
            if ws.view().lifecycle() {
                let archived = ws.selected().is_some_and(|i| i.archived);
                let usual = [
                    (Action::Edit, "edit"),
                    if archived {
                        (Action::Unarchive, "take out of the archive")
                    } else {
                        (Action::Archive, "archive")
                    },
                    (Action::Trash, "move to the trash"),
                ];
                actions.extend(usual.into_iter().filter(|_| ws.selected().is_some()));
            }
            let mut seen = vec![Action::New];
            if let Some(l) = self.new_label() {
                add("Actions", "add", l, keys::key(Action::New).into(), Do::Run(Action::New));
            }
            for (a, l) in actions {
                if !seen.contains(&a) {
                    seen.push(a);
                    add("Actions", "chevron_right", sentence(l), keys::shown(keys::key(a)), Do::Run(a));
                }
            }
        }
        add("Actions", "lock", "Lock app".into(), "Ctrl+L".into(), Do::Lock);
        add("Actions", "settings", "App settings".into(), "g ,".into(), Do::Settings);
        add("Actions", "sync", "Sync feeds".into(), String::new(), Do::Sync);
        let tabs = ws.module().views.iter().map(|x| x.name()).chain(["Settings"]);
        for (i, n) in tabs.enumerate() {
            add("Tabs", self.ui().icon(), format!("{}: {n}", self.ui().title()), String::new(), Do::Tab(i));
        }
        for (i, m) in ws.modules.iter().enumerate() {
            let ui = crate::modules::ui(m.module);
            add("Modules", ui.icon(), ui.title().into(), format!("g {}", keys::go(m.module)), Do::Module(i));
        }
        // Records only once something is typed: otherwise they would bury everything else.
        if !filter.trim().is_empty() {
            for (i, r) in records.iter().enumerate().filter(|(_, r)| matches(&r.title, filter)).take(RECORDS) {
                add("Records", crate::modules::ui(r.module).icon(), r.title.clone(), String::new(), Do::Record(i));
            }
        }
        v
    }

    fn found(&self, cx: &Context<Self>) -> (Vec<Command>, usize) {
        let Some(Overlay::Palette(p)) = &self.overlay else { return (vec![], 0) };
        (self.commands(&p.input.read(cx).value(), &p.records), p.cursor)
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
                if let Some(c) = found.get(at) {
                    self.command(c.what, window, cx);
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
        let record = match (&self.overlay, what) {
            (Some(Overlay::Palette(p)), Do::Record(i)) => p.records.get(i).cloned(),
            _ => None,
        };
        self.close_palette(window, cx);
        match what {
            Do::Record(_) => {
                if let Some(r) = record {
                    self.open_record(&r, window, cx);
                }
            }
            Do::Sync => self.ws.sync_now(None),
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
        let mut rows: Vec<AnyElement> = vec![];
        let mut last = "";
        for (i, c) in found.into_iter().enumerate().skip(from).take(ROWS) {
            if c.group != last {
                last = c.group;
                let head = heading(last).px_4().py_1().bg(bar()).border_b_1().border_color(line());
                rows.push(head.into_any_element());
            }
            let what = c.what;
            let row = div()
                .id(("command", i))
                .flex()
                .items_center()
                .gap_2()
                .h(ROW)
                .px_4()
                .border_b_1()
                .border_color(line())
                .cursor_pointer()
                .map(|d| if i == at { d.bg(selected()) } else { d.hover(|s| s.bg(raised())) })
                .child(icon(c.icon, 15., if i == at { accent() } else { dim() }))
                .child(div().flex_1().min_w_0().truncate().child(c.name))
                .when(!c.key.is_empty(), |d| d.child(keycap(c.key)))
                .on_click(cx.listener(move |s, _, window, cx| s.command(what, window, cx)));
            rows.push(row.into_any_element());
        }
        if rows.is_empty() {
            rows.push(div().p_4().text_color(dim()).child("Nothing matches.").into_any_element());
        }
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
                        .child(Input::new(&p.input).appearance(false))
                        .child(keycap("Ctrl+K")),
                )
                .children(rows),
        )
    }
}
