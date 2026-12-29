//! Feeds in the store: F1-1, M1/M2/M4, TL1/TL5, FE1, W1–W3, and caches stay out of the change log.

use crate::common;

use common::{s, store};
use idazmahai_core::feeds::*;
use idazmahai_core::integrations::{AuthScheme, Integration, Provider, SourceRef};
use idazmahai_core::primitives::{LatLon, Location};
use idazmahai_core::time::{Clock, SignedDuration, Timestamp};
use idazmahai_core::types::Percent;
use idazmahai_core::{Id, Ref};
use idazmahai_store::feeds::*;
use idazmahai_store::{Repo, StoreError, WriteTx};
use jiff::civil::date;
use rust_decimal::Decimal;

async fn provider(tx: &mut WriteTx<'_>) -> Integration {
    let i = Integration::try_new(
        tx.clock(),
        Provider::BigBallsData,
        s("BBD"),
        "https://api.example.com".parse().unwrap(),
        AuthScheme::None,
    )
    .unwrap();
    tx.create_integration(&i).await.unwrap();
    i
}
fn src(c: &dyn Clock, i: &Integration, ext: &str) -> SourceRef {
    SourceRef { integration_id: Ref::new(i.meta.id), external_id: s(ext), api_call_id: c.new_id(), fetched_at: c.now() }
}
fn club(id: &str) -> ExternalTeamRef {
    ExternalTeamRef { provider_id: s(id), name: s(id), kind: TeamKind::Club }
}
fn list(c: &dyn Clock, kind: TrackingListKind, ids: &[&str]) -> TrackingList {
    TrackingList::new(c, kind).try_set_teams(c, ids.iter().map(|i| club(i)).collect(), vec![]).unwrap()
}

#[tokio::test]
async fn rule_f1_1_season_round_unique_and_upsert_refreshes() {
    let t = store().await;
    let mut tx = t.store.write().await.unwrap();
    let i = provider(&mut tx).await;
    let c = t.store.clock();
    let race = |id: Id, ext: &str, name: &str| F1Weekend {
        id,
        source: src(c, &i, ext),
        season: 2027,
        round: 6,
        name: s(name),
        circuit: s("Monte Carlo"),
        country: s("Monaco"),
        sessions: vec![F1Session {
            provider_id: Some(s("bb_session_1")),
            kind: F1SessionKind::Race,
            start: c.now() + SignedDuration::from_hours(48),
            end: None,
        }],
        status: F1WeekendStatus::Scheduled,
    };
    let id = upsert_f1_weekend(tx.conn(), &race(c.new_id(), "2027-6", "Monaco GP")).await.unwrap();
    // refresh by the same source keeps the id
    let again = upsert_f1_weekend(tx.conn(), &race(c.new_id(), "2027-6", "Monaco Grand Prix")).await.unwrap();
    assert_eq!(id, again);
    assert_eq!(get_f1_weekend(tx.conn(), id).await.unwrap().unwrap().name.as_str(), "Monaco Grand Prix");
    let e = upsert_f1_weekend(tx.conn(), &race(c.new_id(), "other-id", "Dup")).await.unwrap_err();
    assert!(e.has_rule("F1-1"), "{e}");
}

/// Teams LIV, MCI, FCB, RMA, SEV; competitions EPL, LALIGA; lists Favourite (LIV), England (MCI), Spain (FCB, RMA).
async fn soccer(tx: &mut WriteTx<'_>, c: &dyn Clock) -> (Integration, Vec<Id>, Vec<Id>) {
    let i = provider(tx).await;
    let mut teams = vec![];
    for t in ["LIV", "MCI", "FCB", "RMA", "SEV"] {
        let team = Team {
            id: c.new_id(),
            source: src(c, &i, t),
            name: s(t),
            short_name: None,
            country: s("X"),
            kind: TeamKind::Club,
            logo: None,
        };
        teams.push(upsert_team(tx.conn(), &team).await.unwrap());
    }
    let mut comps = vec![];
    for (x, k) in [("EPL", CompetitionKind::League), ("LALIGA", CompetitionKind::League)] {
        let comp = Competition { id: c.new_id(), source: src(c, &i, x), name: s(x), country: None, kind: k };
        comps.push(upsert_competition(tx.conn(), &comp).await.unwrap());
    }
    let fav = list(c, TrackingListKind::Favourite, &["LIV"]);
    let eng = list(c, TrackingListKind::England, &["MCI"]);
    let eur = list(c, TrackingListKind::Spain, &["FCB", "RMA"]);
    for l in [&fav, &eng, &eur] {
        tx.create_tracking_list(l).await.unwrap();
    }
    (i, teams, comps)
}

fn fixture(
    c: &dyn Clock,
    i: &Integration,
    ext: &str,
    comp: Id,
    home: Id,
    away: Id,
    tracked: Vec<TrackingListKind>,
) -> Match {
    Match {
        id: c.new_id(),
        source: src(c, i, ext),
        competition_id: comp,
        season: s("2026/27"),
        stage: None,
        is_final: false,
        home_team_id: home,
        away_team_id: away,
        kickoff: c.now() + SignedDuration::from_hours(5),
        venue: None,
        status: MatchStatus::Scheduled,
        score: None,
        minute: None,
        tracked_by: tracked,
        lineups: None,
    }
}

#[tokio::test]
async fn rule_m1_m2_backstops_and_forward_only_status() {
    let t = store().await;
    let mut tx = t.store.write().await.unwrap();
    let (i, teams, comps) = soccer(&mut tx, &*t.clock).await;
    let c = t.store.clock();
    let m = fixture(c, &i, "m1", comps[0], teams[0], teams[1], vec![TrackingListKind::Favourite]);
    upsert_match(tx.conn(), &m).await.unwrap();
    let mut ft = m.clone();
    ft.status = MatchStatus::FullTime;
    ft.score = Some(Score { home: 2, away: 1, penalties: None });
    upsert_match(tx.conn(), &ft).await.unwrap();
    assert!(upsert_match(tx.conn(), &m).await.unwrap_err().has_rule("M2"), "FullTime can't go back to Scheduled");
    let e = StoreError::from(
        sqlx::query("UPDATE soccer_matches SET away_team_id = home_team_id").execute(tx.conn()).await.unwrap_err(),
    );
    assert!(e.has_rule("M1"), "{e}");
    let e = StoreError::from(
        sqlx::query("UPDATE soccer_matches SET score_home = NULL, score_away = NULL")
            .execute(tx.conn())
            .await
            .unwrap_err(),
    );
    assert!(e.has_rule("M2"), "{e}");
}

#[tokio::test]
async fn rule_m4_tl5_retracking_on_list_edit_drops_untracked() {
    let t = store().await;
    let mut tx = t.store.write().await.unwrap();
    let (i, teams, comps) = soccer(&mut tx, &*t.clock).await;
    let c = t.store.clock();
    let liv_mci = fixture(c, &i, "m1", comps[0], teams[0], teams[1], vec![TrackingListKind::England]);
    let fcb_rma = fixture(c, &i, "m2", comps[1], teams[2], teams[3], vec![TrackingListKind::Spain]);
    let fcb_sev = fixture(c, &i, "m3", comps[1], teams[2], teams[4], vec![TrackingListKind::Spain]);
    for m in [&liv_mci, &fcb_rma, &fcb_sev] {
        upsert_match(tx.conn(), m).await.unwrap();
    }
    let lists = tracking_lists(tx.conn()).await.unwrap();
    assert_eq!(retrack_matches(tx.conn(), &lists).await.unwrap(), (2, 1)); // FCB–SEV: Sevilla isn't listed
    let stored = get_match(tx.conn(), liv_mci.id).await.unwrap().unwrap();
    assert_eq!(stored.tracked_by, [TrackingListKind::Favourite, TrackingListKind::England]);
    assert!(get_match(tx.conn(), fcb_sev.id).await.unwrap().is_none());
    // Real Madrid no longer found at the provider drops Barcelona–Real Madrid
    let esp = lists.into_iter().find(|l| l.kind == TrackingListKind::Spain).unwrap();
    let edited = esp.clone().try_set_teams(c, vec![club("FCB")], vec![s("Real Madrid")]).unwrap();
    assert_eq!(tx.save_tracking_list("set_teams", &esp, &edited).await.unwrap(), (1, 1));
    let back = tracking_lists(tx.conn()).await.unwrap();
    assert_eq!(back.iter().find(|l| l.kind == TrackingListKind::Spain).unwrap().missing, [s("Real Madrid")]);
    // an empty tracked_by is rejected outright
    let mut none = fixture(c, &i, "m4", comps[0], teams[0], teams[1], vec![]);
    none.tracked_by.clear();
    assert!(upsert_match(tx.conn(), &none).await.unwrap_err().has_rule("M4"));
}

#[tokio::test]
async fn rule_tl1_one_list_per_kind() {
    let t = store().await;
    let mut tx = t.store.write().await.unwrap();
    soccer(&mut tx, &*t.clock).await;
    let again = TrackingList::new(t.store.clock(), TrackingListKind::England);
    assert!(tx.create_tracking_list(&again).await.unwrap_err().has_rule("TL1"));
}

#[tokio::test]
async fn rule_md1_details_stored_and_read_back() {
    let t = store().await;
    let mut tx = t.store.write().await.unwrap();
    let (i, teams, comps) = soccer(&mut tx, &*t.clock).await;
    let c = t.store.clock();
    let m = fixture(c, &i, "m1", comps[0], teams[0], teams[1], vec![TrackingListKind::Favourite]);
    upsert_match(tx.conn(), &m).await.unwrap();
    let goal = MatchEvent {
        minute: Some(45),
        added: Some(2),
        side: Some(Side::Home),
        kind: EventKind::Goal,
        player: Some("Salah".into()),
        related: Some("Szoboszlai".into()),
        detail: None,
        score: Some((1, 0)),
    };
    let mut d = MatchDetails {
        match_id: m.id,
        events: vec![goal],
        full_events: false,
        stats: vec![TeamStat { name: "Possession".into(), home: "54%".into(), away: "46%".into() }],
        lineups: None,
        injuries: vec![Injury { side: Some(Side::Away), player: "Rodri".into(), reason: Some("Knee".into()) }],
        fetched_at: c.now(),
        attempts: 1,
        complete: false,
    };
    put_match_details(tx.conn(), &d).await.unwrap();
    assert_eq!(match_details(tx.conn(), m.id).await.unwrap().unwrap(), d);
    d.attempts = 2;
    d.complete = true;
    put_match_details(tx.conn(), &d).await.unwrap();
    assert_eq!(match_details(tx.conn(), m.id).await.unwrap().unwrap(), d);
}

#[tokio::test]
async fn rule_f1_2_results_stored_per_session_and_kind() {
    let t = store().await;
    let mut tx = t.store.write().await.unwrap();
    let i = provider(&mut tx).await;
    let c = t.store.clock();
    let w = F1Weekend {
        id: c.new_id(),
        source: src(c, &i, "2027-6"),
        season: 2027,
        round: 6,
        name: s("Monaco Grand Prix"),
        circuit: s("Monte Carlo"),
        country: s("Monaco"),
        sessions: vec![F1Session {
            provider_id: Some(s("bb_session_9")),
            kind: F1SessionKind::Race,
            start: c.now(),
            end: None,
        }],
        status: F1WeekendStatus::Scheduled,
    };
    let id = upsert_f1_weekend(tx.conn(), &w).await.unwrap();
    assert_eq!(get_f1_weekend(tx.conn(), id).await.unwrap().unwrap().sessions[0].provider_id, Some(s("bb_session_9")));
    let row = ResultRow {
        position: Some(1),
        driver: "Max Verstappen".into(),
        team: Some("Red Bull".into()),
        best_lap_seconds: None,
        gap_seconds: None,
        laps: Some(78),
        dnf: false,
        points: Some(Decimal::new(125, 1)),
    };
    let mut r = SessionResults {
        weekend_id: id,
        session: F1SessionKind::Race,
        kind: ResultKind::FinishOrder,
        rows: vec![row],
        fetched_at: c.now(),
        attempts: 1,
    };
    put_session_results(tx.conn(), &r).await.unwrap();
    r.attempts = 2;
    put_session_results(tx.conn(), &r).await.unwrap();
    let mut cl = r.clone();
    cl.kind = ResultKind::Classification;
    put_session_results(tx.conn(), &cl).await.unwrap();
    let all = session_results(tx.conn(), id).await.unwrap();
    assert_eq!(all.len(), 2);
    assert!(all.contains(&r) && all.contains(&cl));
    // re-syncing the weekend keeps its results
    upsert_f1_weekend(tx.conn(), &w).await.unwrap();
    assert_eq!(session_results(tx.conn(), id).await.unwrap().len(), 2);
}

#[tokio::test]
async fn rule_fe1_one_entry_per_film_and_round_trip() {
    let t = store().await;
    let mut tx = t.store.write().await.unwrap();
    let i = provider(&mut tx).await;
    let c = t.store.clock();
    let film = Film {
        id: c.new_id(),
        source: src(c, &i, "tt0111161"),
        imdb_id: s("tt0111161"),
        title: s("The Shawshank Redemption"),
        year: Some(1994),
        runtime_mins: Some(142),
        genres: vec![s("Drama")],
        poster: None,
        imdb_rating: Some(Decimal::new(93, 1)),
        kind: FilmKind::Movie,
        seasons: vec![],
        trailer: None,
    };
    upsert_film(tx.conn(), &film).await.unwrap();
    let w = FilmEntry::try_new(c, s("tt0111161")).unwrap();
    tx.create_film_entry(&w).await.unwrap();
    let seen = w.clone().try_log_watched(c, date(2026, 12, 10), Some(10)).unwrap();
    tx.save_film_entry("log_watched", &w, &seen).await.unwrap();
    assert_eq!(&FilmEntry::get(tx.conn(), w.meta.id).await.unwrap().unwrap(), &seen);
    // A refresh without a trailer keeps the one that was found.
    let link = |id: &str| url::Url::parse(&format!("https://www.youtube.com/watch?v={id}")).unwrap();
    upsert_film(tx.conn(), &Film { trailer: Some(link("a")), ..film.clone() }).await.unwrap();
    upsert_film(tx.conn(), &film).await.unwrap();
    let kept: Option<String> = sqlx::query_scalar("SELECT trailer FROM films").fetch_one(tx.conn()).await.unwrap();
    assert_eq!(kept.as_deref(), Some(link("a").as_str()));
    let dup = FilmEntry::try_new(c, s("tt0111161")).unwrap();
    assert!(tx.create_film_entry(&dup).await.unwrap_err().has_rule("FE1"));
    let e =
        StoreError::from(sqlx::query("UPDATE film_entries SET my_rating = 11").execute(tx.conn()).await.unwrap_err());
    assert!(e.has_rule("FE3"), "{e}");
}

#[tokio::test]
async fn rule_fe4_episodes_round_trip() {
    let t = store().await;
    let mut tx = t.store.write().await.unwrap();
    let c = t.store.clock();
    let w = FilmEntry::try_new(c, s("tt0903747")).unwrap();
    tx.create_film_entry(&w).await.unwrap();
    let seasons = [Season { number: 1, episodes: 7 }, Season { number: 2, episodes: 13 }];
    let some = w.clone().try_set_season(c, &seasons, 2, &[3, 1]).unwrap();
    tx.save_film_entry("set_episodes", &w, &some).await.unwrap();
    assert_eq!(FilmEntry::get(tx.conn(), w.meta.id).await.unwrap().unwrap(), some);
    let e = StoreError::from(sqlx::query("UPDATE film_episodes SET season = 0").execute(tx.conn()).await.unwrap_err());
    assert!(e.has_rule("FE4"), "{e}");
}

async fn weather_loc(
    tx: &mut WriteTx<'_>,
    c: &dyn Clock,
    name: &str,
    coords: bool,
    primary: bool,
) -> idazmahai_store::StoreResult<WeatherLocation> {
    let ll = coords.then(|| LatLon::new(Decimal::new(4188, 2), Decimal::new(-8763, 2)).unwrap());
    let loc = Location::try_new(c, s(name), s(&format!("{name} street")), None, ll).unwrap();
    tx.create(&loc).await.unwrap();
    let mut with = loc.clone();
    with.coordinates = Some(LatLon::new(Decimal::ONE, Decimal::ONE).unwrap());
    let w = WeatherLocation::try_new(c, &with, primary).unwrap();
    tx.create_weather_location(&w).await
}

#[tokio::test]
async fn rule_w2_one_primary_with_coordinates() {
    let t = store().await;
    let mut tx = t.store.write().await.unwrap();
    assert!(weather_loc(&mut tx, &*t.clock, "Nowhere", false, true).await.unwrap_err().has_rule("W2"));
    let home = weather_loc(&mut tx, &*t.clock, "Home", true, false).await.unwrap();
    assert!(home.is_primary, "the first becomes primary");
    let work = weather_loc(&mut tx, &*t.clock, "Work", true, true).await.unwrap();
    assert!(!WeatherLocation::get(tx.conn(), home.meta.id).await.unwrap().unwrap().is_primary);
    tx.set_primary_weather_location(home.meta.id).await.unwrap();
    assert!(!WeatherLocation::get(tx.conn(), work.meta.id).await.unwrap().unwrap().is_primary);
    let e = StoreError::from(
        sqlx::query("UPDATE weather_locations SET is_primary = 1").execute(tx.conn()).await.unwrap_err(),
    );
    assert!(e.has_rule("W2"), "{e}");
}

#[tokio::test]
async fn rule_w1_store_hourly_freezes_past_hours() {
    let t = store().await;
    let mut tx = t.store.write().await.unwrap();
    let w = weather_loc(&mut tx, &*t.clock, "Home", true, true).await.unwrap();
    let c = t.store.clock();
    let now = c.now();
    let h = |n: i64| now + SignedDuration::from_hours(n);
    let row = |hour: Timestamp, issued: Timestamp, temp: i64| HourlyWeather {
        weather_location_id: w.meta.id,
        hour,
        temperature_c: Decimal::from(temp),
        precipitation_probability: Percent::new(Decimal::from(20)).unwrap(),
        precipitation_mm: Decimal::ZERO,
        sky: None,
        apparent_c: None,
        humidity: None,
        wind_kmh: None,
        issued_at: issued,
        api_call_id: c.new_id(),
    };
    assert_eq!(tx.store_hourly(&[row(h(-1), h(-3), 4), row(h(2), h(-3), 6)]).await.unwrap(), 2);
    // a fresh fetch: the past hour stays frozen, the future hour updates
    assert_eq!(tx.store_hourly(&[row(h(-1), h(0), 9), row(h(2), h(0), 8)]).await.unwrap(), 1);
    assert_eq!(get_hourly(tx.conn(), w.meta.id, h(-1)).await.unwrap().unwrap().temperature_c, Decimal::from(4));
    assert_eq!(get_hourly(tx.conn(), w.meta.id, h(2)).await.unwrap().unwrap().temperature_c, Decimal::from(8));
}

#[tokio::test]
async fn rule_w3_spells_replaced_without_overlap() {
    let t = store().await;
    let mut tx = t.store.write().await.unwrap();
    let w = weather_loc(&mut tx, &*t.clock, "Home", true, true).await.unwrap();
    let c = t.store.clock();
    let at = |q: i64| c.now() + SignedDuration::from_mins(15 * q);
    let steps: Vec<_> =
        [(0, 3), (1, 3), (2, 0), (5, 4), (6, 0)].iter().map(|(q, x)| (at(*q), Decimal::new(*x, 1))).collect();
    let found = detect_spells(w.meta.id, &steps, at(0));
    assert_eq!(found.len(), 2);
    tx.replace_spells(w.meta.id, at(0), &found).await.unwrap();
    assert_eq!(spells(tx.conn(), w.meta.id).await.unwrap(), found);
    // a new spell overlapping one that is kept (before `from`) is rejected
    let mut clash = found[1].clone();
    clash.starts_at = at(1);
    clash.ends_at = Some(at(6));
    assert!(tx.replace_spells(w.meta.id, at(3), &[clash]).await.unwrap_err().has_rule("W3"));
    // A refresh whose data starts while a stored spell is still going replaces that spell
    // (the next sync's 15-minute steps start before the last spell ended).
    let again = detect_spells(w.meta.id, &steps[1..], at(1));
    tx.replace_spells(w.meta.id, at(1), &again).await.unwrap();
    let now_stored = spells(tx.conn(), w.meta.id).await.unwrap();
    assert_eq!(now_stored.len(), 2, "{now_stored:?}");
    assert_eq!(now_stored[0].starts_at, at(1), "the old spell from at(0) was replaced, not kept beside the new one");
    let e = StoreError::from(
        sqlx::query("UPDATE weather_spells SET ends_at = starts_at").execute(tx.conn()).await.unwrap_err(),
    );
    assert!(e.has_rule("W3"), "{e}");
}

#[tokio::test]
async fn fetched_caches_stay_out_of_the_change_log() {
    let t = store().await;
    let mut tx = t.store.write().await.unwrap();
    let (i, teams, comps) = soccer(&mut tx, &*t.clock).await;
    let c = t.store.clock();
    upsert_match(tx.conn(), &fixture(c, &i, "m1", comps[0], teams[0], teams[1], vec![TrackingListKind::England]))
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let types: Vec<String> = sqlx::query_scalar("SELECT DISTINCT record_type FROM change_log ORDER BY 1")
        .fetch_all(t.store.raw_writer())
        .await
        .unwrap();
    assert_eq!(types, ["Integration", "TrackingList"]);
}
