//! What a screen says when it has nothing to show: an empty list, a search without results, a
//! list that couldn't be read, and no selection.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, Window, div, px};
use idazmahai_engine::action::Action;

use crate::keys;
use crate::shell::Shell;
use crate::theme::*;
use crate::widgets::*;

/// Lines and buttons, centred in the space that is left.
fn centred() -> Div {
    div().flex_1().min_h_0().flex().flex_col().items_center().justify_center().gap_3().p_4().text_color(dim())
}

impl Shell {
    /// What `n` makes in the current tab (`New task`), if it opens a form.
    pub fn new_label(&self) -> Option<String> {
        if self.settings || !self.ws.view().lifecycle() {
            return None;
        }
        self.ws.view().new_form(&self.ws.cx()).ok().flatten().map(|f| f.title)
    }

    /// The current list when it has no rows: why, and what to do about it.
    pub fn no_rows(&self, cx: &mut Context<Self>) -> AnyElement {
        let ws = &self.ws;
        if let Some(why) = &ws.load_error {
            return centred()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_color(fg())
                        .child(icon("warning", 16., error()))
                        .child("Couldn't load this list"),
                )
                .child(div().max_w(px(480.)).text_center().text_size(px(12.)).child(sentence(why)))
                .child(button("retry", "Try again", "↵", Btn::Main).on_click(cx.listener(|s, _, _, cx| s.retry(cx))))
                .into_any_element();
        }
        if !ws.search.is_empty() || ws.status_filter.is_some() {
            return centred()
                .child("Nothing matches.")
                .child(button("show-all", "Show everything", "Esc", Btn::Plain).on_click(cx.listener(
                    |s, _, window, cx| {
                        s.show_everything(window, cx);
                        cx.notify();
                    },
                )))
                .into_any_element();
        }
        let new = self.new_label().filter(|_| ws.form.is_none());
        centred()
            .child(div().max_w(px(480.)).text_center().child(format!("{}.", sentence(ws.view().empty()))))
            .children(new.map(|l| {
                button("first", l, keys::key(Action::New), Btn::Main)
                    .on_click(cx.listener(|s, _, window, cx| s.run(Action::New, window, cx)))
            }))
            .into_any_element()
    }

    /// The right panel when no row is selected.
    pub fn nothing_selected(&self) -> AnyElement {
        let text = if self.ws.load_error.is_some() { "" } else { "Select something to see its details." };
        div().size_full().flex().child(centred().child(text)).into_any_element()
    }

    /// Reads the current list again.
    fn retry(&mut self, cx: &mut Context<Self>) {
        self.ws.reload();
        cx.notify();
    }

    /// Keys of the list that couldn't be read. True if used.
    pub fn state_key(&mut self, key: &str, _: &mut Window, cx: &mut Context<Self>) -> bool {
        let used = !self.settings && self.ws.load_error.is_some() && key == "enter";
        if used {
            self.retry(cx);
        }
        used
    }
}
