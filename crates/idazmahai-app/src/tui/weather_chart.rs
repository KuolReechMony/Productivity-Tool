//! The weather day graph (`design/01-ui.md` §10.10): one day, left to right.
//!
//! ```text
//!  ━ temp °C   ● max 7.2°   ○ min 2.1°   █ rain mm   ┊ now
//!    8° ⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⣀⠤⠒●7.2°⠢⢄⡀        ← braille temperature line
//!    5° ⠀⠀⠀⣀⡠⠤⠒⠊⠁⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠈⠑⠢⣀       night hours on a darker background,
//!    2° ○2.1°⠉⠀⠀⠀⠀⠀ ┊                       daylight lighter
//!   2mm             ▃ █▆
//!     0          ▁▄ ϟ ██ ▂                ← rain bars with a rain / snow / thunder glyph
//!       00    03    06    09    12    15    18    21
//! ```
//!
//! Everything is drawn into the buffer cell by cell: backgrounds for night and day first, the
//! `now` line, the temperature line, the max/min markers, then the bars and the axes.

use idazmahai_core::feeds::PrecipKind;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};

use super::icons;
use super::screen::Canvas;
use super::style::{ACCENT, BG, DIM, WARN};

/// Background of the hours before sunrise and after sunset.
pub const NIGHT: Color = Color::Rgb(0x08, 0x0C, 0x0E);
/// Background of daylight hours.
pub const DAY: Color = Color::Rgb(0x23, 0x2F, 0x33);
/// The temperature line.
pub const TEMP: Color = Color::Rgb(0xFF, 0xB0, 0x5C);
/// The day's maximum.
pub const HOT: Color = Color::Rgb(0xFF, 0x6B, 0x6B);
/// The day's minimum.
pub const COLD: Color = Color::Rgb(0x6C, 0xB4, 0xFF);
/// Snow bars.
pub const SNOW: Color = Color::Rgb(0xE6, 0xF0, 0xFF);
/// Thunderstorm bars.
pub const THUNDER: Color = Color::Rgb(0xC0, 0x8C, 0xFF);

/// One hour of the graph, already in display units.
#[derive(Debug, Clone, PartialEq)]
pub struct Hour {
    /// Local clock hour (0–23), for the axis.
    pub label: u8,
    /// Temperature in the chart's unit.
    pub temp: f64,
    /// Precipitation in mm.
    pub mm: f64,
    /// Chance of precipitation, 0–100.
    pub prob: u8,
    /// What falls (rain, snow, thunder), if anything.
    pub kind: Option<PrecipKind>,
}

/// One day's graph. Positions (`sunrise`, `sunset`, `now`) are in hours from the start of the
/// first hour, so `7.5` is half past the eighth hour shown.
#[derive(Debug, Clone, PartialEq)]
pub struct DayChart {
    /// The hours, in order (usually 24; 23 or 25 on clock-change days).
    pub hours: Vec<Hour>,
    /// Sunrise, if known for this day.
    pub sunrise: Option<f64>,
    /// Sunset, if known for this day.
    pub sunset: Option<f64>,
    /// The current time, on today's graph.
    pub now: Option<f64>,
    /// `°C` or `°F`.
    pub unit: &'static str,
    /// Nerd Font glyphs.
    pub nerd: bool,
}

const BARS: [&str; 7] = ["▁", "▂", "▃", "▄", "▅", "▆", "▇"];

/// A rain scale ceiling: the first of 1, 2, 5, 10, 20, 50… mm at or above `mm`.
fn nice_ceiling(mm: f64) -> f64 {
    let mut base = 1.0;
    loop {
        for m in [1.0, 2.0, 5.0] {
            if m * base >= mm {
                return m * base;
            }
        }
        base *= 10.0;
    }
}

fn put(buf: &mut Buffer, x: u16, y: u16, s: &str, style: Style) {
    if let Some(c) = buf.cell_mut((x, y)) {
        c.set_symbol(s).set_style(style);
    }
}

fn blank(buf: &Buffer, x: u16, y: u16) -> bool {
    buf.cell((x, y)).is_some_and(|c| c.symbol() == " ")
}

impl DayChart {
    fn extremes(&self) -> Option<(usize, usize)> {
        let temps = self.hours.iter().map(|h| h.temp);
        let max = temps.clone().fold(f64::MIN, f64::max);
        let min = temps.fold(f64::MAX, f64::min);
        let imax = self.hours.iter().position(|h| h.temp == max)?;
        let imin = self.hours.iter().position(|h| h.temp == min)?;
        Some((imax, imin))
    }

    fn deg(&self, t: f64) -> String {
        format!("{t:.1}°")
    }
}

impl Canvas for DayChart {
    fn draw(&self, area: Rect, buf: &mut Buffer) {
        let n = self.hours.len();
        if n == 0 {
            return;
        }
        if area.width < 30 || area.height < 9 {
            buf.set_stringn(area.x, area.y, "make the window larger to see the graph", area.width as usize, fg(DIM));
            return;
        }
        let Some((imax, imin)) = self.extremes() else { return };
        let (tmax, tmin) = (self.hours[imax].temp, self.hours[imin].temp);

        // Layout: legend, temperature plot, rain bars, hour axis.
        let lm: u16 = 6;
        let x0 = area.x + lm;
        let pw = area.width - lm - 1;
        let axis = area.y + area.height - 1;
        let rh = ((area.height - 2) / 4).clamp(2, 7);
        let ry = axis - rh;
        let ty = area.y + 1;
        let th = ry - ty;
        let span = |i: usize| (x0 + (i * pw as usize / n) as u16, x0 + ((i + 1) * pw as usize / n) as u16);
        let col_at = |pos: f64| x0 + ((pos * pw as f64 / n as f64).floor() as u16).min(pw - 1);

        // Night and day.
        if let (Some(rise), Some(set)) = (self.sunrise, self.sunset) {
            for x in x0..x0 + pw {
                let f = ((x - x0) as f64 + 0.5) * n as f64 / pw as f64;
                let bg = if f >= rise && f < set { DAY } else { NIGHT };
                for y in ty..axis {
                    if let Some(c) = buf.cell_mut((x, y)) {
                        c.set_bg(bg);
                    }
                }
            }
        }

        // Now.
        if let Some(now) = self.now {
            let x = col_at(now);
            for y in ty..axis {
                put(buf, x, y, "┊", fg(DIM));
            }
        }

        // Temperature line in braille: 2 × 4 dots per cell.
        let pad = (tmax - tmin).max(2.0);
        let (lo, hi) = (tmin - pad * 0.15, tmax + pad * 0.3);
        let (w, h) = (pw as usize * 2, th as usize * 4);
        let temp_at = |pos: f64| {
            let p = (pos - 0.5).clamp(0.0, (n - 1) as f64);
            let (i, frac) = (p.floor() as usize, p.fract());
            let a = self.hours[i].temp;
            let b = self.hours[(i + 1).min(n - 1)].temp;
            a + (b - a) * frac
        };
        let dot_y = |t: f64| (((hi - t) / (hi - lo)) * (h - 1) as f64).round().clamp(0.0, (h - 1) as f64) as usize;
        let mut dots = vec![vec![false; w]; h];
        let mut prev: Option<usize> = None;
        for dx in 0..w {
            let y = dot_y(temp_at((dx as f64 + 0.5) / w as f64 * n as f64));
            let (a, b) = prev.map_or((y, y), |p| (p.min(y), p.max(y)));
            // Fill the gap from the previous column so steep changes stay connected.
            for row in dots.iter_mut().take(b + 1).skip(a) {
                row[dx] = true;
            }
            dots[y][dx] = true;
            prev = Some(y);
        }
        for cy in 0..th as usize {
            for cx in 0..pw as usize {
                let mut bits = 0u32;
                for (r, row_bits) in [(0, [0, 3]), (1, [1, 4]), (2, [2, 5]), (3, [6, 7])] {
                    for (c, bit) in row_bits.iter().enumerate() {
                        if dots[cy * 4 + r][cx * 2 + c] {
                            bits |= 1 << bit;
                        }
                    }
                }
                if bits != 0 {
                    let ch = char::from_u32(0x2800 + bits).unwrap_or(' ');
                    put(buf, x0 + cx as u16, ty + cy as u16, &ch.to_string(), fg(TEMP));
                }
            }
        }

        // Max and min: different dots and colours, value next to them.
        let mark = |buf: &mut Buffer, i: usize, glyph: &str, color: Color| {
            let pos = i as f64 + 0.5;
            let x = col_at(pos);
            let y = ty + (dot_y(self.hours[i].temp) / 4) as u16;
            let style = fg(color).add_modifier(Modifier::BOLD);
            put(buf, x, y, glyph, style);
            let label = self.deg(self.hours[i].temp);
            let len = label.chars().count() as u16;
            let lx = if x + 1 + len <= x0 + pw { x + 1 } else { x.saturating_sub(len) };
            buf.set_string(lx, y, &label, style);
        };
        if imax != imin {
            mark(buf, imin, "○", COLD);
        }
        mark(buf, imax, "●", HOT);

        // Temperature scale on the left.
        for row in [0, th / 2, th - 1] {
            let t = hi - ((row as f64 * 4.0 + 1.5) / (h - 1) as f64) * (hi - lo);
            buf.set_string(area.x, ty + row, format!("{:>4.0}°", t), fg(DIM));
        }

        // Rain bars, scaled to a round ceiling.
        let top = nice_ceiling(self.hours.iter().map(|h| h.mm).fold(0.0, f64::max).max(1.0));
        let eighths = rh as f64 * 8.0;
        for (i, hr) in self.hours.iter().enumerate() {
            if hr.mm <= 0.0 {
                continue;
            }
            let (xs, xe) = span(i);
            let gap = u16::from(xe - xs >= 3);
            let color = match hr.kind {
                Some(PrecipKind::Snow) => SNOW,
                Some(PrecipKind::Thunder) => THUNDER,
                _ => ACCENT,
            };
            let mut style = fg(color);
            if hr.prob < 30 {
                style = style.add_modifier(Modifier::DIM);
            }
            let e = ((hr.mm / top) * eighths).round().clamp(1.0, eighths) as u16;
            let (full, part) = (e / 8, e % 8);
            for x in xs + gap..xe.max(xs + gap + 1) {
                for k in 0..full {
                    put(buf, x, axis - 1 - k, "█", style);
                }
                if part > 0 {
                    put(buf, x, axis - 1 - full, BARS[part as usize - 1], style);
                }
            }
            if let Some(kind) = hr.kind {
                let x = (xs + gap + xe.max(xs + gap + 1) - 1) / 2;
                let glyph = icons::precip(kind, self.nerd);
                if full >= 1 {
                    // Inside the bar, in reverse colours.
                    put(buf, x, axis - full, glyph, Style::default().fg(BG).bg(color));
                } else if axis - 1 - full > ry {
                    put(buf, x, axis - 2, glyph, fg(color));
                }
            }
        }
        buf.set_string(area.x, ry, format!("{:>3}mm", top), fg(DIM));
        buf.set_string(area.x, axis - 1, format!("{:>5}", 0), fg(DIM));

        // Hour axis: as many labels as fit, on round hours.
        let step = [1, 2, 3, 4, 6, 12].into_iter().find(|k| n.div_ceil(*k) * 4 <= pw as usize).unwrap_or(12);
        for (i, hr) in self.hours.iter().enumerate() {
            if (hr.label as usize).is_multiple_of(step) {
                let x = span(i).0;
                if x + 2 <= x0 + pw {
                    buf.set_string(x, axis, format!("{:02}", hr.label), fg(DIM));
                }
            }
        }
        for (pos, rise) in [(self.sunrise, true), (self.sunset, false)] {
            let Some(p) = pos else { continue };
            let x = col_at(p);
            let g = icons::sun(rise, self.nerd);
            let wide = g.chars().count() as u16;
            if (0..wide).all(|d| blank(buf, x + d, axis)) {
                buf.set_string(x, axis, g, fg(WARN));
            }
        }

        // Legend.
        let legend: Vec<(String, Color)> = vec![
            (format!("━ temp {}", self.unit), TEMP),
            (format!("● max {}", self.deg(tmax)), HOT),
            (format!("○ min {}", self.deg(tmin)), COLD),
            ("█ rain mm".into(), ACCENT),
            ("┊ now".into(), DIM),
        ];
        let mut x = area.x + 1;
        for (text, color) in legend {
            let len = text.chars().count() as u16;
            if x + len >= area.x + area.width {
                break;
            }
            buf.set_string(x, area.y, &text, fg(color));
            x += len + 3;
        }
    }
}

fn fg(c: Color) -> Style {
    Style::default().fg(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day() -> DayChart {
        let hours = (0..24u8)
            .map(|h| Hour {
                label: h,
                temp: 2.0 + 5.0 * (-((f64::from(h) - 14.0) / 5.0).powi(2)).exp(),
                mm: match h {
                    14 => 3.0,
                    15 => 0.4,
                    20 => 1.0,
                    _ => 0.0,
                },
                prob: 80,
                kind: match h {
                    14 | 15 => Some(PrecipKind::Thunder),
                    20 => Some(PrecipKind::Snow),
                    _ => None,
                },
            })
            .collect();
        DayChart { hours, sunrise: Some(8.2), sunset: Some(15.9), now: Some(10.5), unit: "°F", nerd: false }
    }

    fn render(c: &DayChart, w: u16, h: u16) -> Buffer {
        let mut buf = Buffer::empty(Rect::new(0, 0, w, h));
        c.draw(buf.area, &mut buf);
        buf
    }

    fn text(buf: &Buffer) -> String {
        buf.content().iter().map(|c| c.symbol()).collect()
    }

    #[test]
    fn shows_line_markers_unit_bars_and_axis() {
        let buf = render(&day(), 100, 24);
        let t = text(&buf);
        assert!(t.contains("temp °F"), "unit in the legend");
        assert!(t.contains('●') && t.contains('○'), "max and min markers");
        assert!(t.contains("7.0°") && t.contains("2.0°"), "max and min values");
        assert!(t.chars().any(|c| ('\u{2801}'..='\u{28FF}').contains(&c)), "braille line");
        assert!(t.contains('ϟ') && t.contains('*'), "thunder and snow glyphs in the bars");
        assert!(t.contains('█'), "bars");
        assert!(t.contains("00") && t.contains("12"), "hour axis");
        assert!(t.contains('┊'), "now line");
    }

    #[test]
    fn night_is_darker_than_daylight() {
        let buf = render(&day(), 100, 24);
        let x_at = |hour: f64| 6 + (hour * 93.0 / 24.0) as u16;
        assert_eq!(buf[(x_at(3.0), 5)].bg, NIGHT);
        assert_eq!(buf[(x_at(12.0), 5)].bg, DAY);
        assert_eq!(buf[(x_at(20.0), 5)].bg, NIGHT);
    }

    #[test]
    fn small_areas_say_so_instead_of_drawing() {
        let t = text(&render(&day(), 25, 6));
        assert!(t.contains("make the window"));
    }

    #[test]
    fn rain_scale_rounds_up() {
        assert_eq!(nice_ceiling(0.3), 1.0);
        assert_eq!(nice_ceiling(3.0), 5.0);
        assert_eq!(nice_ceiling(12.0), 20.0);
    }
}
