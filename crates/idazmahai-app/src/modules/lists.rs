//! Lists: a template's steps are written in rows, and a run is a list to tick off.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, FontWeight, Window, div, px};
use idazmahai_core::checklists::{Checklist, ChecklistRunData, ChecklistRunStatus};
use idazmahai_core::time::Timestamp;
use idazmahai_engine::action::Action;
use idazmahai_engine::form::Form;
use idazmahai_engine::input::fmt_span;
use idazmahai_engine::modules::checklists;
use idazmahai_engine::screen::{Detail, Item, Tone};

use super::ModuleUi;
use crate::details::block;
use crate::form::OwnInput;
use crate::inputs::{Column, Rows, Sheet};
use crate::shell::Shell;
use crate::theme::*;
use crate::widgets::*;

/// Lists, on top of the shared layout.
pub struct Ui;

fn steps() -> Sheet {
    Sheet {
        columns: &[
            Column { hint: "What to do", width: None, figure: false, wraps: false },
            Column { hint: "then wait 10m", width: Some(130.), figure: true, wraps: false },
        ],
        switch: None,
        what: "step",
        ordered: true,
        height: 230.,
        check: |l, last| checklists::check_step(l, last).err(),
        read: |l| checklists::parse_step(l).map_or_else(|_| l.trim().into(), |s| checklists::step_row(&s)),
    }
}

/// The figures of `item` with these names, side by side.
fn figures(item: &Item, names: &[&str]) -> Option<Div> {
    let found: Vec<Div> = names
        .iter()
        .filter_map(|n| {
            item.details.iter().find_map(|d| match d {
                Detail::Kv(k, v, t) if k == n => Some(figure(k.clone(), v.clone(), *t)),
                _ => None,
            })
        })
        .collect();
    (!found.is_empty()).then(|| div().flex().gap_3().pt_3().border_t_1().border_color(line()).children(found))
}

/// The steps of a template.
fn template(t: &Checklist) -> Div {
    block("Steps").children(t.steps.iter().enumerate().map(|(i, s)| {
        numbered(i, s.title.as_str().to_string()).pb(px(5.)).border_b_1().border_color(line()).children(
            s.duration_to_next_step
                .map(|d| div().flex_none().font_family(MONO).text_color(dim()).child(fmt_span(&d.0))),
        )
    }))
}

/// The steps of a run: ticked ones with their time, and the one to do now.
fn run(shell: &Shell, r: &ChecklistRunData, cx: &mut Context<Shell>) -> Div {
    let clock = shell.ws.clock();
    let today = clock.today();
    let at = |t: Timestamp| {
        let z = t.to_zoned(clock.tz());
        z.strftime(if z.date() == today { "%H:%M" } else { "%Y-%m-%d %H:%M" }).to_string()
    };
    let at = |t| dates(&at(t));
    let open = r.status == ChecklistRunStatus::InProgress;
    let next = r.next_step();
    let last = r.steps.len().saturating_sub(1);
    let rows = r.steps.iter().zip(&r.checked_at).enumerate().map(|(i, (s, checked))| {
        let now = open && Some(i) == next;
        let due = r.due_at(i).filter(|_| now);
        let late = due.is_some_and(|d| d < clock.now());
        let (text, color) = match (checked, due, s.duration_to_next_step) {
            (Some(t), ..) => (at(*t), dim()),
            (_, Some(d), _) => (format!("due {}", at(d)), if late { error() } else { warn() }),
            // How long after it the next one is due.
            (_, _, Some(d)) => (format!("then {}", fmt_span(&d.0)), faint()),
            _ => (String::new(), faint()),
        };
        // Steps are ticked in order: only the next one, and the last ticked one, can change.
        let press = match checked {
            _ if !open => None,
            None if now => Some(Action::CheckNext),
            Some(_) if next == Some(i + 1) => Some(Action::UncheckLast),
            _ => None,
        };
        let (mark, tint) = match checked {
            Some(_) => ("check_box", ok()),
            None => ("check_box_outline_blank", if now { accent() } else { faint() }),
        };
        div()
            .id(("step", i))
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .py(px(6.))
            .when(i < last, |d| d.border_b_1().border_color(line()))
            .when(now, |d| d.bg(selected()))
            .child(icon(mark, 16., tint))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .when(checked.is_some(), |d| d.line_through().text_color(dim()))
                    .when(now, |d| d.font_weight(FontWeight::MEDIUM))
                    .child(s.title.as_str().to_string()),
            )
            .child(div().flex_none().font_family(MONO).text_color(color).child(text))
            .when_some(press, |d, a| {
                d.cursor_pointer().on_click(cx.listener(move |s, _, window, cx| s.run(a, window, cx)))
            })
    });
    block("Checklist").child(
        div()
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(4.))
            .border_1()
            .border_color(line())
            .bg(bar())
            .text_size(px(12.))
            .children(rows),
    )
}

impl ModuleUi for Ui {
    fn icon(&self) -> &'static str {
        "checklist"
    }
    fn title(&self) -> &'static str {
        "Lists"
    }

    fn hints(&self, shell: &Shell) -> Vec<(&'static str, &'static str)> {
        match shell.view_name() {
            "Templates" => vec![("S", "start run")],
            "Runs" => vec![("space", "check next")],
            _ => vec![],
        }
    }

    fn details(&self, shell: &mut Shell, item: &Item, _: &mut Window, cx: &mut Context<Shell>) -> Option<AnyElement> {
        let (numbers, steps) = match shell.view_name() {
            "Templates" => {
                let t: Checklist = shell.ws.db().get(item.id).ok()??;
                (figures(item, &["Total time", "Average run", "Last run"]), template(&t))
            }
            "Runs" => {
                let r: ChecklistRunData = shell.ws.db().get(item.id).ok()??;
                let names = ["Started", "Progress", "Next due", "Completed", "Abandoned"];
                (figures(item, &names), run(shell, &r, cx))
            }
            _ => return None,
        };
        let head = if shell.view_name() == "Templates" {
            let n = item.details.iter().find_map(|d| match d {
                Detail::Kv(k, v, _) if k == "Steps" => Some(v.clone()),
                _ => None,
            });
            let state = n.map(|n| badge(if n == "1" { "1 step".into() } else { format!("{n} steps") }, Tone::Dim));
            let actions = [(Action::StartRun, "start run"), (Action::Edit, "edit")];
            shell.head(item, state, &actions, Some(Action::StartRun), cx)
        } else {
            shell.details_head(item, cx)
        };
        Some(
            div()
                .size_full()
                .flex()
                .flex_col()
                .child(head)
                .child(
                    div()
                        .id("details")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&shell.details_scroll)
                        .p_4()
                        .flex()
                        .flex_col()
                        .gap_4()
                        .child(
                            div()
                                .text_size(px(15.))
                                .line_height(px(20.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(item.title.clone()),
                        )
                        .children(numbers)
                        .child(steps)
                        .children(shell.attached_counts(cx))
                        .children(shell.history()),
                )
                .into_any_element(),
        )
    }

    fn input(&self, form: &Form, i: usize, window: &mut Window, cx: &mut Context<Shell>) -> Option<Rc<dyn OwnInput>> {
        (i == checklists::STEPS)
            .then(|| Rc::new(Rows::new(steps(), &form.fields[i], i, window, cx)) as Rc<dyn OwnInput>)
    }
}
