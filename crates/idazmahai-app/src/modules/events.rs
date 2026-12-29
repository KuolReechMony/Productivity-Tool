//! Events: figures under an event's saved values, and the Calendar tab, a week at a time beside
//! the list of its events. Pressing or dragging over free time starts a new event there.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Context, Div, FontWeight, MouseButton, ScrollHandle, Stateful, Window, div, point, px, relative,
};
use idazmahai_core::Id;
use idazmahai_core::events::EventData;
use idazmahai_core::time::{Date, DateTime, Span, Time};
use idazmahai_engine::action::Action;
use idazmahai_engine::input::{fmt_dt, parse_datetime};
use idazmahai_engine::modules::events::{END, START, Week, visible_hours};
use idazmahai_engine::screen::{Item, Tone};

use super::ModuleUi;
use crate::keys;
use crate::shell::Shell;
use crate::theme::*;
use crate::widgets::*;

/// The least height of an hour; hours grow to fill the space there is.
const HOUR: f32 = 44.;
/// Width of the hours on the left.
const HOURS: f32 = 56.;
/// The least time a block takes, so that its title can be read.
const SHORTEST: f32 = 0.5;

/// The free time being dragged over: the day, and the half hours it began and is at.
type Drag = Option<(Date, i32, i32)>;

/// Events, on top of the shared layout.
#[derive(Default)]
pub struct Ui {
    drag: Rc<Cell<Drag>>,
    scroll: ScrollHandle,
    /// The week, first hour and new event last scrolled to.
    seen: Cell<Option<(Date, i32, bool)>>,
    /// The event last scrolled to.
    at: Cell<Option<Id>>,
}

/// A stretch of one day taken by an event, in hours from midnight.
#[derive(Clone, Copy)]
struct Part {
    from: f32,
    to: f32,
}

/// The part of `day` between `start` and `end`, if there is any.
fn part(day: Date, start: DateTime, end: DateTime) -> Option<Part> {
    let hours = |t: DateTime| {
        let days = (t.date() - day).get_days() as f32;
        days * 24. + f32::from(t.hour()) + f32::from(t.minute()) / 60.
    };
    let p = Part { from: hours(start).max(0.), to: hours(end).min(24.) };
    (p.from < p.to).then_some(p)
}

/// Puts parts that overlap side by side: for each, its lane and how many lanes it shares the
/// width with. `parts` start in order.
fn lanes(parts: &[Part]) -> Vec<(usize, usize)> {
    let mut out = vec![(0, 1); parts.len()];
    let mut group = 0;
    let mut ends: Vec<f32> = vec![];
    for (i, p) in parts.iter().enumerate() {
        if ends.iter().all(|e| *e <= p.from) {
            // Nothing before reaches this one.
            ends.clear();
            group = i;
        }
        let end = p.to.max(p.from + SHORTEST);
        let lane = match ends.iter().position(|e| *e <= p.from) {
            Some(l) => {
                ends[l] = end;
                l
            }
            None => {
                ends.push(end);
                ends.len() - 1
            }
        };
        out[i].0 = lane;
        for o in &mut out[group..=i] {
            o.1 = ends.len();
        }
    }
    out
}

fn plus(day: Date, days: i64) -> Date {
    day.saturating_add(Span::new().days(days))
}

/// The moment `half` half hours into `day`.
fn moment(day: Date, half: i32) -> DateTime {
    day.to_datetime(Time::midnight()).saturating_add(Span::new().minutes(i64::from(half) * 30))
}

/// `10:00–11:30`.
fn hours_text(a: DateTime, b: DateTime) -> String {
    format!("{}–{}", a.strftime("%H:%M"), b.strftime("%H:%M"))
}

/// `Dec 28 – Jan 3, 2027`, or the way the user chose to write dates.
fn week_text(w: &Week) -> String {
    let (a, b) = (w.first(), w.last());
    let first = dates(&a.to_string());
    if first != a.to_string() {
        // Written the way the user chose for every date.
        return format!("{first} – {}", dates(&b.to_string()));
    }
    let b_text = if a.month() == b.month() { b.strftime("%-d, %Y") } else { b.strftime("%b %-d, %Y") };
    format!("{} – {b_text}", a.strftime("%b %-d"))
}

/// Start and end in the form, if it is for a new event and both can be read.
fn draft(shell: &Shell) -> Option<(DateTime, DateTime)> {
    let f = shell.ws.form.as_ref().filter(|f| f.is_new && f.record == "event")?;
    let now = shell.ws.clock().now_civil();
    let at = |i: usize| parse_datetime(f.fields[i].value()?, now, Time::midnight()).ok();
    let (a, b) = (at(START)?, at(END)?);
    (a < b).then_some((a, b))
}

fn in_calendar(shell: &Shell) -> bool {
    !shell.settings && shell.ws.view().week().is_some()
}

/// Moves the calendar by `weeks`; 0 goes to the current one.
fn turn(shell: &mut Shell, weeks: i64, cx: &mut Context<Shell>) {
    let Some(first) = shell.ws.view().week().map(Week::first) else { return };
    if editing(shell) {
        shell.ws.toast("finish the form first: save or discard it", true);
        cx.notify();
        return;
    }
    shell.ws.show_week((weeks != 0).then(|| plus(first, weeks * 7)));
    shell.attached = None;
    cx.notify();
}

/// Puts a new event at this time: in the open form if it is for a new event, else in a new one.
fn place(shell: &mut Shell, a: DateTime, b: DateTime, window: &mut Window, cx: &mut Context<Shell>) {
    if let Some(f) = &shell.ws.form {
        if f.is_new {
            shell.fill(START, &fmt_dt(a), window, cx);
            shell.fill(END, &fmt_dt(b), window, cx);
        }
        return;
    }
    if let Some(w) = shell.ws.view().week() {
        w.pick(Some((a, b)));
    }
    shell.run(Action::New, window, cx);
    if let Some(w) = shell.ws.view().week() {
        w.pick(None);
    }
}

/// The dragged time, from start to end.
fn dragged(drag: Drag) -> Option<(DateTime, DateTime)> {
    let (day, a, b) = drag?;
    // One press is an hour; a drag is what it covers.
    let last = if a == b { a + 2 } else { a.max(b) + 1 };
    Some((moment(day, a.min(b)), moment(day, last)))
}

/// An event is being edited: the week is only to look at.
fn editing(shell: &Shell) -> bool {
    shell.asking.is_some() || shell.ws.form.as_ref().is_some_and(|f| !f.is_new)
}

impl Ui {
    /// The first and last hour to draw: the chosen ones, and more if something is outside.
    fn range(&self, shell: &Shell, week: &Week) -> (i32, i32) {
        let (a, b) = visible_hours(&shell.ws.options);
        let mut out = (i32::from(a), i32::from(b));
        let events = shell.ws.rows.iter().filter_map(|r| week.times(r.id));
        for (start, end) in events.chain(draft(shell)) {
            for p in (0..7).filter_map(|d| part(plus(week.first(), d), start, end)) {
                out = (out.0.min(p.from.floor() as i32), out.1.max(p.to.ceil() as i32));
            }
        }
        out
    }

    fn day(&self, shell: &Shell, week: &Week, day: Date, hours: (i32, i32), cx: &mut Context<Shell>) -> Div {
        let now = shell.ws.clock().now_civil();
        let tall = (hours.1 - hours.0) as f32;
        let place_at = |p: Part| (relative((p.from - hours.0 as f32) / tall), relative((p.to - p.from) / tall));
        let mut events: Vec<(usize, &Item, DateTime, DateTime, Part)> = shell
            .ws
            .rows
            .iter()
            .enumerate()
            .filter_map(|(i, r)| {
                let (a, b) = week.times(r.id)?;
                Some((i, r, a, b, part(day, a, b)?))
            })
            .collect();
        // Rows may be sorted by something else.
        events.sort_by(|x, y| x.4.from.total_cmp(&y.4.from));
        let at = lanes(&events.iter().map(|e| e.4).collect::<Vec<_>>());
        let free: Vec<_> = (hours.0 * 2..hours.1 * 2).map(|half| self.free(day, half, cx)).collect();
        let blocks = events.into_iter().zip(at).map(|((i, r, a, b, p), (lane, of))| {
            let (top, h) = place_at(p);
            let on = i == shell.ws.cursor && shell.ws.form.as_ref().is_none_or(|f| !f.is_new);
            event_block(r, a, b, p, on)
                .id(("event", i))
                .occlude()
                .top(top)
                .h(h)
                .left(relative(lane as f32 / of as f32))
                .w(relative(1. / of as f32))
                .on_click(cx.listener(move |s, e: &gpui_kit::ClickEvent, window, cx| {
                    if s.ws.form.is_none() {
                        s.select(i, cx);
                        if e.click_count() == 2 {
                            s.run(Action::Open, window, cx);
                        }
                    }
                }))
        });
        let new = dragged(self.drag.get()).or_else(|| draft(shell)).and_then(|(a, b)| Some((a, b, part(day, a, b)?)));
        let new = new.map(|(a, b, p)| {
            let (top, h) = place_at(p);
            frame().top(top).h(h).left_0().w_full().child(
                inside(true, Tone::Accent)
                    .child(div().truncate().text_color(accent()).child("New event"))
                    .child(figures(hours_text(a, b), accent())),
            )
        });
        let line_now = part(day, now, now.saturating_add(Span::new().minutes(1)))
            .filter(|p| p.from >= hours.0 as f32 && p.from < hours.1 as f32)
            .map(|p| div().absolute().left_0().w_full().h(px(1.)).bg(accent()).top(place_at(p).0));
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .border_l_1()
            .border_color(line())
            .when(day == now.date(), |d| d.bg(fade(bg(), 0.45)))
            .children(free)
            .children(line_now)
            .children(blocks)
            .children(new)
    }

    /// Half an hour of free time.
    fn free(&self, day: Date, half: i32, cx: &mut Context<Shell>) -> Stateful<Div> {
        let (down, over) = (self.drag.clone(), self.drag.clone());
        let id = i64::from(day.day()) * 100 + i64::from(half);
        div()
            .id(("free", id as usize))
            .flex_1()
            .min_h_0()
            .when(half % 2 == 1, |d| d.border_b_1().border_color(line()))
            .hover(|s| s.bg(fade(accent(), 0.06)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, _, _, cx| {
                    if !editing(s) {
                        down.set(Some((day, half, half)));
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(cx.listener(move |_, e: &gpui_kit::MouseMoveEvent, _, cx| {
                // It stays in the day it began.
                if let (true, Some((d, a, b))) = (e.dragging(), over.get())
                    && b != half
                {
                    over.set(Some((d, a, half)));
                    cx.notify();
                }
            }))
    }

    fn week_list(&self, shell: &Shell, week: &Week, cx: &mut Context<Shell>) -> AnyElement {
        let rows = &shell.ws.rows;
        let n = rows.len();
        let list = rows.iter().enumerate().filter_map(|(i, r)| {
            let (a, b) = week.times(r.id)?;
            let on = i == shell.ws.cursor;
            let state = r.glyph.1;
            let when = format!("{} · {} · {}", a.strftime("%a %d"), a.strftime("%H:%M"), length(a, b));
            Some(
                div()
                    .id(("this-week", i))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_4()
                    .py(px(7.))
                    .border_b_1()
                    .border_color(line())
                    .cursor_pointer()
                    .map(|d| if on { d.bg(selected()) } else { d.hover(|s| s.bg(raised())) })
                    .child(
                        div()
                            .min_w_0()
                            .child(div().truncate().child(r.title.clone()))
                            .child(figures(when, if state == Tone::Accent { accent() } else { dim() })),
                    )
                    .child(badge(r.status.clone(), state))
                    .on_click(cx.listener(move |s, e: &gpui_kit::ClickEvent, window, cx| {
                        if s.ws.form.is_none() {
                            s.select(i, cx);
                            if e.click_count() == 2 {
                                s.run(Action::Open, window, cx);
                            }
                        }
                    })),
            )
        });
        let today = shell.ws.clock().today();
        let this = week.first() <= today && today <= week.last();
        let title = if this { "Events this week".to_string() } else { format!("Events in week {}", week.number()) };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .h(px(45.))
                    .px_4()
                    .bg(bar())
                    .border_b_1()
                    .border_color(line())
                    .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(title))
                    .child(figures(events(n), dim())),
            )
            .child(div().id("week-list").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().children(list).when(
                n == 0,
                |d| {
                    d.child(
                        div()
                            .flex()
                            .flex_col()
                            .items_start()
                            .gap_3()
                            .p_4()
                            .text_color(dim())
                            .child("Nothing planned in this week.")
                            .when(shell.ws.form.is_none(), |d| {
                                d.child(
                                    button("first", "New event", keys::key(Action::New), Btn::Main)
                                        .on_click(cx.listener(|s, _, window, cx| s.run(Action::New, window, cx))),
                                )
                            }),
                    )
                },
            ))
            .into_any_element()
    }
}

fn events(n: usize) -> String {
    if n == 1 { "1 event".into() } else { format!("{n} events") }
}

fn length(a: DateTime, b: DateTime) -> String {
    minutes_text(b.duration_since(a).as_mins())
}

/// `1h30m`, `2h`, `45m`.
fn minutes_text(m: i64) -> String {
    match (m / 60, m % 60) {
        (0, m) => format!("{m}m"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h{m:02}m"),
    }
}

fn figures(text: String, color: gpui_kit::Rgba) -> Div {
    div().truncate().font_family(MONO).text_size(px(12.)).text_color(color).child(text)
}

/// The place of a block in its day, with a little room around it. Set its top, height and left.
fn frame() -> Div {
    div().absolute().min_h(px(22.)).px(px(2.)).py(px(1.))
}

/// The box of a block.
fn inside(on: bool, t: Tone) -> Div {
    let (back, edge) = match (on, t) {
        (true, _) => (selected(), accent()),
        (_, Tone::Accent) => (raised(), fade(accent(), 0.5)),
        _ => (raised(), fade(dim(), 0.35)),
    };
    div()
        .size_full()
        .overflow_hidden()
        .px_1()
        .rounded(px(4.))
        .border_1()
        .border_color(edge)
        .bg(back)
        .text_size(px(12.))
        .line_height(px(17.))
}

fn event_block(r: &Item, a: DateTime, b: DateTime, p: Part, on: bool) -> Div {
    let state = r.glyph.1;
    let color = match state {
        Tone::Fg => dim(),
        t => tone(t),
    };
    frame().cursor_pointer().child(
        inside(on, state)
            .child(div().truncate().font_weight(FontWeight::MEDIUM).child(r.title.clone()))
            // A shorter one has no room for a second line; its time is in the list.
            .when(p.to - p.from >= 1., |d| d.child(figures(hours_text(a, b), color))),
    )
}

impl ModuleUi for Ui {
    fn icon(&self) -> &'static str {
        "event"
    }
    fn title(&self) -> &'static str {
        "Events"
    }

    fn toolbar(&self, shell: &mut Shell, _: &mut Window, cx: &mut Context<Shell>) -> Option<AnyElement> {
        let week = shell.ws.view().week()?;
        let arrow = |id: &'static str, name: &'static str, by: i64, cx: &mut Context<Shell>| {
            div()
                .id(id)
                .flex()
                .items_center()
                .justify_center()
                .size(px(26.))
                .rounded(px(4.))
                .bg(raised())
                .border_1()
                .border_color(line())
                .cursor_pointer()
                .hover(|s| s.border_color(accent()))
                .child(icon(name, 16., fg()))
                .on_click(cx.listener(move |s, _, _, cx| turn(s, by, cx)))
        };
        let right = match dragged(self.drag.get()).or_else(|| draft(shell)) {
            Some((a, b)) => figures(format!("{} · {}", a.strftime("%a %-d"), hours_text(a, b)), accent()),
            None => figures(shell.ws.clock().tz().iana_name().unwrap_or("Local time").to_string(), dim()),
        };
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
                .child(
                    button("this-week", "Today", "t", Btn::Plain).on_click(cx.listener(|s, _, _, cx| turn(s, 0, cx))),
                )
                .child(arrow("week-back", "chevron_left", -1, cx))
                .child(arrow("week-on", "chevron_right", 1, cx))
                .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(week_text(week)))
                .child(badge(format!("W{}", week.number()), Tone::Accent))
                .child(div().flex_1())
                .child(right)
                .into_any_element(),
        )
    }

    fn main(&self, shell: &mut Shell, _: &mut Window, cx: &mut Context<Shell>) -> Option<AnyElement> {
        if shell.ws.load_error.is_some() {
            return None;
        }
        let shell = &*shell;
        let week = shell.ws.view().week()?;
        let today = shell.ws.clock().today();
        let hours = self.range(shell, week);
        let new = draft(shell);
        let seen = (week.first(), hours.0, new.is_some());
        if self.seen.replace(Some(seen)) != Some(seen) {
            // Starts at the new event, or at the morning if the night is shown too.
            let from = new.map_or(8, |(a, _)| i32::from(a.hour()) - 1).max(hours.0) - hours.0;
            self.scroll.set_offset(point(px(0.), px(-HOUR * from as f32)));
        }
        // The selected event stays in sight.
        let chosen = shell.ws.selected().map(|r| r.id);
        if self.at.replace(chosen) != chosen
            && new.is_none()
            && let Some((a, _)) = chosen.and_then(|id| week.times(id))
        {
            let (view, tall) = (f32::from(self.scroll.bounds().size.height), HOUR * (hours.1 - hours.0) as f32);
            // An event from the week before begins at the top.
            let hour = if a.date() < week.first() { 0. } else { f32::from(a.hour()) };
            let y = (hour - hours.0 as f32) * HOUR;
            let top = -f32::from(self.scroll.offset().y);
            if view > 0. && tall > view && (y < top || y + HOUR > top + view) {
                self.scroll.set_offset(point(px(0.), px(-(y - HOUR).clamp(0., tall - view))));
            }
        }
        let (up, out) = (self.drag.clone(), self.drag.clone());
        let days: Vec<Date> = (0..7).map(|d| plus(week.first(), d)).collect();
        let head = days.iter().map(|d| {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .justify_between()
                .px_2()
                .py(px(7.))
                .border_l_1()
                .border_color(line())
                .map(|x| if *d == today { x.bg(selected()).text_color(fg()) } else { x.text_color(dim()) })
                .child(d.strftime("%a").to_string())
                .child(div().font_family(MONO).child(d.strftime("%d").to_string()))
        });
        let gutter = (hours.0..hours.1).map(|h| {
            div()
                .flex_1()
                .min_h_0()
                .border_b_1()
                .border_color(line())
                .pt(px(2.))
                .pr_2()
                .text_right()
                .font_family(MONO)
                .text_size(px(12.))
                .text_color(dim())
                .child(format!("{h:02}:00"))
        });
        Some(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .bg(bar())
                        .border_b_1()
                        .border_color(line())
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .child(div().w(px(HOURS)).flex_none())
                        .children(head),
                )
                .child(
                    div()
                        .id("week")
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll)
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(move |s, _, window, cx| {
                                if let Some((a, b)) = dragged(up.take()) {
                                    place(s, a, b, window, cx);
                                }
                                cx.notify();
                            }),
                        )
                        .on_mouse_up_out(
                            MouseButton::Left,
                            cx.listener(move |_, _, _, cx| {
                                if out.take().is_some() {
                                    cx.notify();
                                }
                            }),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_grow(1.)
                                .flex_shrink_0()
                                .min_h(px(HOUR * (hours.1 - hours.0) as f32))
                                .child(div().w(px(HOURS)).flex_none().flex().flex_col().bg(bar()).children(gutter))
                                .children(days.iter().map(|d| self.day(shell, week, *d, hours, cx)))
                                .into_any_element(),
                        ),
                )
                .into_any_element(),
        )
    }

    fn side(&self, shell: &mut Shell, _: &mut Window, cx: &mut Context<Shell>) -> Option<AnyElement> {
        let shell = &*shell;
        let week = shell.ws.view().week()?;
        // Opening an event shows its details here instead; editing one, what is saved.
        let open = (shell.ws.details || editing(shell)) && shell.ws.selected().is_some();
        (!open).then(|| self.week_list(shell, week, cx))
    }

    fn extra(&self, shell: &mut Shell, item: &Item, _: &mut Window, cx: &mut Context<Shell>) -> Option<AnyElement> {
        // Stats' rows aren't events.
        let ws = &shell.ws;
        let id: Id = item.id;
        let e: EventData = ws.db().get(id).ok()??;
        let now = ws.clock().now();
        let days = (e.start.date() - ws.clock().today()).get_days();
        let day = |t: idazmahai_core::time::Timestamp| t.to_zoned(ws.clock().tz()).date().to_string();
        let stats = div()
            .grid()
            .grid_cols(2)
            .gap(px(8.))
            .child(stat("Created", dates(&day(e.meta.created_at)), Tone::Fg))
            .child(stat("Times rescheduled", ws.times("reschedule").to_string(), Tone::Fg))
            .when(e.start_at() > now, |d| d.child(stat("Days until it starts", days.to_string(), Tone::Fg)));
        let back = (in_calendar(shell) && shell.ws.form.is_none()).then(|| {
            div().flex().child(button("back-to-week", "Back to the week", "Esc", Btn::Plain).on_click(cx.listener(
                |s, _, _, cx| {
                    s.ws.details = false;
                    cx.notify();
                },
            )))
        });
        Some(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(crate::details::block("Stats").child(stats))
                .children(back)
                .into_any_element(),
        )
    }

    fn hints(&self, shell: &Shell) -> Vec<(&'static str, &'static str)> {
        if !in_calendar(shell) {
            return vec![];
        }
        let last = if shell.ws.details { ("escape", "back to the week") } else { ("enter", "details") };
        vec![("h/l", "week"), ("t", "today"), ("j/k", "event"), last, (keys::key(Action::New), "new"), ("←/→", "tabs")]
    }

    fn status(&self, shell: &Shell) -> Option<String> {
        if !in_calendar(shell) {
            return None;
        }
        let week = shell.ws.view().week()?;
        let rows = &shell.ws.rows;
        let total = rows.iter().filter_map(|r| week.times(r.id)).map(|(a, b)| b.duration_since(a).as_mins()).sum();
        let n = events(rows.len());
        Some(format!("Week {} · {n} · {} scheduled", week.number(), minutes_text(total)))
    }

    fn key(&self, shell: &mut Shell, key: &str, _: &mut Window, cx: &mut Context<Shell>) -> bool {
        if !in_calendar(shell) {
            return false;
        }
        match key {
            "h" => turn(shell, -1, cx),
            "l" => turn(shell, 1, cx),
            "t" => turn(shell, 0, cx),
            "escape" if shell.ws.details => shell.ws.details = false,
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlapping_events_share_the_width() {
        let p = |from, to| Part { from, to };
        assert_eq!(lanes(&[p(9., 10.), p(10., 11.)]), [(0, 1), (0, 1)]);
        assert_eq!(lanes(&[p(9., 11.), p(10., 12.), p(11., 12.), p(13., 14.)]), [(0, 2), (1, 2), (0, 2), (0, 1)]);
        assert_eq!(lanes(&[p(9., 9.1), p(9.2, 10.)]), [(0, 2), (1, 2)], "a short one still needs room for its title");
    }

    #[test]
    fn an_event_past_midnight_is_on_both_days() {
        let d = |n| Date::constant(2026, 12, n);
        let (a, b) = (d(30).at(21, 30, 0, 0), d(31).at(2, 0, 0, 0));
        let on = |day| part(day, a, b).map(|p| (p.from, p.to));
        assert_eq!((on(d(29)), on(d(30)), on(d(31))), (None, Some((21.5, 24.)), Some((0., 2.))));
        assert_eq!(part(d(31), a, d(31).at(0, 0, 0, 0)).map(|p| p.to), None, "ends at midnight");
    }
}
