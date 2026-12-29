//! Food: a recipe is shown for as many servings as you like, and written with its ingredients
//! and steps in rows. A grocery shows each purchase that is at home.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, FontWeight, Window, div, px, relative};
use idazmahai_core::nutrition::{Grocery, Recipe};
use idazmahai_engine::action::Action;
use idazmahai_engine::form::Form;
use idazmahai_engine::modules::nutrition::{self, groceries, mins, quantity};
use idazmahai_engine::screen::{Detail, Item, Tone};

use super::ModuleUi;
use crate::details::block;
use crate::form::OwnInput;
use crate::inputs::{Column, Rows, Sheet, Stepper};
use crate::keys;
use crate::shell::Shell;
use crate::theme::*;
use crate::widgets::*;

/// The three numbers of the form: their field, the step of `+` and `−`, and their range.
const NUMBERS: [(usize, i64, (i64, i64)); 3] = [(2, 5, (0, 24 * 60)), (3, 5, (0, 7 * 24 * 60)), (4, 1, (1, 99))];
/// The fields under them on the left side.
const REST: [usize; 2] = [5, 6];

/// The servings of a grocery: the step of `+` and `−`, and their range.
const SERVINGS: (i64, (i64, i64)) = (1, (1, 99));

/// Food, on top of the shared layout.
pub struct Ui;

fn ingredients() -> Sheet {
    const fn col(hint: &'static str, width: Option<f32>) -> Column {
        Column { hint, width, figure: width.is_some(), wraps: false }
    }
    Sheet {
        columns: const { &[col("Qty", Some(64.)), col("unit", Some(64.)), col("Ingredient", None)] },
        switch: Some(("Opt", "optional")),
        what: "ingredient",
        ordered: false,
        height: 270.,
        check: |l, _| nutrition::parse_ingredient(l).err(),
        read: |l| {
            nutrition::parse_ingredient(l)
                .map_or_else(|_| format!("\t\t{}", l.trim()), |i| nutrition::ingredient_row(&i))
        },
    }
}

fn steps() -> Sheet {
    Sheet {
        columns: &[Column { hint: "What to do", width: None, figure: false, wraps: true }],
        switch: None,
        what: "step",
        ordered: true,
        height: 270.,
        check: |_, _| None,
        read: |l| {
            // A copied list brings its own numbers.
            let l = l.trim();
            let text = l.trim_start_matches(|c: char| c.is_ascii_digit());
            match text.strip_prefix(". ").or(text.strip_prefix(") ")) {
                Some(t) if text.len() < l.len() => t.trim().into(),
                _ => l.trim_start_matches(['-', '*', '•']).trim().into(),
            }
        },
    }
}

/// How many servings the quantities are shown for.
fn servings(item: &Item) -> Option<u8> {
    let text = item.details.iter().find_map(|d| match d {
        Detail::Kv(k, v, _) if k == "Serves" => Some(v),
        _ => None,
    })?;
    text.split(' ').next()?.parse().ok()
}

fn scaler(shell: &Shell, r: &Recipe, serves: u8, cx: &mut Context<Shell>) -> Div {
    let press = |id: &'static str, sign: &'static str, a: Action, cx: &mut Context<Shell>| {
        div()
            .id(id)
            .px_2()
            .cursor_pointer()
            .hover(|s| s.text_color(accent()))
            .child(sign)
            .on_click(cx.listener(move |s, _, window, cx| s.run(a, window, cx)))
    };
    let own = shell.ws.form.is_none() && serves != r.servings;
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap_2()
        .when(own, |d| {
            let label = format!("Recipe: {}", r.servings);
            d.child(
                button("as-written", label, keys::key(Action::ResetServings), Btn::Plain)
                    .on_click(cx.listener(|s, _, window, cx| s.run(Action::ResetServings, window, cx))),
            )
        })
        .child(div().text_color(dim()).child("Serves"))
        .child(
            div()
                .flex()
                .items_center()
                .h(px(24.))
                .rounded(px(4.))
                .border_1()
                .border_color(line())
                .bg(raised())
                .font_family(MONO)
                .child(press("fewer", "−", Action::FewerServings, cx))
                .child(
                    div()
                        .px_2()
                        .border_x_1()
                        .border_color(line())
                        .text_color(if serves == r.servings { fg() } else { accent() })
                        .child(serves.to_string()),
                )
                .child(press("more", "+", Action::MoreServings, cx)),
        )
}

impl ModuleUi for Ui {
    fn icon(&self) -> &'static str {
        "restaurant"
    }
    fn title(&self) -> &'static str {
        "Food"
    }

    fn hints(&self, shell: &Shell) -> Vec<(&'static str, &'static str)> {
        match shell.view_name() {
            "Recipes" => vec![("c", "cooked it"), ("+/-", "servings")],
            "Groceries" => {
                let mut offered = shell.ws.actions();
                offered.retain(|(a, _)| matches!(a, Action::Buy | Action::UseUp));
                offered.into_iter().map(|(a, label)| (keys::key(a), label)).collect()
            }
            _ => vec![],
        }
    }

    fn details(&self, shell: &mut Shell, item: &Item, _: &mut Window, cx: &mut Context<Shell>) -> Option<AnyElement> {
        if shell.view_name() != "Recipes" {
            return None;
        }
        let r: Recipe = shell.ws.db().get(item.id).ok()??;
        let serves = servings(item).unwrap_or(r.servings);
        let shown = r.scaled(serves);
        let value = |name: &str| {
            item.details.iter().find_map(|d| match d {
                Detail::Kv(k, v, _) if k == name => Some(v.clone()),
                _ => None,
            })
        };
        let times = value("Times cooked").unwrap_or_default();
        let state = badge(if times == "0" { "Not cooked yet".into() } else { format!("Cooked {times}×") }, Tone::Dim);
        // The servings have buttons of their own below.
        let actions = [(Action::LogCooked, "cooked it"), (Action::Edit, "edit")];
        let time = |name: &'static str, m: u32, t: Tone| {
            div()
                .flex()
                .gap(px(6.))
                .child(div().text_color(dim()).child(name))
                .child(div().font_family(MONO).text_color(tone(t)).child(mins(m)))
        };
        let head = shell.head(item, Some(state), &actions, Some(Action::LogCooked), cx);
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
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .text_size(px(15.))
                                        .line_height(px(20.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(r.title.as_str().to_string()),
                                )
                                .child(div().text_color(dim()).child(r.description.as_str().to_string())),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .pt_3()
                                .border_t_1()
                                .border_color(line())
                                .text_size(px(12.))
                                .child(
                                    div()
                                        .flex()
                                        .gap_3()
                                        .child(time("Prep", r.prep_time_mins, Tone::Fg))
                                        .child(time("Cook", r.cook_time_mins, Tone::Fg))
                                        .child(time("Total", r.prep_time_mins + r.cook_time_mins, Tone::Accent)),
                                )
                                .child(scaler(shell, &r, serves, cx)),
                        )
                        .child(block("Ingredients").children(shown.ingredients.iter().map(|i| {
                            let extra = if i.is_optional { " (optional)" } else { "" };
                            div()
                                .flex()
                                .gap_3()
                                .pb(px(5.))
                                .border_b_1()
                                .border_color(line())
                                .text_size(px(12.))
                                .when(i.is_optional, |d| d.text_color(dim()))
                                .child(
                                    div()
                                        .w(px(84.))
                                        .flex_none()
                                        .text_right()
                                        .font_family(MONO)
                                        .when(!i.is_optional, |d| d.text_color(accent()))
                                        .child(quantity(i)),
                                )
                                .child(div().flex_1().min_w_0().child(format!("{}{extra}", i.name.as_str())))
                        })))
                        .when(!r.instructions.is_empty(), |d| {
                            d.child(block("Steps").children(
                                r.instructions.iter().enumerate().map(|(i, s)| numbered(i, s.as_str().to_string())),
                            ))
                        })
                        .children(shell.attached_counts(cx))
                        .children(value("Last cooked").map(|l| {
                            div()
                                .flex()
                                .gap_2()
                                .text_size(px(12.))
                                .child(div().text_color(dim()).child("Last cooked"))
                                .child(div().font_family(MONO).child(dates(&l)))
                        }))
                        .children(shell.history()),
                )
                .into_any_element(),
        )
    }

    fn extra(&self, shell: &mut Shell, item: &Item, _: &mut Window, _: &mut Context<Shell>) -> Option<AnyElement> {
        if shell.view_name() != "Groceries" {
            return None;
        }
        let g: Grocery = shell.ws.db().get(item.id).ok()??;
        let mut left: Vec<_> = g.at_home().collect();
        if left.is_empty() {
            return None;
        }
        // The one to use first at the top.
        left.sort_by_key(|p| (p.expires_on.is_none(), p.expires_on, p.bought_on));
        let clock = shell.ws.clock();
        Some(
            block("At home")
                .children(left.into_iter().map(|p| {
                    let (much, expires, t) = groceries::purchase(p, clock);
                    div()
                        .flex()
                        .gap_3()
                        .pb(px(5.))
                        .border_b_1()
                        .border_color(line())
                        .text_size(px(12.))
                        .child(div().w(px(84.)).flex_none().font_family(MONO).text_color(accent()).child(much))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_color(dim())
                                .child(format!("bought {}", dates(&p.bought_on.to_string()))),
                        )
                        .child(div().flex_none().text_color(tone(t)).child(dates(&expires)))
                }))
                .into_any_element(),
        )
    }

    fn input(&self, form: &Form, i: usize, window: &mut Window, cx: &mut Context<Shell>) -> Option<Rc<dyn OwnInput>> {
        let f = &form.fields[i];
        if form.record != "recipe" {
            let (step, range) = SERVINGS;
            let own = form.record == "grocery" && i == groceries::SERVINGS;
            return own.then(|| Rc::new(Stepper::new(f, i, step, range, window, cx)) as Rc<dyn OwnInput>);
        }
        if let Some((_, step, range)) = NUMBERS.into_iter().find(|n| n.0 == i) {
            return Some(Rc::new(Stepper::new(f, i, step, range, window, cx)));
        }
        let sheet = match i {
            nutrition::INGR => ingredients(),
            nutrition::STEPS => steps(),
            _ => return None,
        };
        Some(Rc::new(Rows::new(sheet, f, i, window, cx)))
    }

    fn form_body(&self, shell: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
        let mut field = |i: usize| shell.form_field(i, cx);
        if shell.view_name() == "Groceries" {
            let amounts = [1, 2, groceries::SERVINGS].map(|i| div().flex_1().min_w_0().child(field(i)));
            return Some(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(field(0))
                    .child(div().flex().gap_2().children(amounts))
                    .child(field(4))
                    .into_any_element(),
            );
        }
        let left = div()
            .flex_none()
            .map(|d| if narrow() { d.pb_4() } else { d.w(relative(0.4)).pr_4() })
            .flex()
            .flex_col()
            .gap_2()
            .child(field(0))
            .child(field(1))
            .child(div().flex().gap_2().children(NUMBERS.map(|n| div().flex_1().min_w_0().child(field(n.0)))))
            .children(REST.map(&mut field));
        let right = div()
            .min_w_0()
            .map(|d| if narrow() { d.flex_none().pt_4().border_t_1() } else { d.flex_1().pl_4().border_l_1() })
            .border_color(line())
            .flex()
            .flex_col()
            .gap_4()
            .child(field(nutrition::INGR))
            .child(field(nutrition::STEPS));
        Some(div().flex().when(narrow(), |d| d.flex_col()).min_h_full().child(left).child(right).into_any_element())
    }

    fn form_share(&self, shell: &Shell) -> Option<f32> {
        (shell.view_name() == "Recipes").then_some(0.78)
    }
}
