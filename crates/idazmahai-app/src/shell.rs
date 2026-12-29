//! The window: what is open, which key goes where, and the frame around every screen (top bar,
//! tabs, icon rail, status bar). The parts of the frame are in `table`, `details`, `form` and
//! `columns`; what a module adds is in `modules`.

use std::collections::HashSet;
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime};

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, ClipboardItem, Context, Div, Entity, FocusHandle, Focusable, FontWeight, KeystrokeEvent, ScrollHandle,
    ScrollStrategy, SharedString, Subscription, Task, UniformListScrollHandle, Window, div, px,
};
use idazmahai_core::settings::Module;
use idazmahai_engine::action::Action;
use idazmahai_engine::config::Config;
use idazmahai_engine::find::Found;
use idazmahai_engine::screen::{Detail, Linked};
use idazmahai_engine::stats::Side;
use idazmahai_engine::workspace::{Access, Next, Workspace};

use crate::access::Gate;
use crate::app_settings::AppSettings;
use crate::form::{Asking, Editors};
use crate::keys;
use crate::modules::{self, DETAILS, ModuleUi};
use crate::palette::Palette;
use crate::stats::Period;
use crate::theme::*;
use crate::widgets::*;

/// Two ticks this far apart mean the computer was asleep.
const ASLEEP: Duration = Duration::from_secs(30);
/// How long a message stays in the status bar.
const MESSAGE: Duration = Duration::from_secs(8);

/// Something open over the screens.
pub enum Overlay {
    /// The list of keys.
    Keys,
    /// The command palette.
    Palette(Palette),
}

/// The window's state. Everything about the data is in [`Shell::ws`]; the rest is what is open.
pub struct Shell {
    /// The engine: what is shown, and everything that can be done.
    pub ws: Workspace,
    /// Sign up, log in, reset and the recovery key.
    pub gate: Gate,
    /// The module's Settings tab is open.
    pub settings: bool,
    /// Selected row of the Settings tab.
    pub settings_row: usize,
    /// Tables whose columns are folded or unfolded in a Settings tab, unlike at first.
    pub settings_folds: HashSet<String>,
    /// Scroll position of the Settings tab.
    pub settings_scroll: ScrollHandle,
    /// The open form's inputs (the form itself is [`Workspace::form`]).
    pub editors: Option<Editors>,
    /// The question an action asked.
    pub asking: Option<Asking>,
    /// The period being changed, in a Stats tab.
    pub period: Option<Period>,
    /// The app settings, and what they are.
    pub app: AppSettings,
    /// The attached list open in the right panel: its kind and selected row.
    pub attached: Option<(&'static str, usize)>,
    /// What is open over the screens.
    pub overlay: Option<Overlay>,
    /// Scroll position of the table.
    pub table_scroll: UniformListScrollHandle,
    /// Scroll position of the right panel.
    pub details_scroll: ScrollHandle,
    /// The engine is busy with something slow; says what.
    pub busy: Option<&'static str>,
    /// Has the keys when no input does.
    pub focus: FocusHandle,
    uis: Vec<Rc<dyn ModuleUi>>,
    search: Option<(Entity<InputState>, Subscription)>,
    /// `g` was pressed: the next key picks a module.
    go: bool,
    last_input: Instant,
    pub(crate) auto_lock: Option<Duration>,
    /// When [`Shell::tick`] last ran, by the clock on the wall.
    ticked: SystemTime,
    _keys: Subscription,
    _tick: Task<()>,
}

impl Shell {
    /// The window for `ws`, which locks itself after `auto_lock` without input.
    pub fn new(ws: Workspace, auto_lock: Option<Duration>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let uis = ws.modules.iter().map(|m| modules::ui(m.module)).collect();
        let gate = Gate::new(&ws, window, cx);
        let focus = cx.focus_handle();
        let me = cx.weak_entity();
        let handle = window.window_handle();
        // Keys come here before any input sees them.
        let keys = cx.intercept_keystrokes(move |e: &KeystrokeEvent, window, cx| {
            if window.window_handle() != handle {
                return;
            }
            let used = me.update(cx, |s, cx| s.key(&keys::name(&e.keystroke), window, cx)).unwrap_or(false);
            if used {
                cx.stop_propagation();
            }
        });
        let tick = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(500)).await;
                if this.update_in(cx, |s, window, cx| s.tick(window, cx)).is_err() {
                    return;
                }
            }
        });
        Self {
            ws,
            gate,
            settings: false,
            settings_row: 0,
            settings_folds: HashSet::new(),
            settings_scroll: ScrollHandle::new(),
            editors: None,
            asking: None,
            period: None,
            app: AppSettings::new(Config::default(), None),
            attached: None,
            overlay: None,
            table_scroll: UniformListScrollHandle::new(),
            details_scroll: ScrollHandle::new(),
            busy: None,
            focus,
            uis,
            search: None,
            go: false,
            last_input: Instant::now(),
            auto_lock,
            ticked: SystemTime::now(),
            _keys: keys,
            _tick: tick,
        }
    }

    /// Twice a second: background sync results, the auto-lock, messages that have been up long
    /// enough, and the countdown after too many failed logins.
    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Ticks stop while the computer sleeps, but the clock on the wall goes on.
        let slept = self.ticked.elapsed().is_ok_and(|d| d > ASLEEP);
        self.ticked = SystemTime::now();
        if slept && self.app.lock_after_sleep() && !self.gate.showing_key() {
            self.lock(true, window, cx);
        }
        if self.busy.is_some() {
            return;
        }
        if self.ws.access() == Access::Open && !self.gate.showing_key() {
            self.ws.poll_sync();
            for a in self.ws.alerts.drain(..) {
                crate::alerts::show(a);
            }
            if self.auto_lock.is_some_and(|d| self.last_input.elapsed() >= d) {
                self.lock(true, window, cx);
            }
        } else {
            self.gate.tick(&self.ws);
        }
        if self.ws.toast.as_ref().is_some_and(|t| t.2.elapsed() > MESSAGE) {
            self.ws.toast = None;
        }
        cx.notify();
    }

    /// Someone is here: puts off the auto-lock, and keeps an opened security row open.
    pub fn touch(&mut self) {
        self.last_input = Instant::now();
        self.ws.keep_peek();
    }

    /// Locks and shows the login. An open form is kept for after.
    pub fn lock(&mut self, idle: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.ws.lock() {
            self.overlay = None;
            self.asking = None;
            self.period = None;
            self.uis.iter().for_each(|u| u.locked());
            self.attached = None;
            self.close_search(window, cx);
            self.gate.locked(&self.ws, idle, window, cx);
            cx.notify();
        }
    }

    /// The app is open: gives the keys back to the form that was open, or to the table.
    pub fn opened(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.touch();
        match &self.editors {
            Some(e) => e.focus(window, cx),
            None => self.focus.focus(window, cx),
        }
        cx.notify();
    }

    /// Runs something slow after `what` has been drawn, so the window says why it doesn't react.
    pub fn slowly(
        &mut self,
        what: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        if self.busy.is_some() {
            return;
        }
        self.busy = Some(what);
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(40)).await;
            let _ = this.update_in(cx, |s, window, cx| {
                s.busy = None;
                f(s, window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// The current module's interface.
    pub fn ui(&self) -> Rc<dyn ModuleUi> {
        self.uis[self.ws.cur].clone()
    }

    /// The current tab's name (`Settings` for the module's settings).
    pub fn view_name(&self) -> &'static str {
        if self.settings { "Settings" } else { self.ws.view().name() }
    }

    /// The things attached to the selected record, by kind, in the order of its details.
    pub fn attachments(&self) -> Vec<(&'static str, Vec<Linked>)> {
        let details = self.ws.selected().map(|i| i.details.as_slice()).unwrap_or_default();
        details
            .iter()
            .filter_map(|d| match d {
                Detail::Attached(k, v) => Some((*k, v.clone())),
                _ => None,
            })
            .collect()
    }

    // ───────────────────────────── moving around ─────────────────────────────

    /// Opens a module.
    pub fn open_module(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.close_search(window, cx);
        self.app.open = false;
        self.drop_error();
        self.ws.goto(i);
        if self.ws.cur == i {
            self.settings = false;
            self.moved(cx);
        }
    }

    /// Opens a record in its module.
    pub fn open_record(&mut self, r: &Found, window: &mut Window, cx: &mut Context<Self>) {
        self.close_search(window, cx);
        self.ws.open_record(r.module, r.view, r.id);
        if self.ws.module().module == r.module && self.ws.form.is_none() {
            self.settings = false;
            self.moved(cx);
        }
    }

    /// Opens tab `i` of the module; the one after the last view is Settings.
    pub fn open_tab(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.ws.form.is_some() {
            self.ws.toast("finish the form first: save or discard it", true);
            return;
        }
        self.close_search(window, cx);
        self.drop_error();
        self.settings = i >= self.ws.module().views.len();
        self.settings_row = 0;
        if !self.settings {
            self.ws.set_sub(i);
        }
        self.moved(cx);
    }

    /// Takes down an error that was about the screen being left.
    fn drop_error(&mut self) {
        if self.ws.toast.as_ref().is_some_and(|t| t.1) {
            self.ws.toast = None;
        }
    }

    fn tab(&self) -> usize {
        if self.settings { self.ws.module().views.len() } else { self.ws.sub() }
    }

    /// Selects row `i` of the table.
    pub fn select(&mut self, i: usize, cx: &mut Context<Self>) {
        self.ws.select_row(i);
        self.moved(cx);
    }

    /// After the selection moved: shows it, from the top of its details.
    fn moved(&mut self, cx: &mut Context<Self>) {
        self.attached = None;
        self.asking = None;
        self.table_scroll.scroll_to_item(self.ws.cursor, ScrollStrategy::Nearest);
        self.details_scroll.set_offset(Default::default());
        cx.notify();
    }

    // ───────────────────────────── actions ─────────────────────────────

    /// Runs an action on the selected row, and opens whatever it needs next.
    pub fn run(&mut self, a: Action, window: &mut Window, cx: &mut Context<Self>) {
        if self.ws.form.is_some() {
            self.ws.toast("finish the form first: save or discard it", true);
            cx.notify();
            return;
        }
        if a == Action::SetPeriods {
            self.open_period(Side::A, window, cx);
            return;
        }
        if self.ui().run(self, a, window, cx) {
            cx.notify();
            return;
        }
        let next = self.ws.run(a);
        self.follow(next, window, cx);
    }

    /// Opens what an action or an answer needs next.
    pub fn follow(&mut self, next: Next, window: &mut Window, cx: &mut Context<Self>) {
        self.asking = None;
        self.attached = None;
        match next {
            Next::Done => {}
            Next::Ask(ask, item) => self.asking = Some(Asking::new(ask, item, &self.ws, window, cx)),
            Next::Flow(_) => self.ws.toast("this isn't built yet", true),
        }
        if self.ws.form.is_some() && self.editors.is_none() {
            self.close_search(window, cx);
            let ui = self.ui();
            self.editors = Some(Editors::new(&self.ws, &*ui, window, cx));
        }
        match (&self.asking, &self.editors) {
            (Some(a), _) => a.focus(window, cx),
            (_, Some(e)) => e.focus(window, cx),
            _ => self.focus.focus(window, cx),
        }
        self.table_scroll.scroll_to_item(self.ws.cursor, ScrollStrategy::Nearest);
        cx.notify();
    }

    /// Opens what is attached to the selected record, if there is any of that kind.
    pub fn open_attached(&mut self, kind: &'static str, cx: &mut Context<Self>) {
        if self.attachments().iter().any(|(k, v)| *k == kind && !v.is_empty()) {
            self.attached = Some((kind, 0));
            cx.notify();
        }
    }

    // ───────────────────────────── search ─────────────────────────────

    fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.is_none() {
            let text = self.ws.search.clone();
            let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search this table").default_value(text));
            let sub = cx.subscribe_in(&input, window, |this, input, e: &InputEvent, _, cx| {
                if matches!(e, InputEvent::Change) {
                    let text = input.read(cx).value();
                    this.ws.set_search(&text);
                    this.moved(cx);
                }
            });
            self.search = Some((input, sub));
        }
        if let Some((i, _)) = &self.search {
            i.update(cx, |i, cx| i.focus(window, cx));
        }
        cx.notify();
    }

    fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.take().is_some() {
            self.ws.clear_filters();
            self.focus.focus(window, cx);
        }
    }

    /// Drops the search and the status filter.
    pub fn show_everything(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_search(window, cx);
        self.ws.clear_filters();
    }

    fn searching(&self, window: &Window, cx: &Context<Self>) -> bool {
        self.search.as_ref().is_some_and(|(i, _)| i.focus_handle(cx).is_focused(window))
    }

    // ───────────────────────────── keys ─────────────────────────────

    /// A pressed key, before any input gets it. True if it was used.
    fn key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.touch();
        if key == "ctrl-q" {
            cx.quit();
            return true;
        }
        if key == "f11" {
            window.toggle_fullscreen();
            return true;
        }
        if self.busy.is_some() {
            return true;
        }
        if self.ws.access() != Access::Open || self.gate.showing_key() {
            return self.gate_key(key, window, cx);
        }
        let used = self.open_key(key, window, cx);
        if used {
            cx.notify();
        }
        used
    }

    fn open_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if key == "ctrl-l" {
            self.lock(false, window, cx);
            return true;
        }
        match &self.overlay {
            Some(Overlay::Palette(_)) => return self.palette_key(key, window, cx),
            Some(Overlay::Keys) => {
                self.overlay = None;
                return true;
            }
            None => {}
        }
        if key == "ctrl-k" {
            self.overlay = Some(Overlay::Palette(Palette::new(&self.ws, window, cx)));
            return true;
        }
        if let Some(used) = self.ui().bottom_key(self, key, window, cx) {
            return used;
        }
        if self.asking.is_some() {
            return self.asking_key(key, window, cx);
        }
        if self.period.is_some() {
            return self.period_key(key, window, cx);
        }
        if self.editors.is_some() {
            return self.form_key(key, window, cx);
        }
        if self.searching(window, cx) {
            match key {
                "escape" => self.close_search(window, cx),
                "enter" | "down" => self.focus.focus(window, cx),
                _ => return false,
            }
            return true;
        }
        if std::mem::take(&mut self.go) {
            if key == "g" {
                self.select(0, cx);
            } else if key == "," {
                self.open_app_settings(window, cx);
            } else if let Some(i) = self.ws.modules.iter().position(|m| keys::go(m.module) == key) {
                self.open_module(i, window, cx);
            }
            return true;
        }
        if self.app.open {
            if self.app_settings_key(key, window, cx) {
                return true;
            }
            match key {
                "g" => self.go = true,
                "?" => self.overlay = Some(Overlay::Keys),
                _ => return false,
            }
            return true;
        }
        if self.attached.is_some() && self.attached_key(key, cx) {
            return true;
        }
        if self.settings && self.settings_key(key, window, cx) {
            return true;
        }
        if self.state_key(key, window, cx) {
            return true;
        }
        if !self.settings && self.ui().key(self, key, window, cx) {
            return true;
        }
        self.table_key(key, window, cx)
    }

    fn table_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let tabs = self.ws.module().views.len() + 1;
        match key {
            "l" | "right" => self.open_tab((self.tab() + 1) % tabs, window, cx),
            "h" | "left" => self.open_tab((self.tab() + tabs - 1) % tabs, window, cx),
            "g" => self.go = true,
            "?" => self.overlay = Some(Overlay::Keys),
            _ if self.settings => return false,
            "j" | "down" => self.step(1, cx),
            "k" | "up" => self.step(-1, cx),
            "pagedown" => self.step(15, cx),
            "pageup" => self.step(-15, cx),
            "G" | "end" => self.select(usize::MAX, cx),
            "home" => self.select(0, cx),
            "/" => self.open_search(window, cx),
            "escape" => self.show_everything(window, cx),
            "f" if !self.ws.statuses().is_empty() => self.next_status(cx),
            "o" => self.next_sort(cx),
            "H" => self.ws.set_show_archived(!self.ws.show_archived),
            k if k.len() == 1 && matches!(k.as_bytes()[0], b'1'..=b'9') => {
                let n = usize::from(k.as_bytes()[0] - b'1');
                if let Some((kind, _)) = self.attachments().get(n) {
                    self.open_attached(kind, cx);
                }
            }
            k => {
                let everywhere = [Action::New, Action::Edit, Action::Open, Action::Trash, Action::UndoTrash]
                    .into_iter()
                    .chain([Action::Archive, Action::Unarchive]);
                // The view's own actions first: Trash uses `d`, Integrations `e`, for itself.
                let own = keys::action(&self.ws.actions(), k);
                let Some(a) = own.or_else(|| everywhere.into_iter().find(|a| keys::key(*a) == k)) else {
                    return false;
                };
                self.run(a, window, cx);
            }
        }
        true
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        self.ws.move_cursor(by);
        self.moved(cx);
    }

    /// Filters by the next status, then by none again.
    fn next_status(&mut self, cx: &mut Context<Self>) {
        let all = self.ws.statuses();
        let next = match &self.ws.status_filter {
            None => all.first().cloned(),
            Some(s) => all.iter().skip_while(|x| *x != s).nth(1).cloned(),
        };
        self.ws.set_status_filter(next);
        self.moved(cx);
    }

    /// Sorts by the next shown column, then in the view's own order again.
    fn next_sort(&mut self, cx: &mut Context<Self>) {
        let cols = self.ws.shown_columns();
        let next = match self.ws.sort {
            None => cols.first().copied(),
            Some((c, _)) => cols.iter().copied().find(|x| *x > c),
        };
        self.ws.set_sort(next.map(|c| (c, true)));
        self.moved(cx);
    }

    fn attached_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let Some((kind, row)) = self.attached else { return false };
        let list = self.attachments().into_iter().find(|(k, _)| *k == kind).map(|(_, v)| v).unwrap_or_default();
        match key {
            "escape" | "backspace" => self.attached = None,
            "j" | "down" => self.attached = Some((kind, (row + 1).min(list.len().saturating_sub(1)))),
            "k" | "up" => self.attached = Some((kind, row.saturating_sub(1))),
            "enter" => {
                if let Some(x) = list.get(row) {
                    self.open_linked(x, cx);
                }
            }
            "y" => {
                if let Some(x) = list.get(row) {
                    let text = if x.detail.is_empty() { &x.title } else { &x.detail };
                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                    self.ws.toast("copied", false);
                }
            }
            _ => return false,
        }
        true
    }

    /// Opens an attached web address in the browser. Other things have nothing to open.
    pub fn open_linked(&mut self, x: &Linked, cx: &mut Context<Self>) {
        if x.detail.starts_with("https://") || x.detail.starts_with("http://") {
            cx.open_url(&x.detail);
        }
    }

    // ───────────────────────────── frame ─────────────────────────────

    fn top_bar(&self, cx: &mut Context<Self>) -> Div {
        let left = self.ws.left;
        let crumb = |s: SharedString, last: bool| {
            div().text_color(if last { fg() } else { dim() }).font_weight(FontWeight::MEDIUM).child(s)
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .h(TOP_BAR)
            .px_4()
            .bg(bar())
            .border_b_1()
            .border_color(line())
            .text_size(px(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(crumb("Idazmahai".into(), false))
                    .child(icon("chevron_right", 14., dim()))
                    .child(crumb(if self.app.open { "Settings" } else { self.ui().title() }.into(), true)),
            )
            .child(
                div()
                    .id("bell")
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .py(px(3.))
                    .rounded(px(4.))
                    .bg(raised())
                    .border_1()
                    .border_color(line())
                    .cursor_pointer()
                    .child(icon("notifications", 15., dim()))
                    .child(
                        div()
                            .px_1()
                            .rounded(px(2.))
                            .font_family(MONO)
                            .map(|d| if left > 0 { d.bg(accent()).text_color(bg()) } else { d.text_color(dim()) })
                            .child(left.to_string()),
                    )
                    .on_click(cx.listener(|s, _, window, cx| {
                        if let Some(i) = s.ws.modules.iter().position(|m| m.module == Module::Notifications) {
                            s.open_module(i, window, cx);
                        }
                    })),
            )
    }

    fn tabs(&self, cx: &mut Context<Self>) -> Div {
        let names = self.ws.module().views.iter().map(|v| v.name()).chain(["Settings"]);
        let at = self.tab();
        div()
            .flex()
            .flex_none()
            .map(|d| if narrow() { d.flex_wrap().px_2() } else { d.gap_1().px_4() })
            .bg(bar())
            .border_b_1()
            .border_color(line())
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .children(names.enumerate().map(|(i, n)| {
                div()
                    .id(("tab", i))
                    .flex_none()
                    .map(|d| if narrow() { d.px_2() } else { d.px_3() })
                    .py_2()
                    .border_b_2()
                    .cursor_pointer()
                    .map(|d| {
                        if i == at {
                            d.border_color(accent()).bg(panel()).text_color(fg())
                        } else {
                            d.border_color(bar()).text_color(dim()).hover(|s| s.text_color(fg()))
                        }
                    })
                    .child(n)
                    .on_click(cx.listener(move |s, _, window, cx| {
                        s.open_tab(i, window, cx);
                        cx.notify();
                    }))
            }))
    }

    fn rail(&self, cx: &mut Context<Self>) -> Div {
        let entry = |i: usize, cx: &mut Context<Self>| {
            let ui = &self.uis[i];
            let on = i == self.ws.cur && !self.app.open;
            div()
                .id(("module", i))
                .flex()
                .items_center()
                .justify_center()
                .size(px(32.))
                .rounded(px(4.))
                .cursor_pointer()
                .map(|d| if on { d.bg(selected()) } else { d.hover(|s| s.bg(raised())) })
                .child(icon(ui.icon(), 18., if on { accent() } else { dim() }))
                .on_click(cx.listener(move |s, _, window, cx| s.open_module(i, window, cx)))
        };
        let me = self.ws.modules.iter().position(|m| m.module == Module::Account);
        div()
            .flex()
            .flex_col()
            .flex_none()
            .items_center()
            .gap_1()
            .w(RAIL)
            .py_2()
            .bg(bar())
            .border_l_1()
            .border_color(line())
            .children(
                (0..self.uis.len())
                    .filter(|i| Some(*i) != me && self.app.on_rail(self.ws.modules[*i].module))
                    .map(|i| entry(i, cx)),
            )
            .child(div().flex_1())
            .child(div().w(px(32.)).h(px(1.)).bg(line()))
            .children(me.map(|i| entry(i, cx)))
            .child(
                div()
                    .id("app-settings")
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(32.))
                    .rounded(px(4.))
                    .cursor_pointer()
                    .map(|d| if self.app.open { d.bg(selected()) } else { d.hover(|s| s.bg(raised())) })
                    .child(icon("settings", 18., if self.app.open { accent() } else { dim() }))
                    .on_click(cx.listener(|s, _, window, cx| s.open_app_settings(window, cx))),
            )
    }

    fn status_bar(&self, _: &Context<Self>) -> Div {
        let ws = &self.ws;
        let n = ws.rows.len();
        let mut left = vec![format!("{n} {}", if n == 1 { "row" } else { "rows" })];
        if !self.settings {
            if let Some(s) = ws.selected() {
                left.push(format!("selected: {}", s.title));
            }
            if let Some(own) = self.ui().status(self) {
                left = vec![own];
            }
            left.extend(ws.status_filter.as_ref().map(|f| format!("only {f}")));
            left.extend(crate::stats::summary(ws));
            if ws.show_archived {
                left.push("with archived".into());
            }
        } else {
            left = vec![self.settings_status()];
        }
        let own = self.ui().hints(self);
        let hints: Vec<(&str, &str)> = if self.asking.is_some() {
            vec![("enter", "answer"), ("escape", "cancel")]
        } else if self.period.is_some() {
            vec![("space", "add a last day"), ("tab", "other period"), ("enter", "done"), ("escape", "cancel")]
        } else if self.editors.as_ref().is_some_and(Editors::leaving) {
            vec![("q", "discard"), ("escape", "keep editing")]
        } else if self.editors.is_some() {
            vec![("tab", "next"), ("ctrl-s", "save"), ("escape", "close")]
        } else if self.attached.is_some() {
            vec![("enter", "open"), ("y", "copy"), ("escape", "back")]
        } else if self.settings {
            vec![("j/k", "move"), ("space", "change"), ("?", "all keys")]
        } else if ws.view().stats().is_some() {
            vec![("j/k", "move"), ("space", "pick"), ("p", "periods"), ("?", "all keys")]
        } else if !own.is_empty() {
            own.into_iter().chain([("?", "all keys")]).collect()
        } else if !ws.view().lifecycle() {
            vec![("j/k", "move"), ("/", "search"), ("?", "all keys")]
        } else {
            vec![("j/k", "move"), ("n", "new"), ("e", "edit"), ("/", "search"), ("?", "all keys")]
        };
        let (text, color) = match (&self.busy, &ws.toast) {
            (Some(b), _) => (b.to_string(), accent()),
            (_, Some((m, e, _))) => (sentence(m), if *e { error() } else { ok() }),
            _ => (left.join(" · "), dim()),
        };
        status_bar(text, color, &hints)
    }

    fn keys_overlay(&self) -> AnyElement {
        let block = |title: &'static str, keys: Vec<(String, String)>| {
            div().flex().flex_col().gap(px(6.)).child(heading(title)).children(keys.into_iter().map(|(k, w)| {
                div().flex().gap_2().child(div().flex().w(px(80.)).flex_none().child(keycap(k))).child(w)
            }))
        };
        let own = |v: &[(&str, &str)]| v.iter().map(|(k, w)| (keys::shown(k), sentence(w))).collect::<Vec<_>>();
        let actions = self
            .ws
            .view()
            .actions()
            .into_iter()
            .map(|(a, l)| (keys::shown(keys::key(a)), sentence(l)))
            .filter(|(k, _)| !k.is_empty())
            .collect();
        let mut actions: Vec<(String, String)> = actions;
        if !self.settings {
            actions.splice(0..0, own(&self.ui().hints(self)));
        }
        let modules = self
            .ws
            .modules
            .iter()
            .zip(&self.uis)
            .map(|(m, ui)| (format!("g {}", keys::go(m.module)), ui.title().to_string()))
            .collect();
        let col = || div().flex().flex_col().gap_4().w(px(270.));
        modal(
            div()
                .flex()
                .gap_6()
                .p_4()
                .child(col().child(block("Tables", own(keys::TABLE))))
                .child(col().child(block("This tab", actions)).child(block("Everywhere", own(keys::ANYWHERE))))
                .child(col().child(block("Modules", modules)).child(block("Forms", own(keys::FORM)))),
        )
    }

    fn open_screens(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.app.open {
            let screen = self.app_settings_screen(cx);
            return div()
                .size_full()
                .flex()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(self.top_bar(cx))
                        .child(screen)
                        .child(self.app_settings_status()),
                )
                .child(self.rail(cx))
                .into_any_element();
        }
        let ui = self.ui();
        let main = if self.settings {
            self.column_settings(cx)
        } else {
            match ui.main(self, window, cx).or_else(|| self.comparison(cx)) {
                Some(own) => own,
                None => self.table(cx),
            }
        };
        let toolbar = (!self.settings).then(|| ui.toolbar(self, window, cx)).flatten();
        let search = self.search.as_ref().map(|(i, _)| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap_2()
                .px_3()
                .h(ROW)
                .border_b_1()
                .border_color(line())
                .child(icon("search", 15., dim()))
                .child(Input::new(i).appearance(false))
        });
        let right = if self.settings {
            self.column_about()
        } else if self.ws.view().stats().is_some() {
            self.stat_list(cx)
        } else {
            self.right_panel(window, cx)
        };
        let left = 1. - if self.settings { DETAILS } else { ui.details_share(self) };
        let own = ui.bottom(self, window, cx);
        let bottom = if own.is_some() {
            own
        } else if self.asking.is_some() {
            self.asking_panel(cx)
        } else if self.period.is_some() {
            self.period_panel(cx)
        } else {
            self.form_panel(cx)
        };
        div()
            .size_full()
            .flex()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(self.top_bar(cx))
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .child(
                                div()
                                    .w(gpui_kit::relative(left))
                                    .h_full()
                                    .flex()
                                    .flex_col()
                                    .border_r_1()
                                    .border_color(line())
                                    .bg(panel())
                                    .child(self.tabs(cx))
                                    .children(toolbar)
                                    .children(search)
                                    .child(div().flex_1().min_h_0().flex().flex_col().child(main))
                                    .children(bottom),
                            )
                            .child(div().flex_1().min_w_0().h_full().bg(panel()).child(right)),
                    )
                    .child(self.status_bar(cx)),
            )
            .child(self.rail(cx))
            .into_any_element()
    }
}

/// The bar at the bottom: `text` on the left, keys on the right.
pub fn status_bar(text: String, color: gpui_kit::Rgba, hints: &[(&str, &str)]) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_between()
        .gap_4()
        .h(STATUS_BAR)
        .px_4()
        .bg(bar())
        .border_t_1()
        .border_color(line())
        .font_family(MONO)
        .text_size(px(12.))
        .text_color(dim())
        .child(div().min_w_0().truncate().text_color(color).child(text))
        .child(
            div().flex().flex_none().gap_3().children(hints.iter().map(|(k, w)| hint(keys::shown(k), w.to_string()))),
        )
}

/// A box over the dimmed screen.
pub fn modal(content: impl IntoElement) -> AnyElement {
    div()
        .absolute()
        .inset_0()
        .occlude()
        .flex()
        .flex_col()
        .items_center()
        .pt(px(80.))
        .bg(fade(bg(), 0.7))
        .child(div().rounded(px(4.)).border_1().border_color(faint()).bg(panel()).child(content))
        .into_any_element()
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        measure(window.viewport_size().width);
        let open = self.ws.access() == Access::Open && !self.gate.showing_key();
        let screen = if open { self.open_screens(window, cx) } else { self.gate_screen(window, cx) };
        let overlay = match &self.overlay {
            _ if !open => None,
            Some(Overlay::Keys) => Some(self.keys_overlay()),
            Some(Overlay::Palette(_)) => Some(self.palette_box(cx)),
            None => None,
        };
        div()
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .bg(bg())
            .text_color(fg())
            .font_family(SANS)
            .text_size(text_size())
            .line_height(px(18.))
            .on_mouse_move(cx.listener(|s, _, _, _| s.touch()))
            .child(screen)
            .children(overlay)
    }
}
