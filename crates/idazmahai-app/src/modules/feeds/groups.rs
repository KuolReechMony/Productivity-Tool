//! A table with a heading above each group of rows: the days of the Calendar, and the lists of
//! Following. Both start with the column they are grouped by.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, FontWeight, ScrollStrategy, UniformListScrollHandle, div, px, uniform_list};

use crate::shell::Shell;
use crate::theme::*;

/// A line of the table.
#[derive(Debug, Clone, PartialEq)]
pub enum Line {
    /// The name of the group under it.
    Heading(String),
    /// Row `i`.
    Row(usize),
}

/// How far the table is scrolled, and the row that was last brought into view.
#[derive(Default)]
pub struct Scroll {
    handle: UniformListScrollHandle,
    shown: RefCell<Option<(&'static str, usize)>>,
}

/// The lines of the current table; `None` if it isn't in the order of its groups.
pub fn lines(shell: &Shell) -> Option<Vec<Line>> {
    if shell.ws.rows.is_empty() || shell.ws.sort.is_some_and(|(col, _)| col != 0) {
        return None;
    }
    let mut out = vec![];
    let mut last = None;
    for (i, r) in shell.ws.rows.iter().enumerate() {
        let group = r.cells.first()?.text.as_str();
        if last != Some(group) {
            out.push(Line::Heading(heading(shell, group)));
            last = Some(group);
        }
        out.push(Line::Row(i));
    }
    Some(out)
}

/// `Today` and `Tomorrow` with their dates, anything else as it is.
fn heading(shell: &Shell, group: &str) -> String {
    let today = shell.ws.clock().today();
    let day = match group {
        "Today" => Some(today),
        "Tomorrow" => today.tomorrow().ok(),
        _ => None,
    };
    day.map_or_else(|| group.to_string(), |d| format!("{group} · {}", d.strftime("%a %-d %b")))
}

/// The table with its headings; `None` for the usual one.
pub fn table(shell: &Shell, scroll: &Scroll, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let lines = Rc::new(lines(shell)?);
    let now = (shell.view_name(), shell.ws.cursor);
    if scroll.shown.replace(Some(now)) != Some(now) {
        // The first row brings the heading above it along.
        let at = lines.iter().position(|l| *l == Line::Row(now.1)).filter(|_| now.1 > 0).unwrap_or_default();
        scroll.handle.scroll_to_item(at, ScrollStrategy::Nearest);
    }
    let count = lines.len();
    let draw = cx.processor(move |shell: &mut Shell, range: std::ops::Range<usize>, _, cx| {
        let mut out = vec![];
        for l in &lines[range] {
            match l {
                Line::Row(i) => out.extend(shell.rows_in(*i..*i + 1, cx)),
                Line::Heading(h) => out.push(
                    div()
                        .flex()
                        .items_center()
                        .w_full()
                        .h(row_height())
                        .px(px(10.))
                        .bg(bar())
                        .border_b_1()
                        .border_color(line())
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(dim())
                        .child(h.clone())
                        .into_any_element(),
                ),
            }
        }
        out
    });
    Some(
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(shell.table_head(cx))
            .child(uniform_list("groups", count, draw).track_scroll(&scroll.handle).flex_1())
            .into_any_element(),
    )
}
