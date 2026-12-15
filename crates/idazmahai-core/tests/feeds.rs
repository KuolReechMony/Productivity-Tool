//! Feeds rules: F1-1, M1–M4, TL1–TL8, FE1–FE3, W1–W3.

use idazmahai_core::feeds::*;
use idazmahai_core::integrations::SourceRef;
use idazmahai_core::primitives::{LatLon, Location};
use idazmahai_core::time::{Clock, FakeClock, SignedDuration, Timestamp};
use idazmahai_core::types::{NonEmptyString, Percent};
use idazmahai_core::{Id, Ref};
use jiff::ToSpan;
use jiff::civil::date;
use rust_decimal::Decimal;

fn c() -> FakeClock {
    FakeClock::at("2026-12-12T10:00:00", "America/Chicago")
}
fn s(x: &str) -> NonEmptyString {
    NonEmptyString::parse(x).unwrap()
}
fn src(c: &FakeClock, ext: &str) -> SourceRef {
    SourceRef {
        integration_id: Ref::new(c.new_id()),
        external_id: s(ext),
        api_call_id: c.new_id(),
        fetched_at: c.now(),
    }
}
fn team(id: &str, kind: TeamKind) -> TeamCandidate {
    TeamCandidate {
        team: ExternalTeamRef { provider_id: s(id), name: s(id), kind },
        country: s("X"),
        api_call_id: Id(uuid::Uuid::nil()),
    }
}
fn comp(id: &str, kind: CompetitionKind) -> CompetitionCandidate {
    CompetitionCandidate {
        competition: ExternalCompetitionRef { provider_id: s(id), name: s(id) },
        kind,
        api_call_id: Id(uuid::Uuid::nil()),
    }
}
fn view<'a>(
    competition: &'a str,
    kind: CompetitionKind,
    home: &'a str,
    away: &'a str,
    is_final: bool,
) -> MatchView<'a> {
    MatchView { competition, competition_kind: kind, home, away, is_final }
}

#[test]
fn rule_f1_1_sessions_sorted_race_last() {
    let c = c();
    let t0 = c.now();
    let mut w = F1Weekend {
        id: c.new_id(),
        source: src(&c, "2027-6"),
        season: 2027,
        round: 6,
        name: s("Monaco Grand Prix"),
        circuit: s("Monte Carlo"),
        country: s("Monaco"),
        sessions: vec![
            F1Session { kind: F1SessionKind::Qualifying, start: t0, end: Some(t0 + SignedDuration::from_hours(1)) },
            F1Session { kind: F1SessionKind::Race, start: t0 + SignedDuration::from_hours(24), end: None },
        ],
        status: F1WeekendStatus::Scheduled,
    };
    w.validate().unwrap();
    w.sessions.reverse();
    assert!(w.validate().unwrap_err().has_rule("F1-1"));
}

fn a_match(c: &FakeClock) -> Match {
    Match {
        id: c.new_id(),
        source: src(c, "m1"),
        competition_id: c.new_id(),
        season: s("2026/27"),
        stage: Some(s("Matchday 16")),
        is_final: false,
        home_team_id: c.new_id(),
        away_team_id: c.new_id(),
        kickoff: c.now(),
        venue: Some(s("Anfield")),
        status: MatchStatus::Scheduled,
        score: None,
        minute: None,
        tracked_by: vec![TrackingListKind::Favourite],
        lineups: None,
    }
}

#[test]
fn rule_m1_m2_teams_differ_and_score_follows_status() {
    let c = c();
    let m = a_match(&c);
    m.validate().unwrap();
    let mut same = m.clone();
    same.away_team_id = same.home_team_id;
    assert!(same.validate().unwrap_err().has_rule("M1"));
    let mut live = m.clone();
    live.status = MatchStatus::Live;
    assert!(live.validate().unwrap_err().has_rule("M2"));
    live.score = Some(Score { home: 1, away: 0, penalties: None });
    live.minute = Some(23);
    live.validate().unwrap();
    m.check_update(&live).unwrap();
    let mut ft = live.clone();
    ft.status = MatchStatus::FullTime;
    ft.minute = None;
    assert!(ft.check_update(&live).unwrap_err().has_rule("M2"), "no going back from FullTime");
}

#[test]
fn rule_m3_partial_lineups_warn() {
    let c = c();
    let mut m = a_match(&c);
    let p = Player { name: s("Alisson"), number: Some(1), position: Some(s("GK")) };
    let lineup = |n| TeamLineup { formation: Some(s("4-3-3")), starting: vec![p.clone(); n], bench: vec![] };
    m.lineups = Some(Lineups { home: lineup(11), away: lineup(9), fetched_at: c.now() });
    assert_eq!(m.validate().unwrap(), ["M3: away lineup has 9 starters"]);
}

#[test]
fn rule_m4_tracked_by_non_empty() {
    let c = c();
    let mut m = a_match(&c);
    m.tracked_by.clear();
    assert!(m.validate().unwrap_err().has_rule("M4"));
}

fn lists(c: &FakeClock) -> Vec<TrackingList> {
    let fav =
        TrackingList::new(c, TrackingListKind::Favourite).try_set_favourite(c, team("LIV", TeamKind::Club)).unwrap();
    let eng = TrackingList::new(c, TrackingListKind::England)
        .try_add_team(c, team("LIV", TeamKind::Club))
        .unwrap()
        .try_add_team(c, team("MCI", TeamKind::Club))
        .unwrap()
        .try_add_competition(c, comp("EPL", CompetitionKind::League), MatchRule::AnyListTeam)
        .unwrap()
        .try_add_competition(c, comp("UCL", CompetitionKind::Cup), MatchRule::AnyListTeam)
        .unwrap()
        .try_add_competition(c, comp("FAC", CompetitionKind::Cup), MatchRule::BothListTeams)
        .unwrap();
    let eur = TrackingList::new(c, TrackingListKind::Europe)
        .try_add_team(c, team("FCB", TeamKind::Club))
        .unwrap()
        .try_add_team(c, team("RMA", TeamKind::Club))
        .unwrap()
        .try_add_team(c, team("BAY", TeamKind::Club))
        .unwrap()
        .try_add_competition(c, comp("UCL", CompetitionKind::Cup), MatchRule::AnyListTeam)
        .unwrap()
        .try_add_competition(c, comp("LALIGA", CompetitionKind::League), MatchRule::BothListTeams)
        .unwrap()
        .try_add_competition(c, comp("CDR", CompetitionKind::Cup), MatchRule::BothListTeams)
        .unwrap();
    vec![fav, eng, eur]
}

#[test]
fn rule_tl1_one_favourite_team() {
    let c = c();
    let fav =
        TrackingList::new(&c, TrackingListKind::Favourite).try_set_favourite(&c, team("LIV", TeamKind::Club)).unwrap();
    assert!(fav.clone().try_add_team(&c, team("MCI", TeamKind::Club)).unwrap_err().has_rule("TL1"));
    assert!(fav.clone().try_remove_team(&c, "LIV").unwrap_err().has_rule("TL1"));
    let fav = fav.try_set_favourite(&c, team("MCI", TeamKind::Club)).unwrap();
    assert_eq!(fav.teams.len(), 1);
}

#[test]
fn rule_tl2_friendlies_only_for_the_favourite() {
    let c = c();
    let l = lists(&c);
    assert_eq!(
        tracked_by(&l, &view("FRIENDLY", CompetitionKind::Friendly, "LIV", "MCI", false)),
        [TrackingListKind::Favourite]
    );
    assert!(tracked_by(&l, &view("FRIENDLY", CompetitionKind::Friendly, "MCI", "FCB", false)).is_empty());
    let eng = l[1].clone();
    assert!(
        eng.try_add_competition(&c, comp("FRIENDLY", CompetitionKind::Friendly), MatchRule::AnyListTeam)
            .unwrap_err()
            .has_rule("TL2")
    );
}

#[test]
fn rule_tl3_club_and_national_lists() {
    let c = c();
    let nat = TrackingList::new(&c, TrackingListKind::National);
    assert!(nat.clone().try_add_team(&c, team("LIV", TeamKind::Club)).unwrap_err().has_rule("TL3"));
    assert!(nat.try_add_team(&c, team("ESP", TeamKind::National)).is_ok());
    let eng = TrackingList::new(&c, TrackingListKind::England);
    assert!(eng.try_add_team(&c, team("ESP", TeamKind::National)).unwrap_err().has_rule("TL3"));
}

#[test]
fn rule_tl4_no_duplicates() {
    let c = c();
    let eng = lists(&c)[1].clone();
    assert!(eng.clone().try_add_team(&c, team("LIV", TeamKind::Club)).unwrap_err().has_rule("TL4"));
    assert!(
        eng.try_add_competition(&c, comp("EPL", CompetitionKind::League), MatchRule::BothListTeams)
            .unwrap_err()
            .has_rule("TL4")
    );
}

#[test]
fn rule_tl5_stored_once_shown_under_highest() {
    let c = c();
    let l = lists(&c);
    let kinds = tracked_by(&l, &view("EPL", CompetitionKind::League, "LIV", "ARS", false));
    assert_eq!(kinds, [TrackingListKind::Favourite, TrackingListKind::England]);
    let mut m = a_match(&c);
    m.tracked_by = vec![TrackingListKind::Europe, TrackingListKind::England];
    assert_eq!(m.shown_under(), Some(TrackingListKind::England));
}

#[test]
fn rule_tl6_ucl_on_both_lists() {
    let c = c();
    let l = lists(&c);
    assert_eq!(
        tracked_by(&l, &view("UCL", CompetitionKind::Cup, "MCI", "BAY", false)),
        [TrackingListKind::England, TrackingListKind::Europe]
    );
    assert_eq!(tracked_by(&l, &view("UCL", CompetitionKind::Cup, "PSV", "BAY", false)), [TrackingListKind::Europe]);
    // Q-001: domestic matches between two Europe-list clubs, and cup finals
    assert_eq!(
        tracked_by(&l, &view("LALIGA", CompetitionKind::League, "FCB", "RMA", false)),
        [TrackingListKind::Europe]
    );
    assert!(tracked_by(&l, &view("LALIGA", CompetitionKind::League, "FCB", "SEV", false)).is_empty());
    assert_eq!(tracked_by(&l, &view("CDR", CompetitionKind::Cup, "SEV", "BET", true)), [TrackingListKind::Europe]);
    assert!(tracked_by(&l, &view("FAC", CompetitionKind::Cup, "MCI", "BUR", false)).is_empty());
}

#[test]
fn rule_tl7_only_provider_candidates_become_teams() {
    // A team can only be added from a TeamCandidate (a provider search result with its api call);
    // there is no API taking free text. Removing and re-adding works.
    let c = c();
    let eng = lists(&c)[1].clone().try_remove_team(&c, "MCI").unwrap();
    assert_eq!(eng.teams.len(), 1);
    assert!(eng.try_add_team(&c, team("MCI", TeamKind::Club)).is_ok());
}

#[test]
fn rule_tl8_competitions_verified_and_removable() {
    let c = c();
    let eur = lists(&c)[2].clone().try_remove_competition(&c, "CDR").unwrap();
    assert_eq!(eur.competitions.len(), 2);
    let eur = eur.set_include_cup_finals(&c, false).unwrap();
    assert!(!eur.tracks(&view("UCL", CompetitionKind::Cup, "PSV", "AJA", true)));
}

#[test]
fn rule_fe1_imdb_id_format() {
    let c = c();
    assert!(FilmEntry::try_add_to_watchlist(&c, s("tt123")).unwrap_err().has_rule("FE1"));
    assert!(FilmEntry::try_add_to_watchlist(&c, s("nm0000001")).unwrap_err().has_rule("FE1"));
    assert!(FilmEntry::try_add_to_watchlist(&c, s("tt0111161")).is_ok());
}

#[test]
fn rule_fe2_watched_iff_viewings() {
    let c = c();
    let w = FilmEntry::try_add_to_watchlist(&c, s("tt0111161")).unwrap();
    assert!(w.clone().try_log_watched(&c, date(2026, 12, 13), Some(9)).unwrap_err().has_rule("FE2"), "future viewing");
    let seen = w.try_log_watched(&c, date(2026, 12, 10), Some(9)).unwrap();
    assert_eq!(seen.data().status, FilmEntryStatus::Watched);
    let again = seen.try_log_watched(&c, date(2026, 12, 11), Some(10)).unwrap();
    assert_eq!((again.data().viewings.len(), again.data().my_rating), (2, Some(10)));
    let AnyFilmEntry::Watched(one) = again.try_remove_last_viewing(&c).unwrap() else { panic!() };
    assert!(matches!(one.try_remove_last_viewing(&c).unwrap(), AnyFilmEntry::Watchlist(_)));
    let direct = FilmEntry::try_log_watched_directly(&c, s("tt0068646"), date(2026, 12, 1), None).unwrap();
    assert_eq!(direct.data().days_to_watch(), Some(-11));
}

#[test]
fn rule_fe3_ratings_one_to_ten() {
    let c = c();
    let w = FilmEntry::try_add_to_watchlist(&c, s("tt0111161")).unwrap();
    assert!(w.clone().try_set_rating(&c, Some(11)).unwrap_err().has_rule("FE3"));
    assert!(w.try_log_watched(&c, date(2026, 12, 10), Some(0)).unwrap_err().has_rule("FE3"));
}

fn hourly(loc: Id, hour: Timestamp, issued: Timestamp, temp: i64) -> HourlyWeather {
    HourlyWeather {
        weather_location_id: loc,
        hour,
        temperature_c: Decimal::from(temp),
        precipitation_probability: Percent::new(Decimal::from(10)).unwrap(),
        precipitation_mm: Decimal::ZERO,
        sky: None,
        apparent_c: None,
        humidity: None,
        wind_kmh: None,
        issued_at: issued,
        api_call_id: loc,
    }
}

#[test]
fn rule_w1_newer_forecast_wins_past_hours_frozen() {
    let c = c();
    let loc = c.new_id();
    let now = c.now();
    let h = |n: i64| now + SignedDuration::from_hours(n);
    // future hour: a newer forecast replaces an older one; an older one is ignored
    let old = hourly(loc, h(3), h(-2), 5);
    assert!(merge_hourly(Some(&old), hourly(loc, h(3), h(0), 7), now).is_some());
    assert!(merge_hourly(Some(&old), hourly(loc, h(3), h(-3), 7), now).is_none());
    // past hour: frozen at the last forecast issued before it started
    let before = hourly(loc, h(-1), h(-2), 4);
    assert!(merge_hourly(Some(&before), hourly(loc, h(-1), h(0), 6), now).is_none());
    // …unless what we hold was issued after the hour began (a gap fill): then newer wins
    let late = hourly(loc, h(-5), h(-4), 4);
    assert!(merge_hourly(Some(&late), hourly(loc, h(-5), h(0), 6), now).is_some());
    assert!(merge_hourly(None, hourly(loc, h(-5), h(0), 6), now).is_some());
}

#[test]
fn rule_w2_weather_location_needs_coordinates() {
    let c = c();
    let mut home = Location::try_new(&c, s("Home"), s("1 Main St"), None, None).unwrap();
    assert!(WeatherLocation::try_new(&c, &home, true).unwrap_err().has_rule("W2"));
    home.coordinates = Some(LatLon::new(Decimal::new(4188, 2), Decimal::new(-8763, 2)).unwrap());
    assert!(WeatherLocation::try_new(&c, &home, true).unwrap().is_primary);
}

#[test]
fn rule_w3_spell_detection_merges_short_gaps() {
    let c = c();
    let loc = c.new_id();
    let t0 = c.now();
    let at = |q: i64| t0 + SignedDuration::from_mins(15 * q);
    let mm = |x: i64| Decimal::new(x, 1); // tenths of a mm per 15 min
    // rain 0–2, dry 2–3 (15 min gap, merged), rain 3–4 (heavy: 2.5 mm/15 min = 10 mm/h), dry 4–7 (45 min), rain 7–
    let steps: Vec<_> = [(0, 3), (1, 5), (2, 0), (3, 25), (4, 0), (5, 0), (6, 0), (7, 2), (8, 2)]
        .iter()
        .map(|(q, x)| (at(*q), mm(*x)))
        .collect();
    let spells = detect_spells(loc, &steps, at(1));
    assert_eq!(spells.len(), 2);
    assert_eq!((spells[0].starts_at, spells[0].ends_at), (at(0), Some(at(4))));
    assert_eq!(spells[0].peak_intensity, Intensity::Heavy);
    assert_eq!((spells[1].starts_at, spells[1].ends_at), (at(7), None));
    assert!(spells.iter().all(|s| s.forecast));
    check_spells(&spells).unwrap();
    let mut overlapping = spells.clone();
    overlapping[1].starts_at = at(3);
    assert!(check_spells(&overlapping).unwrap_err().has_rule("W3"));
    let _ = 1.hour();
}

#[test]
fn weather_codes_map_to_sky_and_what_falls() {
    assert_eq!(Sky::from_wmo(0), Some(Sky::Clear));
    assert_eq!(Sky::from_wmo(2), Some(Sky::PartlyCloudy));
    assert_eq!(Sky::from_wmo(48), Some(Sky::Fog));
    assert_eq!(Sky::from_wmo(63), Some(Sky::Rain));
    assert_eq!(Sky::from_wmo(81), Some(Sky::Rain), "showers");
    assert_eq!(Sky::from_wmo(67), Some(Sky::Sleet));
    assert_eq!(Sky::from_wmo(86), Some(Sky::Snow));
    assert_eq!(Sky::from_wmo(99), Some(Sky::Thunderstorm));
    assert_eq!(Sky::from_wmo(42), None);
    assert_eq!(Sky::Thunderstorm.precipitation(), Some(PrecipKind::Thunder));
    assert_eq!(Sky::Sleet.precipitation(), Some(PrecipKind::Rain));
    assert_eq!(Sky::Cloudy.precipitation(), None);
    // Rows without a sky still show rain when there is precipitation.
    let mut h = hourly(Id(uuid::Uuid::nil()), Timestamp::UNIX_EPOCH, Timestamp::UNIX_EPOCH, 3);
    assert_eq!(h.precipitation(), None);
    h.precipitation_mm = Decimal::ONE;
    assert_eq!(h.precipitation(), Some(PrecipKind::Rain));
    h.sky = Some(Sky::Snow);
    assert_eq!(h.precipitation(), Some(PrecipKind::Snow));
}
