//! The data behind the drawings, worked out and in display units. How they are drawn is up to
//! the interface.

use std::rc::Rc;

use idazmahai_core::feeds::PrecipKind;

use crate::stats::Comparison;

/// A picture shown for the selected row instead of the table.
#[derive(Debug, Clone, PartialEq)]
pub enum Chart {
    /// One day of weather.
    Weather(Rc<DayChart>),
    /// Statistics compared across periods.
    Comparison(Rc<Comparison>),
}

/// One hour of the weather graph, already in display units.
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

/// One day's weather graph. Positions (`sunrise`, `sunset`, `now`) are in hours from the start
/// of the first hour, so `7.5` is half past the eighth hour shown.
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
}

impl DayChart {
    /// The indexes of the warmest and the coldest hour (the first of each), if there are hours.
    pub fn extremes(&self) -> Option<(usize, usize)> {
        let temps = self.hours.iter().map(|h| h.temp);
        let max = temps.clone().fold(f64::MIN, f64::max);
        let min = temps.fold(f64::MAX, f64::min);
        let imax = self.hours.iter().position(|h| h.temp == max)?;
        let imin = self.hours.iter().position(|h| h.temp == min)?;
        Some((imax, imin))
    }

    /// The top of the rain scale: a round number of mm at or above the wettest hour (at least 1).
    pub fn rain_ceiling(&self) -> f64 {
        nice_ceiling(self.hours.iter().map(|h| h.mm).fold(0.0, f64::max).max(1.0))
    }
}

/// The first of 1, 2, 5, 10, 20, 50… at or above `mm`.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rain_scale_rounds_up() {
        assert_eq!(nice_ceiling(0.3), 1.0);
        assert_eq!(nice_ceiling(3.0), 5.0);
        assert_eq!(nice_ceiling(12.0), 20.0);
    }
}
