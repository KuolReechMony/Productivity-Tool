//! Small pieces every screen is built from.

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Div, ElementId, FontWeight, ObjectFit, Rgba, SharedString, Stateful, div, img, px, relative, svg,
};
use idazmahai_engine::screen::{Picture, Tone};

use crate::theme::*;

/// An icon from `assets/icons`.
pub fn icon(name: &str, size: f32, color: Rgba) -> impl IntoElement {
    svg().path(format!("icons/{name}.svg")).size(px(size)).flex_none().text_color(color)
}

/// A badge or a flag, as large as fits a square of `size`.
pub fn picture(p: &Picture, size: f32) -> impl IntoElement + use<> {
    let i = match p {
        Picture::Flag(code) => img(format!("flags/{code}.svg")),
        Picture::File(f) => img(f.clone()),
    };
    // In a box of its own, as a picture alone takes the shape it has.
    div().size(px(size)).flex_none().child(i.size_full().object_fit(ObjectFit::Contain))
}

/// A key, as in the hints.
pub fn keycap(key: impl Into<SharedString>) -> Div {
    div()
        .flex_none()
        .px_1()
        .rounded(px(2.))
        .bg(raised())
        .border_1()
        .border_color(line())
        .font_family(MONO)
        .text_size(px(11.))
        .text_color(fg())
        .child(key.into())
}

/// A state (`In progress`, `On`).
pub fn badge(text: impl Into<SharedString>, t: Tone) -> Div {
    let d = div().flex_none().px_2().py(px(2.)).rounded(px(4.)).border_1().text_size(px(12.)).line_height(px(16.));
    let d = match t {
        Tone::Fg | Tone::Dim | Tone::Away => d.bg(raised()).border_color(line()).text_color(dim()),
        t => d.bg(fade(tone(t), 0.15)).border_color(fade(tone(t), 0.4)).text_color(tone(t)),
    };
    d.whitespace_nowrap().child(text.into())
}

/// How a button looks.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Btn {
    /// The one thing to do next.
    Main,
    /// Anything else.
    Plain,
    /// Plain, for something that loses data or gives up.
    Danger,
    /// Can't be pressed now.
    Off,
}

/// A button with its key. Add `on_click`; one that is [`Btn::Off`] should not get any.
pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>, key: &str, look: Btn) -> Stateful<Div> {
    let (bg, border, text, hint) = match look {
        Btn::Main => (accent(), accent(), bg(), fade(bg(), 0.6)),
        Btn::Plain => (raised(), line(), fg(), dim()),
        Btn::Danger => (raised(), fade(error(), 0.4), error(), fade(error(), 0.7)),
        Btn::Off => (raised(), line(), faint(), faint()),
    };
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .h(px(26.))
        .px(px(8.))
        .rounded(px(4.))
        .bg(bg)
        .border_1()
        .border_color(border)
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(text)
        .whitespace_nowrap()
        .when(look != Btn::Off, |d| d.cursor_pointer().hover(|s| s.opacity(0.85)))
        .child(label.into())
        .when(!key.is_empty(), |d| {
            d.child(div().font_family(MONO).text_size(px(11.)).text_color(hint).child(key.to_string()))
        })
}

/// A two-way switch.
pub fn switch(id: impl Into<ElementId>, on: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .w(px(32.))
        .h(px(18.))
        .p(px(2.))
        .rounded_full()
        .border_1()
        .border_color(line())
        .cursor_pointer()
        .map(|d| if on { d.bg(accent()).justify_end() } else { d.bg(raised()).justify_start() })
        .child(div().size(px(12.)).rounded_full().bg(if on { bg() } else { dim() }))
}

/// A thin bar, `share` of the way full (`0.0..=1.0`). Normal text gets the accent colour.
pub fn meter(share: f32, t: Tone) -> Div {
    let color = if t == Tone::Fg { accent() } else { tone(t) };
    div()
        .w_full()
        .h(px(3.))
        .rounded_full()
        .bg(line())
        .child(div().h_full().rounded_full().w(relative(share.clamp(0., 1.))).bg(color))
}

/// A small heading above a block (`History`).
pub fn heading(text: impl Into<SharedString>) -> Div {
    div().text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(dim()).child(text.into())
}

/// A key and what it does, for the status bar.
pub fn hint(key: impl Into<SharedString>, what: impl Into<SharedString>) -> Div {
    div().flex().flex_none().items_center().gap(px(6.)).child(keycap(key)).child(what.into())
}

/// A message centred in an empty space.
pub fn empty(text: impl Into<SharedString>) -> AnyElement {
    div()
        .flex_1()
        .flex()
        .items_center()
        .justify_center()
        .p_4()
        .text_color(faint())
        .child(text.into())
        .into_any_element()
}

/// True for text that reads better in the number font: dates, amounts, durations.
pub fn is_figure(s: &str) -> bool {
    let mut c = s.trim_start_matches(['+', '-', '•', '[', ' ']).chars();
    // A name can start with a number too (`2019 Subaru`); a month is at most three letters.
    let name =
        s.split(' ').any(|w| w.starts_with(char::is_uppercase) && w.chars().filter(|c| c.is_lowercase()).count() > 2);
    (c.next().is_some_and(|c| c.is_ascii_digit()) && !name) || s == "—"
}

/// `s` with its first letter in upper case.
pub fn sentence(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// A figure with its name, in a small card. For a block of them, use a two-column grid.
pub fn stat(name: impl Into<SharedString>, value: impl Into<SharedString>, t: Tone) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .p_2()
        .rounded(px(4.))
        .bg(raised())
        .border_1()
        .border_color(line())
        .child(div().text_size(px(12.)).text_color(dim()).child(name.into()))
        .child(div().font_family(MONO).text_size(px(12.)).text_color(tone(t)).child(value.into()))
}

/// A figure with its name above it, for a line of them across the right panel.
pub fn figure(name: impl Into<SharedString>, value: impl Into<SharedString>, t: Tone) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(2.))
        .text_size(px(12.))
        .child(div().text_color(dim()).child(name.into()))
        .child(div().font_family(MONO).text_color(tone(t)).child(dates(&value.into())))
}

/// Line `i` of a numbered list in the right panel, counted from 0.
pub fn numbered(i: usize, text: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .gap_2()
        .text_size(px(12.))
        .child(div().w(px(22.)).flex_none().font_family(MONO).text_color(accent()).child(format!("{}.", i + 1)))
        .child(div().flex_1().min_w_0().child(text.into()))
}

#[cfg(test)]
mod tests {
    use super::is_figure;

    #[test]
    fn names_are_not_figures() {
        for s in ["2026-12-14 10:00", "14 Dec 2026", "+12.50 EUR", "3 / 8", "12 days", "—"] {
            assert!(is_figure(s), "{s}");
        }
        for s in ["2019 Subaru Outback", "Drill", ""] {
            assert!(!is_figure(s), "{s}");
        }
    }
}
