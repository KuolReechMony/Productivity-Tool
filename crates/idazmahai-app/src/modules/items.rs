//! Items: assets and documents are written in two columns.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, div};

use super::ModuleUi;
use crate::shell::Shell;

/// Items, on top of the shared layout.
pub struct Ui;

impl ModuleUi for Ui {
    fn icon(&self) -> &'static str {
        "inventory_2"
    }
    fn title(&self) -> &'static str {
        "Items"
    }

    fn form_body(&self, shell: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
        let mut field = |i: usize| shell.form_field(i, cx).flex_1().min_w_0();
        Some(match shell.view_name() {
            // Title and description, beside what the asset is connected to.
            "Assets" => {
                let col = || div().flex_1().min_w_0().flex().flex_col().gap_2();
                let left = col().children([0, 1].map(|i| field(i).flex_none()));
                let right = col().children([2, 3, 4].map(|i| field(i).flex_none()));
                div().flex().gap_4().child(left).child(right).into_any_element()
            }
            "Documents" => div()
                .flex()
                .flex_col()
                .gap_2()
                .children([[0, 1], [2, 3], [4, 5]].map(|row| div().flex().gap_4().children(row.map(&mut field))))
                .into_any_element(),
            _ => return None,
        })
    }
}
