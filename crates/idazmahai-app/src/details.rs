//! The right panel: the selected record's saved values, how much is attached to it, and its
//! history. Never what is being typed. Pressing a count shows the attached things instead.

use gpui_kit::component::text::TextView;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, ElementId, FontWeight, Window, div, px};
use idazmahai_core::time::Timestamp;
use idazmahai_engine::action::Action;
use idazmahai_engine::screen::{Detail, Item, Linked, Look, Tone};

use crate::keys;
use crate::shell::Shell;
use crate::theme::*;
use crate::widgets::*;

/// How many action buttons fit above the details; the rest are in the command palette.
const BUTTONS: usize = 4;

impl Shell {
    /// The right panel of a view.
    pub fn right_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.attached.is_none()
            && let Some(own) = self.ui().side(self, window, cx)
        {
            return own;
        }
        let Some(item) = self.ws.selected().cloned() else {
            return self.nothing_selected();
        };
        if let Some((kind, row)) = self.attached {
            let list = self.attachments().into_iter().find(|(k, _)| *k == kind).map(|(_, v)| v).unwrap_or_default();
            return self.attached_list(kind, row, &list, &item, cx);
        }
        let ui = self.ui();
        if let Some(own) = ui.details(self, &item, window, cx) {
            return own;
        }
        let extra = ui.extra(self, &item, window, cx);
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.details_head(&item, cx))
            .child(
                div()
                    .id("details")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.details_scroll)
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(self.saved_values(&item))
                    .children(self.attached_counts(cx))
                    .children(extra)
                    .children(self.history()),
            )
            .into_any_element()
    }

    /// The state of the record and what can be done with it.
    pub fn details_head(&self, item: &Item, cx: &mut Context<Self>) -> Div {
        let cols = self.ws.view().columns();
        let state = cols.iter().position(|c| c.look == Look::Badge).and_then(|i| item.cells.get(i));
        let state = match state {
            Some(c) if !c.text.is_empty() => Some(badge(c.text.clone(), c.tone)),
            _ if !item.status.is_empty() => Some(badge(item.status.clone(), item.glyph.1)),
            _ => None,
        };
        let mut actions = self.ws.actions();
        // What is about the list, and not this record, belongs above the table.
        actions.retain(|(a, _)| {
            use Action::*;
            !matches!(a, New | Sync | Filter | CycleMatches | ToggleUnits)
        });
        // The one thing to do next: finishing it, or else what the view offers first.
        let main = actions.iter().position(|(a, _)| *a == Action::Complete).unwrap_or(0);
        let main = actions.get(main).map(|x| x.0);
        actions.truncate(BUTTONS);
        if actions.len() < BUTTONS && self.ws.view().editable() && !actions.iter().any(|(a, _)| *a == Action::Edit) {
            actions.push((Action::Edit, "edit"));
        }
        self.head(item, state, &actions, main, cx)
    }

    /// The top of the right panel with a state and buttons of a module's own choice, `main` being
    /// the one to press next.
    pub fn head(
        &self,
        item: &Item,
        state: Option<Div>,
        actions: &[(Action, &'static str)],
        main: Option<Action>,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap_2()
            .min_h(px(51.))
            .px_4()
            .py_2()
            .bg(bar())
            .border_b_1()
            .border_color(line())
            .child(div().flex().gap_2().children(state).when(item.archived, |d| d.child(badge("Archived", Tone::Dim))))
            .child(div().flex().flex_wrap().justify_end().gap_1().children(actions.iter().enumerate().map(
                |(i, &(a, label))| {
                    let look = match a {
                        Action::Cancel | Action::Abandon | Action::DeleteForever | Action::RevokeKey => Btn::Danger,
                        a if Some(a) == main => Btn::Main,
                        _ => Btn::Plain,
                    };
                    button(("action", i), sentence(label), &keys::shown(keys::key(a)), look)
                        .on_click(cx.listener(move |s, _, window, cx| s.run(a, window, cx)))
                },
            )))
    }

    /// The saved values, without the attachments.
    pub fn saved_values(&self, item: &Item) -> Div {
        // The state is already at the top of the panel.
        let state = |d: &Detail| matches!(d, Detail::Kv(k, ..) if k == "Status");
        let title = item.details.iter().position(|d| matches!(d, Detail::Heading(_))).unwrap_or_default();
        let lines =
            item.details.iter().enumerate().filter(|(_, d)| !state(d)).filter_map(|(i, d)| detail(i, d, i == title));
        div().flex().flex_col().gap(px(4.)).children(lines)
    }

    /// How many things of each kind are attached. Press one, or its number, to list them.
    pub fn attached_counts(&self, cx: &mut Context<Self>) -> Option<Div> {
        let all = self.attachments();
        if all.is_empty() {
            return None;
        }
        Some(block("Attached").child(div().grid().grid_cols(2).gap_2().children(all.into_iter().enumerate().map(
            |(i, (kind, list))| {
                let any = !list.is_empty();
                div()
                    .id(("attached", i))
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_2()
                    .py(px(5.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(line())
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .map(|d| if any { d.bg(raised()).cursor_pointer() } else { d.bg(bar()).text_color(faint()) })
                    .when(any, |d| d.hover(|s| s.border_color(accent())))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(div().font_family(MONO).text_color(faint()).child((i + 1).to_string()))
                            .child(kind),
                    )
                    .child(
                        div()
                            .font_family(MONO)
                            .text_color(if any { accent() } else { faint() })
                            .child(list.len().to_string()),
                    )
                    .on_click(cx.listener(move |s, _, _, cx| s.open_attached(kind, cx)))
            },
        ))))
    }

    /// The last changes to the record.
    pub fn history(&self) -> Option<Div> {
        if self.ws.history.is_empty() {
            return None;
        }
        let tz = self.ws.clock().tz();
        Some(block("History").children(self.ws.history.iter().map(|(what, at)| {
            let at = Timestamp::from_microsecond(*at)
                .map(|t| t.to_zoned(tz.clone()).strftime("%Y-%m-%d %H:%M").to_string())
                .map(|t| dates(&t))
                .unwrap_or_default();
            div()
                .flex()
                .justify_between()
                .pb_1()
                .border_b_1()
                .border_color(line())
                .text_size(px(12.))
                .child(change(what))
                .child(div().font_family(MONO).text_color(dim()).child(at))
        })))
    }

    fn attached_list(
        &self,
        kind: &'static str,
        row: usize,
        list: &[Linked],
        item: &Item,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_3()
                    .h(px(51.))
                    .px_4()
                    .bg(bar())
                    .border_b_1()
                    .border_color(line())
                    .child(button("back", "Back", "Esc", Btn::Plain).on_click(cx.listener(|s, _, _, cx| {
                        s.attached = None;
                        cx.notify();
                    })))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(format!("{kind} ({})", list.len()))),
            )
            .child(div().flex_none().px_4().py_3().text_color(dim()).truncate().child(item.title.clone()))
            .child(div().id("attached-list").flex_1().min_h_0().overflow_y_scroll().children(
                list.iter().enumerate().map(|(i, x)| {
                    let open = x.clone();
                    div()
                        .id(("linked", i))
                        .px_4()
                        .py_2()
                        .border_b_1()
                        .border_color(line())
                        .when(i == row, |d| d.bg(selected()))
                        .child(div().truncate().child(x.title.clone()))
                        .when(!x.detail.is_empty(), |d| {
                            d.child(div().truncate().text_size(px(12.)).text_color(dim()).child(x.detail.clone()))
                        })
                        .on_click(cx.listener(move |s, e: &gpui_kit::ClickEvent, _, cx| {
                            s.attached = Some((kind, i));
                            if e.click_count() == 2 {
                                s.open_linked(&open, cx);
                            }
                            cx.notify();
                        }))
                }),
            ))
            .into_any_element()
    }
}

/// A block of the right panel, with a line above it.
pub fn block(title: &'static str) -> Div {
    div().flex().flex_col().gap_2().pt_4().border_t_1().border_color(line()).child(heading(title))
}

/// A change-log action as a sentence: `update_due_date` is "Due date changed".
fn change(action: &str) -> String {
    let words = action.replace('_', " ");
    if let Some(x) = words.strip_prefix("update ").or(words.strip_prefix("set ")) {
        return format!("{} changed", sentence(x));
    }
    match action {
        "wait" => "Waiting".into(),
        "mark_reviewed" => "Reviewed".into(),
        "log_cooked" => "Cooked".into(),
        "buy" => "Bought".into(),
        "undo_buy" => "Purchase taken back".into(),
        "use_up" => "Used up".into(),
        "undo_use_up" => "At home again".into(),
        "check_next" => "Step checked".into(),
        "uncheck_last" => "Step unchecked".into(),
        "trash" => "Moved to the trash".into(),
        "mark_ready" => "Marked ready".into(),
        "advance" => "Moved to the next stage".into(),
        "receive_offer" => "Offer received".into(),
        "record_feedback" => "Feedback received".into(),
        "mark_attended" => "Attended".into(),
        "unmark_attended" => "Marked as not attended".into(),
        "submit" => "Submitted".into(),
        "unsubmit" => "Taken back".into(),
        "generate" => "Made ahead".into(),
        "edit_future" => "Changed with the later ones".into(),
        "stop" => "Stopped repeating".into(),
        "skip_occurrence" => "Date skipped".into(),
        "unskip_occurrence" => "Skipped date taken back".into(),
        "extend" => "Extended".into(),
        "record_grade" => "Graded".into(),
        "clear_grade" => "Grade cleared".into(),
        "acquire" => "Acquired".into(),
        "add_opening_transaction" => "Opening balance added".into(),
        "record_payment" => "Payment recorded".into(),
        "pause" => "Paused".into(),
        "reverse" => "Reversed".into(),
        "create" | "archive" | "unarchive" | "complete" | "duplicate" | "reschedule" | "reinstate" => {
            format!("{}d", sentence(&words))
        }
        "start" | "restore" | "resume" | "cancel" | "reopen" => {
            let end = if words.ends_with('e') {
                "d"
            } else if words == "cancel" {
                "led"
            } else {
                "ed"
            };
            format!("{}{end}", sentence(&words))
        }
        _ => sentence(&words),
    }
}

/// One line of the details; the first heading is the record's `title`, the rest name a part of
/// it. Attachments are shown as counts, elsewhere.
fn detail(i: usize, d: &Detail, title: bool) -> Option<AnyElement> {
    let pair = |k: &str, v: &str, t: Tone| {
        div()
            .flex()
            .gap_2()
            .text_size(px(12.))
            .child(div().w(px(124.)).flex_none().text_color(dim()).child(k.to_string()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(tone(t))
                    .when(is_figure(v), |d| d.font_family(MONO))
                    .child(dates(v)),
            )
    };
    Some(match d {
        Detail::Attached(..) => return None,
        Detail::Kv(k, v, t) | Detail::IconKv(_, k, v, t) => pair(k, v, *t).into_any_element(),
        Detail::Heading(h) if !title => {
            div().pt_3().pb_1().border_t_1().border_color(line()).child(heading(h.clone())).into_any_element()
        }
        Detail::Heading(h) => div()
            .text_size(px(15.))
            .line_height(px(20.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(h.clone())
            .into_any_element(),
        Detail::Text(t) => div().text_color(dim()).child(t.clone()).into_any_element(),
        Detail::Markdown(m) => {
            TextView::markdown(ElementId::from(("markdown", i)), m.clone()).selectable(true).into_any_element()
        }
        Detail::Gap => div().h(px(4.)).into_any_element(),
        Detail::Spans(v) => div()
            .flex()
            .flex_wrap()
            .text_size(px(12.))
            .children(v.iter().map(|(s, t, bold)| {
                div()
                    .whitespace_nowrap()
                    .text_color(tone(*t))
                    .when(*bold, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .child(s.clone())
            }))
            .into_any_element(),
        Detail::Big { value, unit, side, tone: t, .. } => div()
            .flex()
            .items_center()
            .gap_3()
            .child(
                div()
                    .font_family(MONO)
                    .text_size(px(28.))
                    .line_height(px(32.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(tone(*t))
                    .child(format!("{value}{unit}")),
            )
            .child(div().flex().flex_col().children(side.iter().cloned()))
            .into_any_element(),
    })
}

#[cfg(test)]
mod tests {
    use super::change;

    #[test]
    fn changes_read_as_sentences() {
        for (a, b) in [
            ("create", "Created"),
            ("start", "Started"),
            ("cancel", "Cancelled"),
            ("restore", "Restored"),
            ("update_due_date", "Due date changed"),
            ("record_payment", "Payment recorded"),
        ] {
            assert_eq!(change(a), b);
        }
    }
}
