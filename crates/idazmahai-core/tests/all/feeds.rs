//! Feeds rules: F1-1, F1-2, M1–M4, TL1–TL8, MD1, FE1–FE3, W1–W3.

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
fn team(id: &str, kind: TeamKind) -> ExternalTeamRef {
    ExternalTeamRef { provider_id: s(id), name: s(id), kind }
}
fn view<'a>(
    competition: &'a str,
    kind: CompetitionKind,
    home: &'a str,
    away: &'a str,
    is_final: bool,
) -> MatchView<'a> {
    MatchView { competition_name: competition, competition_kind: kind, home, away, is_final }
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
            F1Session {
                provider_id: None,
                kind: F1SessionKind::Qualifying,
                start: t0,
                end: Some(t0 + SignedDuration::from_hours(1)),
            },
            F1Session {
                provider_id: None,
                kind: F1SessionKind::Race,
                start: t0 + SignedDuration::from_hours(24),
                end: None,
            },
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

fn list(c: &FakeClock, kind: TrackingListKind, ids: &[&str]) -> TrackingList {
    let k = if kind == TrackingListKind::National { TeamKind::National } else { TeamKind::Club };
    TrackingList::new(c, kind).try_set_teams(c, ids.iter().map(|i| team(i, k)).collect(), vec![]).unwrap()
}
fn lists(c: &FakeClock) -> Vec<TrackingList> {
    use TrackingListKind::*;
    vec![
        list(c, Favourite, &["LIV"]),
        list(c, England, &["MCI", "ARS"]),
        list(c, Germany, &["BAY"]),
        list(c, Spain, &["FCB", "RMA"]),
        list(c, Italy, &[]),
        list(c, France, &["PSG"]),
        list(c, Europe, &[]),
        list(c, National, &["ESP", "ARG", "SSD"]),
    ]
}
const UCL: &str = "UEFA Champions League";

#[test]
fn rule_tl1_one_favourite_team() {
    let c = c();
    let fav = TrackingList::new(&c, TrackingListKind::Favourite);
    let two = vec![team("LIV", TeamKind::Club), team("MCI", TeamKind::Club)];
    assert!(fav.clone().try_set_teams(&c, two, vec![]).unwrap_err().has_rule("TL1"));
    assert_eq!(default_teams(TrackingListKind::Favourite).len(), 1);
    assert_eq!(TrackingListKind::ALL.len(), 8);
}

#[test]
fn rule_tl2_friendlies_only_for_the_favourite() {
    let c = c();
    let l = lists(&c);
    assert_eq!(
        tracked_by(&l, &view("Friendly", CompetitionKind::Friendly, "LIV", "MCI", false)),
        [TrackingListKind::Favourite]
    );
    assert!(tracked_by(&l, &view("Friendly", CompetitionKind::Friendly, "MCI", "ARS", false)).is_empty());
    assert!(tracked_by(&l, &view("Friendly", CompetitionKind::Friendly, "ESP", "ARG", false)).is_empty());
}

#[test]
fn rule_tl3_club_and_national_lists() {
    let c = c();
    let nat = TrackingList::new(&c, TrackingListKind::National);
    assert!(nat.clone().try_set_teams(&c, vec![team("LIV", TeamKind::Club)], vec![]).unwrap_err().has_rule("TL3"));
    let eng = TrackingList::new(&c, TrackingListKind::England);
    assert!(eng.try_set_teams(&c, vec![team("ESP", TeamKind::National)], vec![]).unwrap_err().has_rule("TL3"));
    let eur = TrackingList::new(&c, TrackingListKind::Europe);
    assert!(eur.try_set_teams(&c, vec![team("BAY", TeamKind::Club)], vec![]).unwrap_err().has_rule("TL3"));
}

#[test]
fn rule_tl4_no_duplicates() {
    let c = c();
    let eng = TrackingList::new(&c, TrackingListKind::England);
    let dup = vec![team("ARS", TeamKind::Club), team("ARS", TeamKind::Club)];
    assert!(eng.try_set_teams(&c, dup, vec![]).unwrap_err().has_rule("TL4"));
}

#[test]
fn rule_tl5_stored_once_shown_under_highest() {
    let c = c();
    let l = lists(&c);
    let kinds = tracked_by(&l, &view("Premier League", CompetitionKind::League, "LIV", "ARS", false));
    assert_eq!(kinds, [TrackingListKind::Favourite, TrackingListKind::England]);
    let mut m = a_match(&c);
    m.tracked_by = vec![TrackingListKind::National, TrackingListKind::Spain];
    assert_eq!(m.shown_under(), Some(TrackingListKind::Spain));
}

#[test]
fn rule_tl6_ucl_between_listed_clubs_is_europe() {
    let c = c();
    let l = lists(&c);
    assert_eq!(tracked_by(&l, &view(UCL, CompetitionKind::Cup, "MCI", "BAY", false)), [TrackingListKind::Europe]);
    assert_eq!(tracked_by(&l, &view(UCL, CompetitionKind::Cup, "PSG", "RMA", true)), [TrackingListKind::Europe]);
    assert_eq!(
        tracked_by(&l, &view(UCL, CompetitionKind::Cup, "LIV", "FCB", false)),
        [TrackingListKind::Favourite, TrackingListKind::Europe]
    );
    assert!(tracked_by(&l, &view(UCL, CompetitionKind::Cup, "PSV", "BAY", false)).is_empty());
    assert!(tracked_by(&l, &view("UEFA Europa League", CompetitionKind::Cup, "MCI", "BAY", false)).is_empty());
    assert!(!is_champions_league("UEFA Women's Champions League"));
}

#[test]
fn rule_tl7_default_teams_matched_by_name_and_alias() {
    let find = |kind, name: &str| default_teams(kind).iter().map(|d| d.score(name)).max().unwrap_or(0);
    use TrackingListKind::*;
    assert_eq!(find(England, "Manchester United"), 2);
    assert_eq!(find(England, "Man Utd"), 2);
    assert_eq!(find(England, "Arsenal Football Club"), 1);
    assert_eq!(find(Italy, "AC Milan"), 2);
    assert_eq!(find(France, "PSG"), 2);
    assert_eq!(find(Germany, "FC Bayern München"), 2);
    assert_eq!(find(National, "USA"), 2);
    assert_eq!(find(National, "Ivory Coast"), 2);
    assert_eq!(find(National, "Türkiye"), 2);
    assert_eq!(find(England, "Tottenham Hotspur FC"), 2);
    assert_eq!(find(England, "Brentford B"), 1);
    assert_eq!(find(England, "Burnley"), 0);
    assert_eq!(team_code("Liverpool FC", None), "LIV");
    assert_eq!(team_code("Burnley", Some("bur")), "BUR");
    assert_eq!(team_code("West Ham United", None), "WHU");
    assert_eq!(team_code("Inter Miami", None), "IMI", "a near name doesn't take a built-in code");
    // what the provider doesn't know is kept as missing
    let c = c();
    let l = TrackingList::new(&c, National).try_set_teams(&c, vec![], vec![s("South Sudan")]).unwrap();
    assert_eq!(l.missing, [s("South Sudan")]);
}

#[test]
fn rule_tl8_both_teams_listed_in_the_right_competitions() {
    let c = c();
    let l = lists(&c);
    use TrackingListKind::*;
    let league = |h, a| tracked_by(&l, &view("La Liga", CompetitionKind::League, h, a, false));
    assert_eq!(league("FCB", "RMA"), [Spain]);
    assert!(league("FCB", "SEV").is_empty());
    assert_eq!(league("ARS", "LIV"), [Favourite, England]);
    let cup = |h, a, f| tracked_by(&l, &view("FA Cup", CompetitionKind::Cup, h, a, f));
    assert!(cup("MCI", "ARS", false).is_empty());
    assert_eq!(cup("MCI", "ARS", true), [England]);
    let intl = |h, a| tracked_by(&l, &view("World Cup", CompetitionKind::International, h, a, false));
    assert_eq!(intl("ESP", "ARG"), [National]);
    assert_eq!(intl("SSD", "ESP"), [National]);
    assert!(intl("ESP", "ITA").is_empty());
}

#[test]
fn rule_md1_details_fetched_after_full_time_until_complete() {
    let c = c();
    let end = c.now();
    let at = |m: i64| end + SignedDuration::from_mins(m);
    assert!(!MatchDetails::due(None, end, at(20)));
    assert!(MatchDetails::due(None, end, at(31)));
    let mut d = MatchDetails {
        match_id: c.new_id(),
        events: vec![],
        full_events: false,
        stats: vec![],
        lineups: None,
        injuries: vec![],
        fetched_at: at(31),
        attempts: 1,
        complete: false,
    };
    assert!(!MatchDetails::due(Some(&d), end, at(90)));
    assert!(MatchDetails::due(Some(&d), end, at(121)));
    d.fetched_at = at(121);
    assert!(!MatchDetails::due(Some(&d), end, at(300)));
    assert!(MatchDetails::due(Some(&d), end, at(361)));
    d.fetched_at = at(361);
    assert!(!MatchDetails::due(Some(&d), end, at(3000)));
    d.complete = true;
    d.fetched_at = at(31);
    assert!(!MatchDetails::due(Some(&d), end, at(361)));
}

#[test]
fn rule_f1_2_results_schedule() {
    let c = c();
    let start = c.now();
    let race = F1Session { provider_id: None, kind: F1SessionKind::Race, start, end: None };
    let end = start + SignedDuration::from_hours(2);
    let at = |m: i64| end + SignedDuration::from_mins(m);
    let res = |kind, fetched_at| SessionResults {
        weekend_id: Id(uuid::Uuid::nil()),
        session: F1SessionKind::Race,
        kind,
        rows: vec![],
        fetched_at,
        attempts: 1,
    };
    assert!(results_due(&race, &[], at(0)).is_empty());
    assert_eq!(results_due(&race, &[], at(1)), [ResultKind::FinishOrder]);
    let fo = res(ResultKind::FinishOrder, at(1));
    assert!(results_due(&race, std::slice::from_ref(&fo), at(1) + SignedDuration::from_secs(20)).is_empty());
    assert_eq!(results_due(&race, std::slice::from_ref(&fo), at(2)), [ResultKind::FinishOrder]);
    assert!(results_due(&race, std::slice::from_ref(&fo), at(11)).is_empty());
    assert_eq!(results_due(&race, std::slice::from_ref(&fo), at(360)), [ResultKind::Classification]);
    let cl = res(ResultKind::Classification, at(360));
    assert!(results_due(&race, &[fo.clone(), cl], at(500)).is_empty());
    assert_eq!(
        results_due(&race, &[fo.clone(), res(ResultKind::Classification, at(361))], at(541)),
        [ResultKind::Classification]
    );
    assert!(results_due(&race, &[fo, res(ResultKind::Classification, at(541))], at(5000)).is_empty());

    let fp1 = F1Session {
        provider_id: None,
        kind: F1SessionKind::Practice1,
        start,
        end: Some(start + SignedDuration::from_hours(1)),
    };
    let e = start + SignedDuration::from_hours(1);
    assert!(results_due(&fp1, &[], e + SignedDuration::from_mins(5)).is_empty());
    assert_eq!(results_due(&fp1, &[], e + SignedDuration::from_mins(10)), [ResultKind::Session]);
    let mut r = res(ResultKind::Session, e + SignedDuration::from_mins(10));
    r.session = F1SessionKind::Practice1;
    assert!(results_due(&fp1, std::slice::from_ref(&r), e + SignedDuration::from_mins(30)).is_empty());
    assert_eq!(results_due(&fp1, std::slice::from_ref(&r), e + SignedDuration::from_mins(71)), [ResultKind::Session]);
    r.rows.push(ResultRow {
        position: Some(1),
        driver: "A".into(),
        team: None,
        best_lap_seconds: None,
        gap_seconds: None,
        laps: None,
        dnf: false,
        points: None,
    });
    assert!(results_due(&fp1, &[r], e + SignedDuration::from_mins(200)).is_empty());
}

#[test]
fn rule_fe1_imdb_id_format() {
    let c = c();
    assert!(FilmEntry::try_new(&c, s("tt123")).unwrap_err().has_rule("FE1"));
    assert!(FilmEntry::try_new(&c, s("nm0000001")).unwrap_err().has_rule("FE1"));
    assert!(FilmEntry::try_new(&c, s("tt0111161")).is_ok());
}

#[test]
fn rule_fe2_watched_iff_viewings() {
    let c = c();
    let w = FilmEntry::try_new(&c, s("tt0111161")).unwrap();
    assert!(w.clone().try_log_watched(&c, date(2026, 12, 13), Some(9)).unwrap_err().has_rule("FE2"), "future viewing");
    let seen = w.try_log_watched(&c, date(2026, 12, 10), Some(9)).unwrap();
    assert_eq!(seen.status, FilmEntryStatus::Watched);
    let again = seen.try_log_watched(&c, date(2026, 12, 11), Some(10)).unwrap();
    assert_eq!((again.viewings.len(), again.my_rating), (2, Some(10)));
    let one = again.try_remove_last_viewing(&c).unwrap();
    assert_eq!(one.status, FilmEntryStatus::Watched);
    let none = one.try_remove_last_viewing(&c).unwrap();
    assert_eq!((none.status, none.status.label()), (FilmEntryStatus::Watchlist, "To watch"));
    assert!(none.try_remove_last_viewing(&c).unwrap_err().has_rule("FE2"), "nothing left to remove");
    let direct = FilmEntry::try_new_watched(&c, s("tt0068646"), date(2026, 12, 1), None).unwrap();
    assert_eq!(direct.days_to_watch(), Some(-11));
}

#[test]
fn rule_fe3_ratings_one_to_ten() {
    let c = c();
    let w = FilmEntry::try_new(&c, s("tt0111161")).unwrap();
    assert!(w.clone().try_set_rating(&c, Some(11)).unwrap_err().has_rule("FE3"));
    assert!(w.try_log_watched(&c, date(2026, 12, 10), Some(0)).unwrap_err().has_rule("FE3"));
}

#[test]
fn rule_fe4_episodes_in_order_and_numbered_from_one() {
    let c = c();
    let seasons =
        [Season { number: 1, episodes: 10 }, Season { number: 2, episodes: 10 }, Season { number: 3, episodes: 8 }];
    let shown = |e: &FilmEntry| {
        e.progress(&seasons).iter().map(|p| format!("{}/{}", p.watched, p.total)).collect::<Vec<_>>().join(" ")
    };
    let e = FilmEntry::try_new(&c, s("tt0903747")).unwrap();
    assert_eq!((e.series_state(&seasons), shown(&e).as_str()), (SeriesState::ToWatch, "0/10 0/10 0/8"));
    let all: Vec<u16> = (1..=10).collect();
    let e = e.try_set_season(&c, &seasons, 2, &[2, 1, 2]).unwrap().try_set_season(&c, &seasons, 1, &all).unwrap();
    assert_eq!((e.series_state(&seasons), shown(&e).as_str()), (SeriesState::Watching, "10/10 2/10 0/8"));
    assert_eq!(e.episodes[10], Episode { season: 2, episode: 1 }, "in order, each once");
    assert!(e.clone().try_set_season(&c, &seasons, 0, &[1]).unwrap_err().has_rule("FE4"));
    assert!(e.clone().try_set_season(&c, &seasons, 1, &[0]).unwrap_err().has_rule("FE4"));
    let mut twice = e.clone();
    twice.episodes.push(e.episodes[0]);
    assert!(twice.validate(&c).unwrap_err().has_rule("FE4"));
    // Logged as watched before its episodes were known: all of it was watched.
    let whole = FilmEntry::try_new_watched(&c, s("tt0903747"), date(2026, 12, 1), None).unwrap();
    assert_eq!((whole.series_state(&seasons), shown(&whole).as_str()), (SeriesState::Watched, "10/10 10/10 8/8"));
    let less = whole.try_set_season(&c, &seasons, 3, &[]).unwrap();
    assert_eq!((less.series_state(&seasons), shown(&less).as_str()), (SeriesState::Watching, "10/10 10/10 0/8"));
    let none = less.try_set_season(&c, &seasons, 1, &[]).unwrap().try_set_season(&c, &seasons, 2, &[]).unwrap();
    assert_eq!((none.series_state(&seasons), none.status), (SeriesState::ToWatch, FilmEntryStatus::Watchlist));
    // A new season comes out after everything was watched.
    let seen = none.try_log_series_watched(&c, &seasons[..2], date(2026, 12, 1), None).unwrap();
    assert_eq!(shown(&seen), "10/10 10/10 0/8");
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
