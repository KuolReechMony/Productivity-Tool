//! Setup and the sync jobs. Every job reads and writes through a
//! [`Db`]; calls go through [`super::call::get_json`], so each one is logged.

use std::collections::{HashMap, HashSet};

use idazmahai_core::feeds::{
    DefaultTeam, ExternalTeamRef, F1SessionKind, F1Weekend, FilmKind, Match, MatchDetails, MatchView, ResultKind,
    SessionResults, Team, TeamKind, TrackingList, TrackingListKind, default_teams, detect_spells, fold_name,
    results_due, tracked_by,
};
use idazmahai_core::integrations::{AuthScheme, FetchJob, Integration, JobTrigger, SourceRef};
use idazmahai_core::primitives::Location;
use idazmahai_core::settings::Module;
use idazmahai_core::time::{SignedDuration, SpanVal, Time, Timestamp, from_micros};
use idazmahai_core::types::NonEmptyString;
use idazmahai_core::{Id, Ref};
use idazmahai_store::feeds::{
    FilmState, feed_state, film_states, get_f1_weekend, match_details, put_match_details, put_session_results,
    session_results, set_feed_state, set_film_trailer, tracking_lists, upsert_competition, upsert_f1_weekend,
    upsert_film, upsert_match, upsert_team,
};
use idazmahai_store::queries::live;

use super::bbs;
use super::call::{Net, Source, get_json, integration};
use super::images;
use super::jolpica;
use super::omdb;
use super::openmeteo;
use super::tmdb;
use crate::data::Db;

fn nes(s: &str) -> NonEmptyString {
    NonEmptyString::parse(s.trim()).unwrap_or_else(|_| NonEmptyString::parse("?").expect("literal"))
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// The jobs: name, source, trigger.
pub fn job_specs() -> Vec<(&'static str, Source, JobTrigger)> {
    let every = |h: i64, m: i64| JobTrigger::Every { every: SpanVal(jiff::Span::new().hours(h).minutes(m)) };
    vec![
        // Each team is fetched on its own clock (see `team_every`); the job only looks hourly.
        ("soccer.fixtures", Source::Soccer, every(1, 0)),
        ("soccer.live", Source::Soccer, every(0, 5)),
        // Calls only while a favourite match waits for its details (MD1).
        ("soccer.details", Source::Soccer, every(0, 5)),
        ("f1.calendar", Source::F1, JobTrigger::Daily { at: Time::constant(6, 0, 0, 0) }),
        // Calls only when a session's results are due (F1-2); every minute for the finish order.
        ("f1.results", Source::F1, every(0, 1)),
        ("weather.hourly", Source::Weather, every(1, 0)),
        ("weather.nowcast", Source::Weather, every(0, 15)),
        // Calls only for a race or sprint whose results have no points yet.
        ("f1.points", Source::F1Points, every(1, 0)),
        ("films.details", Source::Films, every(6, 0)),
        // After the details: a trailer is kept with them.
        ("films.trailers", Source::Trailers, every(6, 0)),
    ]
}

/// Creates whatever is missing: one integration per [`Source`] (Open-Meteo enabled, it needs
/// no key), the built-in tracking lists (**TL1**, **TL7**), and the jobs (a job whose built-in
/// schedule changed gets the new one). Safe to run at every start.
pub fn seed(db: &Db) -> Result<(), String> {
    // Each step stands alone, so one feed's problem never keeps another from being set up.
    let mut errors = vec![];
    let mut step = |what: &str, r: Result<(), String>| {
        if let Err(e) = r {
            errors.push(format!("{what}: {e}"));
        }
    };
    for src in Source::ALL {
        step(src.name(), seed_source(db, src));
    }
    step("tracking lists", seed_lists(db));
    if errors.is_empty() { Ok(()) } else { Err(errors.join("; ")) }
}

/// The integration of `src` (enabled at once when it needs no key) and its jobs.
fn seed_source(db: &Db, src: Source) -> Result<(), String> {
    let c = db.clock();
    let existing = db.read(async |x| live::<Integration>(x, true).await).map_err(err)?;
    if !existing.iter().any(|i| Source::of(i) == Some(src)) {
        let auth = src.auth();
        let url = url::Url::parse(src.base_url()).map_err(err)?;
        let i = Integration::try_new(c, src.provider(), nes(src.name()), url, auth.clone())
            .map_err(|e| crate::form::plain(&e))?;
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
        if s != src {
            continue;
        }
        if let Some(j) = jobs.iter().find(|j| j.name.as_str() == name) {
            if j.trigger != trigger {
                let (id, t) = (j.meta.id, trigger.clone());
                db.write(async |tx| tx.set_job_trigger(id, t).await.map(|_| ())).map_err(err)?;
            }
            continue;
        }
        let j = FetchJob::try_new(c, nes(name), &i, Module::Feeds, trigger).map_err(|e| crate::form::plain(&e))?;
        db.write(async |tx| tx.create_fetch_job(&j).await).map_err(err)?;
    }
    Ok(())
}

/// The built-in lists (**TL1**): each starts with its built-in names as missing, to be matched
/// to the provider at the next soccer sync (**TL7**).
fn seed_lists(db: &Db) -> Result<(), String> {
    let c = db.clock();
    let lists = db.read(async |x| tracking_lists(x).await).map_err(err)?;
    for k in TrackingListKind::ALL {
        if !lists.iter().any(|l| l.kind == *k) {
            let names = default_teams(*k).iter().map(|d| nes(d.name)).collect();
            let l = TrackingList::new(c, *k).try_set_teams(c, vec![], names).map_err(|e| crate::form::plain(&e))?;
            db.write(async |tx| tx.create_tracking_list(&l).await).map_err(err)?;
        }
    }
    Ok(())
}

/// Result of one job run: a short outcome for the job record and the UI.
pub type Outcome = Result<String, String>;

/// The newest row of the call log (to tell whether a run made any call).
fn last_call(db: &Db) -> i64 {
    db.read(async |c| Ok(sqlx::query_scalar::<_, Option<i64>>("SELECT max(rowid) FROM api_calls").fetch_one(c).await?))
        .ok()
        .flatten()
        .unwrap_or(0)
}

/// Runs one job now (manual or scheduled) and records the run (with backoff on failure).
pub fn run(db: &Db, net: &Net, job: &FetchJob) -> Outcome {
    run_job(db, net, job).0
}

/// Runs one job; the flag says it was idle: it made no call and found the same as last time.
/// An idle run isn't recorded (a waiting job is looked at every worker tick, and writing each
/// look to the job's history would fill the change log), so the job stays due and looks again.
fn run_job(db: &Db, net: &Net, job: &FetchJob) -> (Outcome, bool) {
    let name = job.name.as_str();
    let calls = last_call(db);
    let out = match name {
        "soccer.fixtures" => soccer_fixtures(db, net, name),
        "soccer.live" => soccer_live(db, net, name),
        "soccer.details" => soccer_details(db, net, name),
        "f1.calendar" => f1_schedule(db, net, name),
        "f1.results" => f1_results(db, net, name),
        "weather.hourly" | "weather.nowcast" => weather(db, net, name),
        "films.details" => film_details(db, net, name),
        "films.trailers" => film_trailers(db, net, name),
        "f1.points" => f1_points(db, net, name),
        other => Err(format!("unknown job {other}")),
    };
    let (ok, text) = match &out {
        Ok(s) => (true, s.clone()),
        Err(e) => (false, e.clone()),
    };
    let text: String = text.chars().take(200).collect();
    let idle = ok && last_call(db) == calls && job.last_outcome.as_ref().is_some_and(|o| o.as_str() == text);
    if !idle {
        let id = job.meta.id;
        let outcome = nes(&text);
        if let Err(e) = db.write(async |tx| tx.record_job_run(id, ok, outcome, &[]).await.map(|_| ())) {
            return (Err(err(e)), false);
        }
    }
    (out, idle)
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
        let (outcome, idle) = run_job(db, net, &j);
        if !idle {
            out.push((j.name.as_str().to_string(), outcome));
        }
    }
    images::fetch_missing(db, net.http.as_ref());
    out
}

/// The feed a job belongs to.
pub fn source_of(job: &str) -> Option<Source> {
    job_specs().into_iter().find(|(n, _, _)| *n == job).map(|(_, s, _)| s)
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
    images::fetch_missing(db, net.http.as_ref());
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
            competition_name: &r.league.1,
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
            let team = |(id, name): &(String, String), logo: &Option<String>| Team {
                logo: logo.as_deref().and_then(|u| url::Url::parse(u).ok()).filter(|u| u.scheme() == "https"),
                id: Id(uuid::Uuid::now_v7()),
                source: src(id),
                name: nes(name),
                short_name: None,
                country: nes("?"),
                kind: if national.contains(id.as_str()) { TeamKind::National } else { TeamKind::Club },
            };
            let home = upsert_team(tx.conn(), &team(&r.home, &r.logos[0])).await?;
            let away = upsert_team(tx.conn(), &team(&r.away, &r.logos[1])).await?;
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

/// How often a team's fixtures and results are fetched: the favourite hourly, clubs twice a
/// day, national teams daily (they play rarely, and it keeps the plan's limits free).
fn team_every(kind: TrackingListKind) -> SignedDuration {
    match kind {
        TrackingListKind::Favourite => SignedDuration::from_hours(1),
        TrackingListKind::National => SignedDuration::from_hours(24),
        _ => SignedDuration::from_hours(12),
    }
}

fn state_time(db: &Db, key: &str) -> Option<Timestamp> {
    let k = key.to_string();
    db.read(async |c| feed_state(c, &k).await).ok().flatten().and_then(|v| v.parse::<i64>().ok()).map(from_micros)
}

fn set_state(db: &Db, key: &str, value: &str) -> Result<(), String> {
    let (k, v) = (key.to_string(), value.to_string());
    db.write(async |tx| set_feed_state(tx.conn(), &k, &v).await).map_err(err)
}

/// Words the provider may use for the country of a list's clubs.
fn country_words(kind: TrackingListKind) -> &'static [&'static str] {
    use TrackingListKind::*;
    match kind {
        Favourite | England => &["eng", "england", "gb", "gbr", "uk", "united kingdom", "gb eng"],
        Germany => &["ger", "deu", "de", "germany", "deutschland"],
        Spain => &["esp", "es", "spain", "espana"],
        Italy => &["ita", "it", "italy", "italia"],
        France => &["fra", "fr", "france"],
        Europe | National => &[],
    }
}

/// The provider's team for a built-in name (**TL7**): an exact name or alias, or a name
/// starting with it from the list's country. Youth, reserve and women's sides never count;
/// national teams must match exactly.
pub fn find_team<'a>(d: &DefaultTeam, kind: TrackingListKind, rows: &'a [bbs::TeamRow]) -> Option<&'a bbs::TeamRow> {
    let national = kind == TrackingListKind::National;
    rows.iter()
        .filter(|r| !bbs::is_other_side(&r.name))
        .filter_map(|r| {
            let score = d.score(&r.name).max(r.short.as_deref().map_or(0, |s| d.score(s)));
            let country = fold_name(&r.country);
            let home = country_words(kind).iter().any(|w| country == *w);
            let ok = score == 2 || (score == 1 && home && !national);
            ok.then_some(((score, home, std::cmp::Reverse(r.name.len())), r))
        })
        .max_by_key(|(k, _)| *k)
        .map(|(_, r)| r)
}

/// The provider's team listing (national teams from the World Cup listing first), fetched
/// once per session as there is no search endpoint.
fn team_rows(db: &Db, net: &Net, national: bool) -> Result<Vec<bbs::TeamRow>, String> {
    let mut cache = net.team_cache.lock().expect("cache");
    if let Some((rows, _)) = cache.get(&national).filter(|(r, _)| !r.is_empty()) {
        return Ok(rows.clone());
    }
    let mut rows = vec![];
    let mut call = Id(uuid::Uuid::nil());
    for page in 0..25 {
        let mut q =
            vec![("sport", "football".to_string()), ("limit", "200".into()), ("offset", (page * 200).to_string())];
        if national {
            q.push(("tournament", "wc2026".into()));
        }
        let f = get_json(db, net, Source::Soccer, "soccer.teams", "/v1/teams", "/v1/teams", &q)?;
        let got = bbs::teams(&f.json, national);
        let n = got.len();
        rows.extend(got);
        call = f.call_id;
        if n < 200 {
            break;
        }
    }
    cache.insert(national, (rows.clone(), call));
    Ok(rows)
}

/// **TL7**: matches the built-in names still missing to the provider's teams (at most every 6
/// hours). Returns the names still not found.
fn resolve_lists(db: &Db, net: &Net) -> Result<Vec<String>, String> {
    let lists = db.read(async |x| tracking_lists(x).await).map_err(err)?;
    let missing: Vec<String> = lists.iter().flat_map(|l| l.missing.iter().map(|n| n.as_str().to_string())).collect();
    if missing.is_empty() {
        return Ok(vec![]);
    }
    let now = db.clock().now();
    if state_time(db, "soccer.resolved_at").is_some_and(|t| t + SignedDuration::from_hours(6) > now) {
        return Ok(missing);
    }
    let needs_national = lists.iter().any(|l| l.kind == TrackingListKind::National && !l.missing.is_empty());
    let wc = if needs_national { team_rows(db, net, true)? } else { vec![] };
    let mut all: Option<Vec<bbs::TeamRow>> = None;
    let c = db.clock();
    let mut still = vec![];
    for list in lists.iter().filter(|l| !l.missing.is_empty()) {
        let mut teams = list.teams.clone();
        let mut left = vec![];
        for name in &list.missing {
            let Some(d) = default_teams(list.kind).iter().find(|d| d.name == name.as_str()) else { continue };
            let mut hit = find_team(d, list.kind, &wc).filter(|_| list.kind == TrackingListKind::National).cloned();
            if hit.is_none() {
                if all.is_none() {
                    all = Some(team_rows(db, net, false)?);
                }
                hit = find_team(d, list.kind, all.as_deref().unwrap_or_default()).cloned();
            }
            match hit {
                Some(r) if !teams.iter().any(|t| t.provider_id.as_str() == r.id) => teams.push(ExternalTeamRef {
                    provider_id: nes(&r.id),
                    name: nes(&r.name),
                    kind: list.kind.team_kind().unwrap_or(TeamKind::Club),
                }),
                Some(_) => {}
                None => {
                    left.push(name.clone());
                    still.push(name.as_str().to_string());
                }
            }
        }
        let before = list.clone();
        let after = before.clone().try_set_teams(c, teams, left).map_err(|e| crate::form::plain(&e))?;
        db.write(async |tx| tx.save_tracking_list("match_built_in_teams", &before, &after).await.map(|_| ()))
            .map_err(err)?;
    }
    set_state(db, "soccer.resolved_at", &now.as_microsecond().to_string())?;
    Ok(still)
}

fn soccer_fixtures(db: &Db, net: &Net, job: &str) -> Outcome {
    let not_found = resolve_lists(db, net)?;
    let lists = db.read(async |c| tracking_lists(c).await).map_err(err)?;
    // Each team once, on the clock of its highest list.
    let mut teams: Vec<(String, TrackingListKind)> = vec![];
    let mut by_rank: Vec<&TrackingList> = lists.iter().collect();
    by_rank.sort_by_key(|l| l.kind.rank());
    for l in by_rank {
        for t in &l.teams {
            if !teams.iter().any(|(id, _)| id == t.provider_id.as_str()) {
                teams.push((t.provider_id.as_str().to_string(), l.kind));
            }
        }
    }
    let note = if not_found.is_empty() {
        String::new()
    } else {
        format!("; not found at the provider: {}", not_found.join(", "))
    };
    if teams.is_empty() {
        return Ok(format!("no teams found at the provider yet{note}"));
    }
    let now = db.clock().now();
    let due: Vec<&(String, TrackingListKind)> = teams
        .iter()
        .filter(|(id, kind)| state_time(db, &format!("fixtures:{id}")).is_none_or(|t| t + team_every(*kind) <= now))
        .collect();
    let (mut stored, mut skipped, mut failed, mut errors) = (0, 0, 0, vec![]);
    for (t, _) in &due {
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
                set_state(db, &format!("fixtures:{t}"), &now.as_microsecond().to_string())?;
            }
            Err(e) => errors.push(e),
        }
    }
    if !due.is_empty() && errors.len() == due.len() {
        return Err(errors.remove(0));
    }
    Ok(format!(
        "{stored} matches for {} of {} teams{}{}{note}",
        due.len() - errors.len(),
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
    // A match that was live and is no longer in the live list has ended: read its final state.
    let live_ids: HashSet<&str> = rows.iter().map(|r| r.id.as_str()).collect();
    let mut ended = 0;
    for status in ["Live", "HalfTime"] {
        let gone: Vec<_> = db
            .read(async |c| {
                idazmahai_store::queries::match_lines(c, status, None, from - 3 * 3600 * 1_000_000, to).await
            })
            .map_err(err)?
            .into_iter()
            .filter(|m| !live_ids.contains(m.ext.as_str()))
            .collect();
        for m in gone {
            let f = get_json(
                db,
                net,
                Source::Soccer,
                job,
                "/v1/matches/{id}",
                &format!("/v1/matches/{}", super::call::enc(&m.ext)),
                &[],
            )?;
            if let Some(r) = bbs::one_match(&f.json) {
                let (n, _, _) = store_matches(db, &[r], &lists, f.integration.meta.id, f.call_id)?;
                ended += n;
            }
        }
    }
    Ok(format!("{s} live matches updated{}", plural_note(ended as usize, "finished")))
}

/// **MD1**: when the favourite's matches of this season end, their events, statistics,
/// lineups and injuries are fetched and stored, so they can be read offline. The full event
/// stream (cards, substitutions) needs a paid plan: once refused, goals only are fetched.
fn soccer_details(db: &Db, net: &Net, job: &str) -> Outcome {
    let now = db.clock().now();
    let season_start = season_start(db);
    let done: Vec<_> = db
        .read(async |c| {
            idazmahai_store::queries::match_lines(
                c,
                "FullTime",
                Some(TrackingListKind::Favourite.as_str()),
                season_start.as_microsecond(),
                now.as_microsecond(),
            )
            .await
        })
        .map_err(err)?;
    let mut fetched = 0;
    // A few per run, newest first, so a new season's backlog doesn't spend the plan at once.
    for m in done {
        if fetched >= 3 {
            break;
        }
        let ended = from_micros(m.kickoff) + SignedDuration::from_hours(2);
        let id = m.id;
        let existing = db.read(async |c| match_details(c, id).await).map_err(err)?;
        if !MatchDetails::due(existing.as_ref(), ended, now) {
            continue;
        }
        let d = fetch_details(db, net, job, &m, existing.as_ref())?;
        db.write(async |tx| put_match_details(tx.conn(), &d).await).map_err(err)?;
        fetched += 1;
    }
    Ok(if fetched == 0 { "no match waiting for details".into() } else { format!("details of {fetched} matches") })
}

/// A new reading, or the stored one when the new one came back empty.
fn keep<T>(new: Vec<T>, old: Option<Vec<T>>) -> Vec<T> {
    if new.is_empty() { old.unwrap_or_default() } else { new }
}

fn fetch_details(
    db: &Db,
    net: &Net,
    job: &str,
    m: &idazmahai_store::queries::MatchLine,
    existing: Option<&MatchDetails>,
) -> Result<MatchDetails, String> {
    let sides = bbs::Sides {
        home_id: m.home.0.clone(),
        away_id: m.away.0.clone(),
        home_name: m.home.1.clone(),
        away_name: m.away.1.clone(),
    };
    let ext = super::call::enc(&m.ext);
    let path = |p: &str| format!("/v1/matches/{ext}{p}");
    let refused =
        db.read(async |c| feed_state(c, "soccer.events_all").await).map_err(err)?.as_deref() == Some("refused");
    let mut full = false;
    let mut events = None;
    if !refused {
        match get_json(
            db,
            net,
            Source::Soccer,
            job,
            "/v1/matches/{id}/events",
            &path("/events"),
            &[("type", "all".into())],
        ) {
            Ok(f) => {
                events = Some(bbs::events(&f.json, &sides));
                full = true;
            }
            // Refused for the plan (the key itself works: other calls succeed).
            Err(e) if e.contains("rejected") || e.contains("HTTP 402") => {
                set_state(db, "soccer.events_all", "refused")?
            }
            Err(e) => return Err(e),
        }
    }
    let events = match events {
        Some(e) => e,
        None => {
            let f = get_json(
                db,
                net,
                Source::Soccer,
                job,
                "/v1/matches/{id}/events",
                &path("/events"),
                &[("type", "goals".into())],
            )?;
            bbs::events(&f.json, &sides)
        }
    };
    let stats = get_json(db, net, Source::Soccer, job, "/v1/matches/{id}/statistics", &path("/statistics"), &[])
        .map(|f| bbs::statistics(&f.json))
        .unwrap_or_default();
    let now = db.clock().now();
    let (lineups, injuries) = match get_json(
        db,
        net,
        Source::Soccer,
        job,
        "/v1/matches/{id}",
        &path(""),
        &[("fields", "lineups,injuries".into())],
    ) {
        Ok(f) => (bbs::lineups(&f.json, &sides, now), bbs::injuries(&f.json, &sides)),
        Err(_) => (None, vec![]),
    };
    Ok(MatchDetails {
        match_id: m.id,
        events: keep(events, existing.map(|d| d.events.clone())),
        full_events: full || existing.is_some_and(|d| d.full_events),
        complete: !stats.is_empty(),
        stats: keep(stats, existing.map(|d| d.stats.clone())),
        lineups: lineups.or_else(|| existing.and_then(|d| d.lineups.clone())),
        injuries: keep(injuries, existing.map(|d| d.injuries.clone())),
        fetched_at: now,
        attempts: existing.map_or(1, |d| d.attempts.saturating_add(1)),
    })
}

/// The start of the current season (1 July), in UTC.
pub fn season_start(db: &Db) -> Timestamp {
    let d = db.clock().today();
    let y = if d.month() >= 7 { d.year() } else { d.year() - 1 };
    jiff::civil::date(y, 7, 1).to_zoned(jiff::tz::TimeZone::UTC).map(|z| z.timestamp()).unwrap_or(Timestamp::UNIX_EPOCH)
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

/// **F1-2**: fetches the results of sessions that are over: each session once (retried while
/// empty), the race's finish order every minute for ten minutes, and its classification 6 and
/// 9 hours after it. At most 6 calls a run, latest sessions first, so a season's backlog is
/// spread out.
fn f1_results(db: &Db, net: &Net, job: &str) -> Outcome {
    let now = db.clock().now();
    let ws = db
        .read(async |c| {
            let mut ws = vec![];
            for id in idazmahai_store::queries::f1_weekend_ids(c).await? {
                ws.extend(get_f1_weekend(c, id).await?);
            }
            Ok(ws)
        })
        .map_err(err)?;
    let mut todo = vec![];
    for w in ws.iter().filter(|w| w.status != idazmahai_core::feeds::F1WeekendStatus::Cancelled) {
        let id = w.id;
        let stored = db.read(async |c| session_results(c, id).await).map_err(err)?;
        for s in &w.sessions {
            let Some(pid) = &s.provider_id else { continue };
            for kind in results_due(s, &stored, now) {
                let prev = stored.iter().find(|r| r.session == s.kind && r.kind == kind).cloned();
                todo.push((s.start, w.id, s.kind, kind, pid.as_str().to_string(), prev));
            }
        }
    }
    if todo.is_empty() {
        return Ok("no session results due".into());
    }
    todo.sort_by_key(|t| std::cmp::Reverse(t.0));
    let mut n = 0;
    for (_, weekend, session, kind, pid, prev) in todo.into_iter().take(6) {
        let f = get_json(
            db,
            net,
            Source::F1,
            job,
            "/v1/matches/{id}",
            &format!("/v1/matches/{}", super::call::enc(&pid)),
            &[("fields", "sessions".into())],
        )?;
        let rows = bbs::results(&f.json);
        // An empty reply never replaces results already stored.
        let rows = if rows.is_empty() { prev.as_ref().map(|p| p.rows.clone()).unwrap_or_default() } else { rows };
        let r = SessionResults {
            weekend_id: weekend,
            session,
            kind,
            rows,
            fetched_at: now,
            attempts: prev.map_or(1, |p| p.attempts.saturating_add(1)),
        };
        db.write(async |tx| put_session_results(tx.conn(), &r).await).map_err(err)?;
        if !r.rows.is_empty() || kind != ResultKind::Session {
            n += 1;
        }
    }
    Ok(format!("results of {n} sessions"))
}

// ───────────────────────────── weather ─────────────────────────────

fn weather(db: &Db, net: &Net, job: &str) -> Outcome {
    let Some((loc_id, _)) =
        db.read(async |c| idazmahai_store::queries::primary_weather_location(c).await).map_err(err)?
    else {
        return Ok("no weather location (in Me → Places, use a place with coordinates for weather)".into());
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
    let steps = openmeteo::steps(&f.json);
    let spells = detect_spells(loc_id, &steps, now);
    // The new spells cover the time from the first 15-minute step on (yesterday, with
    // `past_days=1`): everything stored from there is replaced.
    let from = steps.first().map_or(now, |s| s.0);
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

/// Searches films and series by title.
pub fn search_films(db: &Db, net: &Net, query: &str) -> Result<Vec<omdb::Hit>, String> {
    let f = get_json(db, net, Source::Films, "films.search", "/", "/", &[("s", query.to_string())])?;
    if let Some(e) = omdb::error(&f.json) {
        return if e.to_lowercase().contains("not found") { Ok(vec![]) } else { Err(format!("OMDb: {e}")) };
    }
    Ok(omdb::search(&f.json))
}

/// Fetches and stores the details of a film or series, with the seasons of a series. Only the
/// last season known can still grow, so earlier ones aren't asked for again.
pub fn fetch_film(db: &Db, net: &Net, job: &str, imdb: &str) -> Result<(), String> {
    let ask = |query: &[(&str, String)]| {
        let f = get_json(db, net, Source::Films, job, "/", "/", query)?;
        match omdb::error(&f.json) {
            Some(e) => Err(format!("OMDb: {e}")),
            None => Ok(f),
        }
    };
    let f = ask(&[("i", imdb.to_string())])?;
    let mut film =
        omdb::film(&f.json, f.integration.meta.id, f.call_id, db.clock().now()).ok_or("OMDb: unexpected reply")?;
    if film.kind == FilmKind::Series {
        let known = films(db)?.into_iter().find(|s| s.imdb_id == imdb).map(|s| s.seasons).unwrap_or_default();
        let last = known.iter().map(|s| s.number).max().unwrap_or(0);
        for n in 1..=omdb::season_count(&f.json) {
            let old = known.iter().find(|s| s.number == n).copied();
            let season = match old {
                Some(s) if n < last => Some(s),
                // A season that can't be read now is asked for again with the next refresh.
                _ => ask(&[("i", imdb.to_string()), ("Season", n.to_string())])
                    .ok()
                    .and_then(|f| omdb::season(&f.json, n))
                    .or(old),
            };
            film.seasons.extend(season);
        }
    }
    db.write(async |tx| upsert_film(tx.conn(), &film).await.map(|_| ())).map_err(err)
}

fn films(db: &Db) -> Result<Vec<FilmState>, String> {
    db.read(async |c| film_states(c).await).map_err(err)
}

/// The IMDb ids of the films in the list.
fn listed_films(db: &Db) -> Result<Vec<String>, String> {
    let entries = db.read(async |c| live::<idazmahai_core::feeds::FilmEntry>(c, true).await).map_err(err)?;
    Ok(entries.iter().map(|e| e.imdb_id.as_str().to_string()).collect())
}

/// Details of the films that have none yet, then of the oldest ones: a series is looked at again
/// every week, as it may have new episodes, and a film every three months.
fn film_details(db: &Db, net: &Net, job: &str) -> Outcome {
    let have: HashMap<String, FilmState> = films(db)?.into_iter().map(|f| (f.imdb_id.clone(), f)).collect();
    let now = db.clock().now();
    let old = |f: &FilmState| {
        let days = if f.kind == FilmKind::Series { 7 } else { 90 };
        f.fetched_at + SignedDuration::from_hours(24 * days) <= now
    };
    let (mut missing, mut stale) = (vec![], vec![]);
    for i in listed_films(db)? {
        match have.get(&i) {
            None => missing.push(i),
            Some(f) if old(f) => stale.push((f.fetched_at, i)),
            Some(_) => {}
        }
    }
    stale.sort();
    let todo: Vec<String> = missing.into_iter().chain(stale.into_iter().map(|(_, i)| i)).take(20).collect();
    if todo.is_empty() {
        return Ok("all films have details".into());
    }
    let mut errors: HashMap<String, usize> = HashMap::new();
    let mut ok = 0;
    for i in &todo {
        match fetch_film(db, net, job, i) {
            Ok(()) => ok += 1,
            Err(e) => *errors.entry(e).or_default() += 1,
        }
    }
    if ok == 0 {
        return Err(errors.into_keys().next().unwrap_or_default());
    }
    Ok(format!("details for {ok} {}", if ok == 1 { "film" } else { "films" }))
}

/// Trailers of the films that have none. One that TMDB doesn't have is asked for again after a
/// month.
fn film_trailers(db: &Db, net: &Net, job: &str) -> Outcome {
    let listed: HashSet<String> = listed_films(db)?.into_iter().collect();
    let now = db.clock().now();
    let waits = |id: &str| {
        state_time(db, &format!("trailer:{id}")).is_some_and(|t| t + SignedDuration::from_hours(24 * 30) > now)
    };
    let todo: Vec<FilmState> = films(db)?
        .into_iter()
        .filter(|f| !f.has_trailer && listed.contains(&f.imdb_id) && !waits(&f.imdb_id))
        .take(20)
        .collect();
    if todo.is_empty() {
        return Ok("no film waiting for a trailer".into());
    }
    let mut n = 0;
    for f in &todo {
        let imdb = f.imdb_id.as_str();
        let q = [("external_source", "imdb_id".to_string())];
        let path = format!("/3/find/{}", super::call::enc(imdb));
        let found = tmdb::found(&get_json(db, net, Source::Trailers, job, "/3/find/{id}", &path, &q)?.json);
        let link = match found {
            Some((kind, id)) => {
                let path = tmdb::videos_path(kind, &id);
                tmdb::trailer(&get_json(db, net, Source::Trailers, job, "/3/{kind}/{id}/videos", &path, &[])?.json)
            }
            None => None,
        };
        match link {
            Some(url) => {
                db.write(async |tx| set_film_trailer(tx.conn(), imdb, url.as_str()).await).map_err(err)?;
                n += 1;
            }
            None => set_state(db, &format!("trailer:{imdb}"), &now.as_microsecond().to_string())?,
        }
    }
    Ok(format!("{n} trailers"))
}

/// The points of races and sprints that have results without them. Tried again every 3 hours for
/// two weeks after the race, at most 4 weekends a run.
fn f1_points(db: &Db, net: &Net, job: &str) -> Outcome {
    let now = db.clock().now();
    let mut ws = db
        .read(async |c| {
            let mut ws = vec![];
            for id in idazmahai_store::queries::f1_weekend_ids(c).await? {
                if let Some(w) = get_f1_weekend(c, id).await? {
                    let r = session_results(c, id).await?;
                    ws.push((w, r));
                }
            }
            Ok(ws)
        })
        .map_err(err)?;
    ws.sort_by_key(|(w, _)| std::cmp::Reverse(w.sessions.last().map(|s| s.start)));
    let without = |r: &SessionResults| {
        let counts = match r.session {
            F1SessionKind::Race => r.kind == ResultKind::Classification,
            s => s == F1SessionKind::Sprint,
        };
        counts && !r.rows.is_empty() && r.rows.iter().all(|x| x.points.is_none())
    };
    let (mut n, mut looked) = (0, 0);
    for (w, results) in ws {
        let Some(race) = w.sessions.last() else { continue };
        let todo: Vec<SessionResults> = results.into_iter().filter(without).collect();
        let key = format!("points:{}", w.source.external_id.as_str());
        let again = match state_time(db, &key) {
            None => true,
            Some(t) => {
                t + SignedDuration::from_hours(3) <= now && race.start + SignedDuration::from_hours(24 * 14) > now
            }
        };
        if todo.is_empty() || !again {
            continue;
        }
        if looked == 4 {
            break;
        }
        looked += 1;
        set_state(db, &key, &now.as_microsecond().to_string())?;
        let day = race.start.to_zoned(jiff::tz::TimeZone::UTC).date();
        for mut r in todo {
            let Some(path) = jolpica::path(w.season, w.round, r.session) else { continue };
            let f = get_json(db, net, Source::F1Points, job, "/ergast/f1/{season}/{round}", &path, &[])?;
            let Some(points) = jolpica::points(&f.json, day).filter(|p| !p.is_empty()) else { continue };
            jolpica::fill(&mut r.rows, &points);
            db.write(async |tx| put_session_results(tx.conn(), &r).await).map_err(err)?;
            n += 1;
        }
    }
    Ok(if looked == 0 { "no race waiting for points".into() } else { format!("points of {n} sessions") })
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
