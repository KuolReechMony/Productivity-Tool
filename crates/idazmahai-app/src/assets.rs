//! The fonts and icons built into the app. Icons are Google's Material Symbols (Apache-2.0),
//! fonts are Hanken Grotesk and JetBrains Mono (OFL), flags are flag-icons (MIT); the licences are beside the files.

use std::borrow::Cow;

use gpui_kit::{App, AssetSource, Result, SharedString};

macro_rules! icons {
    ($($name:literal),* $(,)?) => {
        /// The file behind an icon path (`icons/lock.svg`).
        fn icon(path: &str) -> Option<&'static [u8]> {
            match path {
                $(concat!("icons/", $name, ".svg") => Some(include_bytes!(concat!("../assets/icons/", $name, ".svg"))),)*
                _ => None,
            }
        }
    };
}

macro_rules! flags {
    ($($code:literal),* $(,)?) => {
        /// The file behind a flag path (`flags/es.svg`), from the flags every app shares.
        fn flag(path: &str) -> Option<&'static [u8]> {
            match path {
                $(concat!("flags/", $code, ".svg") => {
                    Some(include_bytes!(concat!("../../../assets/flags/", $code, ".svg")))
                })*
                _ => None,
            }
        }
    };
}

flags!(
    "ar", "at", "au", "be", "br", "ca", "cd", "ch", "ci", "cl", "cm", "co", "de", "dk", "dz", "ec", "eg", "es", "fr",
    "gb-eng", "gb-sct", "gb-wls", "gh", "hr", "it", "jp", "ke", "kr", "ma", "mx", "ng", "nl", "no", "pe", "pl", "pt",
    "py", "rs", "se", "sn", "ss", "tn", "tr", "ua", "us", "uy", "za",
);

icons!(
    "add",
    "arrow_downward",
    "arrow_upward",
    "bedtime",
    "calendar_today",
    "check",
    "check_box",
    "check_box_outline_blank",
    "checklist",
    "chevron_left",
    "chevron_right",
    "close",
    "cloud",
    "content_copy",
    "drag_indicator",
    "event",
    "expand_more",
    "foggy",
    "inventory_2",
    "link",
    "lock",
    "menu_book",
    "movie",
    "notifications",
    "partly_cloudy_day",
    "payments",
    "person",
    "rainy",
    "restaurant",
    "rss_feed",
    "save",
    "school",
    "search",
    "settings",
    "sunny",
    "sync",
    "thunderstorm",
    "timer",
    "visibility",
    "visibility_off",
    "warning",
    "weather_snowy",
    "work",
);

/// The app's own icons, then the ones the input widgets bring.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match icon(path).or_else(|| flag(path)) {
            Some(b) => Ok(Some(Cow::Borrowed(b))),
            None => gpui_kit::assets::Assets.load(path),
        }
    }
    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        gpui_kit::assets::Assets.list(path)
    }
}

/// Makes the built-in fonts available.
pub fn load_fonts(cx: &App) -> Result<()> {
    macro_rules! fonts {
        ($($f:literal),*) => { vec![$(Cow::Borrowed(include_bytes!(concat!("../assets/fonts/", $f, ".ttf")).as_slice())),*] };
    }
    cx.text_system().add_fonts(fonts![
        "HankenGrotesk-Regular",
        "HankenGrotesk-Medium",
        "HankenGrotesk-SemiBold",
        "HankenGrotesk-Italic",
        "HankenGrotesk-SemiBoldItalic",
        "JetBrainsMono-Regular",
        "JetBrainsMono-Medium",
        "JetBrainsMono-SemiBold"
    ])
}
