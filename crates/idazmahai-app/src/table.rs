//! The table: the shown columns of the current view, one row per record.

use std::ops::Range;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, FontWeight, Window, div, px, uniform_list};
use idazmahai_engine::action::Action;
use idazmahai_engine::screen::{Cell, Col, Look, Show, Tone, W};

use crate::shell::Shell;
use crate::theme::*;
use crate::widgets::*;

/// The space a column takes, for its header and its cells alike.
fn slot(c: &Col) -> Div {
    let d = div().flex().items_center().px_3().overflow_hidden();
    let d = match c.width {
        // Where there is no room for all, the columns that are always shown stay whole.
        W::Fixed(n) => {
            let shrink = if c.show == Show::Always { 0. } else { 1. };
            d.w(px(f32::from(n) * 7.4 + 24.)).flex_shrink(shrink)
        }
        W::Flex(n) => d.flex_1().min_w(px(f32::from(n) * 7.4)),
    };
    if c.look == Look::Number { d.justify_end() } else { d }
}

fn cell(c: &Col, x: &Cell, archived: bool) -> Div {
    let t = if archived { Tone::Dim } else { x.tone };
    let d = slot(c);
    if x.text.is_empty() {
        return d;
    }
    if c.look == Look::Badge {
        return d.child(badge(x.text.clone(), t));
    }
    let figure = c.look == Look::Number || is_figure(&x.text);
    let text = div()
        .truncate()
        .text_color(tone(t))
        .when(figure, |d| d.font_family(MONO).text_size(px(12.)))
        .child(dates(&x.text));
    match x.share {
        Some(s) => d.child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .line_height(px(15.))
                .when(c.look == Look::Number, |d| d.items_end())
                .child(text)
                .child(meter(s, t)),
        ),
        None => d.gap_2().children(x.picture.as_ref().map(|p| picture(p, 16.))).child(text),
    }
}

/// What the number beside row `i` says: its place, or how far it is from the selected one.
fn row_number(i: usize, cursor: usize) -> Option<String> {
    match Choice::RowNumbers.chosen() {
        0 => None,
        1 if i != cursor => Some(i.abs_diff(cursor).to_string()),
        _ => Some((i + 1).to_string()),
    }
}

fn number(text: String) -> Div {
    div()
        .flex()
        .flex_none()
        .justify_end()
        .w(px(36.))
        .font_family(MONO)
        .text_size(px(12.))
        .text_color(faint())
        .child(text)
}

/// The header for `cols` (used again as the preview in the settings).
pub fn header(cols: &[Col]) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(ROW)
        .bg(bar())
        .border_b_1()
        .border_color(line())
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(dim())
        .children(cols.iter().map(|c| slot(c).child(div().truncate().child(c.name))))
}

impl Shell {
    /// The table of the current view, or what it says when there is nothing in it.
    pub fn table(&self, cx: &mut Context<Self>) -> AnyElement {
        let body = if self.ws.rows.is_empty() {
            self.no_rows(cx)
        } else {
            uniform_list("rows", self.ws.rows.len(), cx.processor(Self::table_rows))
                .track_scroll(&self.table_scroll)
                .flex_1()
                .into_any_element()
        };
        div().flex_1().min_h_0().flex().flex_col().child(self.table_head(cx)).child(body).into_any_element()
    }

    /// The header of the current table. Pressing a column sorts by it.
    pub fn table_head(&self, cx: &mut Context<Self>) -> Div {
        let ws = &self.ws;
        let all = ws.view().columns();
        let shown = ws.shown_columns();
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(ROW)
            .bg(bar())
            .border_b_1()
            .border_color(line())
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(dim())
            .when(Choice::RowNumbers.chosen() > 0, |d| d.child(number(String::new())))
            .children(shown.iter().map(|&i| {
                let sorted = ws.sort.filter(|(c, _)| *c == i).map(|(_, asc)| asc);
                slot(&all[i])
                    .id(("column", i))
                    .gap_1()
                    .cursor_pointer()
                    .child(div().truncate().child(all[i].name))
                    .children(
                        sorted.map(|asc| icon(if asc { "arrow_upward" } else { "arrow_downward" }, 12., accent())),
                    )
                    .on_click(cx.listener(move |s, _, _, cx| {
                        let next = match s.ws.sort {
                            Some((c, true)) if c == i => Some((i, false)),
                            Some((c, false)) if c == i => None,
                            _ => Some((i, true)),
                        };
                        s.ws.set_sort(next);
                        cx.notify();
                    }))
            }))
    }

    fn table_rows(&mut self, range: Range<usize>, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        self.rows_in(range, cx)
    }

    /// Rows `range` of the current table, for a module that puts something between them.
    pub fn rows_in(&self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let all = self.ws.view().columns();
        let shown = self.ws.shown_columns();
        range
            .filter_map(|i| Some((i, self.ws.rows.get(i)?)))
            .map(|(i, r)| {
                let on = i == self.ws.cursor;
                div()
                    .id(("row", i))
                    .flex()
                    .items_center()
                    .w_full()
                    .h(row_height())
                    .border_b_1()
                    .border_color(line())
                    .map(|d| if on { d.bg(selected()) } else { d.hover(|s| s.bg(raised())) })
                    .children(row_number(i, self.ws.cursor).map(number))
                    .children(shown.iter().filter_map(|&c| Some(cell(&all[c], r.cells.get(c)?, r.archived))))
                    .on_click(cx.listener(move |s, e: &gpui_kit::ClickEvent, window, cx| {
                        // A form keeps its record: the table can be read but not moved.
                        if s.ws.form.is_none() {
                            s.select(i, cx);
                            if e.click_count() == 2 {
                                s.run(Action::Open, window, cx);
                            }
                        }
                    }))
                    .into_any_element()
            })
            .collect()
    }
}
