//! Weather glyphs: Nerd Font (Material Design weather icons, `nf-md-weather_*`) when
//! `ui.nerd_font` is on, plain one-cell Unicode otherwise. Emoji are never used: they are two
//! cells wide in most terminals and would break the graph's columns.

use idazmahai_core::feeds::{PrecipKind, Sky};

/// The glyph for a sky; `night` picks the moon for a clear night.
pub fn sky(s: Sky, night: bool, nerd: bool) -> &'static str {
    match (s, nerd) {
        (Sky::Clear, true) if night => "\u{f0594}",        // weather_night
        (Sky::Clear, true) => "\u{f0599}",                 // weather_sunny
        (Sky::PartlyCloudy, true) if night => "\u{f0f31}", // weather_night_partly_cloudy
        (Sky::PartlyCloudy, true) => "\u{f0595}",          // weather_partly_cloudy
        (Sky::Cloudy, true) => "\u{f0590}",                // weather_cloudy
        (Sky::Fog, true) => "\u{f0591}",                   // weather_fog
        (Sky::Drizzle, true) => "\u{f0597}",               // weather_rainy
        (Sky::Rain, true) => "\u{f0596}",                  // weather_pouring
        (Sky::Sleet, true) => "\u{f067f}",                 // weather_snowy_rainy
        (Sky::Snow, true) => "\u{f0598}",                  // weather_snowy
        (Sky::Thunderstorm, true) => "\u{f067e}",          // weather_lightning_rainy
        (Sky::Clear, false) if night => "☾",
        (Sky::Clear, false) => "☀",
        (Sky::PartlyCloudy | Sky::Cloudy, false) => "☁",
        (Sky::Fog, false) => "≡",
        (Sky::Drizzle | Sky::Rain | Sky::Sleet, false) => "☂",
        (Sky::Snow, false) => "❄",
        (Sky::Thunderstorm, false) => "ϟ",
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

/// Sunrise and sunset.
pub fn sun(rise: bool, nerd: bool) -> &'static str {
    match (rise, nerd) {
        (true, true) => "\u{f059c}",  // weather_sunset_up
        (false, true) => "\u{f059b}", // weather_sunset_down
        (true, false) => "↑☀",
        (false, false) => "↓☀",
    }
}

/// Small labels for the details pane: feels-like, rain, wind, humidity, updated.
pub fn label(what: &str, nerd: bool) -> &'static str {
    if !nerd {
        return "";
    }
    match what {
        "feels" => "\u{f050f} ",    // thermometer
        "rain" => "\u{f0597} ",     // weather_rainy
        "wind" => "\u{f059d} ",     // weather_windy
        "humidity" => "\u{f058e} ", // water_percent
        "updated" => "\u{f0450} ",  // refresh
        _ => "",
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
                assert_eq!(sky(*s, night, false).width(), 1, "{s:?}");
            }
        }
        for k in PrecipKind::ALL {
            assert_eq!(precip(*k, false).width(), 1, "{k:?}");
            assert_eq!(precip(*k, true).width(), 1, "{k:?}");
        }
    }
}
