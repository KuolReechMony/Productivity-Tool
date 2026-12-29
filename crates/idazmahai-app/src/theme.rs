//! Colours, fonts and sizes. Every screen takes them from here.

use gpui_kit::component::theme::{Theme, ThemeMode};
use gpui_kit::{App, Hsla, Pixels, Rgba, px, rgb};
use idazmahai_engine::screen::Tone;

/// Text font.
pub const SANS: &str = "Hanken Grotesk";
/// Font for dates, numbers and keys.
pub const MONO: &str = "JetBrains Mono";

/// Height of a table row and of a one-line input.
pub const ROW: Pixels = px(32.);
/// Height of the top bar.
pub const TOP_BAR: Pixels = px(36.);
/// Height of the status bar.
pub const STATUS_BAR: Pixels = px(28.);
/// Width of the icon rail.
pub const RAIL: Pixels = px(48.);

macro_rules! colors {
    ($($(#[$doc:meta])* $name:ident = $hex:literal;)*) => {
        $($(#[$doc])* pub fn $name() -> Rgba { rgb($hex) })*
    };
}

colors! {
    /// Window background.
    bg = 0x0E0E10;
    /// Panels: the table, the details, cards.
    panel = 0x1B1B1D;
    /// Bars: top, tabs, table header, status, rail.
    bar = 0x131315;
    /// Raised things on a panel: inputs, buttons, badges.
    raised = 0x1F1F21;
    /// Lines.
    line = 0x2A2A2B;
    /// Selected row.
    selected = 0x212833;
    /// Text.
    fg = 0xE4E2E4;
    /// Secondary text.
    dim = 0x9E9EA6;
    /// Placeholders and things that can't be used now.
    faint = 0x71717A;
    /// Focus, the main button, the current module.
    accent = 0xB9C7E0;
    /// Errors, overdue, expenses.
    error = 0xF87171;
    /// Background of an input with an error.
    error_bg = 0x2D1618;
    /// Warnings, waiting.
    warn = 0xFBBF24;
    /// Done, income, on.
    ok = 0x4ADE80;
}

/// `c` at `a` opacity.
pub fn fade(c: Rgba, a: f32) -> Rgba {
    Rgba { a, ..c }
}

/// The colour of a tone.
pub fn tone(t: Tone) -> Rgba {
    match t {
        Tone::Fg => fg(),
        Tone::Dim | Tone::Away => dim(),
        Tone::Accent => accent(),
        Tone::Ok => ok(),
        Tone::Warn => warn(),
        Tone::Error => error(),
    }
}

/// Gives the input widgets the app's colours.
pub fn apply(cx: &mut App) {
    Theme::change(ThemeMode::Dark, None, cx);
    Theme::update(cx, |t| {
        t.font_family = SANS.into();
        t.mono_font_family = MONO.into();
        t.font_size = px(13.);
        t.mono_font_size = px(12.);
        t.radius = px(4.);
        t.radius_lg = px(4.);
        t.shadow = false;
        let c = &mut t.colors;
        c.background = bg().into();
        c.foreground = fg().into();
        c.muted = bar().into();
        c.muted_foreground = faint().into();
        c.border = line().into();
        c.input = line().into();
        c.ring = accent().into();
        c.caret = accent().into();
        c.selection = Hsla::from(fade(accent(), 0.25));
        c.primary = accent().into();
        c.primary_foreground = bg().into();
        c.link = accent().into();
        c.popover = panel().into();
        c.popover_foreground = fg().into();
        c.accent = selected().into();
        c.accent_foreground = fg().into();
        c.scrollbar_thumb = Hsla::from(fade(faint(), 0.5));
    });
}
