//! A module's Settings tab: which columns its tables show, then its options (default tab,
//! default sort and the module's own, see [`idazmahai_engine::options`]), then what the module
//! adds with [`crate::modules::ModuleUi::settings`]. With several tables, each is a section that
//! folds.

use std::ops::Range;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, FontWeight, Stateful, Window, div, px};
use idazmahai_engine::options::{Allowed, Choice};
use idazmahai_engine::screen::{Col, Show, Tone};

use crate::modules::Setting;
use crate::shell::Shell;
use crate::table::header;
use crate::theme::*;
use crate::widgets::*;

/// One kind of table of the module.
struct Table {
    /// The view its columns are taken from (views with the same rows share them).
    view: usize,
    /// What the rows are (`Tasks`).
    name: &'static str,
    /// The columns, each with its place in the view's columns and whether it is shown.
    cols: Vec<(usize, Col, bool)>,
    /// Its columns are listed.
    open: bool,
}

impl Table {
    fn shown(&self) -> Vec<Col> {
        self.cols.iter().filter(|c| c.2).map(|c| c.1).collect()
    }
}

/// What the cursor can be on.
enum Line {
    /// The name of table `t`, when there are several.
    Table(usize),
    /// Column `c` of table `t`.
    Column(usize, usize),
    /// An option.
    Choice(Choice),
    /// Row `i` of what the module adds.
    Own(usize, Setting),
}

impl Shell {
    fn setting_tables(&self) -> Vec<Table> {
        let ws = &self.ws;
        let mut out: Vec<Table> = vec![];
        for (view, v) in ws.module().views.iter().enumerate() {
            let name = v.rows_name();
            // Stats and other lists that aren't tables have nothing to choose.
            if v.side_list() || v.paged() || out.iter().any(|t| t.name == name) {
                continue;
            }
            let key = ws.table_name(view);
            let cols = v.columns().into_iter().enumerate().filter(|(_, c)| !c.name.is_empty());
            let cols: Vec<_> = cols.map(|(i, c)| (i, c, ws.columns.shown(&key, &c))).collect();
            if cols.is_empty() {
                continue;
            }
            // The first one starts open, the others folded.
            let open = out.is_empty() != self.settings_folds.contains(&key);
            out.push(Table { view, name, cols, open });
        }
        if let [only] = &mut out[..] {
            only.open = true;
        }
        out
    }

    /// Everything the cursor can be on, from top to bottom: options under a heading come before
    /// the ones at the bottom.
    fn setting_lines(&self, tables: &[Table]) -> Vec<Line> {
        let mut out = vec![];
        for (t, table) in tables.iter().enumerate() {
            if tables.len() > 1 {
                out.push(Line::Table(t));
            }
            if table.open {
                out.extend((0..table.cols.len()).map(|c| Line::Column(t, c)));
            }
        }
        let (loose, grouped): (Vec<_>, Vec<_>) = self.ws.choices().into_iter().partition(|c| c.group.is_empty());
        out.extend(grouped.into_iter().chain(loose).map(Line::Choice));
        out.extend(self.ui().settings(self).into_iter().enumerate().map(|(i, s)| Line::Own(i, s)));
        out
    }

    /// Keys of the Settings tab. True if used.
    pub fn settings_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let tables = self.setting_tables();
        let lines = self.setting_lines(&tables);
        let at = self.settings_row.min(lines.len().saturating_sub(1));
        match key {
            "j" | "down" => self.settings_row = (at + 1).min(lines.len().saturating_sub(1)),
            "k" | "up" => self.settings_row = at.saturating_sub(1),
            "home" => self.settings_row = 0,
            "G" | "end" => self.settings_row = lines.len().saturating_sub(1),
            "enter" if tables.len() > 1 && matches!(lines.get(at), Some(Line::Column(..))) => {
                if let Some(Line::Column(t, _)) = lines.get(at) {
                    // Folding hides the row, so the cursor goes to the table's name.
                    self.fold(tables[*t].view);
                    self.settings_row =
                        lines.iter().position(|l| matches!(l, Line::Table(x) if x == t)).unwrap_or_default();
                }
            }
            "space" | "enter" => self.press_line(at, window, cx),
            _ => return false,
        }
        self.show_line();
        cx.notify();
        true
    }

    /// Scrolls to the part of the settings that has the cursor.
    fn show_line(&self) {
        let tables = self.setting_tables();
        let lines = self.setting_lines(&tables);
        // What scrolls is one element per table name and list of columns, or per column if there
        // is one table; then a heading and a list for each group.
        let several = tables.len() > 1;
        let block = match lines.get(self.settings_row) {
            Some(Line::Table(t)) => (0..*t).map(|i| 1 + usize::from(tables[i].open)).sum(),
            Some(Line::Column(t, _)) if several => 1 + (0..*t).map(|i| 1 + usize::from(tables[i].open)).sum::<usize>(),
            Some(Line::Column(_, c)) => {
                if *c == 0 {
                    0
                } else {
                    1 + c
                }
            }
            Some(Line::Choice(c)) if !c.group.is_empty() => usize::MAX,
            _ => return,
        };
        self.settings_scroll.scroll_to_item(block.min(self.settings_scroll.children_count().saturating_sub(1)));
    }

    fn fold(&mut self, view: usize) {
        let key = self.ws.table_name(view);
        if !self.settings_folds.remove(&key) {
            self.settings_folds.insert(key);
        }
    }

    /// Switches, folds or asks, whatever line `i` is for.
    fn press_line(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let tables = self.setting_tables();
        let Some(line) = self.setting_lines(&tables).into_iter().nth(i) else { return };
        self.settings_row = i;
        match line {
            Line::Table(t) => self.fold(tables[t].view),
            Line::Column(t, c) => {
                let (index, _, shown) = tables[t].cols[c];
                self.ws.show_column(tables[t].view, index, !shown);
            }
            Line::Choice(c) => {
                let next = self.ws.change_choice(c.key);
                self.follow(next, window, cx);
            }
            Line::Own(i, _) => self.ui().press_setting(self, i, window, cx),
        }
        cx.notify();
    }

    /// The settings, with the resulting header above each table's columns.
    pub fn column_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let tables = self.setting_tables();
        let lines = self.setting_lines(&tables);
        let mut list = div()
            .id("columns")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.settings_scroll)
            .flex()
            .flex_col();
        let first_of = |t: usize| lines.iter().position(|l| matches!(l, Line::Column(x, _) if *x == t));
        if let [only] = &tables[..] {
            list = list.child(
                div()
                    .flex_none()
                    .px_4()
                    .py_3()
                    .border_b_1()
                    .border_color(line())
                    .child(div().border_1().border_color(line()).rounded(px(4.)).child(header(&only.shown()))),
            );
            list = list.children((0..only.cols.len()).map(|i| {
                let (_, col, shown) = only.cols[i];
                self.setting_row(i, col.name, col.about, cx).child(self.column_state(i, &col, shown, cx))
            }));
        } else {
            for (t, table) in tables.iter().enumerate() {
                let at = lines.iter().position(|l| matches!(l, Line::Table(x) if *x == t)).unwrap_or_default();
                list = list.child(self.table_line(at, table, cx));
                if let (true, Some(first)) = (table.open, first_of(t)) {
                    let cells = table.cols.iter().enumerate().map(|(i, (_, col, shown))| {
                        let row = first + i;
                        self.setting_row(row, col.name, "", cx)
                            .when(!shown, |d| d.text_color(dim()))
                            .child(self.column_state(row, col, *shown, cx))
                    });
                    list = list.child(halves(cells.collect()));
                }
            }
        }
        // Options with a heading of their own.
        let choices: Vec<(usize, &Choice)> = lines
            .iter()
            .enumerate()
            .filter_map(|(i, l)| if let Line::Choice(c) = l { Some((i, c)) } else { None })
            .collect();
        for r in groups(&choices) {
            let part = &choices[r];
            list = list
                .child(
                    div()
                        .flex_none()
                        .px_4()
                        .py_1()
                        .bg(bar())
                        .border_b_1()
                        .border_color(line())
                        .child(heading(part[0].1.group)),
                )
                .child(halves(
                    part.iter()
                        .map(|(i, c)| self.setting_row(*i, c.name, "", cx).child(self.choice_state(*i, c, cx)))
                        .collect(),
                ));
        }
        let loose = lines.iter().enumerate().filter_map(|(i, l)| match l {
            Line::Choice(c) if c.group.is_empty() => Some((i, c.name, self.choice_state(i, c, cx))),
            Line::Own(_, s) => Some((i, s.name, self.value_box(i, s.value.clone(), cx).into_any_element())),
            _ => None,
        });
        let loose = loose.map(|(i, name, state)| {
            div()
                .w(gpui_kit::relative(0.5))
                .px_2()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .text_size(px(12.))
                .text_color(if i == self.settings_row { fg() } else { dim() })
                .child(name)
                .child(state)
        });
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(list)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .flex_wrap()
                    .gap_y_2()
                    .px_2()
                    .py_3()
                    .bg(bar())
                    .border_t_1()
                    .border_color(line())
                    .children(loose),
            )
            .into_any_element()
    }

    /// The name of a table, how many of its columns are shown, and its header.
    fn table_line(&self, i: usize, t: &Table, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id(("table-line", i))
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .px_4()
            .py_1()
            .bg(if i == self.settings_row { selected() } else { bar() })
            .border_b_1()
            .border_color(line())
            .cursor_pointer()
            .on_click(cx.listener(move |s, _, window, cx| s.press_line(i, window, cx)))
            .child(icon(if t.open { "expand_more" } else { "chevron_right" }, 16., dim()))
            .child(
                div()
                    .w(px(180.))
                    .flex_none()
                    .flex()
                    .items_baseline()
                    .gap_2()
                    .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(t.name))
                    .child(div().font_family(MONO).text_size(px(12.)).text_color(dim()).child(format!(
                        "{} / {}",
                        t.shown().len(),
                        t.cols.len()
                    ))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .border_1()
                    .border_color(line())
                    .rounded(px(4.))
                    .child(header(&t.shown())),
            )
    }

    /// A line with a name and, if there is room, what it is about. Add its state.
    fn setting_row(&self, i: usize, name: &'static str, about: &'static str, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id(("setting", i))
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap_4()
            .h(ROW)
            .px_4()
            .border_b_1()
            .border_color(line())
            .when(i == self.settings_row, |d| d.bg(selected()))
            .on_click(cx.listener(move |s, _, _, cx| {
                s.settings_row = i;
                cx.notify();
            }))
            .child(div().w(px(140.)).flex_none().font_weight(FontWeight::MEDIUM).child(name))
            .when(!about.is_empty(), |d| {
                d.child(div().flex_1().min_w_0().truncate().text_size(px(12.)).text_color(dim()).child(about))
            })
    }

    fn column_state(&self, i: usize, col: &Col, shown: bool, cx: &mut Context<Self>) -> AnyElement {
        if col.show != Show::Always {
            return self.setting_switch(i, shown, cx);
        }
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .text_size(px(12.))
            .text_color(dim())
            .child(icon("lock", 13., dim()))
            .child("Always shown")
            .into_any_element()
    }

    fn setting_switch(&self, i: usize, on: bool, cx: &mut Context<Self>) -> AnyElement {
        switch(("switch", i), on)
            .on_click(cx.listener(move |s, _, window, cx| {
                cx.stop_propagation();
                s.press_line(i, window, cx);
            }))
            .into_any_element()
    }

    fn choice_state(&self, i: usize, c: &Choice, cx: &mut Context<Self>) -> AnyElement {
        let v = self.ws.choice_value(c);
        if matches!(c.allowed, Allowed::Switch(_)) {
            return self.setting_switch(i, v == "yes", cx);
        }
        self.value_box(i, shown_value(c, v), cx).into_any_element()
    }

    /// A value that opens a question when pressed.
    fn value_box(&self, i: usize, value: String, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id(("value", i))
            .w(px(190.))
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .gap_1()
            .h(px(28.))
            .px_2()
            .rounded(px(4.))
            .bg(raised())
            .border_1()
            .border_color(if i == self.settings_row { accent() } else { line() })
            .text_color(fg())
            .cursor_pointer()
            .child(div().min_w_0().truncate().when(is_figure(&value), |d| d.font_family(MONO)).child(value))
            .child(icon("expand_more", 16., dim()))
            .on_click(cx.listener(move |s, _, window, cx| s.press_line(i, window, cx)))
    }

    /// The left of the status bar in the Settings tab.
    pub fn settings_status(&self) -> String {
        let tables = self.setting_tables();
        let (all, shown) =
            tables.iter().fold((0, 0), |(a, s), t| (a + t.cols.len(), s + t.cols.iter().filter(|c| c.2).count()));
        match tables.len() {
            0 => "no columns to choose".into(),
            1 => format!("{shown} of {all} columns shown"),
            n => format!("{n} tables · {shown} of {all} columns shown"),
        }
    }

    /// The right panel of the Settings tab: what the selected line means.
    pub fn column_about(&self) -> AnyElement {
        let tables = self.setting_tables();
        let Some(at) = self.setting_lines(&tables).into_iter().nth(self.settings_row) else {
            return div().into_any_element();
        };
        let several = tables.len() > 1;
        let (title, state, t, about, more) = match at {
            Line::Table(t) => {
                let t = &tables[t];
                let state = format!("{} of {} shown", t.shown().len(), t.cols.len());
                (t.name.to_string(), state, Tone::Dim, "", "Which columns this table shows.".to_string())
            }
            Line::Column(t, c) => {
                let (t, (_, col, shown)) = (&tables[t], &tables[t].cols[c]);
                let (state, tone) = match (col.show, shown) {
                    (Show::Always, _) => ("Always shown", Tone::Dim),
                    (_, true) => ("Shown", Tone::Ok),
                    (_, false) => ("Hidden", Tone::Dim),
                };
                let title = if several { format!("{} · {}", t.name, col.name) } else { col.name.to_string() };
                let more = match col.show {
                    Show::Always => format!("This column of {} can't be hidden.", t.name),
                    _ => format!(
                        "A column of {}. Hiding it only changes the table: its value stays in the details.",
                        t.name
                    ),
                };
                (title, state.to_string(), tone, col.about, more)
            }
            Line::Choice(c) => {
                let v = self.ws.choice_value(&c);
                let (state, tone) = match (&c.allowed, v.as_str()) {
                    (Allowed::Switch(_), "yes") => ("On".into(), Tone::Ok),
                    (Allowed::Switch(_), _) => ("Off".into(), Tone::Dim),
                    _ => (shown_value(&c, v), Tone::Dim),
                };
                (c.name.to_string(), state, tone, c.about, String::new())
            }
            Line::Own(_, s) => (s.name.to_string(), s.value, Tone::Dim, s.about, String::new()),
        };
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
                    .h(px(51.))
                    .px_4()
                    .bg(bar())
                    .border_b_1()
                    .border_color(line())
                    .child(div().min_w_0().truncate().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(title))
                    .child(badge(state, t)),
            )
            .child(
                div()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .when(!about.is_empty(), |d| d.child(about))
                    .when(!more.is_empty(), |d| d.child(div().text_color(dim()).text_size(px(12.)).child(more))),
            )
            .into_any_element()
    }
}

/// An option's value as it is shown.
fn shown_value(c: &Choice, v: String) -> String {
    match &c.allowed {
        Allowed::Number { unit, .. } => format!("{v} {unit}"),
        _ if v.is_empty() => "Not set".into(),
        _ => v,
    }
}

/// Rows in two columns, read down the left one first.
fn halves(mut rows: Vec<Stateful<Div>>) -> Div {
    let right = rows.split_off(rows.len().div_ceil(2));
    let half = || div().w(gpui_kit::relative(0.5)).flex().flex_col();
    div()
        .flex()
        .flex_none()
        .child(half().border_r_1().border_color(line()).children(rows))
        .child(half().children(right))
}

/// The runs of choices under the same heading, without the ones that have none.
fn groups(v: &[(usize, &Choice)]) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = vec![];
    for (i, (_, c)) in v.iter().enumerate().filter(|(_, (_, c))| !c.group.is_empty()) {
        match out.last_mut() {
            Some(r) if v[r.start].1.group == c.group => r.end = i + 1,
            _ => out.push(i..i + 1),
        }
    }
    out
}
