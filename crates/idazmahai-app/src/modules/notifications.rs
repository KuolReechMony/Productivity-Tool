//! Notifications: the list under headings by how soon things are due.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, FontWeight, Window, div, px};
use idazmahai_core::settings::Module;
use idazmahai_engine::action::Action;
use idazmahai_engine::modules::notifications::{MODULES, listed, look_ahead};
use idazmahai_engine::screen::Tone;

use super::ModuleUi;
use crate::keys::key;
use crate::shell::Shell;
use crate::theme::*;

/// Notifications, on top of the shared layout.
#[derive(Default)]
pub struct Ui {
    scroll: gpui_kit::ScrollHandle,
    /// The row last scrolled to.
    at: std::cell::Cell<usize>,
}

/// The module whose own tab is open.
fn only(shell: &Shell) -> Option<Module> {
    MODULES.iter().find(|(_, n)| *n == shell.view_name()).map(|(m, _)| *m)
}

impl ModuleUi for Ui {
    fn icon(&self) -> &'static str {
        "notifications"
    }
    fn title(&self) -> &'static str {
        "Notifications"
    }

    fn main(&self, shell: &mut Shell, _: &mut Window, cx: &mut Context<Shell>) -> Option<AnyElement> {
        // Sorted by a column, the headings would repeat, so it is a plain table then.
        if shell.ws.rows.is_empty() || shell.ws.sort.is_some() {
            return None;
        }
        let rows = &shell.ws.rows;
        let mut list = vec![];
        let mut selected = 0;
        let mut from = 0;
        while from < rows.len() {
            let name = &rows[from].status;
            let n = rows[from..].iter().take_while(|r| r.status == *name).count();
            let t = rows[from].glyph.1;
            list.push(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(px(26.))
                    .px_3()
                    .bg(bar())
                    .border_b_1()
                    .border_color(line())
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if t == Tone::Fg { dim() } else { tone(t) })
                    .child(format!("{name} ({n})"))
                    .into_any_element(),
            );
            if (from..from + n).contains(&shell.ws.cursor) {
                // The first row brings its heading into view.
                let row = shell.ws.cursor - from;
                selected = list.len() - usize::from(row == 0) + row;
            }
            list.extend(shell.rows_in(from..from + n, cx));
            from += n;
        }
        if self.at.replace(selected) != selected {
            self.scroll.scroll_to_item(selected);
        }
        Some(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(shell.table_head(cx))
                .child(
                    div()
                        .id("notifications")
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll)
                        .children(list),
                )
                .into_any_element(),
        )
    }

    fn hints(&self, shell: &Shell) -> Vec<(&'static str, &'static str)> {
        if shell.ws.rows.is_empty() {
            return vec![("/", "search")];
        }
        vec![
            ("j/k", "move"),
            (key(Action::OpenInModule), "open in module"),
            (key(Action::Edit), "edit"),
            ("/", "search"),
        ]
    }

    fn status(&self, shell: &Shell) -> Option<String> {
        let options = &shell.ws.options;
        if only(shell).is_some_and(|m| !listed(options, m)) {
            return Some("this module is switched off in Settings".into());
        }
        let n = shell.ws.rows.len();
        let items = if n == 1 { "1 item".into() } else { format!("{n} items") };
        Some(format!("{items} · overdue and the next {} days", look_ahead(options)))
    }
}
