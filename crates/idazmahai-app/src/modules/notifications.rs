//! Notifications: the list under headings by how soon things are due, and the calendar of
//! everything with a date, two weeks at a time.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, ClickEvent, Context, FontWeight, Window, div, px};
use idazmahai_core::settings::Module;
use idazmahai_core::time::Date;
use idazmahai_engine::action::Action;
use idazmahai_engine::modules::agenda::WEEKS;
use idazmahai_engine::modules::notifications::{MODULES, listed, look_ahead};
use idazmahai_engine::screen::Tone;

use super::ModuleUi;
use super::events::{arrow, plus, turn, week_text};
use crate::keys::key;
use crate::shell::Shell;
use crate::theme::*;
use crate::widgets::*;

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

/// How many lines of a day are drawn; the day's height hides what doesn't fit.
const LINES: usize = 14;

/// Two weeks of days, each with what is on it. Moving the selection goes through them in order.
fn calendar(shell: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let week = shell.ws.view().week()?;
    let agenda = shell.ws.view().agenda()?;
    let today = shell.ws.clock().today();
    let cx = &*cx;
    let day = |d: Date| {
        let on: Vec<_> = shell
            .ws
            .rows
            .iter()
            .enumerate()
            .filter_map(|(i, r)| Some((i, r, agenda.entry(r.id)?, week.times(r.id)?.0)))
            .filter(|(_, _, _, at)| at.date() == d)
            .collect();
        // The selected one is always among the ones drawn.
        let at = on.iter().position(|(i, ..)| *i == shell.ws.cursor).unwrap_or(0);
        let skip = (at + 1).saturating_sub(LINES);
        let n = on.len();
        let lines = on.into_iter().skip(skip).take(LINES).map(|(i, r, e, at)| {
            let color = tone(r.cells[2].tone);
            div()
                .id(("agenda", i))
                .flex()
                .flex_none()
                .items_center()
                .gap_1()
                .px_1()
                .h(px(19.))
                .rounded(px(3.))
                .text_size(px(12.))
                .cursor_pointer()
                .map(|x| if i == shell.ws.cursor { x.bg(selected()) } else { x.hover(|s| s.bg(raised())) })
                .child(icon(super::ui(e.module).icon(), 12., if e.done { faint() } else { accent() }))
                .when(!e.all_day, |x| {
                    let time = at.strftime("%H:%M").to_string();
                    x.child(div().flex_none().font_family(MONO).text_size(px(11.)).text_color(dim()).child(time))
                })
                .child(div().min_w_0().truncate().text_color(color).child(r.title.clone()))
                .on_click(cx.listener(move |s, e: &ClickEvent, window, cx| {
                    s.select(i, cx);
                    if e.click_count() == 2 {
                        s.run(Action::OpenInModule, window, cx);
                    }
                }))
        });
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .border_l_1()
            .border_color(line())
            .when(d == today, |x| x.bg(fade(accent(), 0.06)))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .justify_between()
                    .px_2()
                    .py(px(5.))
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if d == today { accent() } else { dim() })
                    .child(d.strftime(if d.day() == 1 { "%a %-d %b" } else { "%a %-d" }).to_string())
                    .when(n > 0, |x| x.child(div().font_family(MONO).text_color(faint()).child(n.to_string()))),
            )
            .child(div().flex().flex_col().px_1().children(lines))
    };
    let weeks = (0..WEEKS).map(|w| {
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .border_b_1()
            .border_color(line())
            .children((0..7).map(|i| day(plus(week.first(), w * 7 + i))))
    });
    Some(div().flex_1().min_h_0().flex().flex_col().children(weeks).into_any_element())
}

impl ModuleUi for Ui {
    fn icon(&self) -> &'static str {
        "notifications"
    }
    fn title(&self) -> &'static str {
        "Notifications"
    }

    fn main(&self, shell: &mut Shell, _: &mut Window, cx: &mut Context<Shell>) -> Option<AnyElement> {
        if shell.ws.view().agenda().is_some() {
            return calendar(shell, cx);
        }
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

    fn toolbar(&self, shell: &mut Shell, _: &mut Window, cx: &mut Context<Shell>) -> Option<AnyElement> {
        shell.ws.view().agenda()?;
        let text = week_text(shell.ws.view().week()?);
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap_2()
                .h(px(45.))
                .px_4()
                .bg(bar())
                .border_b_1()
                .border_color(line())
                .child(button("today", "Today", "t", Btn::Plain).on_click(cx.listener(|s, _, _, cx| turn(s, 0, cx))))
                .child(arrow("back", "chevron_left", -1, cx))
                .child(arrow("on", "chevron_right", 1, cx))
                .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(text))
                .into_any_element(),
        )
    }

    fn key(&self, shell: &mut Shell, key: &str, _: &mut Window, cx: &mut Context<Shell>) -> bool {
        if shell.ws.view().agenda().is_none() {
            return false;
        }
        match key {
            "h" => turn(shell, -1, cx),
            "l" => turn(shell, 1, cx),
            "t" => turn(shell, 0, cx),
            _ => return false,
        }
        true
    }

    fn hints(&self, shell: &Shell) -> Vec<(&'static str, &'static str)> {
        if shell.ws.view().agenda().is_some() {
            let open = (key(Action::OpenInModule), "open in module");
            return vec![("h/l", "week"), ("t", "today"), ("j/k", "move"), open, ("f", "one module"), ("←/→", "tabs")];
        }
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
        if shell.ws.view().agenda().is_some() {
            let n = shell.ws.rows.len();
            return Some(format!("{n} {} in two weeks", if n == 1 { "thing" } else { "things" }));
        }
        if only(shell).is_some_and(|m| !listed(options, m)) {
            return Some("this module is switched off in Settings".into());
        }
        let n = shell.ws.rows.len();
        let items = if n == 1 { "1 item".into() } else { format!("{n} items") };
        Some(format!("{items} · overdue and the next {} days", look_ahead(options)))
    }
}
