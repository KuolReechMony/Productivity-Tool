//! The form under the table, and the one-question panel some actions open. Each field checks
//! itself while it is typed in (the engine does the checking) and says what is wrong under it;
//! Save stays off until nothing is. Date fields open a calendar and list fields a list.

use std::rc::Rc;

use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, Context, Div, Entity, FontWeight, ScrollHandle, Subscription, Window, anchored, deferred, div,
    px, relative,
};
use idazmahai_core::Id;
use idazmahai_core::time::Date;
use idazmahai_engine::form::{Field, Form, Kind, date_mode};
use idazmahai_engine::input::DateMode;
use idazmahai_engine::picker::{Calendar, List, Picker, Row};
use idazmahai_engine::screen::{Ask, Tone};
use idazmahai_engine::workspace::Workspace;

use crate::modules::ModuleUi;
use crate::modules::me::week;
use crate::shell::Shell;
use crate::stats::Period;
use crate::theme::*;
use crate::widgets::*;

/// Rows of an open list that are visible at once.
const LIST_ROWS: usize = 8;
/// How far to look for a day that can be picked when the arrow keys meet days that can't.
const SKIP_DAYS: usize = 366;

/// Which input something is about.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    /// Field `i` of the open form.
    Form(usize),
    /// The question.
    Ask,
    /// A period to compare statistics over.
    Period,
}

/// An input that a module draws itself for one field ([`ModuleUi::input`]): rows of ingredients, a
/// page editor, a search. It is made when the form opens and dropped when it closes. Its value is
/// text like any other field's: hand it to [`Shell::type_field`] whenever it changes, and the
/// engine checks it. The label, and what is wrong, are drawn around it.
pub trait OwnInput {
    /// Draws it as field `i`.
    fn render(&self, shell: &Shell, i: usize, look: Look, cx: &mut Context<Shell>) -> AnyElement;
    /// Takes the keys, on reaching the field. One without an input inside calls `window.blur(cx)`
    /// and gets its keys through [`OwnInput::key`].
    fn focus(&self, window: &mut Window, cx: &mut Context<Shell>);
    /// A key while the field is current, before the form sees it. True if it was used.
    fn key(&self, _shell: &mut Shell, _i: usize, _key: &str, _window: &mut Window, _cx: &mut Context<Shell>) -> bool {
        false
    }
    /// It says itself what is wrong, so the form only lists it beside Save.
    fn shows_problems(&self) -> bool {
        false
    }
}

/// The input of one field.
pub struct Editor {
    own: Option<Rc<dyn OwnInput>>,
    pub(crate) line: Option<Entity<InputState>>,
    area: Option<Entity<TextareaState>>,
    pub(crate) picker: Option<Picker>,
    _changes: Option<Subscription>,
}

/// The inputs of the open form.
pub struct Editors {
    items: Vec<Editor>,
    /// The field with the keys.
    at: usize,
    /// Its calendar or list is open.
    open: bool,
    /// Asking whether to throw the changes away.
    leaving: bool,
    scroll: ScrollHandle,
}

/// A question an action asked, with its input.
pub struct Asking {
    ask: Ask,
    item: Option<Id>,
    /// The answer so far, as the engine wants it.
    text: String,
    /// What is wrong with it.
    problem: Option<String>,
    editor: Editor,
    open: bool,
}

impl Editor {
    pub(crate) fn new(
        slot: Slot,
        f: &Field,
        mode: DateMode,
        masked: bool,
        ws: &Workspace,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Self {
        if matches!(slot, Slot::Form(_)) && f.segmented() {
            return Self { own: None, line: None, area: None, picker: None, _changes: None };
        }
        let list = matches!(f.kind, Kind::Choice | Kind::Multi);
        let picker = Picker::for_field_in(f, ws.clock().now_civil(), mode);
        let text = if list { String::new() } else { f.value().unwrap_or_default().to_string() };
        let mut out = Self { own: None, line: None, area: None, picker, _changes: None };
        if f.kind == Kind::Bool || f.read_only {
            return out;
        }
        if f.kind == Kind::Long {
            let area = cx.new(|cx| TextareaState::new(window, cx).default_value(text));
            out._changes = Some(cx.subscribe_in(&area, window, move |s, area, e: &InputEvent, window, cx| {
                let text = area.read(cx).value().to_string();
                s.input_event(slot, e, text, window, cx);
            }));
            out.area = Some(area);
        } else {
            let hint = match f.kind {
                Kind::Text => "",
                Kind::Choice | Kind::Multi if f.creates.is_some() => "type to find or create",
                k => k.hint(),
            };
            let line = cx.new(|cx| InputState::new(window, cx).placeholder(hint).default_value(text).masked(masked));
            out._changes = Some(cx.subscribe_in(&line, window, move |s, line, e: &InputEvent, window, cx| {
                let text = line.read(cx).value().to_string();
                s.input_event(slot, e, text, window, cx);
            }));
            out.line = Some(line);
        }
        out
    }

    fn own(own: Rc<dyn OwnInput>) -> Self {
        Self { own: Some(own), line: None, area: None, picker: None, _changes: None }
    }

    pub(crate) fn focus(&self, window: &mut Window, cx: &mut Context<Shell>) -> bool {
        if let Some(o) = &self.own {
            o.focus(window, cx);
        } else if let Some(l) = &self.line {
            l.update(cx, |l, cx| l.focus(window, cx));
        } else if let Some(a) = &self.area {
            a.update(cx, |a, cx| a.focus(window, cx));
        } else {
            return false;
        }
        true
    }

    fn text(&self, cx: &Context<Shell>) -> String {
        match (&self.line, &self.area) {
            (Some(l), _) => l.read(cx).value().to_string(),
            (_, Some(a)) => a.read(cx).value().to_string(),
            _ => String::new(),
        }
    }

    pub(crate) fn set_text(&self, text: &str, window: &mut Window, cx: &mut Context<Shell>) {
        if let Some(l) = &self.line {
            l.update(cx, |l, cx| l.set_value(text.to_string(), window, cx));
        } else if let Some(a) = &self.area {
            a.update(cx, |a, cx| a.set_value(text.to_string(), window, cx));
        }
    }

    fn is_list(&self) -> bool {
        self.line.is_some() && matches!(self.picker, Some(Picker::List(_)))
    }
}

impl Editors {
    /// Inputs for the workspace's open form.
    pub fn new(ws: &Workspace, ui: &dyn ModuleUi, window: &mut Window, cx: &mut Context<Shell>) -> Self {
        let form = ws.form.as_ref().expect("a form is open");
        let now = ws.clock().now_civil();
        let items = (0..form.fields.len())
            .map(|i| {
                if let Some(own) = ui.input(form, i, window, cx) {
                    return Editor::own(own);
                }
                let mode = date_mode(&form.fields, i, now);
                Editor::new(Slot::Form(i), &form.fields[i], mode, false, ws, window, cx)
            })
            .collect();
        Self { items, at: form.sel, open: true, leaving: false, scroll: ScrollHandle::new() }
    }

    /// Asking whether to throw the changes away.
    pub fn leaving(&self) -> bool {
        self.leaving
    }

    /// Gives the keys to the current field. A switch has no input: the window keeps them.
    pub fn focus(&self, window: &mut Window, cx: &mut Context<Shell>) {
        if !self.items.get(self.at).is_some_and(|e| e.focus(window, cx)) {
            window.blur(cx);
        }
    }
}

impl Asking {
    /// The panel for `ask` about record `item`.
    pub fn new(ask: Ask, item: Option<Id>, ws: &Workspace, window: &mut Window, cx: &mut Context<Shell>) -> Self {
        let mut f = Field::new("", ask.kind).opts(ask.opts.clone());
        if !ask.prefill.is_empty() {
            f = f.prefill(ask.prefill.clone());
        }
        let editor = Editor::new(Slot::Ask, &f, DateMode::Next, ask.masked, ws, window, cx);
        Self { text: ask.prefill.clone(), ask, item, problem: None, editor, open: true }
    }

    /// Gives the keys to its input.
    pub fn focus(&self, window: &mut Window, cx: &mut Context<Shell>) {
        self.editor.focus(window, cx);
    }
}

/// Something typed into the form would be lost by closing it.
fn typed(f: &Form) -> bool {
    f.fields.iter().any(|f| f.touched && f.changed())
}

/// A problem as a sentence of its own: "Title is required", "Due date: expected a date".
fn full_problem(f: &Form, i: Option<usize>, message: &str) -> String {
    match i.map(|i| f.fields[i].label) {
        Some(l) if message == "required" => format!("{l} is required"),
        Some(l) if !message.to_lowercase().contains(&l.to_lowercase()) => format!("{l}: {message}"),
        _ => sentence(message),
    }
}

/// The columns (out of three) a field takes.
fn units(f: &Field) -> usize {
    if let Some(n) = f.thirds {
        return n.into();
    }
    match f.kind {
        Kind::Long => 3,
        Kind::Text | Kind::Url => 2,
        _ => 1,
    }
}

/// These fields, with their place in the form, in rows of three columns, in order; a
/// row's last field takes what is left.
fn rows<'a>(fields: impl Iterator<Item = (usize, &'a Field)>, across: usize) -> Vec<Vec<(usize, usize)>> {
    let mut out: Vec<Vec<(usize, usize)>> = vec![];
    let mut left = 0;
    for (i, f) in fields {
        let u = units(f).min(across);
        if u > left {
            if let Some(last) = out.last_mut().and_then(|r| r.last_mut()) {
                last.1 += left;
            }
            out.push(vec![]);
            left = across;
        }
        left -= u;
        if let Some(r) = out.last_mut() {
            r.push((i, u));
        }
    }
    if let Some(last) = out.last_mut().and_then(|r| r.last_mut()) {
        last.1 += left;
    }
    out
}

impl Shell {
    fn editor(&self, slot: Slot) -> Option<&Editor> {
        match slot {
            Slot::Form(i) => self.editors.as_ref()?.items.get(i),
            Slot::Ask => self.asking.as_ref().map(|a| &a.editor),
            Slot::Period => self.period.as_ref().map(|p| &p.editor),
        }
    }

    fn picker(&mut self, slot: Slot) -> Option<&mut Picker> {
        match slot {
            Slot::Form(i) => self.editors.as_mut()?.items.get_mut(i)?.picker.as_mut(),
            Slot::Ask => self.asking.as_mut()?.editor.picker.as_mut(),
            Slot::Period => self.period.as_mut()?.editor.picker.as_mut(),
        }
    }

    fn input_event(&mut self, slot: Slot, e: &InputEvent, text: String, window: &mut Window, cx: &mut Context<Self>) {
        match e {
            InputEvent::Focus => {
                if let (Slot::Form(i), Some(ed)) = (slot, self.editors.as_mut())
                    && ed.at != i
                {
                    ed.at = i;
                    ed.open = true;
                }
            }
            InputEvent::Change => {
                let now = self.ws.clock().now_civil();
                if let Some(p) = self.picker(slot) {
                    // Of a range, the calendar shows the end being typed.
                    let day = if slot == Slot::Period { text.rsplit("..").next().unwrap_or(&text) } else { &text };
                    p.sync_from_text(day, now);
                }
                match slot {
                    Slot::Form(_) => self.editors.iter_mut().for_each(|e| e.open = true),
                    Slot::Ask => self.asking.iter_mut().for_each(|a| a.open = true),
                    Slot::Period => {}
                }
                if !self.editor(slot).is_some_and(Editor::is_list) {
                    self.stage(slot, &text, window, cx);
                }
            }
            _ => {}
        }
        cx.notify();
    }

    /// Puts `text` in field `i` of the open form, as if it had been typed.
    pub fn fill(&mut self, i: usize, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(e) = self.editor(Slot::Form(i)) {
            e.set_text(text, window, cx);
        }
        self.stage(Slot::Form(i), text, window, cx);
    }

    /// Hands a value to the engine, which checks it.
    pub(crate) fn stage(&mut self, slot: Slot, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        match slot {
            Slot::Period => self.type_period(value),
            Slot::Ask => {
                let clock = self.ws.clock();
                if let Some(a) = self.asking.as_mut() {
                    a.text = value.to_string();
                    a.problem = a.ask.check(value, clock);
                }
            }
            Slot::Form(i) => {
                self.ws.type_into(i, value);
                // The other end of a range may have moved with it.
                let (Some(form), Some(ed)) = (&self.ws.form, &self.editors) else { return };
                for (j, (f, e)) in form.fields.iter().zip(&ed.items).enumerate() {
                    let v = f.value().unwrap_or_default();
                    if j != i && e.own.is_none() && !e.is_list() && f.kind != Kind::Bool && e.text(cx) != v {
                        e.set_text(v, window, cx);
                    }
                }
            }
        }
        cx.notify();
    }

    /// An [`OwnInput`]'s value changed: `value` is checked and staged as field `i`.
    pub fn type_field(&mut self, i: usize, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.reach_field(i);
        self.stage(Slot::Form(i), value, window, cx);
    }

    /// An [`OwnInput`] got the keys by a click: field `i` is the current one now.
    pub fn reach_field(&mut self, i: usize) {
        if let Some(ed) = self.editors.as_mut()
            && ed.at != i
        {
            ed.at = i;
            ed.open = true;
        }
    }

    /// Why `day` can't be picked, if it can't.
    fn day_problem(&self, slot: Slot, day: Date) -> Option<String> {
        let clock = self.ws.clock();
        match slot {
            Slot::Ask => self.asking.as_ref()?.ask.day_problem(day, clock),
            Slot::Period => {
                let p = self.period.as_ref()?;
                self.ws.period_day_problem(p.side, p.first(), day)
            }
            Slot::Form(i) => self.ws.form.as_ref()?.day_problem(i, day, clock),
        }
    }

    /// Moves the calendar, past days that can't be picked, and types the day it lands on.
    fn move_day(&mut self, slot: Slot, days: i64, months: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Picker::Calendar(start)) = self.editor(slot).and_then(|e| e.picker.clone()) else { return };
        let mut c = start;
        c.shift_months(months);
        c.shift_days(days);
        let on = if days == 0 { months.signum() } else { days.signum() };
        for _ in 0..SKIP_DAYS {
            if self.day_problem(slot, c.cursor).is_none() {
                self.pick_day(slot, c, window, cx);
                return;
            }
            c.shift_days(on);
        }
    }

    fn pick_day(&mut self, slot: Slot, c: Calendar, window: &mut Window, cx: &mut Context<Self>) {
        let text = match (slot, self.period.as_ref().and_then(Period::first)) {
            (Slot::Period, Some(first)) => format!("{first}..{}", c.text()),
            _ => c.text(),
        };
        if let Some(p) = self.picker(slot) {
            *p = Picker::Calendar(c);
        }
        if let Some(e) = self.editor(slot) {
            e.set_text(&text, window, cx);
        }
        self.stage(slot, &text, window, cx);
    }

    /// Takes a row of the open list: chooses it, ticks it, or creates it.
    fn pick_row(&mut self, slot: Slot, row: Row, window: &mut Window, cx: &mut Context<Self>) {
        if let (Slot::Form(i), Some(f)) = (slot, self.ws.form.as_mut()) {
            // What is created depends on the field.
            f.sel = i;
        }
        let created = match &row {
            Row::Opt(_) => None,
            Row::Create(text) => match self.ws.create_option(text) {
                Ok(o) => Some(o),
                Err(m) => {
                    self.ws.toast(m, true);
                    return;
                }
            },
        };
        let Some(Picker::List(l)) = self.picker(slot) else { return };
        let i = match (row, created) {
            (Row::Opt(i), _) => i,
            (_, Some(o)) => {
                l.opts.push(o);
                l.opts.len() - 1
            }
            _ => return,
        };
        let key = l.opts[i].key.clone();
        let value = if l.multi {
            match l.selected.iter().position(|s| *s == key) {
                Some(p) => drop(l.selected.remove(p)),
                None => l.selected.push(key),
            }
            l.selected.join(",")
        } else {
            key
        };
        let multi = l.multi;
        l.filter.clear();
        if let Some(e) = self.editor(slot) {
            e.set_text("", window, cx);
        }
        self.stage(slot, &value, window, cx);
        if !multi {
            match slot {
                Slot::Form(_) => self.move_field(1, window, cx),
                Slot::Ask => self.submit_answer(window, cx),
                Slot::Period => {}
            }
        }
    }

    /// Keys of the calendar or list of `slot`. True if used.
    pub(crate) fn picker_key(&mut self, slot: Slot, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match self.picker(slot) {
            Some(Picker::Calendar(_)) => {
                let (d, m) = match key {
                    "up" => (-1, 0),
                    "down" => (1, 0),
                    "shift-up" => (-7, 0),
                    "shift-down" => (7, 0),
                    "pageup" => (0, -1),
                    "pagedown" => (0, 1),
                    _ => return false,
                };
                self.move_day(slot, d, m, window, cx);
            }
            Some(Picker::List(l)) => match key {
                "up" => l.move_cursor(-1),
                "down" => l.move_cursor(1),
                "enter" => {
                    if let Some(r) = l.current() {
                        self.pick_row(slot, r, window, cx);
                    }
                }
                "backspace" if l.filter.is_empty() => {
                    l.selected.pop();
                    let v = l.selected.join(",");
                    self.stage(slot, &v, window, cx);
                }
                _ => return false,
            },
            None => return false,
        }
        cx.notify();
        true
    }

    // ───────────────────────────── the form ─────────────────────────────

    /// Goes `by` fields on.
    pub(crate) fn move_field(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(f), Some(e)) = (self.ws.form.as_mut(), self.editors.as_mut()) else { return };
        f.sel = e.at;
        f.move_sel(by);
        e.at = f.sel;
        e.open = true;
        e.focus(window, cx);
        cx.notify();
    }

    /// Keys while the form is open. True if used; the rest is typed.
    pub fn form_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let (Some(_), Some(ed)) = (&self.ws.form, self.editors.as_mut()) else { return false };
        if ed.leaving {
            match key {
                "q" => self.close_form(window, cx),
                "escape" => {
                    ed.leaving = false;
                    ed.focus(window, cx);
                }
                _ => {}
            }
            return true;
        }
        let at = ed.at;
        if let Some(own) = ed.items[at].own.clone()
            && own.key(self, at, key, window, cx)
        {
            cx.notify();
            return true;
        }
        let (Some(form), Some(ed)) = (&self.ws.form, self.editors.as_mut()) else { return true };
        let kind = form.fields[at].kind;
        let slot = Slot::Form(at);
        match key {
            "ctrl-s" | "ctrl-enter" => self.save_form(window, cx),
            "escape" if ed.open && ed.items[at].line.is_some() && ed.items[at].picker.is_some() => ed.open = false,
            "escape" => self.leave_form(window, cx),
            "tab" => self.move_field(1, window, cx),
            "shift-tab" => self.move_field(-1, window, cx),
            _ if kind == Kind::Bool && ed.items[at].own.is_none() => {
                let on = form.fields[at].value() == Some("yes");
                match key {
                    "space" | "left" | "right" => self.stage(slot, if on { "no" } else { "yes" }, window, cx),
                    "y" => self.stage(slot, "yes", window, cx),
                    "n" => self.stage(slot, "no", window, cx),
                    "enter" => self.move_field(1, window, cx),
                    _ => {}
                }
            }
            _ if form.fields[at].segmented() => {
                let f = &form.fields[at];
                let n = f.opts.len();
                let i = f.opts.iter().position(|o| Some(o.key.as_str()) == f.value());
                let to = match key {
                    "left" => Some(i.map_or(n - 1, |i| (i + n - 1) % n)),
                    "right" | "space" => Some(i.map_or(0, |i| (i + 1) % n)),
                    _ => key.parse::<usize>().ok().filter(|k| (1..=n).contains(k)).map(|k| k - 1),
                };
                match (key, to.map(|i| f.opts[i].key.clone())) {
                    (_, Some(v)) => self.stage(slot, &v, window, cx),
                    ("backspace" | "delete", _) if !f.required => self.stage(slot, "", window, cx),
                    ("enter", _) => self.move_field(1, window, cx),
                    _ => {}
                }
            }
            _ if self.picker_key(slot, key, window, cx) => {}
            "enter" if kind != Kind::Long => self.move_field(1, window, cx),
            _ => return false,
        }
        true
    }

    fn save_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ws.save() {
            self.editors = None;
            self.focus.focus(window, cx);
        }
        cx.notify();
    }

    fn leave_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ws.form.as_ref().is_some_and(typed) {
            if let Some(e) = self.editors.as_mut() {
                e.leaving = true;
            }
        } else {
            self.close_form(window, cx);
        }
        cx.notify();
    }

    fn close_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ws.discard();
        self.editors = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// The open form, or nothing.
    pub fn form_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (form, ed) = (self.ws.form.as_ref()?, self.editors.as_ref()?);
        let changes = form.fields.iter().filter(|f| f.touched && f.changed()).count();
        let ui = self.ui();
        let across = if narrow() { 2 } else { 3 };
        let body = match ui.form_body(self, cx) {
            Some(own) => vec![own],
            None => rows(form.fields.iter().enumerate().filter(|(i, _)| form.shown(*i)), across)
                .into_iter()
                .map(|r| {
                    let fields = r.into_iter().map(|(i, u)| {
                        // A field of two columns is as wide as two and the gap between them.
                        div().w(relative(u as f32 / across as f32)).min_w_0().child(self.field(form, ed, i, cx))
                    });
                    div().flex().gap_3().children(fields).into_any_element()
                })
                .collect(),
        };
        let foot = if ed.leaving {
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap_3()
                .p_2()
                .rounded(px(4.))
                .border_1()
                .border_color(fade(warn(), 0.6))
                .child(icon("warning", 16., warn()))
                .child(div().flex_1().child(match changes {
                    1 => "Discard 1 change? This can't be undone.".to_string(),
                    n => format!("Discard {n} changes? This can't be undone."),
                }))
                .child(
                    button("discard", "Discard", "q", Btn::Danger)
                        .on_click(cx.listener(|s, _, window, cx| s.close_form(window, cx))),
                )
                .child(button("keep", "Keep editing", "Esc", Btn::Main).on_click(cx.listener(|s, _, window, cx| {
                    if let Some(e) = s.editors.as_mut() {
                        e.leaving = false;
                        e.focus(window, cx);
                    }
                    cx.notify();
                })))
        } else {
            let can = form.can_save() && !form.no_change;
            let save = button("save", form.save_label, "Ctrl+S", if can { Btn::Main } else { Btn::Off });
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap_3()
                .pt_2()
                .border_t_1()
                .border_color(line())
                .child(
                    div().flex_1().min_w_0().flex().flex_wrap().gap_x_3().text_size(px(12.)).children(
                        form.problems
                            .iter()
                            .map(|p| {
                                div()
                                    .text_color(error())
                                    .child(format!("• {}", full_problem(form, p.field, &p.message)))
                            })
                            .chain(
                                form.warnings
                                    .iter()
                                    .map(|w| div().text_color(warn()).child(format!("• {}", sentence(w)))),
                            ),
                    ),
                )
                .child(
                    button("cancel", "Cancel", "Esc", Btn::Plain)
                        .on_click(cx.listener(|s, _, window, cx| s.leave_form(window, cx))),
                )
                .child(if can { save.on_click(cx.listener(|s, _, window, cx| s.save_form(window, cx))) } else { save })
        };
        Some(
            div()
                .flex_none()
                .map(|d| match ui.form_share(self) {
                    Some(share) => d.h(relative(share)),
                    None => d.max_h(relative(0.66)),
                })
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
                        .flex_none()
                        .items_center()
                        .gap_2()
                        .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(form.title.clone()))
                        .when(changes > 0 && !form.is_new, |d| {
                            let s = if changes == 1 { "" } else { "s" };
                            d.child(badge(format!("{changes} unsaved change{s}"), Tone::Warn))
                        }),
                )
                .child(
                    div()
                        .id("fields")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&ed.scroll)
                        .flex()
                        .flex_col()
                        .gap_2()
                        .children(body),
                )
                .child(foot)
                .into_any_element(),
        )
    }

    /// Field `i` of the open form with its label and what is wrong with it, for a module that
    /// arranges its form itself ([`ModuleUi::form_body`]).
    pub fn form_field(&self, i: usize, cx: &mut Context<Self>) -> Div {
        match (&self.ws.form, &self.editors) {
            (Some(form), Some(ed)) if form.shown(i) => self.field(form, ed, i, cx),
            _ => div(),
        }
    }

    fn field(&self, form: &Form, ed: &Editors, i: usize, cx: &mut Context<Self>) -> Div {
        let f = &form.fields[i];
        let on = ed.at == i && !ed.leaving;
        let problem = form.field_problems(i).next().map(|m| match m {
            "required" => format!("{} is required", f.label),
            m => sentence(m),
        });
        let edited = !form.is_new && f.changed();
        let look = Look { on, bad: problem.is_some(), edited };
        let own = ed.items.get(i).and_then(|e| e.own.clone());
        let input = match &own {
            Some(o) => o.render(self, i, look, cx),
            None => self.input_box(Slot::Form(i), f, look, cx),
        };
        let problem = problem.filter(|_| !own.is_some_and(|o| o.shows_problems()));
        div()
            .flex()
            .flex_col()
            .children((on && ed.open).then(|| self.popover(Slot::Form(i), cx)).flatten())
            .child(
                div()
                    .flex()
                    .gap_1()
                    .pb_1()
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(f.label)
                    .when(edited, |d| d.child(div().text_color(warn()).child("· edited")))
                    .when(f.read_only, |d| d.child(div().text_color(faint()).child("· can't be changed here"))),
            )
            .child(input)
            .children(problem.map(|m| div().pt_1().text_size(px(12.)).text_color(error()).child(m)))
            // Opening hours as a week, while they are typed.
            .children(f.value().filter(|_| f.kind == Kind::Hours).and_then(week).map(|w| w.pt_1()))
    }

    pub(crate) fn input_box(&self, slot: Slot, f: &Field, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let Some(e) = self.editor(slot) else { return div().into_any_element() };
        let boxed = div()
            .flex()
            .items_center()
            .min_h(px(30.))
            .rounded(px(4.))
            .border_1()
            .border_color(look.border())
            .bg(if look.bad { error_bg() } else { raised() });
        if f.kind == Kind::Bool {
            let yes = f.value() == Some("yes");
            let id = match slot {
                Slot::Form(i) => i,
                Slot::Ask | Slot::Period => usize::MAX,
            };
            return boxed
                .gap_2()
                .px_2()
                .child(switch(("yes-no", id), yes).on_click(cx.listener(move |s, _, window, cx| {
                    if let (Slot::Form(i), Some(e)) = (slot, s.editors.as_mut()) {
                        e.at = i;
                        window.blur(cx);
                    }
                    s.stage(slot, if yes { "no" } else { "yes" }, window, cx);
                })))
                .child(div().text_size(px(12.)).text_color(dim()).child(if yes { "Yes" } else { "No" }))
                .into_any_element();
        }
        if f.read_only {
            return boxed.px_2().text_color(dim()).child(f.display()).into_any_element();
        }
        if let (Slot::Form(i), true) = (slot, f.segmented()) {
            return boxed.p(px(2.)).gap(px(2.)).children(self.segments(i, f, cx)).into_any_element();
        }
        if let Some(a) = &e.area {
            return boxed
                .child(Textarea::new(a).appearance(false).h(px(if look.on { 96. } else { 48. })))
                .into_any_element();
        }
        let Some(l) = &e.line else { return boxed.into_any_element() };
        let input = Input::new(l).appearance(false);
        if let Some(Picker::List(list)) = &e.picker {
            let chosen: Vec<String> =
                if list.multi { list.selected_labels() } else { f.value().map(|_| f.display()).into_iter().collect() };
            let chip = |s: String| {
                div()
                    .flex_none()
                    .max_w_full()
                    .truncate()
                    .px_2()
                    .rounded(px(4.))
                    .bg(selected())
                    .text_size(px(12.))
                    .child(s)
            };
            return boxed
                .flex_wrap()
                .gap_1()
                .p(px(3.))
                .children(chosen.into_iter().map(chip))
                .child(div().flex_1().min_w(px(90.)).h(px(22.)).flex().items_center().child(input))
                .into_any_element();
        }
        let figure = !matches!(f.kind, Kind::Text | Kind::Url | Kind::Email | Kind::Hours);
        boxed.when(figure, |d| d.font_family(MONO)).child(input).into_any_element()
    }

    /// The answers of a [`Field::segmented`] choice, side by side.
    fn segments(&self, i: usize, f: &Field, cx: &mut Context<Self>) -> Vec<AnyElement> {
        f.opts
            .iter()
            .enumerate()
            .map(|(n, o)| {
                let on = f.value() == Some(o.key.as_str());
                let key = o.key.clone();
                div()
                    .id(("segment", i * 3 + n))
                    .flex_1()
                    .h(px(24.))
                    .px_2()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(3.))
                    .cursor_pointer()
                    .text_size(px(12.))
                    .whitespace_nowrap()
                    .map(|d| if on { d.bg(selected()).text_color(accent()) } else { d.text_color(dim()) })
                    .when(!on, |d| d.hover(|s| s.text_color(fg())))
                    .child(o.label.clone())
                    .on_click(cx.listener(move |s, _, window, cx| {
                        if let Some(e) = s.editors.as_mut() {
                            e.at = i;
                            window.blur(cx);
                        }
                        s.stage(Slot::Form(i), &key, window, cx);
                    }))
                    .into_any_element()
            })
            .collect()
    }

    // ───────────────────────────── pickers ─────────────────────────────

    /// The open calendar or list of `slot`, floating above its input (the form is at the
    /// bottom of the window, so there is always room there).
    pub(crate) fn popover(&self, slot: Slot, cx: &mut Context<Self>) -> Option<AnyElement> {
        let e = self.editor(slot)?;
        e.line.as_ref()?;
        let content = match e.picker.as_ref()? {
            Picker::Calendar(c) => self.calendar(slot, c, cx),
            Picker::List(l) => self.list(slot, l, cx),
        };
        Some(
            div()
                .h_0()
                .child(
                    deferred(anchored().anchor(Anchor::BottomLeft).snap_to_window_with_margin(px(8.)).child(
                        div().occlude().rounded(px(4.)).border_1().border_color(faint()).bg(panel()).child(content),
                    ))
                    .with_priority(1),
                )
                .into_any_element(),
        )
    }

    fn calendar(&self, slot: Slot, c: &Calendar, cx: &mut Context<Self>) -> AnyElement {
        let today = self.ws.clock().today();
        let first = c.cursor.first_of_month();
        let back = i64::from(first.weekday().to_monday_zero_offset());
        let day = |n: i64| first.checked_add(idazmahai_core::time::Span::new().days(n)).unwrap_or(first);
        let arrow = |id: &'static str, name: &'static str, months: i64, cx: &mut Context<Self>| {
            div()
                .id(id)
                .p_1()
                .rounded(px(4.))
                .cursor_pointer()
                .hover(|s| s.bg(raised()))
                .child(icon(name, 16., fg()))
                .on_click(cx.listener(move |s, _, window, cx| s.move_day(slot, 0, months, window, cx)))
        };
        let why = self.day_problem(slot, c.cursor);
        let from = if slot == Slot::Period { self.period.as_ref().and_then(Period::first) } else { None };
        let mut grid = div().grid().grid_cols(7).gap(px(2.));
        for w in ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"] {
            grid = grid.child(day_cell(w.into()).text_color(faint()));
        }
        for n in -back..42 - back {
            let d: Date = day(n);
            let there = Calendar { cursor: d, ..c.clone() };
            let blocked = self.day_problem(slot, d).is_some();
            let cell = day_cell(d.day().to_string());
            grid = grid.child(
                cell.id(("day", (n + back) as usize))
                    .when(d == today, |s| s.border_color(faint()))
                    .map(|s| {
                        if blocked {
                            s.text_color(fade(faint(), 0.45)).line_through()
                        } else if d == c.cursor || Some(d) == from {
                            s.bg(accent()).text_color(bg())
                        } else if from.is_some_and(|f| f < d && d < c.cursor) {
                            s.bg(selected())
                        } else if d.month() != c.cursor.month() {
                            s.text_color(faint()).cursor_pointer().hover(|s| s.bg(raised()))
                        } else {
                            s.cursor_pointer().hover(|s| s.bg(raised()))
                        }
                    })
                    .when(!blocked, |s| {
                        s.on_click(cx.listener(move |s, _, window, cx| {
                            if let (Slot::Period, Some(p)) = (slot, s.period.as_mut()) {
                                p.click(d);
                            }
                            s.pick_day(slot, there.clone(), window, cx);
                        }))
                    }),
            );
        }
        div()
            .w(px(252.))
            .p_2()
            .flex()
            .flex_col()
            .gap_2()
            .text_size(px(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(arrow("month-back", "chevron_left", -1, cx))
                    .child(div().font_weight(FontWeight::MEDIUM).child(c.cursor.strftime("%B %Y").to_string()))
                    .child(arrow("month-on", "chevron_right", 1, cx)),
            )
            .child(grid)
            .child(div().pt_1().border_t_1().border_color(line()).map(|d| match why {
                Some(m) => d.text_color(error()).child(sentence(&m)),
                None => d.font_family(MONO).text_color(dim()).child(match c.time {
                    Some(_) => format!("{} {}", c.cursor.strftime("%a"), c.text()),
                    None => format!("{} {}", c.cursor.strftime("%a"), c.cursor),
                }),
            }))
            .into_any_element()
    }

    fn list(&self, slot: Slot, l: &List, cx: &mut Context<Self>) -> AnyElement {
        let rows = l.visible();
        let from = l.cursor.saturating_sub(LIST_ROWS - 1);
        let mut out = div().w(px(300.)).flex().flex_col().text_size(px(12.));
        if rows.is_empty() {
            let text =
                if l.opts.is_empty() && l.can_create { "Type a name to create the first one" } else { "No match" };
            return out.p_3().text_color(faint()).child(text).into_any_element();
        }
        for (i, r) in rows.iter().enumerate().skip(from).take(LIST_ROWS) {
            let (label, mark) = match r {
                Row::Opt(o) => {
                    let o = &l.opts[*o];
                    let mark = match (l.multi, l.selected.contains(&o.key)) {
                        (true, true) => Some(icon("check_box", 15., accent())),
                        (true, false) => Some(icon("check_box_outline_blank", 15., faint())),
                        _ => None,
                    };
                    (o.label.clone(), mark)
                }
                Row::Create(s) => (format!("Create \"{s}\""), Some(icon("add", 15., accent()))),
            };
            let row = r.clone();
            out = out.child(
                div()
                    .id(("option", i))
                    .flex()
                    .items_center()
                    .gap_2()
                    .h(px(28.))
                    .px_2()
                    .cursor_pointer()
                    .map(|d| if i == l.cursor { d.bg(selected()) } else { d.hover(|s| s.bg(raised())) })
                    .children(mark)
                    .child(div().min_w_0().truncate().child(label))
                    .on_click(cx.listener(move |s, _, window, cx| s.pick_row(slot, row.clone(), window, cx))),
            );
        }
        if rows.len() > LIST_ROWS {
            out = out.child(div().px_2().py_1().text_color(faint()).child(format!("{} in all", rows.len())));
        }
        out.into_any_element()
    }

    // ───────────────────────────── one question ─────────────────────────────

    /// Keys while a question is open. True if used; the rest is typed.
    pub fn asking_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(a) = self.asking.as_ref() else { return false };
        let list = a.editor.is_list();
        match key {
            "escape" => {
                self.asking = None;
                self.focus.focus(window, cx);
            }
            "enter" if !list => self.submit_answer(window, cx),
            "ctrl-s" | "ctrl-enter" => self.submit_answer(window, cx),
            _ => return self.picker_key(Slot::Ask, key, window, cx),
        }
        cx.notify();
        true
    }

    fn submit_answer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(a) = &self.asking else { return };
        if a.problem.is_some() {
            return;
        }
        let (tag, item, text) = (a.ask.tag, a.item, a.text.clone());
        let next = self.ws.answer(tag, item, &text);
        // Refused: say why under the input, and let it be corrected.
        if let (idazmahai_engine::workspace::Next::Done, Some((m, true, _))) = (&next, &self.ws.toast) {
            let m = m.clone();
            if let Some(a) = self.asking.as_mut() {
                a.problem = Some(m);
            }
            cx.notify();
            return;
        }
        self.follow(next, window, cx);
    }

    /// The open question, under the table.
    pub fn asking_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let a = self.asking.as_ref()?;
        let mut f = Field::new("", a.ask.kind).opts(a.ask.opts.clone());
        if !a.text.is_empty() {
            f = f.prefill(a.text.clone());
        }
        let look = Look { on: true, bad: a.problem.is_some(), edited: false };
        let ok = a.problem.is_none();
        let label = if a.ask.button.is_empty() { "OK" } else { a.ask.button };
        let go = button("answer", label, "↵", if ok { Btn::Main } else { Btn::Off });
        let about = self.ws.selected().filter(|i| Some(i.id) == a.item).map(|i| i.title.clone());
        Some(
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
                // Above the question, which has to stay readable.
                .child(
                    div().children(a.open.then(|| self.popover(Slot::Ask, cx)).flatten()).child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(px(15.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .flex_none()
                                    .child(sentence(&a.ask.label)),
                            )
                            .children(about.map(|t| div().text_color(dim()).min_w_0().truncate().child(t))),
                    ),
                )
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap_2()
                        .child(
                            div()
                                .w(px(320.))
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(self.input_box(Slot::Ask, &f, look, cx))
                                .children(
                                    match &a.problem {
                                        Some(m) => Some((sentence(m), error())),
                                        None => Some((sentence(a.ask.hint), dim())).filter(|h| !h.0.is_empty()),
                                    }
                                    .map(|(m, color)| div().text_size(px(12.)).text_color(color).child(m)),
                                ),
                        )
                        .child(if ok {
                            go.on_click(cx.listener(|s, _, window, cx| s.submit_answer(window, cx)))
                        } else {
                            go
                        })
                        .child(button("no-answer", "Cancel", "Esc", Btn::Plain).on_click(cx.listener(
                            |s, _, window, cx| {
                                s.asking = None;
                                s.focus.focus(window, cx);
                                cx.notify();
                            },
                        ))),
                )
                .into_any_element(),
        )
    }
}

/// How an input's box is drawn.
#[derive(Clone, Copy)]
pub struct Look {
    /// It is the current field.
    pub on: bool,
    /// Something is wrong with its value.
    pub bad: bool,
    /// It differs from the saved value.
    pub edited: bool,
}

impl Look {
    /// The colour of its border.
    pub fn border(self) -> gpui_kit::Rgba {
        match self {
            Look { bad: true, .. } => error(),
            Look { on: true, .. } => accent(),
            Look { edited: true, .. } => fade(warn(), 0.6),
            _ => line(),
        }
    }
}

fn day_cell(text: String) -> Div {
    div()
        .flex()
        .items_center()
        .justify_center()
        .h(px(26.))
        .rounded(px(4.))
        .border_1()
        .border_color(fade(line(), 0.))
        .font_family(MONO)
        .child(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_fill_rows_of_three() {
        let f = |k| Field::new("x", k);
        let v = [f(Kind::Text), f(Kind::Long), f(Kind::Date), f(Kind::Date), f(Kind::Text), f(Kind::Int)];
        assert_eq!(
            rows(v.iter().enumerate(), 3),
            [vec![(0, 3)], vec![(1, 3)], vec![(2, 1), (3, 2)], vec![(4, 2), (5, 1)]]
        );
        let v = [f(Kind::Text).thirds(1), f(Kind::Text), f(Kind::Text).thirds(3), f(Kind::Date)];
        assert_eq!(rows(v.iter().enumerate(), 3), [vec![(0, 1), (1, 2)], vec![(2, 3)], vec![(3, 3)]]);
    }
}
