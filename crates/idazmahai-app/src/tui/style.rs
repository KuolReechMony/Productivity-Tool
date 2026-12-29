//! Colours and key hints: every key is shown as a green `[key]`
//! followed by its action in the normal text colour.

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

use idazmahai_engine::screen::Tone;

/// Background.
pub const BG: Color = Color::Rgb(0x0E, 0x14, 0x16);
/// Bars and headers.
pub const SURFACE: Color = Color::Rgb(0x16, 0x1D, 0x1E);
/// Selected row.
pub const SURFACE_HI: Color = Color::Rgb(0x1E, 0x26, 0x28);
/// Text.
pub const FG: Color = Color::Rgb(0xDD, 0xE4, 0xE5);
/// Secondary text.
pub const DIM: Color = Color::Rgb(0x85, 0x93, 0x97);
/// Borders.
pub const BORDER: Color = Color::Rgb(0x3C, 0x49, 0x4C);
/// Focus, active module.
pub const ACCENT: Color = Color::Rgb(0x2F, 0xD9, 0xF4);
/// Errors, overdue, `-` lines.
pub const ERROR: Color = Color::Rgb(0xFF, 0x6B, 0x6B);
/// Warnings, waiting.
pub const WARN: Color = Color::Rgb(0xFA, 0xCC, 0x15);
/// The away side of a match.
pub const AWAY: Color = Color::Rgb(0xF4, 0x72, 0xB6);
/// Done, valid, `+` lines.
pub const OK: Color = Color::Rgb(0x4A, 0xDE, 0x80);
/// Key labels.
pub const KEY: Color = OK;

/// Foreground style.
pub fn fg(c: Color) -> Style {
    Style::new().fg(c)
}

/// The colour of a tone.
pub fn tone(t: Tone) -> Color {
    match t {
        Tone::Fg => FG,
        Tone::Dim => DIM,
        Tone::Accent => ACCENT,
        Tone::Ok => OK,
        Tone::Warn => WARN,
        Tone::Error => ERROR,
        Tone::Away => AWAY,
    }
}

/// `[key]` in green and bold.
pub fn key(k: &str) -> Span<'static> {
    Span::styled(format!("[{k}]"), fg(KEY).add_modifier(Modifier::BOLD))
}

/// `[k] action  [k] action …` with actions in `text` colour.
pub fn keys(pairs: &[(&str, &str)], text: Color) -> Vec<Span<'static>> {
    let mut out = vec![];
    for (i, (k, a)) in pairs.iter().enumerate() {
        if i > 0 {
            out.push(Span::raw("  "));
        }
        out.push(key(k));
        out.push(Span::styled(format!(" {a}"), fg(text)));
    }
    out
}

/// A whole line of key hints.
pub fn key_line(pairs: &[(&str, &str)], text: Color) -> Line<'static> {
    Line::from(keys(pairs, text))
}
