//! Open-Meteo (`api.open-meteo.com`, no key). One forecast call per job:
//! `GET /v1/forecast?latitude&longitude&hourly=temperature_2m,precipitation_probability,precipitation,weather_code,
//! apparent_temperature,relative_humidity_2m,wind_speed_10m
//! &daily=sunrise,sunset&minutely_15=precipitation&past_days=1&forecast_days=7&timezone=UTC&timeformat=unixtime`.
//! Arrays are parallel: `hourly.time[i]` goes with `hourly.temperature_2m[i]`, and so on.

use idazmahai_core::Id;
use idazmahai_core::feeds::{HourlyWeather, Sky, SunTimes};
use idazmahai_core::time::Timestamp;
use idazmahai_core::types::Percent;
use rust_decimal::Decimal;
use serde_json::Value;

/// The query for one location.
pub fn query(lat: Decimal, lon: Decimal) -> Vec<(&'static str, String)> {
    vec![
        ("latitude", lat.normalize().to_string()),
        ("longitude", lon.normalize().to_string()),
        (
            "hourly",
            "temperature_2m,precipitation_probability,precipitation,weather_code,apparent_temperature,relative_humidity_2m,wind_speed_10m"
                .into(),
        ),
        ("daily", "sunrise,sunset".into()),
        ("minutely_15", "precipitation".into()),
        ("past_days", "1".into()),
        ("forecast_days", "7".into()),
        ("timezone", "UTC".into()),
        ("timeformat", "unixtime".into()),
    ]
}

fn arr<'a>(v: &'a Value, block: &str, field: &str) -> Vec<&'a Value> {
    v.get(block).and_then(|b| b.get(field)).and_then(Value::as_array).map(|a| a.iter().collect()).unwrap_or_default()
}

fn ts(v: &Value) -> Option<Timestamp> {
    Timestamp::from_second(v.as_i64()?).ok()
}

fn num(v: &Value) -> Option<Decimal> {
    v.as_f64().and_then(|f| Decimal::try_from(f).ok()).map(|d| d.round_dp(2))
}

/// Hourly rows (rows with missing values are skipped).
pub fn hourly(v: &Value, loc: Id, issued_at: Timestamp, call: Id) -> Vec<HourlyWeather> {
    let t = arr(v, "hourly", "time");
    let temp = arr(v, "hourly", "temperature_2m");
    let prob = arr(v, "hourly", "precipitation_probability");
    let mm = arr(v, "hourly", "precipitation");
    let code = arr(v, "hourly", "weather_code");
    let feels = arr(v, "hourly", "apparent_temperature");
    let hum = arr(v, "hourly", "relative_humidity_2m");
    let wind = arr(v, "hourly", "wind_speed_10m");
    let pct = |d: Decimal| Percent::parse(&d.round().clamp(Decimal::ZERO, Decimal::ONE_HUNDRED).to_string()).ok();
    (0..t.len())
        .filter_map(|i| {
            Some(HourlyWeather {
                weather_location_id: loc,
                hour: ts(t[i])?,
                temperature_c: num(temp.get(i)?)?,
                precipitation_probability: Percent::parse(
                    &num(prob.get(i)?).unwrap_or_default().clamp(Decimal::ZERO, Decimal::ONE_HUNDRED).to_string(),
                )
                .ok()?,
                precipitation_mm: num(mm.get(i)?)?.max(Decimal::ZERO),
                sky: code.get(i).and_then(|c| c.as_i64()).and_then(Sky::from_wmo),
                apparent_c: feels.get(i).and_then(|x| num(x)),
                humidity: hum.get(i).and_then(|x| num(x)).and_then(pct),
                wind_kmh: wind.get(i).and_then(|x| num(x)).map(|w| w.max(Decimal::ZERO)),
                issued_at,
                api_call_id: call,
            })
        })
        .collect()
}

/// Sunrise and sunset per day.
pub fn sun(v: &Value) -> Vec<SunTimes> {
    let days = arr(v, "daily", "time");
    let rise = arr(v, "daily", "sunrise");
    let set = arr(v, "daily", "sunset");
    (0..days.len())
        .filter_map(|i| {
            let day = ts(days[i])?;
            Some(SunTimes {
                date: day.to_zoned(jiff::tz::TimeZone::UTC).date(),
                sunrise: ts(rise.get(i)?)?,
                sunset: ts(set.get(i)?)?,
            })
        })
        .collect()
}

/// The 15-minute precipitation steps `(start, mm in 15 min)` for spell detection.
pub fn steps(v: &Value) -> Vec<(Timestamp, Decimal)> {
    let t = arr(v, "minutely_15", "time");
    let p = arr(v, "minutely_15", "precipitation");
    (0..t.len()).filter_map(|i| Some((ts(t[i])?, num(p.get(i)?)?.max(Decimal::ZERO)))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_parallel_arrays() {
        let v = json!({
            "hourly": {"time": [1797278400, 1797282000], "temperature_2m": [7.4, 6.9],
                       "precipitation_probability": [20, 65], "precipitation": [0.0, 1.2],
                       "weather_code": [3, 95], "relative_humidity_2m": [80, 91]},
            "daily": {"time": [1797206400], "sunrise": [1797236000], "sunset": [1797265000]},
            "minutely_15": {"time": [1797278400, 1797279300], "precipitation": [0.0, null]}
        });
        let id = Id(uuid::Uuid::nil());
        let now = Timestamp::from_second(1797278000).unwrap();
        let h = hourly(&v, id, now, id);
        assert_eq!(h.len(), 2);
        assert_eq!(h[1].precipitation_mm.to_string(), "1.2");
        assert_eq!(h[1].sky, Some(Sky::Thunderstorm));
        assert_eq!(h[0].humidity.map(|p| p.value().to_string()).as_deref(), Some("80"));
        assert_eq!(h[0].apparent_c, None, "missing arrays are left empty, the row is kept");
        assert_eq!(sun(&v).len(), 1);
        assert_eq!(steps(&v).len(), 1, "null steps are skipped");
    }
}
