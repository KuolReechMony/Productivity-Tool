//! Setup and the sync jobs. Every job reads and writes through a
//! [`Db`]; calls go through [`super::call::get_json`], so each one is logged.

use std::collections::{HashMap, HashSet};

use idazmahai_core::feeds::{
    CompetitionCandidate, CompetitionKind, F1Weekend, Match, MatchRule, MatchView, Team, TeamCandidate, TeamKind,
    TrackingList, TrackingListKind, detect_spells, tracked_by,
};
use idazmahai_core::integrations::{AuthScheme, FetchJob, Integration, JobTrigger, SourceRef};
use idazmahai_core::primitives::Location;
use idazmahai_core::settings::Module;
use idazmahai_core::time::{SpanVal, Time};
use idazmahai_core::types::NonEmptyString;
use idazmahai_core::{Id, Ref};
use idazmahai_store::feeds::{
    tracking_lists, upsert_competition, upsert_f1_weekend, upsert_film, upsert_match, upsert_team,
};
use idazmahai_store::queries::live;

use super::bbs;
use super::call::{Net, Source, get_json, integration};
use super::omdb;
use super::openmeteo;
use crate::data::Db;

fn nes(s: &str) -> NonEmptyString {
    NonEmptyString::parse(s.trim()).unwrap_or_else(|_| NonEmptyString::parse("?").expect("literal"))
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// The jobs: name, source, trigger. (`f1.schedule` ran on the single BigBallsData integration
/// before keys were split per sport; it is archived by [`seed`] and `f1.calendar` replaces it.)
pub fn job_specs() -> Vec<(&'static str, Source, JobTrigger)> {
    let every = |h: i64, m: i64| JobTrigger::Every { every: SpanVal(jiff::Span::new().hours(h).minutes(m)) };
    vec![
        ("soccer.fixtures", Source::Soccer, every(6, 0)),
        ("soccer.live", Source::Soccer, every(0, 5)),
        ("f1.calendar", Source::F1, JobTrigger::Daily { at: Time::constant(6, 0, 0, 0) }),
        ("weather.hourly", Source::Weather, every(1, 0)),
        ("weather.nowcast", Source::Weather, every(0, 15)),
        ("films.details", Source::Films, every(6, 0)),
    ]
}

/// Name of the single BigBallsData integration from before keys were split per sport.
const LEGACY_BBS: &str = "BigBallsData";

/// Creates whatever is missing: one integration per [`Source`] (Open-Meteo enabled, it needs
/// no key), one tracking list of each kind (**TL1**), and the jobs. Safe to run at every start.
///
/// An install from before the split has one integration called `BigBallsData`; it becomes
/// `BigBallsData Soccer` (its key, if any, stays with it: test it in Me → Integrations), and
/// its F1 job is archived so the new `f1.calendar` job runs on `BigBallsData F1`.
pub fn seed(db: &Db) -> Result<(), String> {
    // Each step stands alone, so one feed's problem never keeps another from being set up.
    let mut errors = vec![];
    let mut step = |what: &str, r: Result<(), String>| {
        if let Err(e) = r {
            errors.push(format!("{what}: {e}"));
        }
    };
    step("rename", adopt_legacy_bbs(db));
    for src in Source::ALL {
        step(src.name(), seed_source(db, src));
    }
    step("tracking lists", seed_lists(db));
    if errors.is_empty() { Ok(()) } else { Err(errors.join("; ")) }
}

/// An install from before the split: `BigBallsData` becomes `BigBallsData Soccer`, and its
/// F1 job is archived (the F1 integration gets its own).
fn adopt_legacy_bbs(db: &Db) -> Result<(), String> {
    let c = db.clock();
    let existing = db.read(async |x| live::<Integration>(x, true).await).map_err(err)?;
    let has = |n: &str| existing.iter().any(|i| i.name.as_str().eq_ignore_ascii_case(n));
    if let Some(old) = existing.iter().find(|i| i.name.as_str() == LEGACY_BBS)
        && !has(Source::Soccer.name())
    {
        let after = old
            .clone()
            .try_update(c, nes(Source::Soccer.name()), old.base_url.clone(), old.quota.clone(), old.notes.clone())
            .map_err(|e| crate::tui::form::plain(&e))?;
        db.write(async |tx| tx.save_integration("rename", old, &after).await).map_err(err)?;
    }
    let jobs = db.read(async |x| live::<FetchJob>(x, false).await).map_err(err)?;
    if let Some(old) = jobs.iter().find(|j| j.name.as_str() == "f1.schedule") {
        let id = old.meta.id;
        db.write(async |tx| tx.archive::<FetchJob>(id).await.map(|_| ())).map_err(err)?;
    }
    Ok(())
}

/// The integration of `src` (enabled at once when it needs no key) and its jobs.
fn seed_source(db: &Db, src: Source) -> Result<(), String> {
    let c = db.clock();
    let existing = db.read(async |x| live::<Integration>(x, true).await).map_err(err)?;
    if !existing.iter().any(|i| Source::of(i) == Some(src)) {
        let auth = src.auth();
        let url = url::Url::parse(src.base_url()).map_err(err)?;
        let i = Integration::try_new(c, src.provider(), nes(src.name()), url, auth.clone())
            .map_err(|e| crate::tui::form::plain(&e))?;
        let id = i.meta.id;
        db.write(async |tx| {
            tx.create_integration(&i).await?;
            if auth == AuthScheme::None {
                tx.enable_integration(id).await?;
            }
            Ok(())
        })
        .map_err(err)?;
    }
    let Some(i) = integration(db, src)? else { return Ok(()) };
    let jobs = db.read(async |x| live::<FetchJob>(x, true).await).map_err(err)?;
    for (name, s, trigger) in job_specs() {
        if s != src || jobs.iter().any(|j| j.name.as_str() == name) {
            continue;
        }
        let j = FetchJob::try_new(c, nes(name), &i, Module::Feeds, trigger).map_err(|e| crate::tui::form::plain(&e))?;
        db.write(async |tx| tx.create_fetch_job(&j).await).map_err(err)?;
    }
    Ok(())
}

/// One tracking list of each kind (**TL1**).
fn seed_lists(db: &Db) -> Result<(), String> {
    let c = db.clock();
    let lists = db.read(async |x| tracking_lists(x).await).map_err(err)?;
    for k in TrackingListKind::ALL {
        if !lists.iter().any(|l| l.kind == *k) {
            let l = TrackingList::new(c, *k);
            db.write(async |tx| tx.create_tracking_list(&l).await).map_err(err)?;
        }
    }
    Ok(())
}

/// Result of one job run: a short outcome for the job record and the UI.
pub type Outcome = Result<String, String>;

/// Runs one job now (manual or scheduled) and records the run (with backoff on failure).
pub fn run(db: &Db, net: &Net, job: &FetchJob) -> Outcome {
    let name = job.name.as_str();
    let out = match name {
        "soccer.fixtures" => soccer_fixtures(db, net, name),
        "soccer.live" => soccer_live(db, net, name),
        "f1.calendar" | "f1.schedule" => f1_schedule(db, net, name),
        "weather.hourly" | "weather.nowcast" => weather(db, net, name),
        "films.details" => film_details(db, net, name),
        other => Err(format!("unknown job {other}")),
    };
    let (ok, text) = match &out {
        Ok(s) => (true, s.clone()),
        Err(e) => (false, e.clone()),
    };
    let id = job.meta.id;
    let outcome = nes(&text.chars().take(200).collect::<String>());
    db.write(async |tx| tx.record_job_run(id, ok, outcome, &[]).await.map(|_| ())).map_err(err)?;
    out
}

/// Runs every due job whose integration and job are enabled. Returns `(job, outcome)` per job
/// that ran.
pub fn run_due(db: &Db, net: &Net) -> Vec<(String, Outcome)> {
    let now = db.clock().now();
    let Ok(due) = db.read(async |c| idazmahai_store::integrations::due_jobs(c, now).await) else { return vec![] };
    let integs = db.read(async |c| live::<Integration>(c, false).await).unwrap_or_default();
    let mut out = vec![];
    for j in due {
        let Some(i) = integs.iter().find(|i| i.meta.id == j.integration_id.id) else { continue };
        if j.blocked_by(i).is_some() {
            continue;
        }
        out.push((j.name.as_str().to_string(), run(db, net, &j)));
    }
    out
}

/// The feed a job belongs to.
pub fn source_of(job: &str) -> Option<Source> {
    match job {
        "f1.schedule" => Some(Source::F1),
        _ => job_specs().into_iter().find(|(n, _, _)| *n == job).map(|(_, s, _)| s),
    }
}

/// Runs the jobs of one feed (`Some`) or of every feed (`None`) now, ignoring schedules.
/// Each feed stands alone: when one feed is asked for and isn't set up, that is reported;
/// when all are, the ones not set up are simply skipped.
pub fn run_all(db: &Db, net: &Net, only: Option<Source>) -> Vec<(String, Outcome)> {
    let jobs = db.read(async |c| live::<FetchJob>(c, false).await).unwrap_or_default();
    let integs = db.read(async |c| live::<Integration>(c, false).await).unwrap_or_default();
    let mut out = vec![];
    for j in jobs.iter().filter(|j| j.enabled) {
        let src = source_of(j.name.as_str());
        if only.is_some() && src != only {
            continue;
        }
        let i = integs.iter().find(|i| i.meta.id == j.integration_id.id);
        if !i.is_some_and(|i| i.enabled) {
            if only.is_some() {
                let name = i.map_or("?", |i| i.name.as_str());
                out.push((
                    j.name.as_str().to_string(),
                    Err(format!("{name} isn't set up: add its key in Me → Integrations")),
                ));
            }
            continue;
        }
        out.push((j.name.as_str().to_string(), run(db, net, j)));
    }
    out
}

// ───────────────────────────── soccer ─────────────────────────────

/// Stores matches that at least one list tracks (**M4**), with their teams and competitions.
/// Returns `(stored, untracked, failed)`.
pub fn store_matches(
    db: &Db,
    rows: &[bbs::MatchRow],
    lists: &[TrackingList],
    integ: Id,
    call: Id,
) -> Result<(u32, u32, u32), String> {
    let at = db.clock().now();
    let national: HashSet<&str> = lists
        .iter()
        .filter(|l| l.kind == TrackingListKind::National)
        .flat_map(|l| l.teams.iter().map(|t| t.provider_id.as_str()))
        .collect();
    let src = |ext: &str| SourceRef {
        integration_id: Ref::new(integ),
        external_id: nes(ext),
        api_call_id: call,
        fetched_at: at,
    };
    let mut keep = vec![];
    let mut untracked = 0;
    for r in rows {
        let kind = bbs::competition_kind(&r.league.1);
        let view = MatchView {
            competition: &r.league.0,
            competition_kind: kind,
            home: &r.home.0,
            away: &r.away.0,
            is_final: r.is_final,
        };
        let tracked = tracked_by(lists, &view);
        if tracked.is_empty() {
            untracked += 1;
        } else {
            keep.push((r, kind, tracked));
        }
    }
    let (mut stored, mut failed) = (0u32, 0u32);
    db.write(async |tx| {
        for (r, kind, tracked) in &keep {
            let team = |(id, name): &(String, String)| Team {
                id: Id(uuid::Uuid::now_v7()),
                source: src(id),
                name: nes(name),
                short_name: None,
                country: nes("?"),
                kind: if national.contains(id.as_str()) { TeamKind::National } else { TeamKind::Club },
            };
            let home = upsert_team(tx.conn(), &team(&r.home)).await?;
            let away = upsert_team(tx.conn(), &team(&r.away)).await?;
            let comp = idazmahai_core::feeds::Competition {
                id: Id(uuid::Uuid::now_v7()),
                source: src(&r.league.0),
                name: nes(&r.league.1),
                country: None,
                kind: *kind,
            };
            let comp = upsert_competition(tx.conn(), &comp).await?;
            let m = Match {
                id: Id(uuid::Uuid::now_v7()),
                source: src(&r.id),
                competition_id: comp,
                season: nes(&r.season),
                stage: r.stage.as_deref().map(nes),
                is_final: r.is_final,
                home_team_id: home,
                away_team_id: away,
                kickoff: r.kickoff,
                venue: r.venue.as_deref().map(nes),
                status: r.status,
                score: r.score,
                minute: r.minute,
                tracked_by: tracked.clone(),
                lineups: None,
            };
            // A bad row (e.g. a status going backwards, M2) is skipped, not fatal.
            sqlx::query("SAVEPOINT m").execute(tx.conn()).await?;
            match upsert_match(tx.conn(), &m).await {
                Ok(_) => {
                    sqlx::query("RELEASE m").execute(tx.conn()).await?;
                    stored += 1;
                }
                Err(_) => {
                    sqlx::query("ROLLBACK TO m").execute(tx.conn()).await?;
                    sqlx::query("RELEASE m").execute(tx.conn()).await?;
                    failed += 1;
                }
            }
        }
        Ok(())
    })
    .map_err(err)?;
    Ok((stored, untracked, failed))
}

fn soccer_fixtures(db: &Db, net: &Net, job: &str) -> Outcome {
    let lists = db.read(async |c| tracking_lists(c).await).map_err(err)?;
    let teams: Vec<String> = {
        let mut seen = HashSet::new();
        lists
            .iter()
            .flat_map(|l| l.teams.iter())
            .map(|t| t.provider_id.as_str().to_string())
            .filter(|t| seen.insert(t.clone()))
            .collect()
    };
    if teams.is_empty() {
        return Ok("no teams on the lists yet (Feeds → Lists)".into());
    }
    let (mut stored, mut skipped, mut failed, mut errors) = (0, 0, 0, vec![]);
    for t in &teams {
        match get_json(
            db,
            net,
            Source::Soccer,
            job,
            "/v1/teams/{id}/matches",
            &format!("/v1/teams/{}/matches", super::call::enc(t)),
            &[("limit", "100".into())],
        ) {
            Ok(f) => {
                let (rows, bad) = bbs::matches(&f.json);
                let (s, _, x) = store_matches(db, &rows, &lists, f.integration.meta.id, f.call_id)?;
                stored += s;
                skipped += bad;
                failed += x;
            }
            Err(e) => errors.push(e),
        }
    }
    if errors.len() == teams.len() {
        return Err(errors.remove(0));
    }
    Ok(format!(
        "{stored} matches for {} teams{}{}",
        teams.len(),
        plural_note(skipped + failed as usize, "unreadable"),
        plural_note(errors.len(), "team failed")
    ))
}

fn plural_note(n: usize, what: &str) -> String {
    if n == 0 { String::new() } else { format!(", {n} {what}") }
}

fn soccer_live(db: &Db, net: &Net, job: &str) -> Outcome {
    let now = db.clock().now().as_microsecond();
    let from = now - 3 * 3600 * 1_000_000;
    let to = now + 10 * 60 * 1_000_000;
    let soon: i64 = db
        .read(async |c| {
            Ok(sqlx::query_scalar(
                "SELECT count(*) FROM soccer_matches WHERE kickoff BETWEEN ? AND ? AND status IN ('Scheduled','Live','HalfTime')",
            )
            .bind(from)
            .bind(to)
            .fetch_one(c)
            .await?)
        })
        .map_err(err)?;
    if soon == 0 {
        return Ok("no tracked match in progress".into());
    }
    let lists = db.read(async |c| tracking_lists(c).await).map_err(err)?;
    let f = get_json(
        db,
        net,
        Source::Soccer,
        job,
        "/v1/matches",
        "/v1/matches",
        &[("sport", "football".into()), ("status", "live".into()), ("limit", "200".into())],
    )?;
    let (rows, _) = bbs::matches(&f.json);
    let (s, _, _) = store_matches(db, &rows, &lists, f.integration.meta.id, f.call_id)?;
    Ok(format!("{s} live matches updated"))
}

/// Searches the provider's teams by name (**TL7**). National teams come from the World Cup
/// listing; clubs from the full listing (cached for the session, as there is no search endpoint).
pub fn search_teams(db: &Db, net: &Net, query: &str, national: bool) -> Result<Vec<TeamCandidate>, String> {
    let mut cache = net.team_cache.lock().expect("cache");
    let entry = cache.entry(national).or_insert_with(|| (vec![], Id(uuid::Uuid::nil())));
    if entry.0.is_empty() {
        for page in 0..15 {
            let mut q =
                vec![("sport", "football".to_string()), ("limit", "200".into()), ("offset", (page * 200).to_string())];
            if national {
                q.push(("tournament", "wc2026".into()));
            }
            let f = get_json(db, net, Source::Soccer, "teams.search", "/v1/teams", "/v1/teams", &q)?;
            let rows = bbs::teams(&f.json, national);
            let n = rows.len();
            entry.0.extend(rows);
            entry.1 = f.call_id;
            if n < 200 {
                break;
            }
        }
    }
    let call = entry.1;
    Ok(bbs::search(&entry.0, query).iter().take(30).filter_map(|r| bbs::candidate(r, call)).collect())
}

/// The provider's football competitions (**TL8**).
pub fn competitions(db: &Db, net: &Net) -> Result<Vec<CompetitionCandidate>, String> {
    let f = get_json(
        db,
        net,
        Source::Soccer,
        "leagues.list",
        "/v1/leagues",
        "/v1/leagues",
        &[("sport", "football".into())],
    )?;
    let mut v = bbs::leagues(&f.json, f.call_id);
    v.sort_by_key(|c| c.competition.name.as_str().to_lowercase());
    Ok(v)
}

/// The default competitions of each tracking list, as `(list, name patterns, rule)`.
/// A pattern matches when every `&`-separated word is in the folded competition name.
pub fn default_scopes() -> Vec<(TrackingListKind, &'static [&'static str], MatchRule)> {
    use MatchRule::{AnyListTeam as Any, BothListTeams as Both};
    use TrackingListKind::{England, Europe, National};
    vec![
        (England, &["premier league"], Any),
        (England, &["champions league"], Any),
        (England, &["fa cup"], Both),
        (England, &["efl cup", "league cup", "carabao"], Both),
        (England, &["community shield"], Both),
        (Europe, &["champions league"], Any),
        (Europe, &["europa league"], Both),
        (Europe, &["conference league"], Both),
        (Europe, &["uefa super cup"], Both),
        (Europe, &["la liga", "laliga"], Both),
        (Europe, &["bundesliga"], Both),
        (Europe, &["serie a"], Both),
        (Europe, &["ligue 1"], Both),
        (Europe, &["copa del rey"], Both),
        (Europe, &["dfb pokal", "dfb-pokal"], Both),
        (Europe, &["coppa italia"], Both),
        (Europe, &["coupe de france"], Both),
        (Europe, &["supercopa"], Both),
        (Europe, &["dfl supercup", "dfl-supercup"], Both),
        (Europe, &["supercoppa"], Both),
        (Europe, &["trophee des champions"], Both),
        (National, &["world cup"], Both),
        (National, &["european championship", "uefa euro"], Both),
        (National, &["copa america"], Both),
        (National, &["nations league"], Both),
        (National, &["africa cup", "afcon"], Both),
    ]
}

/// Adds the default scopes to the lists, using the provider's competition list. Returns how
/// many were added (existing ones are kept).
pub fn apply_default_scopes(db: &Db, net: &Net) -> Result<usize, String> {
    let comps = competitions(db, net)?;
    let c = db.clock();
    let mut lists = db.read(async |x| tracking_lists(x).await).map_err(err)?;
    let mut added = 0;
    for (kind, patterns, rule) in default_scopes() {
        let Some(list) = lists.iter_mut().find(|l| l.kind == kind) else { continue };
        let found = comps.iter().filter(|cc| {
            let n = bbs::fold(cc.competition.name.as_str());
            let women = n.contains("women") || n.contains("femenin") || n.contains("frauen");
            let lower = n.contains("2. bundesliga")
                || n.contains("bundesliga 2")
                || n.contains("serie b")
                || n.contains("ligue 2");
            !women && !lower && patterns.iter().any(|p| n.contains(&bbs::fold(p)))
        });
        for cc in found {
            if list.competitions.iter().any(|x| x.competition.provider_id == cc.competition.provider_id) {
                continue;
            }
            let before = list.clone();
            match before.clone().try_add_competition(c, cc.clone(), rule) {
                Ok(after) => {
                    db.write(async |tx| tx.save_tracking_list("add_competition", &before, &after).await)
                        .map_err(err)?;
                    *list = after;
                    added += 1;
                }
                Err(_) => continue,
            }
        }
    }
    Ok(added)
}

// ───────────────────────────── F1 ─────────────────────────────

fn f1_schedule(db: &Db, net: &Net, job: &str) -> Outcome {
    let year = db.clock().today().year();
    let f = get_json(
        db,
        net,
        Source::F1,
        job,
        "/v1/matches",
        "/v1/matches",
        &[("sport", "formula1".into()), ("season", year.to_string()), ("limit", "200".into())],
    )?;
    let ws = bbs::weekends(&bbs::f1_sessions(&f.json), year);
    if ws.is_empty() {
        return Ok("no F1 sessions in the reply".into());
    }
    let (integ, call, at) = (f.integration.meta.id, f.call_id, db.clock().now());
    let mut n = 0;
    db.write(async |tx| {
        for w in &ws {
            let wk = F1Weekend {
                id: Id(uuid::Uuid::now_v7()),
                source: SourceRef {
                    integration_id: Ref::new(integ),
                    external_id: nes(&w.external_id),
                    api_call_id: call,
                    fetched_at: at,
                },
                season: u16::try_from(year).unwrap_or(0),
                round: w.round,
                name: nes(&w.name),
                circuit: nes(&w.circuit),
                country: nes(&w.country),
                sessions: w.sessions.clone(),
                status: w.status,
            };
            if wk.validate().is_ok() {
                upsert_f1_weekend(tx.conn(), &wk).await?;
                n += 1;
            }
        }
        Ok(())
    })
    .map_err(err)?;
    Ok(format!("{n} race weekends"))
}

// ───────────────────────────── weather ─────────────────────────────

fn weather(db: &Db, net: &Net, job: &str) -> Outcome {
    let Some((loc_id, _)) =
        db.read(async |c| idazmahai_store::queries::primary_weather_location(c).await).map_err(err)?
    else {
        return Ok("no weather location (Me → Places: [W] on a place with coordinates)".into());
    };
    let wl: idazmahai_core::feeds::WeatherLocation = db.get(loc_id).map_err(err)?.ok_or("weather location gone")?;
    let place: Location = db.get(wl.location_id.id).map_err(err)?.ok_or("place gone")?;
    let Some(coord) = place.coordinates else { return Err(format!("{} has no coordinates", place.name.as_str())) };
    let f = get_json(
        db,
        net,
        Source::Weather,
        job,
        "/v1/forecast",
        "/v1/forecast",
        &openmeteo::query(coord.lat(), coord.lon()),
    )?;
    let now = db.clock().now();
    let rows = openmeteo::hourly(&f.json, loc_id, now, f.call_id);
    let sun = openmeteo::sun(&f.json);
    let spells = detect_spells(loc_id, &openmeteo::steps(&f.json), now);
    let from = now - jiff::SignedDuration::from_hours(1);
    let stored = db
        .write(async |tx| {
            let n = tx.store_hourly(&rows).await?;
            tx.store_sun(loc_id, &sun).await?;
            tx.replace_spells(loc_id, from, &spells).await?;
            Ok(n)
        })
        .map_err(err)?;
    Ok(format!(
        "{stored} hours, {} rain spells for {}",
        spells.iter().filter(|s| s.forecast).count(),
        place.name.as_str()
    ))
}

// ───────────────────────────── films ─────────────────────────────

/// Searches films by title.
pub fn search_films(db: &Db, net: &Net, query: &str) -> Result<Vec<omdb::Hit>, String> {
    let f = get_json(
        db,
        net,
        Source::Films,
        "films.search",
        "/",
        "/",
        &[("s", query.to_string()), ("type", "movie".into())],
    )?;
    if let Some(e) = omdb::error(&f.json) {
        return if e.to_lowercase().contains("not found") { Ok(vec![]) } else { Err(format!("OMDb: {e}")) };
    }
    Ok(omdb::search(&f.json))
}

/// Fetches and stores one film's details.
pub fn fetch_film(db: &Db, net: &Net, job: &str, imdb: &str) -> Result<(), String> {
    let f = get_json(db, net, Source::Films, job, "/", "/", &[("i", imdb.to_string())])?;
    if let Some(e) = omdb::error(&f.json) {
        return Err(format!("OMDb: {e}"));
    }
    let film =
        omdb::film(&f.json, f.integration.meta.id, f.call_id, db.clock().now()).ok_or("OMDb: unexpected reply")?;
    db.write(async |tx| upsert_film(tx.conn(), &film).await.map(|_| ())).map_err(err)
}

fn film_details(db: &Db, net: &Net, job: &str) -> Outcome {
    let have: HashSet<String> = db
        .read(async |c| idazmahai_store::queries::film_titles(c).await)
        .map_err(err)?
        .into_iter()
        .map(|t| t.0)
        .collect();
    let entries: Vec<idazmahai_core::feeds::FilmEntryData> =
        db.read(async |c| live::<idazmahai_core::feeds::FilmEntryData>(c, true).await).map_err(err)?;
    let missing: Vec<String> =
        entries.iter().map(|e| e.imdb_id.as_str().to_string()).filter(|i| !have.contains(i)).take(20).collect();
    if missing.is_empty() {
        return Ok("all films have details".into());
    }
    let mut errors: HashMap<String, usize> = HashMap::new();
    let mut ok = 0;
    for i in &missing {
        match fetch_film(db, net, job, i) {
            Ok(()) => ok += 1,
            Err(e) => *errors.entry(e).or_default() += 1,
        }
    }
    if ok == 0 {
        return Err(errors.into_keys().next().unwrap_or_default());
    }
    Ok(format!("details for {ok} films"))
}

/// Integration and kind of a candidate for UI messages.
pub fn kind_word(k: CompetitionKind) -> &'static str {
    match k {
        CompetitionKind::League => "league",
        CompetitionKind::Cup => "cup",
        CompetitionKind::International => "international",
        CompetitionKind::Friendly => "friendlies",
    }
}

/// True if the integration of `s` exists, is enabled and (if it needs one) has a key.
pub fn ready(db: &Db, s: Source) -> bool {
    integration(db, s).ok().flatten().is_some_and(|i| i.enabled)
}

/// Time of the next run of each job, for the Integrations pane.
pub fn jobs(db: &Db) -> Vec<FetchJob> {
    db.read(async |c| live::<FetchJob>(c, true).await).unwrap_or_default()
}

/// `:feeds check`: one call per endpoint the app uses; each reply is written as pretty JSON to
/// `dir/<name>.json` (replies never contain the API key) so parsing problems can be reported.
/// Returns `(name, Ok(rows read) | Err(why))` per endpoint.
pub fn check(db: &Db, net: &Net, dir: &std::path::Path) -> Vec<(String, Result<String, String>)> {
    let year = db.clock().today().year().to_string();
    type Probe<'a> = (&'a str, Source, &'a str, Vec<(&'a str, String)>);
    let calls: Vec<Probe> = vec![
        ("bbs-leagues", Source::Soccer, "/v1/leagues", vec![("sport", "football".into())]),
        ("bbs-teams", Source::Soccer, "/v1/teams", vec![("sport", "football".into()), ("limit", "50".into())]),
        (
            "bbs-matches-live",
            Source::Soccer,
            "/v1/matches",
            vec![("sport", "football".into()), ("status", "live".into())],
        ),
        (
            "bbs-matches-epl",
            Source::Soccer,
            "/v1/matches",
            vec![("sport", "football".into()), ("league", "epl".into())],
        ),
        ("bbs-f1", Source::F1, "/v1/matches", vec![("sport", "formula1".into()), ("season", year)]),
        ("omdb-title", Source::Films, "/", vec![("i", "tt0111161".into())]),
        (
            "openmeteo",
            Source::Weather,
            "/v1/forecast",
            openmeteo::query(rust_decimal::Decimal::new(5252, 2), rust_decimal::Decimal::new(1341, 2)),
        ),
    ];
    if let Err(e) = std::fs::create_dir_all(dir) {
        return vec![("folder".into(), Err(e.to_string()))];
    }
    let mut out = vec![];
    for (name, p, path, q) in calls {
        let r = get_json(db, net, p, "check", path, path, &q).and_then(|f| {
            let file = dir.join(format!("{name}.json"));
            std::fs::write(&file, serde_json::to_string_pretty(&f.json).unwrap_or_default()).map_err(err)?;
            let read = match name {
                "bbs-leagues" => format!("{} competitions", bbs::leagues(&f.json, f.call_id).len()),
                "bbs-teams" => format!("{} teams", bbs::teams(&f.json, false).len()),
                "bbs-f1" => format!("{} weekends", bbs::weekends(&bbs::f1_sessions(&f.json), 0).len()),
                n if n.starts_with("bbs-matches") => {
                    let (rows, bad) = bbs::matches(&f.json);
                    format!("{} matches, {bad} unreadable", rows.len())
                }
                "omdb-title" => omdb::error(&f.json).map_or_else(|| "film details".into(), |e| format!("error: {e}")),
                _ => format!(
                    "{} hours",
                    openmeteo::hourly(&f.json, Id(uuid::Uuid::nil()), db.clock().now(), f.call_id).len()
                ),
            };
            Ok(format!("{read} → {}", file.display()))
        });
        out.push((name.to_string(), r));
    }
    out
}
