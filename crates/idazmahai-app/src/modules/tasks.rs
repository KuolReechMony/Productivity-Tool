//! Tasks: the worked example. The table, details, form and actions are the shared ones; this
//! adds the block of figures under a task's saved values.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Window, div, px};
use idazmahai_core::tasks::TaskData;
use idazmahai_engine::screen::{Item, Tone};

use super::ModuleUi;
use crate::shell::Shell;
use crate::widgets::{heading, stat};

/// Tasks, on top of the shared layout.
pub struct Ui;

impl ModuleUi for Ui {
    fn icon(&self) -> &'static str {
        "check_box"
    }
    fn title(&self) -> &'static str {
        "Tasks"
    }
    fn extra(&self, shell: &mut Shell, item: &Item, _: &mut Window, _: &mut Context<Shell>) -> Option<AnyElement> {
        let ws = &shell.ws;
        let t: TaskData = ws.db().get(item.id).ok()??;
        let tz = ws.clock().tz();
        let day = |t: idazmahai_core::time::Timestamp| t.to_zoned(tz.clone()).date().to_string();
        let left = (t.due_date.date() - ws.clock().today()).get_days();
        let (label, days, tone) = match left {
            _ if !t.status.is_open() => ("Original due date", t.original_due_date.date().to_string(), Tone::Fg),
            n if n < 0 => ("Days overdue", (-n).to_string(), Tone::Error),
            n => ("Days until due", n.to_string(), Tone::Fg),
        };
        Some(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(heading("Stats"))
                .child(
                    div()
                        .grid()
                        .grid_cols(2)
                        .gap(px(8.))
                        .child(stat("Created", day(t.meta.created_at), Tone::Fg))
                        .child(stat("Started", t.started_at.map_or("—".into(), day), Tone::Fg))
                        .child(stat("Last changed", day(t.meta.updated_at), Tone::Fg))
                        .child(stat(label, days, tone)),
                )
                .into_any_element(),
        )
    }
}
