//! Lenient JSON reading. Provider responses are not fully documented, so fields are looked up
//! along several candidate paths and in several shapes (string or number, nested or flat).

use serde_json::Value;

/// The list in a response: the value itself if it is an array, else the first array found
/// under `data`, `data.<anything>`, `results`, `items`, `matches`, `teams`, `leagues`.
pub fn list(v: &Value) -> Vec<&Value> {
    if let Some(a) = v.as_array() {
        return a.iter().collect();
    }
    for k in ["data", "results", "items", "matches", "teams", "leagues", "response", "Search"] {
        if let Some(x) = v.get(k) {
            if let Some(a) = x.as_array() {
                return a.iter().collect();
            }
            if x.is_object() {
                let inner = list(x);
                if !inner.is_empty() {
                    return inner;
                }
            }
        }
    }
    vec![]
}

/// The value at a dotted path (`home.name`).
pub fn at<'a>(v: &'a Value, path: &str) -> Option<&'a Value> {
    let mut cur = v;
    for part in path.split('.') {
        cur = cur.get(part)?;
    }
    (!cur.is_null()).then_some(cur)
}

/// The first non-empty string (numbers are formatted) among `paths`.
pub fn str_(v: &Value, paths: &[&str]) -> Option<String> {
    paths.iter().find_map(|p| match at(v, p)? {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    })
}

/// The first integer among `paths` (strings holding a number count too).
pub fn int(v: &Value, paths: &[&str]) -> Option<i64> {
    paths.iter().find_map(|p| match at(v, p)? {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    })
}

/// The first decimal among `paths`.
pub fn dec(v: &Value, paths: &[&str]) -> Option<rust_decimal::Decimal> {
    paths.iter().find_map(|p| match at(v, p)? {
        Value::Number(n) => n.to_string().parse().ok(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    })
}

/// The first boolean among `paths`.
pub fn bool_(v: &Value, paths: &[&str]) -> Option<bool> {
    paths.iter().find_map(|p| at(v, p)?.as_bool())
}

/// A timestamp from an RFC 3339 string, a `YYYY-MM-DD HH:MM[:SS]` UTC string, or Unix
/// seconds/milliseconds.
pub fn time(v: &Value, paths: &[&str]) -> Option<idazmahai_core::time::Timestamp> {
    use idazmahai_core::time::Timestamp;
    paths.iter().find_map(|p| match at(v, p)? {
        Value::String(s) => {
            let s = s.trim();
            s.parse::<Timestamp>().ok().or_else(|| {
                let civil = s.replace(' ', "T");
                civil
                    .parse::<jiff::civil::DateTime>()
                    .ok()
                    .and_then(|d| d.to_zoned(jiff::tz::TimeZone::UTC).ok())
                    .map(|z| z.timestamp())
            })
        }
        Value::Number(n) => {
            let n = n.as_i64()?;
            if n > 100_000_000_000 { Timestamp::from_millisecond(n).ok() } else { Timestamp::from_second(n).ok() }
        }
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn finds_lists_and_fields_in_several_shapes() {
        let v = json!({"data": {"matches": [{"home": {"name": "Liverpool"}, "score": {"home": "2"}}]}});
        let l = list(&v);
        assert_eq!(l.len(), 1);
        assert_eq!(str_(l[0], &["home_team", "home.name"]).as_deref(), Some("Liverpool"));
        assert_eq!(int(l[0], &["score.home"]), Some(2));
        assert_eq!(list(&json!([1, 2])).len(), 2);
        assert!(list(&json!({"error": "x"})).is_empty());
    }

    #[test]
    fn reads_timestamps_in_several_formats() {
        let v =
            json!({"a": "2026-12-14T20:00:00Z", "b": "2026-12-14 20:00:00", "c": 1797278400, "d": 1797278400000_i64});
        let a = time(&v, &["a"]).unwrap();
        assert_eq!(time(&v, &["b"]), Some(a));
        assert_eq!(time(&v, &["c"]).unwrap().as_second(), 1797278400);
        assert_eq!(time(&v, &["d"]).unwrap().as_second(), 1797278400);
    }
}
