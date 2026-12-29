//! A module's Stats tab: the picked statistics as cards over two periods, the list to pick them
//! from on the right, and the panel at the bottom that changes a period.

use std::collections::BTreeSet;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, FontWeight, Rgba, Window, div, px, relative};
use idazmahai_core::time::Date;
use idazmahai_engine::action::Action;
use idazmahai_engine::charts::Chart;
use idazmahai_engine::form::{Field, Kind};
use idazmahai_engine::input::DateMode;
use idazmahai_engine::picker::{Calendar, Picker};
use idazmahai_engine::screen::Detail;
use idazmahai_engine::stats::{Compared, Comparison, Measure, PRESETS, Side, Val};
use idazmahai_engine::workspace::Workspace;

use crate::form::{Editor, Look, Slot};
use crate::shell::Shell;
use crate::theme::*;
use crate::widgets::*;

/// One of the two periods, being changed.
pub struct Period {
    pub(crate) side: Side,
    pub(crate) editor: Editor,
    text: String,
    problem: Option<String>,
}

impl Period {
    fn new(side: Side, ws: &Workspace, window: &mut Window, cx: &mut Context<Shell>) -> Self {
        let text = ws.periods().map(|p| p[side as usize].clone()).unwrap_or_default();
        let field = Field::new("", Kind::Text).prefill(text.clone());
        let mut editor = Editor::new(Slot::Period, &field, DateMode::Next, false, ws, window, cx);
        let cursor = text.rsplit("..").next().and_then(|d| d.parse().ok()).unwrap_or(ws.clock().today());
        editor.picker = Some(Picker::Calendar(Calendar { cursor, time: None, saved: None, mode: DateMode::Next }));
        Self { side, editor, problem: ws.check_period(side, &text), text }
    }

    /// The first day, once it is chosen and the last one is being chosen (`2026-01-01..`).
    pub(crate) fn first(&self) -> Option<Date> {
        self.text.split_once("..")?.0.trim().parse().ok()
    }

    /// A click on `day`: the last day if only an earlier first one is chosen, else a new first.
    pub(crate) fn click(&mut self, day: Date) {
        self.text = match self.text.trim().parse::<Date>() {
            Ok(first) if day > first => format!("{first}.."),
            _ => String::new(),
        };
    }
}

fn letter(side: Side) -> &'static str {
    match side {
        Side::A => "A",
        Side::B => "B",
    }
}

/// How period `side` is drawn: A stands out, B is the one compared against.
fn shade(side: Side) -> Rgba {
    match side {
        Side::A => accent(),
        Side::B => faint(),
    }
}

/// One pair of bars: a label if there are several, and both values with their sizes.
struct Pair {
    label: String,
    sides: [Option<(f64, String)>; 2],
}

/// A statistic as pairs of bars. Money gets a pair per currency, since amounts in different
/// currencies can't share a scale.
fn pairs(c: &Compared) -> Vec<Pair> {
    let value = |i: usize| c.sides[i].as_ref().ok().map(|m| &m.value);
    let money = |i: usize| match value(i) {
        Some(Val::Money(m)) => Some(m),
        _ => None,
    };
    let codes: BTreeSet<&String> = (0..2).filter_map(money).flat_map(|m| m.keys()).collect();
    if codes.is_empty() {
        let side = |i| value(i).map(|v| (v.size().unwrap_or(0.), v.text()));
        return vec![Pair { label: String::new(), sides: [side(0), side(1)] }];
    }
    codes
        .into_iter()
        .map(|code| {
            let side = |i| {
                money(i).map(|m| {
                    let one = Val::Money(m.iter().filter(|(c, _)| *c == code).map(|(c, a)| (c.clone(), *a)).collect());
                    let text = one.text().trim_end_matches(code.as_str()).trim().to_string();
                    (one.size().unwrap_or(0.), if text.is_empty() || text == "—" { "0".into() } else { text })
                })
            };
            Pair { label: code.clone(), sides: [side(0), side(1)] }
        })
        .collect()
}

/// How much A differs from B, when the two can be held against each other: the same number of
/// days, and one number each.
fn change(c: &Compared) -> Option<String> {
    let [Ok(a), Ok(b)] = &c.sides else { return None };
    let single = |m: &Measure| match &m.value {
        Val::Count(n) => Some(*n as f64),
        Val::Num(v, _) => *v,
        _ => None,
    };
    let (a, b) = (single(a)?, single(b)?);
    if c.uneven() || b == 0. {
        return None;
    }
    Some(format!("{:+.0}%", (a - b) / b * 100.))
}

fn days(m: &Measure) -> String {
    match m.days() {
        1 => "1 day".into(),
        n => format!("{n} days"),
    }
}

impl Shell {
    // ───────────────────────────── the cards ─────────────────────────────

    fn compared(&self) -> Option<std::rc::Rc<Comparison>> {
        match self.ws.view().chart(self.ws.selected()?)? {
            Chart::Comparison(c) => Some(c),
            Chart::Weather(_) => None,
        }
    }

    /// The Stats tab's main area; nothing in any other tab.
    pub fn comparison(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.ws.view().stats()?;
        let Some(c) = self.compared() else { return Some(empty("No statistics here")) };
        let legend = |side: Side, cx: &mut Context<Self>| {
            div()
                .id(("period", side as usize))
                .flex()
                .items_center()
                .gap(px(6.))
                .px_2()
                .py(px(3.))
                .rounded(px(4.))
                .border_1()
                .border_color(line())
                .bg(raised())
                .cursor_pointer()
                .hover(|s| s.border_color(faint()))
                .child(div().size(px(10.)).rounded(px(2.)).bg(shade(side)))
                .child(sentence(&c.periods[side as usize]))
                .on_click(cx.listener(move |s, _, window, cx| s.open_period(side, window, cx)))
        };
        Some(
            div()
                .size_full()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap_2()
                        .px_4()
                        .py_2()
                        .border_b_1()
                        .border_color(line())
                        .text_size(px(12.))
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(13.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("Period comparison"),
                        )
                        .child(legend(Side::A, cx))
                        .child(div().text_color(faint()).child("vs"))
                        .child(legend(Side::B, cx)),
                )
                .child(div().id("cards").flex_1().min_h_0().overflow_y_scroll().p_4().child(
                    div().grid().grid_cols(2).gap_3().children(c.rows.iter().map(|r| self.stat_card(r, &c.periods))),
                ))
                .into_any_element(),
        )
    }

    fn stat_card(&self, c: &Compared, periods: &[String; 2]) -> Div {
        let uneven = c.uneven();
        let all = pairs(c);
        let name = |side: Side| {
            let i = side as usize;
            let count = c.sides[i].as_ref().ok().filter(|_| uneven).map(|m| format!(" · {}", days(m)));
            div().min_w_0().truncate().text_size(px(12.)).text_color(dim()).child(format!(
                "{}{}",
                sentence(&periods[i]),
                count.unwrap_or_default()
            ))
        };
        let pair = |p: &Pair| {
            let max = p.sides.iter().flatten().map(|(n, _)| *n).fold(0., f64::max);
            let bar = |side: Side| {
                let n = p.sides[side as usize].as_ref().map_or(0., |(n, _)| *n);
                let w = if max > 0. { (n / max) as f32 } else { 0. };
                div().h(px(6.)).rounded(px(1.)).bg(bg()).child(div().h_full().w(relative(w)).bg(shade(side)))
            };
            let figure = |side: Side| {
                let i = side as usize;
                let text = p.sides[i].as_ref().map_or("—".to_string(), |(_, t)| t.clone());
                div().flex_1().min_w_0().child(name(side)).child(
                    div()
                        .font_family(MONO)
                        .text_size(px(20.))
                        .line_height(px(28.))
                        .truncate()
                        .text_color(if side == Side::A { fg() } else { dim() })
                        .child(text),
                )
            };
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .when(!p.label.is_empty(), |d| {
                    d.child(div().font_family(MONO).text_size(px(12.)).text_color(dim()).child(p.label.clone()))
                })
                .child(div().flex().gap_3().child(figure(Side::A)).child(figure(Side::B)))
                .when(max > 0., |d| d.child(bar(Side::A)).child(bar(Side::B)))
        };
        let why = [Side::A, Side::B].into_iter().filter_map(|s| {
            let e = c.sides[s as usize].as_ref().err()?;
            let text = format!("{}: {e}", sentence(&periods[s as usize]));
            Some(div().text_size(px(12.)).text_color(warn()).child(text))
        });
        div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded(px(4.))
            .bg(raised())
            .border_1()
            .border_color(line())
            .child(
                div()
                    .flex()
                    .justify_between()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(c.name))
                    .children(change(c).map(|t| div().font_family(MONO).text_size(px(12.)).text_color(dim()).child(t))),
            )
            .children(all.iter().map(pair))
            .children(why)
    }

    // ───────────────────────────── the list ─────────────────────────────

    /// The statistics to pick from, and what the selected one counts.
    pub fn stat_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let picked: Vec<&str> = self
            .compared()
            .filter(|c| c.picked > 0)
            .map(|c| c.rows.iter().map(|r| r.name).collect())
            .unwrap_or_default();
        let about = self.ws.selected().and_then(|i| match i.details.first() {
            Some(Detail::Text(t)) => Some((i.title.clone(), t.clone())),
            _ => None,
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .justify_between()
                    .px_4()
                    .py_3()
                    .border_b_1()
                    .border_color(line())
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Statistics"))
                    .child(div().font_family(MONO).text_size(px(12.)).text_color(dim()).child(format!(
                        "{} / {} picked",
                        picked.len(),
                        self.ws.rows.len()
                    ))),
            )
            .child(div().id("statistics").flex_1().min_h_0().overflow_y_scroll().children(
                self.ws.rows.iter().enumerate().map(|(i, r)| {
                    let on = picked.contains(&r.title.as_str());
                    div()
                        .id(("statistic", i))
                        .flex()
                        .items_center()
                        .justify_between()
                        .h(ROW)
                        .px_4()
                        .border_b_1()
                        .border_color(line())
                        .cursor_pointer()
                        .map(|d| if i == self.ws.cursor { d.bg(selected()) } else { d.hover(|s| s.bg(raised())) })
                        .child(div().text_color(if on { fg() } else { dim() }).child(r.title.clone()))
                        .child(if on {
                            icon("check_box", 16., accent()).into_any_element()
                        } else {
                            icon("check_box_outline_blank", 16., faint()).into_any_element()
                        })
                        .on_click(cx.listener(move |s, _, window, cx| {
                            s.select(i, cx);
                            s.run(Action::PickStat, window, cx);
                        }))
                }),
            ))
            .children(about.map(|(name, text)| {
                let hint = if picked.is_empty() { "Nothing is picked, so the selected one is shown." } else { "" };
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .gap_1()
                    .p_4()
                    .border_t_1()
                    .border_color(line())
                    .child(div().font_weight(FontWeight::MEDIUM).child(name))
                    .child(div().text_color(dim()).child(sentence(&text)))
                    .when(!hint.is_empty(), |d| d.child(div().text_size(px(12.)).text_color(faint()).child(hint)))
            }))
            .into_any_element()
    }

    // ───────────────────────────── a period ─────────────────────────────

    /// Opens the panel that changes period `side`.
    pub fn open_period(&mut self, side: Side, window: &mut Window, cx: &mut Context<Self>) {
        self.asking = None;
        let p = Period::new(side, &self.ws, window, cx);
        p.editor.focus(window, cx);
        self.period = Some(p);
        cx.notify();
    }

    /// What is typed as the period so far.
    pub(crate) fn type_period(&mut self, text: &str) {
        let Some(p) = self.period.as_mut() else { return };
        p.text = text.to_string();
        // A range without its last day yet isn't wrong, only unfinished.
        let open = p.first().is_some() && text.trim_end().ends_with("..");
        p.problem = if open { Some("choose the last day".into()) } else { self.ws.check_period(p.side, text) };
    }

    /// Keys while a period is being changed. True if used; the rest is typed.
    pub fn period_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(p) = &self.period else { return false };
        match key {
            "escape" => self.close_period(window, cx),
            "enter" | "ctrl-s" => {
                self.take_period(window, cx);
            }
            "tab" | "shift-tab" => {
                let other = if p.side == Side::A { Side::B } else { Side::A };
                if p.problem.is_none() && self.take_period(window, cx) {
                    self.open_period(other, window, cx);
                }
            }
            "space" if p.text.trim().parse::<Date>().is_ok() => {
                let text = format!("{}..", p.text.trim());
                self.write_period(&text, window, cx);
            }
            k if k.starts_with("alt-") => {
                let i = k["alt-".len()..].parse::<usize>().unwrap_or(0);
                let Some(text) = i.checked_sub(1).and_then(|i| PRESETS.get(i)) else { return false };
                self.write_period(text, window, cx);
            }
            _ => return self.picker_key(Slot::Period, key, window, cx),
        }
        cx.notify();
        true
    }

    fn write_period(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = &self.period {
            p.editor.set_text(text, window, cx);
        }
        self.stage(Slot::Period, text, window, cx);
    }

    fn close_period(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.period = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Compares over the period as typed. False if the engine refuses it.
    fn take_period(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(p) = self.period.as_mut() else { return false };
        if p.problem.is_some() {
            return false;
        }
        if let Err(m) = self.ws.set_period(p.side, &p.text) {
            p.problem = Some(m);
            return false;
        }
        self.close_period(window, cx);
        true
    }

    /// The panel under the cards.
    pub fn period_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.period.as_ref()?;
        let good = p.problem.is_none();
        let field = Field::new("", Kind::Date);
        let other = self.ws.periods().map(|v| v[1 - p.side as usize].clone()).unwrap_or_default();
        let done = button("period-done", "Compare", "↵", if good { Btn::Main } else { Btn::Off });
        Some(
            div()
                .flex_none()
                .flex()
                .flex_col()
                .gap_2()
                .px_4()
                .py_3()
                .bg(bar())
                .border_t_1()
                .border_color(line())
                .children(self.popover(Slot::Period, cx))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().size(px(10.)).rounded(px(2.)).bg(shade(p.side)))
                        .child(
                            div()
                                .text_size(px(15.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(format!("Period {}", letter(p.side))),
                        )
                        .child(div().text_color(dim()).child(format!("compared with {other}"))),
                )
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap_2()
                        .child(div().flex_1().min_w_0().child(self.input_box(
                            Slot::Period,
                            &field,
                            Look { on: true, bad: !good, edited: false },
                            cx,
                        )))
                        .child(if good {
                            done.on_click(cx.listener(|s, _, window, cx| {
                                s.take_period(window, cx);
                            }))
                        } else {
                            done
                        })
                        .child(
                            button("period-cancel", "Cancel", "Esc", Btn::Plain)
                                .on_click(cx.listener(|s, _, window, cx| s.close_period(window, cx))),
                        ),
                )
                .child(div().flex().flex_wrap().items_center().gap_2().children(PRESETS.iter().enumerate().map(
                    |(i, t)| {
                        // One that doesn't suit the statistics on show, or is the other period.
                        let look = if self.ws.check_period(p.side, t).is_none() { Btn::Plain } else { Btn::Off };
                        let b = button(("preset", i), sentence(t), &format!("Alt+{}", i + 1), look);
                        if look == Btn::Off {
                            return b;
                        }
                        b.on_click(cx.listener(move |s, _, window, cx| s.write_period(t, window, cx)))
                    },
                )))
                .child(match &p.problem {
                    Some(m) => div().text_size(px(12.)).text_color(error()).child(sentence(m)),
                    None => div()
                        .text_size(px(12.))
                        .text_color(dim())
                        .child("Any days work too: 2026-01-01..2026-03-31, or pick them in the calendar."),
                })
                .into_any_element(),
        )
    }
}

/// What the status bar says in a Stats tab.
pub(crate) fn summary(ws: &Workspace) -> Option<String> {
    let [a, b] = ws.periods()?;
    Some(format!("{a} vs {b}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compared(a: Val, b: Val, last: &str) -> Compared {
        let m = |first: &str, last: &str, value| {
            Ok(Measure { first: first.parse().unwrap(), last: last.parse().unwrap(), value })
        };
        Compared { name: "x", sides: [m("2026-12-01", last, a), m("2026-11-01", "2026-11-30", b)] }
    }

    #[test]
    fn a_change_needs_periods_of_one_length() {
        assert_eq!(change(&compared(Val::Count(6), Val::Count(8), "2026-12-30")).as_deref(), Some("-25%"));
        assert_eq!(change(&compared(Val::Count(6), Val::Count(8), "2026-12-31")), None);
        assert_eq!(change(&compared(Val::Count(6), Val::Count(0), "2026-12-30")), None);
    }

    #[test]
    fn each_currency_has_its_own_bars() {
        let money = |v: &[(&str, i64)]| Val::Money(v.iter().map(|(c, n)| (c.to_string(), (*n).into())).collect());
        let p = pairs(&compared(money(&[("EUR", 30), ("USD", 5)]), money(&[("EUR", 20)]), "2026-12-31"));
        assert_eq!(p.iter().map(|p| p.label.as_str()).collect::<Vec<_>>(), ["EUR", "USD"]);
        assert_eq!(p[0].sides, [Some((30., "30".into())), Some((20., "20".into()))]);
        assert_eq!(p[1].sides[1], Some((0., "0".into())));
    }
}
