//! Weather: a week as tabs, the selected day as a graph, and its conditions on the right.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Bounds, Context, Div, FontWeight, PathBuilder, Pixels, Point, Rgba, TextAlign, TextRun, Window,
    canvas, div, fill, font, point, px, size,
};
use idazmahai_core::feeds::Sky;
use idazmahai_engine::action::Action;
use idazmahai_engine::charts::{Chart, DayChart};
use idazmahai_engine::icon::Icon;
use idazmahai_engine::screen::{Detail, Item};

use super::{aside, chip, head, pair, sheet};
use crate::details::block;
use crate::shell::Shell;
use crate::theme::*;
use crate::widgets::*;

/// Room around the graph for its labels.
const LEFT: Pixels = px(44.);
const RIGHT: Pixels = px(20.);
const TOP: Pixels = px(36.);
const BOTTOM: Pixels = px(32.);
/// The part of the graph's height that rain may take; the temperature stays above it.
const RAIN: f32 = 0.25;

fn sky_icon(sky: Sky, night: bool) -> &'static str {
    match sky {
        Sky::Clear if night => "bedtime",
        Sky::Clear => "sunny",
        Sky::PartlyCloudy => "partly_cloudy_day",
        Sky::Cloudy => "cloud",
        Sky::Fog => "foggy",
        Sky::Drizzle | Sky::Rain | Sky::Sleet => "rainy",
        Sky::Snow => "weather_snowy",
        Sky::Thunderstorm => "thunderstorm",
    }
}

/// The place, and °C or °F.
pub fn units(shell: &Shell, cx: &mut Context<Shell>) -> Div {
    let place = shell.ws.rows.first().and_then(|r| match r.details.first() {
        Some(Detail::Heading(h)) => h.split_once(" · ").map(|(_, p)| p.to_string()),
        _ => None,
    });
    let now = chart(shell).map(|c| c.unit);
    div()
        .flex()
        .items_center()
        .gap_3()
        .children(place.map(|p| div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(p)))
        .children(now.map(|now| {
            div().flex().gap_1().font_family(MONO).children(["°C", "°F"].into_iter().enumerate().map(|(i, u)| {
                chip(("unit", i), u, u == now).when(u != now, |d| {
                    d.on_click(cx.listener(|s, _, window, cx| s.run(Action::ToggleUnits, window, cx)))
                })
            }))
        }))
}

fn chart(shell: &Shell) -> Option<Rc<DayChart>> {
    match shell.ws.view().chart(shell.ws.selected()?)? {
        Chart::Weather(c) => Some(c),
        Chart::Comparison(_) => None,
    }
}

/// The days and the graph of the selected one.
pub fn forecast(shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
    let Some(c) = chart(shell) else { return empty(sentence(shell.ws.view().empty())) };
    let days = shell.ws.rows.iter().enumerate().map(|(i, r)| {
        let on = i == shell.ws.cursor;
        let cell = |n: usize| r.cells.get(n).map(|c| c.text.clone()).unwrap_or_default();
        div()
            .id(("day", i))
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .px_2()
            .py_2()
            .border_b_2()
            .border_r_1()
            .border_color(line())
            .cursor_pointer()
            .text_size(px(12.))
            .map(|d| if on { d.bg(selected()).border_color(accent()) } else { d.hover(|s| s.bg(raised())) })
            .child(div().font_weight(FontWeight::MEDIUM).child(if i == 0 { "Today".into() } else { cell(0) }))
            .child(div().font_family(MONO).text_color(dim()).child(format!("{} / {}", cell(1), cell(2))))
            .child(div().font_family(MONO).text_color(dim()).child(format!("{} rain", cell(4))))
            .on_click(cx.listener(move |s, _, _, cx| s.select(i, cx)))
    });
    let key = |mark: Div, text: String| div().flex().items_center().gap_2().child(mark).child(text);
    let legend = div()
        .flex()
        .flex_none()
        .justify_between()
        .text_size(px(12.))
        .text_color(dim())
        .child(div().font_weight(FontWeight::MEDIUM).child("Temperature and rain by hour"))
        .child(
            div()
                .flex()
                .gap_4()
                .font_family(MONO)
                .child(key(div().w(px(12.)).h(px(2.)).bg(accent()), format!("Temperature ({})", c.unit)))
                .child(key(div().size(px(10.)).rounded(px(2.)).bg(faint()), "Rain (mm)".into()))
                .when(c.now.is_some(), |d| d.child(key(div().w(px(2.)).h(px(12.)).bg(warn()), "Now".into()))),
        );
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .child(div().flex().flex_none().border_b_1().border_color(line()).children(days))
        .child(
            div().flex_1().min_h_0().flex().flex_col().gap_3().p_4().child(legend).child(
                div()
                    .flex_1()
                    .min_h_0()
                    .rounded(px(4.))
                    .border_1()
                    .border_color(line())
                    .bg(raised())
                    .child(canvas(|_, _, _| (), move |b, _, window, cx| draw(&c, b, window, cx)).size_full()),
            ),
        )
        .into_any_element()
}

/// Where the graph's values go.
#[derive(Clone, Copy)]
struct Scale {
    area: Bounds<Pixels>,
    hours: f32,
    low: f64,
    high: f64,
    rain: f64,
}

impl Scale {
    fn new(c: &DayChart, b: Bounds<Pixels>) -> (Self, f64) {
        let temps = || c.hours.iter().map(|h| h.temp);
        let (min, max) = (temps().fold(f64::MAX, f64::min), temps().fold(f64::MIN, f64::max));
        let step = step(max - min);
        let area = Bounds::new(
            b.origin + point(LEFT, TOP),
            size((b.size.width - LEFT - RIGHT).max(px(1.)), (b.size.height - TOP - BOTTOM).max(px(1.))),
        );
        let low = (min / step).floor() * step;
        let high = ((max / step).ceil() * step).max(low + step);
        (Self { area, hours: c.hours.len() as f32, low, high, rain: c.rain_ceiling() }, step)
    }
    /// The left edge of hour `h`, counted from the first.
    fn x(&self, h: f32) -> Pixels {
        self.area.left() + self.area.size.width * (h / self.hours)
    }
    fn temp(&self, t: f64) -> Pixels {
        let up = ((t - self.low) / (self.high - self.low)) as f32;
        self.area.top() + self.area.size.height * ((1. - RAIN) * (1. - up))
    }
    fn rain(&self, mm: f64) -> Pixels {
        self.area.size.height * (RAIN * 0.8 * (mm / self.rain) as f32)
    }
}

/// The distance between two lines of the temperature scale, so that there are three to six.
fn step(range: f64) -> f64 {
    [1., 2., 5., 10.].into_iter().find(|s| range / s <= 4.).unwrap_or(20.)
}

fn draw(c: &DayChart, b: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
    if c.hours.is_empty() {
        return;
    }
    let (s, step) = Scale::new(c, b);
    let (left, right, bottom) = (s.area.left(), s.area.right(), s.area.bottom());
    let mut t = s.low;
    while t <= s.high + 0.01 {
        let y = s.temp(t);
        window.paint_quad(fill(Bounds::new(point(left, y), size(right - left, px(1.))), line()));
        label(&format!("{t:.0}°"), point(left - px(8.), y - px(8.)), TextAlign::Right, dim(), window, cx);
        t += step;
    }
    window.paint_quad(fill(Bounds::new(point(left, bottom), size(right - left, px(1.))), line()));

    let wettest = c.hours.iter().map(|h| h.mm).fold(0., f64::max);
    let mut said = false;
    for (i, h) in c.hours.iter().enumerate() {
        let x = s.x(i as f32);
        if h.mm > 0. {
            let tall = s.rain(h.mm).max(px(2.));
            let wide = s.x(1.) - left;
            let shade = 0.45 + 0.45 * (h.prob as f32 / 100.);
            window.paint_quad(fill(
                Bounds::new(point(x + wide * 0.15, bottom - tall), size(wide * 0.7, tall)),
                fade(faint(), shade),
            ));
            if h.mm == wettest && !said {
                said = true;
                let at = point(x + wide * 0.5, bottom - tall - px(18.));
                label(&format!("{:.1} mm", h.mm), at, TextAlign::Center, dim(), window, cx);
            }
        }
        if h.label % 3 == 0 {
            let at = point(x, bottom + px(8.));
            label(&format!("{:02}:00", h.label), at, TextAlign::Center, dim(), window, cx);
        }
    }

    let at = |i: usize| point(s.x(i as f32), s.temp(c.hours[i].temp));
    path(PathBuilder::stroke(px(2.)), (0..c.hours.len()).map(at), accent(), window);

    if let Some(now) = c.now {
        let x = s.x(now as f32);
        let dashed = PathBuilder::stroke(px(1.)).dash_array(&[px(5.), px(4.)]);
        path(dashed, [point(x, s.area.top() - px(16.)), point(x, bottom)], warn(), window);
        // Late in the day there is no room to the right of the line.
        let (side, dx) =
            if now as f32 > s.hours * 0.9 { (TextAlign::Right, px(-6.)) } else { (TextAlign::Left, px(6.)) };
        label("Now", point(x + dx, s.area.top() - px(20.)), side, warn(), window, cx);
    }
    if let Some((high, low)) = c.extremes().filter(|(h, l)| c.hours[*h].temp > c.hours[*l].temp) {
        for (i, word, dy) in [(high, "High", px(-26.)), (low, "Low", px(10.))] {
            let p = at(i);
            let dot = |r: Pixels| Bounds::new(p - point(r, r), size(r * 2., r * 2.));
            window.paint_quad(fill(dot(px(5.)), accent()).corner_radii(px(5.)));
            window.paint_quad(fill(dot(px(3.)), raised()).corner_radii(px(3.)));
            let side = if i < 2 {
                TextAlign::Left
            } else if i + 2 >= c.hours.len() {
                TextAlign::Right
            } else {
                TextAlign::Center
            };
            label(&format!("{word} {:.0}°", c.hours[i].temp), p + point(px(0.), dy), side, fg(), window, cx);
        }
    }
}

fn path(mut b: PathBuilder, points: impl IntoIterator<Item = Point<Pixels>>, color: Rgba, window: &mut Window) {
    for (i, p) in points.into_iter().enumerate() {
        if i == 0 { b.move_to(p) } else { b.line_to(p) }
    }
    if let Ok(p) = b.build() {
        window.paint_path(p, color);
    }
}

/// Writes `text` with its top at `at`, which is its left end, middle or right end.
fn label(text: &str, at: Point<Pixels>, align: TextAlign, color: Rgba, window: &mut Window, cx: &mut App) {
    let run = TextRun {
        len: text.len(),
        font: font(MONO),
        color: color.into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let shaped = window.text_system().shape_line(text.to_string().into(), px(12.), &[run], None);
    let back = match align {
        TextAlign::Left => px(0.),
        TextAlign::Center => shaped.width() * 0.5,
        TextAlign::Right => shaped.width(),
    };
    // Only fails if a glyph can't be drawn, and then there is nothing better to show.
    let _ = shaped.paint(at - point(back, px(0.)), px(16.), TextAlign::Left, None, window, cx);
}

/// The selected day's conditions.
pub fn panel(shell: &Shell, item: &Item) -> AnyElement {
    let today = shell.ws.cursor == 0;
    let mut cards = div().grid().grid_cols(2).gap_2();
    let mut summary = div().flex().flex_col().gap_1();
    let mut big = None;
    let mut updated = None;
    for d in &item.details {
        match d {
            Detail::Big { value, unit, icon: i, side, .. } => big = Some((value, unit, i, side)),
            Detail::IconKv(Icon::Updated, _, v, t) => updated = Some((v.clone(), *t)),
            Detail::IconKv(_, k, v, t) => cards = cards.child(stat(k.clone(), v.clone(), *t)),
            Detail::Kv(k, v, _) => summary = summary.child(pair(k.clone(), v.clone())),
            _ => {}
        }
    }
    let title = if today { "Current conditions".to_string() } else { item.title.clone() };
    let head = head(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(title), div());
    let mut blocks = vec![];
    if let Some((value, unit, sky, side)) = big {
        let picture = match sky {
            Some(Icon::Sky { sky, night }) => Some(icon(sky_icon(*sky, *night), 32., accent())),
            _ => None,
        };
        let card = div()
            .flex()
            .items_center()
            .justify_between()
            .p_4()
            .rounded(px(4.))
            .border_1()
            .border_color(line())
            .bg(raised())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .font_family(MONO)
                            .text_size(px(28.))
                            .line_height(px(32.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(accent())
                            .child(format!("{value}{unit}")),
                    )
                    .children(side.iter().enumerate().map(|(i, s)| {
                        div()
                            .map(|d| if i == 0 { d.text_size(px(15.)) } else { d.text_size(px(12.)).text_color(dim()) })
                            .child(sentence(s))
                    })),
            )
            .children(picture);
        blocks.push(card.into_any_element());
    }
    blocks.push(block("Details").child(cards).into_any_element());
    blocks.push(block(if today { "Today" } else { "The day" }).child(summary).into_any_element());
    if let Some((text, t)) = updated {
        blocks.push(aside(format!("Updated {text}")).text_color(tone(t)).into_any_element());
    }
    sheet(shell, head, blocks)
}

#[cfg(test)]
mod tests {
    use super::step;

    #[test]
    fn the_scale_has_a_few_round_lines() {
        assert_eq!([3., 6., 14., 38., 90.].map(step), [1., 2., 5., 10., 20.]);
    }
}
