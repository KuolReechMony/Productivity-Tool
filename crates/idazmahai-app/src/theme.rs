//! Colours, fonts and sizes. Every screen takes them from here.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

use gpui_kit::component::theme::{Theme, ThemeMode};
use gpui_kit::{App, Hsla, Pixels, Rgba, px, rgb};
use idazmahai_core::time::Date;
use idazmahai_engine::screen::Tone;

/// Text font.
pub const SANS: &str = "Hanken Grotesk";
/// Font for dates, numbers and keys.
pub const MONO: &str = "JetBrains Mono";

/// What the user can choose about the look, each as the place of the chosen option. It is the
/// same for the whole app, like the colours, so it is kept here and not in the window.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    /// The colours.
    Theme,
    /// The height of a table's rows.
    RowHeight,
    /// The size of the text.
    TextSize,
    /// The numbers beside a table's rows.
    RowNumbers,
    /// How dates are written.
    Dates,
}

static CHOSEN: [AtomicUsize; 5] = [const { AtomicUsize::new(0) }; 5];

impl Choice {
    /// Every choice, in the order they are offered.
    pub const ALL: [Choice; 5] =
        [Choice::Theme, Choice::RowHeight, Choice::TextSize, Choice::RowNumbers, Choice::Dates];
    /// What can be chosen, as it is written in `config.toml`. The first is the default.
    pub fn options(self) -> &'static [&'static str] {
        match self {
            Choice::Theme => &["slate dark", "carbon", "warm ink"],
            Choice::RowHeight => &["compact", "comfortable"],
            Choice::TextSize => &["13", "12", "14"],
            Choice::RowNumbers => &["none", "relative", "absolute"],
            Choice::Dates => &["YYYY-MM-DD", "DD/MM/YYYY", "D MMM YYYY"],
        }
    }
    /// The place of the chosen option.
    pub fn chosen(self) -> usize {
        CHOSEN[self as usize].load(Relaxed)
    }
    /// Chooses an option. Draw everything again, and call [`apply`] after changing the colours.
    pub fn choose(self, i: usize) {
        CHOSEN[self as usize].store(i.min(self.options().len() - 1), Relaxed);
    }
}

/// The colour of the chosen theme.
fn pick(of: [u32; 3]) -> u32 {
    of[Choice::Theme.chosen()]
}

/// Height of a table row.
pub fn row_height() -> Pixels {
    px([32., 40.][Choice::RowHeight.chosen()])
}

static NARROW: AtomicBool = AtomicBool::new(false);

/// Notes how wide the window is, before anything in it is drawn.
pub fn measure(width: Pixels) {
    NARROW.store(width < px(900.), Relaxed);
}

/// The window is half of a scaled screen: forms take two columns instead of three.
pub fn narrow() -> bool {
    NARROW.load(Relaxed)
}

/// Size of ordinary text.
pub fn text_size() -> Pixels {
    px([13., 12., 14.][Choice::TextSize.chosen()])
}

/// `text` with its dates (`2026-12-14`) written the chosen way. Inputs always take and show
/// `2026-12-14`.
pub fn dates(text: &str) -> String {
    let how = Choice::Dates.chosen();
    if how == 0 {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        // A date, and not the middle of a longer number.
        let after_digit = out.ends_with(|c: char| c.is_ascii_digit());
        let day = rest.get(..10).filter(|d| !after_digit && d.as_bytes()[4] == b'-' && d.as_bytes()[7] == b'-');
        if let Some(d) = day.and_then(|d| d.parse::<Date>().ok()) {
            out += &d.strftime(if how == 1 { "%d/%m/%Y" } else { "%-d %b %Y" }).to_string();
            rest = &rest[10..];
        } else {
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}

/// Height of a one-line input, a table's header and other bars of one line.
pub const ROW: Pixels = px(32.);
/// Height of the top bar.
pub const TOP_BAR: Pixels = px(36.);
/// Height of the status bar.
pub const STATUS_BAR: Pixels = px(28.);
/// Width of the icon rail.
pub const RAIL: Pixels = px(48.);

macro_rules! colors {
    ($($(#[$doc:meta])* $name:ident = $hex:expr;)*) => {
        $($(#[$doc])* pub fn $name() -> Rgba { rgb(pick($hex)) })*
    };
}

colors! {
    /// Window background.
    bg = [0x0E0E10, 0x000000, 0x12100E];
    /// Panels: the table, the details, cards.
    panel = [0x1B1B1D, 0x121212, 0x1E1B18];
    /// Bars: top, tabs, table header, status, rail.
    bar = [0x131315, 0x0A0A0A, 0x171411];
    /// Raised things on a panel: inputs, buttons, badges.
    raised = [0x1F1F21, 0x1A1A1A, 0x24201C];
    /// Lines.
    line = [0x2A2A2B, 0x2A2A2A, 0x332E29];
    /// Selected row.
    selected = [0x212833, 0x262626, 0x33291B];
    /// Text.
    fg = [0xE4E2E4, 0xEDEDED, 0xEDE6DC];
    /// Secondary text.
    dim = [0x9E9EA6, 0xA1A1A1, 0xA89F93];
    /// Placeholders and things that can't be used now.
    faint = [0x71717A, 0x737373, 0x7D756B];
    /// Focus, the main button, the current module.
    accent = [0xB9C7E0, 0xF5F5F5, 0xE8B04B];
    /// Errors, overdue, expenses.
    error = [0xF87171, 0xF87171, 0xF87171];
    /// Background of an input with an error.
    error_bg = [0x2D1618, 0x2D1618, 0x33191A];
    /// Warnings, waiting.
    warn = [0xFBBF24, 0xFBBF24, 0xFB923C];
    /// Done, income, on.
    ok = [0x4ADE80, 0x4ADE80, 0x86C06C];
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
        t.font_size = text_size();
        t.mono_font_size = px(12.);
        t.radius = px(4.);
        t.radius_lg = px(4.);
        t.shadow = false;
        let mut code = (*t.highlight_theme).clone();
        code.style.editor_background = Some(raised().into());
        code.style.editor_gutter_background = Some(bar().into());
        code.style.editor_active_line = Some(Hsla::from(fade(selected(), 0.6)));
        t.highlight_theme = std::sync::Arc::new(code);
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
