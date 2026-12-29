//! Inputs for a form ([`OwnInput`]) that more than one module uses: a list of [`Rows`] (the
//! ingredients of a recipe, the steps of a list) and a number with a [`Stepper`].

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Entity, ScrollHandle, Subscription, Window, div, px};
use idazmahai_engine::form::Field;

use crate::form::{Look, OwnInput};
use crate::shell::Shell;
use crate::theme::*;
use crate::widgets::*;

/// Keys inside a list of rows, for its hint line.
const ROW_KEYS: &str = "↵ adds · Alt+↑↓ moves · Ctrl+D removes";

/// A column of a list of rows.
#[derive(Clone, Copy)]
pub struct Column {
    /// Shown while it is empty.
    pub hint: &'static str,
    /// Its width; `None` takes what the others leave.
    pub width: Option<f32>,
    /// Numbers and units, in the number font.
    pub figure: bool,
    /// Text that can be long: it wraps instead of scrolling sideways.
    pub wraps: bool,
}

/// How a list of rows is laid out and checked. Its value has one line for each row that has
/// something in it, with a tab between the columns.
pub struct Sheet {
    /// What the columns are.
    pub columns: &'static [Column],
    /// A switch at the end of a row: what is on its button, and its value when it is on.
    pub switch: Option<(&'static str, &'static str)>,
    /// What one row is (`step`).
    pub what: &'static str,
    /// The rows have an order that matters: they are numbered and have a grip to drag them by.
    pub ordered: bool,
    /// The height it grows to before it scrolls.
    pub height: f32,
    /// What is wrong with a row; the flag is true for the last one.
    pub check: fn(&str, bool) -> Option<String>,
    /// Reads a pasted line into columns.
    pub read: fn(&str) -> String,
}

/// The text input of one cell.
enum Text {
    Line(Entity<InputState>),
    Area(Entity<TextareaState>),
}

impl Text {
    fn get(&self, cx: &Context<Shell>) -> String {
        match self {
            Text::Line(l) => l.read(cx).value().to_string(),
            Text::Area(a) => a.read(cx).value().to_string(),
        }
    }
}

/// One row.
struct Line {
    /// Stays the same when the row moves, so its inputs keep their place on the screen.
    id: usize,
    cells: Vec<Text>,
    on: bool,
    _changes: Vec<Subscription>,
}

struct Inner {
    sheet: Sheet,
    field: usize,
    me: Weak<Inner>,
    lines: RefCell<Vec<Line>>,
    /// The row and column with the keys. The column after the last is the switch.
    at: Cell<(usize, usize)>,
    next: Cell<usize>,
    scroll: ScrollHandle,
}

/// A list of rows as the input of one field. There is always at least one row to type in; an
/// empty one is left out of the value.
pub struct Rows(Rc<Inner>);

/// A row on its way to another place.
struct Dragged {
    field: usize,
    row: usize,
}

/// What hangs on the pointer meanwhile.
struct Ghost(String);

impl Render for Ghost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .max_w(px(320.))
            .truncate()
            .rounded(px(4.))
            .border_1()
            .border_color(accent())
            .bg(panel())
            .text_color(fg())
            .text_size(px(12.))
            .child(self.0.clone())
    }
}

impl Rows {
    /// The rows of field `i`, which is `f`.
    pub fn new(sheet: Sheet, f: &Field, i: usize, window: &mut Window, cx: &mut Context<Shell>) -> Self {
        let inner = Rc::new_cyclic(|me| Inner {
            sheet,
            field: i,
            me: me.clone(),
            lines: RefCell::default(),
            at: Cell::default(),
            next: Cell::default(),
            scroll: ScrollHandle::new(),
        });
        for l in f.value().unwrap_or_default().lines().filter(|l| !l.trim().is_empty()) {
            let line = inner.line(l, window, cx);
            inner.lines.borrow_mut().push(line);
        }
        if inner.lines.borrow().is_empty() {
            let line = inner.line("", window, cx);
            inner.lines.borrow_mut().push(line);
        }
        Self(inner)
    }
}

impl Inner {
    /// A new row with these columns.
    fn line(&self, text: &str, window: &mut Window, cx: &mut Context<Shell>) -> Line {
        let id = self.next.get();
        self.next.set(id + 1);
        let mut cols = text.split('\t');
        let mut changes = vec![];
        let cells = self
            .sheet
            .columns
            .iter()
            .enumerate()
            .map(|(c, col)| {
                let v = cols.next().unwrap_or_default().trim().to_string();
                let me = self.me.clone();
                let event = move |s: &mut Shell, e: &InputEvent, window: &mut Window, cx: &mut Context<Shell>| {
                    if let Some(me) = me.upgrade() {
                        me.event(s, id, c, e, window, cx);
                    }
                };
                if col.wraps {
                    let area = cx.new(|cx| {
                        TextareaState::new(window, cx).auto_grow(1, 6).placeholder(col.hint).default_value(v)
                    });
                    changes.push(cx.subscribe_in(&area, window, move |s, _, e, w, cx| event(s, e, w, cx)));
                    Text::Area(area)
                } else {
                    let line = cx.new(|cx| InputState::new(window, cx).placeholder(col.hint).default_value(v));
                    changes.push(cx.subscribe_in(&line, window, move |s, _, e, w, cx| event(s, e, w, cx)));
                    Text::Line(line)
                }
            })
            .collect();
        let on = self.sheet.switch.is_some() && cols.next().is_some_and(|v| !v.trim().is_empty());
        Line { id, cells, on, _changes: changes }
    }

    fn event(
        &self,
        shell: &mut Shell,
        id: usize,
        c: usize,
        e: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) {
        match e {
            InputEvent::Focus => {
                if let Some(r) = self.lines.borrow().iter().position(|l| l.id == id) {
                    self.at.set((r, c));
                }
                shell.reach_field(self.field);
                cx.notify();
            }
            InputEvent::Change => self.changed(shell, window, cx),
            _ => {}
        }
    }

    /// The columns of a row, as one line.
    fn text(&self, l: &Line, cx: &Context<Shell>) -> String {
        let mut cols: Vec<String> = l.cells.iter().map(|c| c.get(cx).replace(['\t', '\n', '\r'], " ")).collect();
        if let Some((_, v)) = self.sheet.switch {
            cols.push(if l.on { v.into() } else { String::new() });
        }
        cols.join("\t")
    }

    fn is_empty(l: &Line, cx: &Context<Shell>) -> bool {
        l.cells.iter().all(|c| c.get(cx).trim().is_empty())
    }

    /// The value: the rows with something in them.
    fn value(&self, cx: &Context<Shell>) -> String {
        let lines = self.lines.borrow();
        let full = lines.iter().filter(|l| !Self::is_empty(l, cx));
        full.map(|l| self.text(l, cx)).collect::<Vec<_>>().join("\n")
    }

    fn changed(&self, shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>) {
        let value = self.value(cx);
        shell.type_field(self.field, &value, window, cx);
    }

    /// Gives the keys to a cell.
    fn go(&self, row: usize, col: usize, window: &mut Window, cx: &mut Context<Shell>) {
        let lines = self.lines.borrow();
        let row = row.min(lines.len() - 1);
        self.at.set((row, col));
        self.scroll.scroll_to_item(row);
        match lines[row].cells.get(col) {
            Some(Text::Line(l)) => l.update(cx, |l, cx| l.focus(window, cx)),
            Some(Text::Area(a)) => a.update(cx, |a, cx| a.focus(window, cx)),
            None => window.blur(cx),
        }
        cx.notify();
    }

    /// Adds rows at `at` and goes to the last of them.
    fn add(&self, shell: &mut Shell, at: usize, rows: &[String], window: &mut Window, cx: &mut Context<Shell>) {
        for (n, r) in rows.iter().enumerate() {
            let line = self.line(r, window, cx);
            self.lines.borrow_mut().insert(at + n, line);
        }
        shell.reach_field(self.field);
        self.changed(shell, window, cx);
        self.go(at + rows.len().max(1) - 1, 0, window, cx);
    }

    fn remove(&self, shell: &mut Shell, row: usize, window: &mut Window, cx: &mut Context<Shell>) {
        if row >= self.lines.borrow().len() {
            return;
        }
        self.lines.borrow_mut().remove(row);
        if self.lines.borrow().is_empty() {
            let line = self.line("", window, cx);
            self.lines.borrow_mut().push(line);
        }
        self.changed(shell, window, cx);
        self.go(row, 0, window, cx);
    }

    fn shift(&self, shell: &mut Shell, from: usize, to: usize, window: &mut Window, cx: &mut Context<Shell>) {
        let n = self.lines.borrow().len();
        if from == to || from >= n || to >= n {
            return;
        }
        let line = self.lines.borrow_mut().remove(from);
        self.lines.borrow_mut().insert(to, line);
        self.changed(shell, window, cx);
        self.go(to, self.at.get().1, window, cx);
    }

    fn flip(&self, shell: &mut Shell, row: usize, window: &mut Window, cx: &mut Context<Shell>) {
        if let Some(l) = self.lines.borrow_mut().get_mut(row) {
            l.on = !l.on;
        }
        self.changed(shell, window, cx);
        self.go(row, self.sheet.columns.len(), window, cx);
    }

    fn paste(&self, shell: &mut Shell, row: usize, window: &mut Window, cx: &mut Context<Shell>) -> bool {
        let text = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
        let rows: Vec<String> = text.lines().filter(|l| !l.trim().is_empty()).map(self.sheet.read).collect();
        if rows.len() < 2 {
            return false;
        }
        let empty = Self::is_empty(&self.lines.borrow()[row], cx);
        if empty {
            self.lines.borrow_mut().remove(row);
        }
        self.add(shell, if empty { row } else { row + 1 }, &rows, window, cx);
        true
    }

    fn row(
        &self,
        r: usize,
        l: &Line,
        last: bool,
        on: bool,
        blank_is_wrong: bool,
        cx: &mut Context<Shell>,
    ) -> AnyElement {
        let me = |f: fn(&Inner, &mut Shell, usize, &mut Window, &mut Context<Shell>)| {
            let me = self.me.clone();
            move |s: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
                if let Some(me) = me.upgrade() {
                    f(&me, s, r, window, cx);
                }
            }
        };
        let empty = Self::is_empty(l, cx);
        let problem = if empty { None } else { (self.sheet.check)(&self.text(l, cx), last) };
        let bad = problem.is_some() || (empty && blank_is_wrong);
        let at = self.at.get();
        let cells = self.sheet.columns.iter().zip(&l.cells).enumerate().map(|(c, (col, text))| {
            div()
                .min_h(px(28.))
                .flex()
                .items_center()
                .rounded(px(4.))
                .border_1()
                .border_color(Look { on: on && at == (r, c), bad, edited: false }.border())
                .bg(if bad { error_bg() } else { raised() })
                .map(|d| match col.width {
                    Some(w) => d.w(px(w)).flex_none(),
                    None => d.flex_1().min_w_0(),
                })
                .when(col.figure, |d| d.font_family(MONO))
                .child(match text {
                    Text::Line(i) => Input::new(i).appearance(false).into_any_element(),
                    Text::Area(a) => Textarea::new(a).appearance(false).into_any_element(),
                })
        });
        let field = self.field;
        let title = l.cells.iter().map(|c| c.get(cx)).collect::<Vec<_>>().join(" ");
        let (flip, remove) = (me(Inner::flip), me(Inner::remove));
        let switch = self.sheet.switch.map(|(name, _)| {
            let current = on && at == (r, self.sheet.columns.len());
            div()
                .id(("switch", l.id))
                .h(px(28.))
                .px_2()
                .flex()
                .flex_none()
                .items_center()
                .rounded(px(4.))
                .border_1()
                .cursor_pointer()
                .text_size(px(12.))
                .border_color(if current { accent() } else { line() })
                .map(|d| if l.on { d.bg(selected()).text_color(accent()) } else { d.bg(raised()).text_color(faint()) })
                .child(name)
                .on_click(cx.listener(move |s, _, window, cx| {
                    s.reach_field(field);
                    flip(s, window, cx);
                }))
        });
        let grip = self.sheet.ordered.then(|| {
            div()
                .id(("grip", l.id))
                .flex()
                .flex_none()
                .items_center()
                .h(px(28.))
                .cursor_grab()
                .child(icon("drag_indicator", 16., faint()))
                .child(
                    div()
                        .w(px(22.))
                        .font_family(MONO)
                        .text_size(px(12.))
                        .text_color(dim())
                        .child(format!("{}.", r + 1)),
                )
                .on_drag(Dragged { field, row: r }, move |_, _, _, cx| cx.new(|_| Ghost(title.clone())))
        });
        let drop = self.me.clone();
        div()
            .id(("row", l.id))
            .flex()
            .flex_col()
            .flex_none()
            .pb(px(4.))
            .drag_over::<Dragged>(move |s, d, _, _| if d.field == field { s.bg(selected()) } else { s })
            .on_drop(cx.listener(move |s, d: &Dragged, window, cx| {
                if let Some(me) = drop.upgrade().filter(|_| d.field == field) {
                    me.shift(s, d.row, r, window, cx);
                }
            }))
            .child(
                div().flex().items_start().gap_1().children(grip).children(cells).children(switch).child(
                    div()
                        .id(("remove", l.id))
                        .h(px(28.))
                        .px(px(5.))
                        .flex()
                        .flex_none()
                        .items_center()
                        .rounded(px(4.))
                        .cursor_pointer()
                        .hover(|s| s.bg(raised()))
                        .child(icon("close", 14., dim()))
                        .on_click(cx.listener(move |s, _, window, cx| {
                            s.reach_field(field);
                            remove(s, window, cx);
                        })),
                ),
            )
            .children(problem.map(|p| div().pt(px(2.)).text_size(px(12.)).text_color(error()).child(sentence(&p))))
            .into_any_element()
    }
}

impl OwnInput for Rows {
    fn render(&self, shell: &Shell, i: usize, look: Look, cx: &mut Context<Shell>) -> AnyElement {
        let me = &self.0;
        let lines = me.lines.borrow();
        let filled: Vec<bool> = lines.iter().map(|l| !Inner::is_empty(l, cx)).collect();
        let last = filled.iter().rposition(|f| *f);
        let n = filled.iter().filter(|f| **f).count();
        let rows: Vec<AnyElement> = lines
            .iter()
            .enumerate()
            .map(|(r, l)| me.row(r, l, Some(r) == last, look.on, look.bad && n == 0, cx))
            .collect();
        // What is wrong with the list as a whole; a row says itself what is wrong with it.
        let own: Vec<String> = lines
            .iter()
            .enumerate()
            .filter(|(r, _)| filled[*r])
            .filter_map(|(r, l)| (me.sheet.check)(&me.text(l, cx), Some(r) == last))
            .collect();
        let whole = shell.ws.form.iter().flat_map(|f| f.field_problems(i)).find(|p| !own.iter().any(|o| o == p));
        let what = me.sheet.what;
        let add = me.me.clone();
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .id(("rows", i))
                    .max_h(px(me.sheet.height))
                    .overflow_y_scroll()
                    .track_scroll(&me.scroll)
                    .flex()
                    .flex_col()
                    .children(rows),
            )
            .children(whole.map(|p| div().text_size(px(12.)).text_color(error()).child(sentence(p))))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(12.))
                    .text_color(faint())
                    .child(button(("add", i), format!("+ Add {what}"), "", Btn::Plain).on_click(cx.listener(
                        move |s, _, window, cx| {
                            if let Some(me) = add.upgrade() {
                                let end = me.lines.borrow().len();
                                me.add(s, end, &[String::new()], window, cx);
                            }
                        },
                    )))
                    .child(div().flex_1().min_w_0().truncate().when(look.on, |d| d.child(ROW_KEYS)))
                    .child(div().flex_none().font_family(MONO).child(match n {
                        1 => format!("1 {what}"),
                        n => format!("{n} {what}s"),
                    })),
            )
            .into_any_element()
    }

    fn focus(&self, window: &mut Window, cx: &mut Context<Shell>) {
        let (r, c) = self.0.at.get();
        self.0.go(r, c, window, cx);
    }

    fn key(&self, shell: &mut Shell, _: usize, key: &str, window: &mut Window, cx: &mut Context<Shell>) -> bool {
        let me = &self.0;
        let (r, c) = me.at.get();
        let columns = me.sheet.columns.len();
        let last = columns - usize::from(me.sheet.switch.is_none());
        let rows = me.lines.borrow().len();
        let empty = Inner::is_empty(&me.lines.borrow()[r], cx);
        let wraps = me.sheet.columns.get(c).is_some_and(|c| c.wraps);
        match key {
            "tab" if c < last => me.go(r, c + 1, window, cx),
            "tab" if r + 1 < rows => me.go(r + 1, 0, window, cx),
            "shift-tab" if c > 0 => me.go(r, c - 1, window, cx),
            "shift-tab" if r > 0 => me.go(r - 1, last, window, cx),
            // A second Enter, on the empty last row, goes on to the next field.
            "enter" if empty && r + 1 == rows => shell.move_field(1, window, cx),
            "enter" => me.add(shell, r + 1, &[String::new()], window, cx),
            "up" if r > 0 && !wraps => me.go(r - 1, c, window, cx),
            "down" if r + 1 < rows && !wraps => me.go(r + 1, c, window, cx),
            "alt-up" if r > 0 => me.shift(shell, r, r - 1, window, cx),
            "alt-down" => me.shift(shell, r, r + 1, window, cx),
            "ctrl-d" => me.remove(shell, r, window, cx),
            "backspace" if empty && rows > 1 && c < columns => {
                me.remove(shell, r, window, cx);
                me.go(r.saturating_sub(1), columns - 1, window, cx);
            }
            "space" if c == columns => me.flip(shell, r, window, cx),
            "ctrl-v" => return me.paste(shell, r, window, cx),
            _ => return false,
        }
        true
    }

    fn shows_problems(&self) -> bool {
        true
    }
}

/// A whole number that `−` and `+`, or the arrow keys, change by a step.
pub struct Stepper {
    line: Entity<InputState>,
    step: i64,
    least: i64,
    most: i64,
    _changes: Subscription,
}

impl Stepper {
    /// The number of field `i`, which is `f`, from `range.0` to `range.1`.
    pub fn new(
        f: &Field,
        i: usize,
        step: i64,
        range: (i64, i64),
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Self {
        let text = f.value().unwrap_or_default().to_string();
        let line = cx.new(|cx| InputState::new(window, cx).default_value(text));
        let changes = cx.subscribe_in(&line, window, move |s: &mut Shell, line, e: &InputEvent, window, cx| match e {
            InputEvent::Focus => {
                s.reach_field(i);
                cx.notify();
            }
            InputEvent::Change => {
                let text = line.read(cx).value().to_string();
                s.type_field(i, &text, window, cx);
            }
            _ => {}
        });
        Self { line, step, least: range.0, most: range.1, _changes: changes }
    }
}

/// The next number up or down from `text`, on a multiple of `step`.
fn stepped(text: &str, step: i64, up: bool, (least, most): (i64, i64)) -> i64 {
    let Ok(n) = text.trim().parse::<i64>() else { return least.max(if up { step } else { 0 }) };
    let to = if up { (n.div_euclid(step) + 1) * step } else { (n - 1).div_euclid(step) * step };
    to.clamp(least, most)
}

impl OwnInput for Stepper {
    fn render(&self, _: &Shell, i: usize, look: Look, cx: &mut Context<Shell>) -> AnyElement {
        let press = |id: &'static str, sign: &'static str, up: bool, cx: &mut Context<Shell>| {
            let (line, step, range) = (self.line.clone(), self.step, (self.least, self.most));
            div()
                .id((id, i))
                .px(px(6.))
                .flex_none()
                .cursor_pointer()
                .text_color(dim())
                .hover(|s| s.text_color(fg()))
                .child(sign)
                .on_click(cx.listener(move |s, _, window, cx| {
                    let to = stepped(&line.read(cx).value(), step, up, range).to_string();
                    line.update(cx, |l, cx| {
                        l.set_value(to.clone(), window, cx);
                        l.focus(window, cx);
                    });
                    s.type_field(i, &to, window, cx);
                }))
        };
        div()
            .flex()
            .items_center()
            .h(px(30.))
            .rounded(px(4.))
            .border_1()
            .border_color(look.border())
            .bg(if look.bad { error_bg() } else { raised() })
            .font_family(MONO)
            .child(press("less", "−", false, cx))
            .child(div().flex_1().min_w_0().child(Input::new(&self.line).appearance(false).px_0()))
            .child(press("more", "+", true, cx))
            .into_any_element()
    }

    fn focus(&self, window: &mut Window, cx: &mut Context<Shell>) {
        self.line.update(cx, |l, cx| l.focus(window, cx));
    }

    fn key(&self, shell: &mut Shell, i: usize, key: &str, window: &mut Window, cx: &mut Context<Shell>) -> bool {
        let up = match key {
            "up" => true,
            "down" => false,
            _ => return false,
        };
        let to = stepped(&self.line.read(cx).value(), self.step, up, (self.least, self.most)).to_string();
        self.line.update(cx, |l, cx| l.set_value(to.clone(), window, cx));
        shell.type_field(i, &to, window, cx);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::stepped;

    #[test]
    fn steps_land_on_multiples() {
        let r = (0, 100);
        assert_eq!(stepped("10", 5, true, r), 15);
        assert_eq!(stepped("12", 5, true, r), 15);
        assert_eq!(stepped("12", 5, false, r), 10);
        assert_eq!(stepped("10", 5, false, r), 5);
        assert_eq!(stepped("0", 5, false, r), 0);
        assert_eq!(stepped("99", 5, true, r), 100);
        assert_eq!(stepped("1", 1, false, (1, 99)), 1);
        assert_eq!(stepped("x", 1, true, (1, 99)), 1);
    }
}
