//! Small pictures that go with a value, by meaning. An interface with an icon font or image set
//! maps them itself; [`Icon::plain`] is a one-character stand-in for the ones that have one.

use idazmahai_core::feeds::Sky;

/// What a picture stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    /// The sky; `night` picks the moon for a clear night.
    Sky {
        /// The conditions.
        sky: Sky,
        /// Before sunrise or after sunset.
        night: bool,
    },
    /// Precipitation.
    Rain,
    /// Wind.
    Wind,
    /// Humidity.
    Humidity,
    /// When the data was last updated.
    Updated,
    /// Sunrise.
    Sunrise,
    /// Sunset.
    Sunset,
}

impl Icon {
    /// Plain Unicode for the icon, empty if there is no good character for it. Never an emoji:
    /// those are two cells wide in fixed-width text.
    pub fn plain(self) -> &'static str {
        match self {
            Icon::Sky { sky, night } => match sky {
                Sky::Clear if night => "☾",
                Sky::Clear => "☀",
                Sky::PartlyCloudy | Sky::Cloudy => "☁",
                Sky::Fog => "≡",
                Sky::Drizzle | Sky::Rain | Sky::Sleet => "☂",
                Sky::Snow => "❄",
                Sky::Thunderstorm => "ϟ",
            },
            Icon::Sunrise => "↑☀",
            Icon::Sunset => "↓☀",
            Icon::Rain | Icon::Wind | Icon::Humidity | Icon::Updated => "",
        }
    }
}
