//! How the window opens: filling the screen, and never narrower than half of it.

use std::time::Duration;

use gpui_kit::{App, Bounds, Pixels, Size, TitlebarOptions, Window, WindowBounds, WindowOptions, point, px, size};

/// Half of a 1920 pixels wide screen, for when the screen isn't known.
const HALF: Size<Pixels> = size(px(960.), px(600.));

/// Where the window opens on a screen, and the smallest it can be made.
///
/// A 16:10 screen (1920x1200) is always filled whole. Others (1920x1080) start with a maximized
/// window that can go down to half their width, so that it fits beside another one. Sizes are in
/// the screen's own scale: at 125 %, half of a 1920x1080 screen is 768 wide.
fn opening(screen: Bounds<Pixels>) -> (WindowBounds, Size<Pixels>) {
    let s = screen.size;
    let least = size(s.width / 2., HALF.height.min(s.height * 0.6));
    if s.height / s.width >= 0.6 {
        return (WindowBounds::Fullscreen(screen), least);
    }
    // What it goes back to when it is no longer maximized.
    let back = size(s.width * 0.75, s.height * 0.8);
    let corner = point(s.width * 0.125, s.height * 0.1);
    (WindowBounds::Maximized(Bounds::new(screen.origin + corner, back)), least)
}

/// The options of the app's one window.
pub fn options(cx: &App) -> WindowOptions {
    // Wayland doesn't say which screen is the main one.
    let screen = cx.primary_display().or_else(|| cx.displays().into_iter().next());
    let (bounds, least) = match screen {
        Some(d) if d.bounds().size.width > px(0.) => opening(d.bounds()),
        _ => (WindowBounds::Maximized(Bounds::centered(None, size(px(1440.), px(900.)), cx)), HALF),
    };
    WindowOptions {
        window_bounds: Some(bounds),
        window_min_size: Some(least),
        titlebar: Some(TitlebarOptions { title: Some("Idazmahai".into()), ..Default::default() }),
        app_id: Some("idazmahai".into()),
        icon: icon(),
        ..Default::default()
    }
}

/// Fills the screen on X11, where a window manager ignores what is asked before the window shows.
pub fn fill_screen(window: &mut Window, cx: &mut App) {
    if !cfg!(target_os = "linux") {
        return;
    }
    let whole = matches!(options(cx).window_bounds, Some(WindowBounds::Fullscreen(_)));
    window
        .spawn(cx, async move |cx| {
            cx.background_executor().timer(Duration::from_millis(150)).await;
            cx.update(|window, _| {
                if whole && !window.is_fullscreen() {
                    window.toggle_fullscreen();
                } else if !whole && !window.is_maximized() {
                    window.zoom_window();
                }
            })
            .ok();
        })
        .detach();
}

/// The icon for X11. Wayland takes it from the desktop file, Windows from the program.
#[cfg(target_os = "linux")]
fn icon() -> Option<std::sync::Arc<image::RgbaImage>> {
    let png = include_bytes!("../assets/app/idazmahai.png");
    image::load_from_memory(png).ok().map(|i| std::sync::Arc::new(i.into_rgba8()))
}

#[cfg(not(target_os = "linux"))]
fn icon() -> Option<std::sync::Arc<image::RgbaImage>> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on(w: f32, h: f32) -> (WindowBounds, Size<Pixels>) {
        opening(Bounds::new(point(px(0.), px(0.)), size(px(w), px(h))))
    }

    #[test]
    fn half_of_a_wide_screen_is_the_least() {
        let (bounds, least) = on(1920., 1080.);
        assert!(matches!(bounds, WindowBounds::Maximized(_)));
        assert_eq!(least, size(px(960.), px(600.)));
        // The same screen at 125 %.
        assert_eq!(on(1536., 864.).1.width, px(768.));
    }

    #[test]
    fn a_taller_screen_is_always_filled() {
        assert!(matches!(on(1920., 1200.).0, WindowBounds::Fullscreen(_)));
        assert!(matches!(on(1280., 800.).0, WindowBounds::Fullscreen(_)));
    }

    #[test]
    fn the_icon_can_be_read() {
        assert_eq!(icon().is_some(), cfg!(target_os = "linux"));
    }
}
