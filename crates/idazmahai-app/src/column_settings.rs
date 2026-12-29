//! A module's Settings tab: which columns its tables show.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, FontWeight, div, px};
use idazmahai_engine::screen::{Col, Show, Tone};

use crate::shell::Shell;
use crate::table::header;
use crate::theme::*;
use crate::widgets::*;

/// One column that a module's tables can have.
struct Row {
    /// The view it is taken from (views with the same rows share their columns).
    view: usize,
    /// What the rows are (`Tasks`).
    table: &'static str,
    /// Its place in the view's columns.
    index: usize,
    col: Col,
    shown: bool,
}

impl Shell {
    fn column_rows(&self) -> Vec<Row> {
        let ws = &self.ws;
        let mut seen = vec![];
        let mut rows = vec![];
        for (view, v) in ws.module().views.iter().enumerate() {
            let table = v.rows_name();
            // Stats and other lists that aren't tables have nothing to choose.
            if v.side_list() || v.paged() || seen.contains(&table) {
                continue;
            }
            seen.push(table);
            let name = ws.table_name(view);
            rows.extend(v.columns().into_iter().enumerate().filter(|(_, c)| !c.name.is_empty()).map(|(index, col)| {
                Row { view, table, index, col, shown: ws.columns.shown(&name, &col) }
            }));
        }
        rows
    }

    /// Keys of the Settings tab.
    pub fn settings_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let n = self.column_rows().len();
        match key {
            "j" | "down" => self.settings_row = (self.settings_row + 1).min(n.saturating_sub(1)),
            "k" | "up" => self.settings_row = self.settings_row.saturating_sub(1),
            "space" | "enter" => self.switch_column(self.settings_row),
            _ => return false,
        }
        cx.notify();
        true
    }

    fn switch_column(&mut self, i: usize) {
        if let Some(r) = self.column_rows().get(i) {
            self.ws.show_column(r.view, r.index, !r.shown);
        }
    }

    /// The columns to choose from, with the resulting header above each group.
    pub fn column_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let rows = self.column_rows();
        let mut out = div().id("columns").flex_1().min_h_0().overflow_y_scroll().flex().flex_col();
        let mut last = "";
        for (i, r) in rows.iter().enumerate() {
            if r.table != last {
                last = r.table;
                let cols: Vec<Col> = rows.iter().filter(|x| x.table == last && x.shown).map(|x| x.col).collect();
                out = out
                    .child(
                        div()
                            .flex_none()
                            .px_4()
                            .pt_4()
                            .pb_2()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(last),
                    )
                    .child(div().flex_none().mx_4().mb_2().border_1().border_color(line()).child(header(&cols)));
            }
            let locked = r.col.show == Show::Always;
            out = out.child(
                div()
                    .id(("column-row", i))
                    .flex()
                    .flex_none()
                    .items_center()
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
                    .child(div().w(px(140.)).flex_none().font_weight(FontWeight::MEDIUM).child(r.col.name))
                    .child(div().flex_1().min_w_0().truncate().text_size(px(12.)).text_color(dim()).child(r.col.about))
                    .child(if locked {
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
                    } else {
                        switch(("switch", i), r.shown)
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.settings_row = i;
                                s.switch_column(i);
                                cx.notify();
                            }))
                            .into_any_element()
                    }),
            );
        }
        if rows.is_empty() {
            return empty("This module has no columns to choose");
        }
        out.into_any_element()
    }

    /// The right panel of the Settings tab: the selected column.
    pub fn column_about(&self) -> AnyElement {
        let rows = self.column_rows();
        let Some(r) = rows.get(self.settings_row) else { return div().into_any_element() };
        let (state, t) = match (r.col.show, r.shown) {
            (Show::Always, _) => ("Always shown", Tone::Dim),
            (_, true) => ("Shown", Tone::Ok),
            (_, false) => ("Hidden", Tone::Dim),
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
                    .h(px(51.))
                    .px_4()
                    .bg(bar())
                    .border_b_1()
                    .border_color(line())
                    .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(r.col.name))
                    .child(badge(state, t)),
            )
            .child(
                div()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .when(!r.col.about.is_empty(), |d| d.child(r.col.about))
                    .child(div().text_color(dim()).text_size(px(12.)).child(format!(
                        "A column of {}. Hiding it only changes the table: its value stays in the details.",
                        r.table
                    ))),
            )
            .into_any_element()
    }
}
