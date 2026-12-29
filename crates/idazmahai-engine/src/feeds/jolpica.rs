//! Jolpica (`api.jolpi.ca`, no key), for the points drivers were given: the F1 provider doesn't
//! send any, and a race that is cut short gives fewer than usual.
//! `/ergast/f1/{season}/{round}/results.json` is the race, `sprint.json` the sprint.

use idazmahai_core::feeds::{F1SessionKind, ResultRow, fold_name};
use idazmahai_core::time::Date;
use rust_decimal::Decimal;
use serde_json::Value;

use super::json::{at, dec, str_};

/// The path with the results of a round; `None` for a session that gives no points.
pub fn path(season: u16, round: u8, session: F1SessionKind) -> Option<String> {
    let what = match session {
        F1SessionKind::Race => "results",
        F1SessionKind::Sprint => "sprint",
        _ => return None,
    };
    Some(format!("/ergast/f1/{season}/{round}/{what}.json"))
}

/// The points in a reply: the driver's family name (folded) and what they got. `None` unless the
/// reply is about the race on `day`, as the two providers may number the rounds differently.
pub fn points(v: &Value, day: Date) -> Option<Vec<(String, Decimal)>> {
    let race = at(v, "MRData.RaceTable.Races")?.as_array()?.first()?;
    let on: Date = str_(race, &["date"])?.parse().ok()?;
    if (on - day).get_days().abs() > 1 {
        return None;
    }
    let rows = at(race, "Results").or_else(|| at(race, "SprintResults"))?.as_array()?;
    Some(
        rows.iter()
            .filter_map(|r| Some((fold_name(&str_(r, &["Driver.familyName"])?), dec(r, &["points"])?)))
            .collect(),
    )
}

/// Writes the points into a session's lines. Returns whether every line got some (or zero).
pub fn fill(rows: &mut [ResultRow], points: &[(String, Decimal)]) -> bool {
    for r in rows.iter_mut() {
        let name = fold_name(&r.driver);
        let its = |family: &str| name == *family || name.ends_with(&format!(" {family}"));
        r.points = points.iter().find(|(family, _)| its(family)).map(|(_, p)| *p);
    }
    rows.iter().all(|r| r.points.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn points_of_the_right_race_go_to_their_drivers() {
        let v = json!({"MRData": {"RaceTable": {"Races": [{"date": "2026-12-06", "Results": [
            {"points": "12.5", "Driver": {"familyName": "Verstappen"}},
            {"points": "9", "Driver": {"familyName": "Hülkenberg"}}]}]}}});
        let day = |d| jiff::civil::date(2026, 12, d);
        assert_eq!(points(&v, day(20)), None, "another race");
        let got = points(&v, day(6)).unwrap();
        let row = |driver: &str| ResultRow {
            position: None,
            driver: driver.into(),
            team: None,
            best_lap_seconds: None,
            gap_seconds: None,
            laps: None,
            dnf: false,
            points: None,
        };
        let mut rows = [row("Max Verstappen"), row("Nico Hulkenberg"), row("Someone New")];
        assert!(!fill(&mut rows, &got));
        let shown: Vec<_> = rows.iter().map(|r| r.points.map(|p| p.to_string())).collect();
        assert_eq!(shown, [Some("12.5".into()), Some("9".into()), None]);
        assert_eq!(path(2026, 24, F1SessionKind::Sprint).as_deref(), Some("/ergast/f1/2026/24/sprint.json"));
        assert_eq!(path(2026, 24, F1SessionKind::Practice1), None);
    }
}
