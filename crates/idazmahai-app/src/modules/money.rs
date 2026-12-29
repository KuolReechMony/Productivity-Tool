//! Money: the shared table and forms, with the amounts brought forward in the right panel: a
//! transaction's beside its title, a budget's in two cards, an account's balance over time.

use std::cell::RefCell;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, FontWeight, Window, div, px};
use idazmahai_core::time::Date;
use idazmahai_engine::modules::finance::{AccountFigures, account_figures};
use idazmahai_engine::screen::{Cell, Detail, Item, Tone};

use super::ModuleUi;
use crate::details::block;
use crate::shell::Shell;
use crate::theme::*;
use crate::widgets::{heading, meter};

/// Height of the tallest bar of the balance over time.
const BARS: f32 = 44.;

/// Money, on top of the shared layout.
#[derive(Default)]
pub struct Ui {
    /// The figures of the account shown last, and what they were worked out for. Only the
    /// selected account's are needed, but at every draw.
    figures: RefCell<Option<(Item, Date, AccountFigures)>>,
}

impl ModuleUi for Ui {
    fn icon(&self) -> &'static str {
        "payments"
    }
    fn title(&self) -> &'static str {
        "Money"
    }
    fn details(&self, shell: &mut Shell, item: &Item, _: &mut Window, cx: &mut Context<Shell>) -> Option<AnyElement> {
        if shell.view_name() != "Accounts" {
            // Its transactions may change in the other tabs.
            self.figures.take();
        }
        let cell = |name| column(shell, item, name).cloned();
        let (top, moved): (Div, &[&str]) = match shell.view_name() {
            "Transactions" | "Subscriptions" => (title(item, cell("Amount")?), &["Amount"]),
            "Budgets" => {
                let (spent, left) = (cell("Spent")?, cell("Left")?);
                let share = spent.share.unwrap_or_default();
                let cards = div().flex().gap_2().child(card("Spent", &spent)).child(card("Left", &left));
                let top = div().flex().flex_col().gap_2().child(title(item, cell("Amount")?)).child(cards);
                (top.child(meter(share, spent.tone)), &["Spent", "Left", "Amount", "Phase"])
            }
            _ => return None,
        };
        let mut rest = item.clone();
        rest.details.retain(|d| match d {
            Detail::Heading(h) => *h != item.title,
            Detail::Kv(k, ..) => !moved.contains(&k.as_str()),
            _ => true,
        });
        Some(
            div()
                .size_full()
                .flex()
                .flex_col()
                .child(shell.details_head(item, cx))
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
                        .child(top)
                        .child(shell.saved_values(&rest))
                        .children(shell.attached_counts(cx))
                        .children(shell.history()),
                )
                .into_any_element(),
        )
    }
    fn extra(&self, shell: &mut Shell, item: &Item, _: &mut Window, _: &mut Context<Shell>) -> Option<AnyElement> {
        if shell.view_name() != "Accounts" {
            return None;
        }
        let today = shell.ws.clock().today();
        let mut kept = self.figures.borrow_mut();
        if !kept.as_ref().is_some_and(|(i, d, _)| i == item && *d == today) {
            *kept = Some((item.clone(), today, account_figures(&shell.ws.cx(), item.id).ok()??));
        }
        let (_, _, f) = kept.as_ref()?;
        Some(
            div()
                .flex()
                .flex_col()
                .gap_4()
                .child(block("Balance over time").child(balances(f)))
                .when(!f.latest.is_empty(), |d| d.child(block("Last transactions").children(latest(f))))
                .into_any_element(),
        )
    }
}

/// The cell of the column called `name`, whether the table shows it or not.
fn column<'a>(shell: &Shell, item: &'a Item, name: &str) -> Option<&'a Cell> {
    let i = shell.ws.view().columns().iter().position(|c| c.name == name)?;
    item.cells.get(i)
}

/// The record's title, with its amount across from it.
fn title(item: &Item, amount: Cell) -> Div {
    div()
        .flex()
        .items_start()
        .justify_between()
        .gap_4()
        .text_size(px(15.))
        .line_height(px(20.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(div().flex_1().min_w_0().child(item.title.clone()))
        .child(div().flex_none().font_family(MONO).text_color(tone(amount.tone)).child(amount.text))
}

/// A headline figure in a card.
fn card(name: &'static str, value: &Cell) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_1()
        .p_3()
        .rounded(px(4.))
        .bg(raised())
        .border_1()
        .border_color(line())
        .child(heading(name))
        .child(
            div()
                .truncate()
                .font_family(MONO)
                .text_size(px(20.))
                .line_height(px(26.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(tone(value.tone))
                .child(value.text.clone()),
        )
}

/// A bar for the balance at the end of each month. What is owed is red.
fn balances(f: &AccountFigures) -> Div {
    let top = f.months.iter().map(|m| m.1.abs()).fold(0., f64::max);
    let last = f.months.len().saturating_sub(1);
    div().flex().items_end().gap_1().children(f.months.iter().enumerate().map(|(i, (name, value, text))| {
        let height = if top > 0. { (value.abs() / top) as f32 * BARS } else { 0. };
        let color = tone(if *value < 0. { Tone::Error } else { Tone::Accent });
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .items_center()
            .font_family(MONO)
            .text_size(px(11.))
            .line_height(px(15.))
            .text_color(if i == last { fg() } else { dim() })
            .child(
                div().w_full().h(px(height.max(2.))).rounded(px(2.)).bg(fade(color, if i == last { 1. } else { 0.4 })),
            )
            .child(div().pt_1().child(name.clone()))
            .child(div().max_w_full().truncate().child(text.clone()))
    }))
}

fn latest(f: &AccountFigures) -> impl Iterator<Item = Div> + '_ {
    f.latest.iter().map(|(what, when, amount, t)| {
        div()
            .flex()
            .gap_3()
            .pb_1()
            .border_b_1()
            .border_color(line())
            .text_size(px(12.))
            .child(div().flex_1().min_w_0().truncate().child(what.clone()))
            .child(div().flex_none().font_family(MONO).text_color(dim()).child(when.clone()))
            .child(div().flex_none().font_family(MONO).text_color(tone(*t)).child(amount.clone()))
    })
}
