//! Weather glyphs: Nerd Font (Material Design weather icons, `nf-md-weather_*`) when
//! `ui.nerd_font` is on, plain one-cell Unicode otherwise. Emoji are never used: they are two
//! cells wide in most terminals and would break the graph's columns.

use idazmahai_core::feeds::{PrecipKind, Sky};
use idazmahai_engine::icon::Icon;

/// The glyph for an icon.
pub fn glyph(i: Icon, nerd: bool) -> &'static str {
    if !nerd {
        return i.plain();
    }
    match i {
        Icon::Sky { sky, night } => match sky {
            Sky::Clear if night => "\u{f0594}",        // weather_night
            Sky::Clear => "\u{f0599}",                 // weather_sunny
            Sky::PartlyCloudy if night => "\u{f0f31}", // weather_night_partly_cloudy
            Sky::PartlyCloudy => "\u{f0595}",          // weather_partly_cloudy
            Sky::Cloudy => "\u{f0590}",                // weather_cloudy
            Sky::Fog => "\u{f0591}",                   // weather_fog
            Sky::Drizzle => "\u{f0597}",               // weather_rainy
            Sky::Rain => "\u{f0596}",                  // weather_pouring
            Sky::Sleet => "\u{f067f}",                 // weather_snowy_rainy
            Sky::Snow => "\u{f0598}",                  // weather_snowy
            Sky::Thunderstorm => "\u{f067e}",          // weather_lightning_rainy
        },
        Icon::Rain => "\u{f0597}",     // weather_rainy
        Icon::Wind => "\u{f059d}",     // weather_windy
        Icon::Humidity => "\u{f058e}", // water_percent
        Icon::Updated => "\u{f0450}",  // refresh
        Icon::Sunrise => "\u{f059c}",  // weather_sunset_up
        Icon::Sunset => "\u{f059b}",   // weather_sunset_down
    }
}

/// The glyph inside a precipitation bar.
pub fn precip(k: PrecipKind, nerd: bool) -> &'static str {
    match (k, nerd) {
        (PrecipKind::Rain, true) => "\u{f058c}",    // water
        (PrecipKind::Snow, true) => "\u{f0717}",    // snowflake
        (PrecipKind::Thunder, true) => "\u{f140b}", // lightning_bolt
        (PrecipKind::Rain, false) => "╎",
        (PrecipKind::Snow, false) => "*",
        (PrecipKind::Thunder, false) => "ϟ",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use unicode_width::UnicodeWidthStr;

    /// Every fallback is one cell wide, so the graph's columns stay aligned.
    #[test]
    fn fallbacks_are_one_cell() {
        for s in Sky::ALL {
            for night in [false, true] {
                assert_eq!(glyph(Icon::Sky { sky: *s, night }, false).width(), 1, "{s:?}");
            }
        }
        for k in PrecipKind::ALL {
            assert_eq!(precip(*k, false).width(), 1, "{k:?}");
            assert_eq!(precip(*k, true).width(), 1, "{k:?}");
        }
    }
}
