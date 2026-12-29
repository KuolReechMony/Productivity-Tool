//! Draws the Stats comparison: one bar per period for each statistic.

use idazmahai_engine::stats::{Comparison, Val};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};

use super::style::{ACCENT, DIM, FG, OK, WARN};

fn put(buf: &mut Buffer, x: u16, y: u16, s: &str, w: u16, style: Style) {
    if w > 0 {
        buf.set_stringn(x, y, s, w as usize, style);
    }
}

/// A bar of `frac` (0–1) of `w` cells, in eighths.
fn bar(frac: f64, w: u16) -> String {
    const PART: [&str; 8] = ["", "▏", "▎", "▍", "▌", "▋", "▊", "▉"];
    let eighths = (frac.clamp(0.0, 1.0) * f64::from(w) * 8.0).round() as usize;
    let mut s = "█".repeat(eighths / 8);
    s.push_str(PART[eighths % 8]);
    s
}

/// Draws `c` into `area`.
pub fn draw(c: &Comparison, area: Rect, buf: &mut Buffer) {
    if area.width < 20 || area.height < 4 {
        return;
    }
    let (x0, w) = (area.x + 1, area.width - 2);
    let head = if c.picked == 0 {
        "the highlighted stat · [Space] pick several · [p] periods".to_string()
    } else {
        format!("{} picked · [Space] pick or drop · [x] clear · [p] periods", c.picked)
    };
    put(buf, x0, area.y, &head, w, Style::default().fg(DIM));
    let mut y = area.y + 2;
    let bottom = area.y + area.height;
    if c.periods.is_empty() {
        put(buf, x0, y, "no valid period: press [p]", w, Style::default().fg(DIM));
        return;
    }
    let label_w = c.periods.iter().map(|p| p.chars().count()).max().unwrap_or(0).clamp(6, 24) as u16;
    for (row, (name, vals)) in c.rows.iter().enumerate() {
        if y + 1 >= bottom {
            break;
        }
        put(buf, x0, y, name, w, Style::default().fg(FG).add_modifier(Modifier::BOLD));
        y += 1;
        let max = c.max(row);
        let texts: Vec<String> = vals.iter().map(Val::text).collect();
        let val_w = texts.iter().map(|t| t.chars().count()).max().unwrap_or(1).min(40) as u16;
        for (i, (label, (v, text))) in c.periods.iter().zip(vals.iter().zip(&texts)).enumerate() {
            if y >= bottom {
                break;
            }
            let colour = [ACCENT, OK, WARN][i % 3];
            put(buf, x0 + 2, y, label, label_w, Style::default().fg(DIM));
            let vx = x0 + 3 + label_w;
            put(buf, vx, y, &format!("{text:>width$}", width = val_w as usize), val_w, Style::default().fg(FG));
            let bx = vx + val_w + 2;
            let bw = (x0 + w).saturating_sub(bx);
            if let Some(size) = v.size()
                && max > 0.0
                && bw > 0
            {
                put(buf, bx, y, &bar(size.abs() / max, bw), bw, Style::default().fg(colour));
            }
            y += 1;
        }
        y += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bars_are_drawn_in_eighths() {
        assert_eq!(bar(0.5, 4), "██");
        assert_eq!(bar(1.0 / 16.0, 4), "▎");
    }

    #[test]
    fn comparison_draws_one_bar_per_period() {
        let c = Comparison {
            periods: vec!["jan..jun".into(), "jan..today".into()],
            rows: vec![("Completed".into(), vec![Val::Count(10), Val::Count(20)])],
            picked: 0,
        };
        let mut buf = Buffer::empty(Rect::new(0, 0, 60, 8));
        let area = buf.area;
        draw(&c, area, &mut buf);
        let text: String = buf.content().iter().map(|c| c.symbol()).collect();
        assert!(text.contains("Completed") && text.contains("jan..jun") && text.contains("jan..today"));
        let bars: Vec<usize> = (0..8)
            .map(|y| (0..60).filter(|&x| buf[(x as u16, y as u16)].symbol() == "█").count())
            .filter(|&n| n > 0)
            .collect();
        assert_eq!(bars.len(), 2);
        assert!(bars[1] > bars[0] && bars[1] <= bars[0] * 2 + 1, "twice as long: {bars:?}");
    }
}
