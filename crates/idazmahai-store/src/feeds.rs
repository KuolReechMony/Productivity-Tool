//! Feeds storage.
//!
//! Fetched records (F1, soccer, films, weather values) are caches: upserted by source, never in
//! the change log (their history is the API usage log). Tracking lists, film entries and
//! weather locations are normal records.

use idazmahai_core::feeds::*;
use idazmahai_core::integrations::SourceRef;
use idazmahai_core::primitives::{Location, Tag};
use idazmahai_core::rules::DomainError;
use idazmahai_core::time::{Date, Timestamp, from_micros, to_micros};
use idazmahai_core::types::{Markdown, NonEmptyString, Percent};
use idazmahai_core::{Id, Record, Ref};
use rust_decimal::Decimal;
use sqlx::SqliteConnection;

use crate::error::{StoreError, StoreResult};
use crate::repo::{MetaRow, Repo, meta_cols, parse};
use crate::store::WriteTx;

join_table!(
    ins_film_tags,
    del_film_tags,
    sel_film_tags,
    "INSERT INTO film_entry_tags (owner_id, target_id, position) VALUES (?, ?, ?)",
    "DELETE FROM film_entry_tags WHERE owner_id = ?",
    r#"SELECT target_id as "t: uuid::Uuid" FROM film_entry_tags WHERE owner_id = ? ORDER BY position"#
);

fn meta(id: uuid::Uuid, c: i64, u: i64, a: Option<i64>, t: Option<i64>) -> idazmahai_core::Meta {
    MetaRow { id, created_at: c, updated_at: u, archived_at: a, trashed_at: t }.into_meta()
}
fn not_found<T: Record>(id: Id) -> StoreError {
    StoreError::NotFound { record_type: T::RECORD_TYPE, id }
}
fn nes(t: &'static str, s: String) -> StoreResult<NonEmptyString> {
    parse(t, NonEmptyString::parse(s))
}
fn dec(t: &'static str, s: &str) -> StoreResult<Decimal> {
    parse(t, s.parse::<Decimal>().map_err(|e| DomainError::invalid("decimal", e.to_string())))
}
fn source(t: &'static str, integ: uuid::Uuid, ext: String, call: uuid::Uuid, at: i64) -> StoreResult<SourceRef> {
    Ok(SourceRef {
        integration_id: Ref::new(Id(integ)),
        external_id: nes(t, ext)?,
        api_call_id: Id(call),
        fetched_at: from_micros(at),
    })
}

// ───────────── fetched: F1 ─────────────

/// Insert or refresh a weekend by its source (**F1-1**).
pub async fn upsert_f1_weekend(conn: &mut SqliteConnection, w: &F1Weekend) -> StoreResult<Id> {
    w.validate()?;
    let s = &w.source;
    let (integ, ext, call, at) =
        (s.integration_id.id.0, s.external_id.as_str(), s.api_call_id.0, to_micros(s.fetched_at));
    let (season, round, status) = (i64::from(w.season), i64::from(w.round), w.status.as_str());
    let (name, circuit, country) = (w.name.as_str(), w.circuit.as_str(), w.country.as_str());
    let id = sqlx::query_scalar!(
        r#"INSERT INTO f1_weekends (id, source_integration_id, source_external_id, source_api_call_id, source_fetched_at, season, round,
             name, circuit, country, status) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
           ON CONFLICT (source_integration_id, source_external_id) DO UPDATE SET source_api_call_id = excluded.source_api_call_id,
             source_fetched_at = excluded.source_fetched_at, season = excluded.season, round = excluded.round, name = excluded.name,
             circuit = excluded.circuit, country = excluded.country, status = excluded.status
           RETURNING id as "id: uuid::Uuid""#,
        w.id.0, integ, ext, call, at, season, round, name, circuit, country, status
    )
    .fetch_one(&mut *conn)
    .await?;
    sqlx::query!("DELETE FROM f1_sessions WHERE weekend_id = ?", id).execute(&mut *conn).await?;
    for x in &w.sessions {
        let (kind, start, end) = (x.kind.as_str(), to_micros(x.start), x.end.map(to_micros));
        let pid = x.provider_id.as_ref().map(|p| p.as_str());
        sqlx::query!(
            r#"INSERT INTO f1_sessions (weekend_id, kind, start, "end", provider_id) VALUES (?, ?, ?, ?, ?)"#,
            id,
            kind,
            start,
            end,
            pid
        )
        .execute(&mut *conn)
        .await?;
    }
    Ok(Id(id))
}

/// A stored F1 weekend with its sessions.
pub async fn get_f1_weekend(conn: &mut SqliteConnection, id: Id) -> StoreResult<Option<F1Weekend>> {
    const T: &str = "f1_weekends";
    let Some(r) = sqlx::query!(
        r#"SELECT id as "id: uuid::Uuid", source_integration_id as "si: uuid::Uuid", source_external_id, source_api_call_id as "sc: uuid::Uuid",
             source_fetched_at, season, round, name, circuit, country, status FROM f1_weekends WHERE id = ?"#,
        id.0
    )
    .fetch_optional(&mut *conn)
    .await?
    else {
        return Ok(None);
    };
    let sessions = sqlx::query!(
        r#"SELECT kind, start, "end" as end_, provider_id FROM f1_sessions WHERE weekend_id = ? ORDER BY start"#,
        id.0
    )
    .fetch_all(&mut *conn)
    .await?
    .into_iter()
    .map(|x| {
        Ok(F1Session {
            provider_id: x.provider_id.map(|p| nes(T, p)).transpose()?,
            kind: parse(T, F1SessionKind::parse(&x.kind))?,
            start: from_micros(x.start),
            end: x.end_.map(from_micros),
        })
    })
    .collect::<StoreResult<Vec<_>>>()?;
    Ok(Some(F1Weekend {
        id: Id(r.id),
        source: source(T, r.si, r.source_external_id, r.sc, r.source_fetched_at)?,
        season: u16::try_from(r.season).unwrap_or_default(),
        round: u8::try_from(r.round).unwrap_or_default(),
        name: nes(T, r.name)?,
        circuit: nes(T, r.circuit)?,
        country: nes(T, r.country)?,
        sessions,
        status: parse(T, F1WeekendStatus::parse(&r.status))?,
    }))
}

// ───────────── fetched: soccer ─────────────

/// Inserts or refreshes a team by its source; returns its local id.
pub async fn upsert_team(conn: &mut SqliteConnection, t: &Team) -> StoreResult<Id> {
    let s = &t.source;
    let (integ, ext, call, at) =
        (s.integration_id.id.0, s.external_id.as_str(), s.api_call_id.0, to_micros(s.fetched_at));
    let (name, short, country, kind) =
        (t.name.as_str(), t.short_name.as_ref().map(|x| x.as_str()), t.country.as_str(), t.kind.as_str());
    let logo = t.logo.as_ref().map(|u| u.as_str());
    let id = sqlx::query_scalar!(
        r#"INSERT INTO soccer_teams (id, source_integration_id, source_external_id, source_api_call_id, source_fetched_at, name, short_name,
             country, kind, logo) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
           ON CONFLICT (source_integration_id, source_external_id) DO UPDATE SET source_api_call_id = excluded.source_api_call_id,
             source_fetched_at = excluded.source_fetched_at, name = excluded.name, short_name = excluded.short_name,
             country = excluded.country, kind = excluded.kind, logo = coalesce(excluded.logo, logo)
           RETURNING id as "id: uuid::Uuid""#,
        t.id.0, integ, ext, call, at, name, short, country, kind, logo
    )
    .fetch_one(&mut *conn)
    .await?;
    Ok(Id(id))
}

/// Inserts or refreshes a competition by its source; returns its local id.
pub async fn upsert_competition(conn: &mut SqliteConnection, c: &Competition) -> StoreResult<Id> {
    let s = &c.source;
    let (integ, ext, call, at) =
        (s.integration_id.id.0, s.external_id.as_str(), s.api_call_id.0, to_micros(s.fetched_at));
    let (name, country, kind) = (c.name.as_str(), c.country.as_ref().map(|x| x.as_str()), c.kind.as_str());
    let id = sqlx::query_scalar!(
        r#"INSERT INTO soccer_competitions (id, source_integration_id, source_external_id, source_api_call_id, source_fetched_at, name,
             country, kind) VALUES (?, ?, ?, ?, ?, ?, ?, ?)
           ON CONFLICT (source_integration_id, source_external_id) DO UPDATE SET source_api_call_id = excluded.source_api_call_id,
             source_fetched_at = excluded.source_fetched_at, name = excluded.name, country = excluded.country, kind = excluded.kind
           RETURNING id as "id: uuid::Uuid""#,
        c.id.0, integ, ext, call, at, name, country, kind
    )
    .fetch_one(&mut *conn)
    .await?;
    Ok(Id(id))
}

/// Insert or refresh a match (**M1**, **M2**, **M4**; the status may only move forward).
/// Returns the M3 warnings.
pub async fn upsert_match(conn: &mut SqliteConnection, m: &Match) -> StoreResult<Vec<String>> {
    let warnings = m.validate()?;
    let s = &m.source;
    let (integ, ext, call, at) =
        (s.integration_id.id.0, s.external_id.as_str(), s.api_call_id.0, to_micros(s.fetched_at));
    let existing = sqlx::query_scalar!(
        r#"SELECT id as "id: uuid::Uuid" FROM soccer_matches WHERE source_integration_id = ? AND source_external_id = ?"#,
        integ,
        ext
    )
    .fetch_optional(&mut *conn)
    .await?;
    if let Some(e) = existing
        && let Some(old) = get_match(conn, Id(e)).await?
    {
        old.check_update(m)?;
    }
    let (season, stage, fin) = (m.season.as_str(), m.stage.as_ref().map(|x| x.as_str()), m.is_final);
    let (comp, home, away, kick, venue, status) = (
        m.competition_id.0,
        m.home_team_id.0,
        m.away_team_id.0,
        to_micros(m.kickoff),
        m.venue.as_ref().map(|x| x.as_str()),
        m.status.as_str(),
    );
    let (sh, sa) = (m.score.map(|x| i64::from(x.home)), m.score.map(|x| i64::from(x.away)));
    let (ph, pa) = (
        m.score.and_then(|x| x.penalties).map(|p| i64::from(p.0)),
        m.score.and_then(|x| x.penalties).map(|p| i64::from(p.1)),
    );
    let (minute, lineups) =
        (m.minute.map(i64::from), m.lineups.as_ref().map(|l| serde_json::to_string(l).expect("json")));
    let id = sqlx::query_scalar!(
        r#"INSERT INTO soccer_matches (id, source_integration_id, source_external_id, source_api_call_id, source_fetched_at, competition_id,
             season, stage, is_final, home_team_id, away_team_id, kickoff, venue, status, score_home, score_away, pens_home, pens_away,
             minute, lineups) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
           ON CONFLICT (source_integration_id, source_external_id) DO UPDATE SET source_api_call_id = excluded.source_api_call_id,
             source_fetched_at = excluded.source_fetched_at, competition_id = excluded.competition_id, season = excluded.season,
             stage = excluded.stage, is_final = excluded.is_final, home_team_id = excluded.home_team_id,
             away_team_id = excluded.away_team_id, kickoff = excluded.kickoff, venue = excluded.venue, status = excluded.status,
             score_home = excluded.score_home, score_away = excluded.score_away, pens_home = excluded.pens_home,
             pens_away = excluded.pens_away, minute = excluded.minute, lineups = coalesce(excluded.lineups, lineups)
           RETURNING id as "id: uuid::Uuid""#,
        m.id.0, integ, ext, call, at, comp, season, stage, fin, home, away, kick, venue, status, sh, sa, ph, pa, minute, lineups
    )
    .fetch_one(&mut *conn)
    .await?;
    write_tracked_by(conn, Id(id), &m.tracked_by).await?;
    Ok(warnings)
}

async fn write_tracked_by(conn: &mut SqliteConnection, id: Id, kinds: &[TrackingListKind]) -> StoreResult<()> {
    sqlx::query!("DELETE FROM soccer_match_tracked_by WHERE match_id = ?", id.0).execute(&mut *conn).await?;
    for k in kinds {
        let k = k.as_str();
        sqlx::query!("INSERT INTO soccer_match_tracked_by (match_id, list_kind) VALUES (?, ?)", id.0, k)
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

/// A stored match with its `tracked_by` lists.
pub async fn get_match(conn: &mut SqliteConnection, id: Id) -> StoreResult<Option<Match>> {
    const T: &str = "soccer_matches";
    let Some(r) = sqlx::query!(
        r#"SELECT id as "id: uuid::Uuid", source_integration_id as "si: uuid::Uuid", source_external_id, source_api_call_id as "sc: uuid::Uuid",
             source_fetched_at, competition_id as "comp: uuid::Uuid", season, stage, is_final as "is_final: bool",
             home_team_id as "home: uuid::Uuid", away_team_id as "away: uuid::Uuid", kickoff, venue, status, score_home, score_away,
             pens_home, pens_away, minute, lineups FROM soccer_matches WHERE id = ?"#,
        id.0
    )
    .fetch_optional(&mut *conn)
    .await?
    else {
        return Ok(None);
    };
    let mut tracked = sqlx::query_scalar!("SELECT list_kind FROM soccer_match_tracked_by WHERE match_id = ?", id.0)
        .fetch_all(&mut *conn)
        .await?
        .iter()
        .map(|k| parse(T, TrackingListKind::parse(k)))
        .collect::<StoreResult<Vec<_>>>()?;
    tracked.sort_by_key(|k| k.rank());
    let u8_ = |v: i64| u8::try_from(v).unwrap_or(u8::MAX);
    let score = match (r.score_home, r.score_away) {
        (Some(h), Some(a)) => Some(Score {
            home: u8_(h),
            away: u8_(a),
            penalties: r.pens_home.zip(r.pens_away).map(|(x, y)| (u8_(x), u8_(y))),
        }),
        _ => None,
    };
    Ok(Some(Match {
        id: Id(r.id),
        source: source(T, r.si, r.source_external_id, r.sc, r.source_fetched_at)?,
        competition_id: Id(r.comp),
        season: nes(T, r.season)?,
        stage: r.stage.map(|x| nes(T, x)).transpose()?,
        is_final: r.is_final,
        home_team_id: Id(r.home),
        away_team_id: Id(r.away),
        kickoff: from_micros(r.kickoff),
        venue: r.venue.map(|x| nes(T, x)).transpose()?,
        status: parse(T, MatchStatus::parse(&r.status))?,
        score,
        minute: r.minute.map(u8_),
        tracked_by: tracked,
        lineups: r
            .lineups
            .map(|l| serde_json::from_str(&l).map_err(|e| StoreError::Corrupt { table: T, message: e.to_string() }))
            .transpose()?,
    }))
}

/// **TL5**/**M4**: recomputes `tracked_by` for every stored match from the lists; matches no list
/// tracks any more are dropped. Returns (kept, dropped).
pub async fn retrack_matches(conn: &mut SqliteConnection, lists: &[TrackingList]) -> StoreResult<(usize, usize)> {
    let rows = sqlx::query!(
        r#"SELECT m.id as "id: uuid::Uuid", c.name as comp, c.kind as comp_kind, h.source_external_id as home,
             a.source_external_id as away, m.is_final as "is_final: bool"
           FROM soccer_matches m JOIN soccer_competitions c ON c.id = m.competition_id
           JOIN soccer_teams h ON h.id = m.home_team_id JOIN soccer_teams a ON a.id = m.away_team_id"#
    )
    .fetch_all(&mut *conn)
    .await?;
    let (mut kept, mut dropped) = (0, 0);
    for r in rows {
        let kind = parse("soccer_competitions", CompetitionKind::parse(&r.comp_kind))?;
        let v = MatchView {
            competition_name: &r.comp,
            competition_kind: kind,
            home: &r.home,
            away: &r.away,
            is_final: r.is_final,
        };
        let kinds = tracked_by(lists, &v);
        if kinds.is_empty() {
            sqlx::query!("DELETE FROM soccer_matches WHERE id = ?", r.id).execute(&mut *conn).await?;
            dropped += 1;
        } else {
            write_tracked_by(conn, Id(r.id), &kinds).await?;
            kept += 1;
        }
    }
    Ok((kept, dropped))
}

// ───────────── fetched: match details, F1 results ─────────────

fn to_json<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_string(v).expect("json")
}
fn from_json<T: serde::de::DeserializeOwned>(t: &'static str, s: &str) -> StoreResult<T> {
    serde_json::from_str(s).map_err(|e| StoreError::Corrupt { table: t, message: e.to_string() })
}

/// **MD1**: stores (or replaces) the details of a match.
pub async fn put_match_details(conn: &mut SqliteConnection, d: &MatchDetails) -> StoreResult<()> {
    let (events, stats, injuries) = (to_json(&d.events), to_json(&d.stats), to_json(&d.injuries));
    let lineups = d.lineups.as_ref().map(to_json);
    let (at, attempts) = (to_micros(d.fetched_at), i64::from(d.attempts));
    sqlx::query!(
        r#"INSERT INTO soccer_match_details (match_id, events, full_events, stats, lineups, injuries, fetched_at, attempts, complete)
           VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
           ON CONFLICT (match_id) DO UPDATE SET events = excluded.events, full_events = excluded.full_events, stats = excluded.stats,
             lineups = excluded.lineups, injuries = excluded.injuries, fetched_at = excluded.fetched_at,
             attempts = excluded.attempts, complete = excluded.complete"#,
        d.match_id.0, events, d.full_events, stats, lineups, injuries, at, attempts, d.complete
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// **MD1**: the stored details of a match.
pub async fn match_details(conn: &mut SqliteConnection, id: Id) -> StoreResult<Option<MatchDetails>> {
    const T: &str = "soccer_match_details";
    let Some(r) = sqlx::query!(
        r#"SELECT events, full_events as "full: bool", stats, lineups, injuries, fetched_at, attempts, complete as "complete: bool"
           FROM soccer_match_details WHERE match_id = ?"#,
        id.0
    )
    .fetch_optional(&mut *conn)
    .await?
    else {
        return Ok(None);
    };
    Ok(Some(MatchDetails {
        match_id: id,
        events: from_json(T, &r.events)?,
        full_events: r.full,
        stats: from_json(T, &r.stats)?,
        lineups: r.lineups.as_deref().map(|l| from_json(T, l)).transpose()?,
        injuries: from_json(T, &r.injuries)?,
        fetched_at: from_micros(r.fetched_at),
        attempts: u8::try_from(r.attempts).unwrap_or(u8::MAX),
        complete: r.complete,
    }))
}

/// **F1-2**: stores (or replaces) results of a session.
pub async fn put_session_results(conn: &mut SqliteConnection, r: &SessionResults) -> StoreResult<()> {
    let (session, kind, rows) = (r.session.as_str(), r.kind.as_str(), to_json(&r.rows));
    let (at, attempts) = (to_micros(r.fetched_at), i64::from(r.attempts));
    sqlx::query!(
        r#"INSERT INTO f1_session_results (weekend_id, session, kind, rows, fetched_at, attempts) VALUES (?, ?, ?, ?, ?, ?)
           ON CONFLICT (weekend_id, session, kind) DO UPDATE SET rows = excluded.rows, fetched_at = excluded.fetched_at,
             attempts = excluded.attempts"#,
        r.weekend_id.0,
        session,
        kind,
        rows,
        at,
        attempts
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// **F1-2**: every stored result of a weekend.
pub async fn session_results(conn: &mut SqliteConnection, weekend: Id) -> StoreResult<Vec<SessionResults>> {
    const T: &str = "f1_session_results";
    let rows = sqlx::query!(
        "SELECT session, kind, rows, fetched_at, attempts FROM f1_session_results WHERE weekend_id = ?",
        weekend.0
    )
    .fetch_all(&mut *conn)
    .await?;
    rows.into_iter()
        .map(|r| {
            Ok(SessionResults {
                weekend_id: weekend,
                session: parse(T, F1SessionKind::parse(&r.session))?,
                kind: parse(T, ResultKind::parse(&r.kind))?,
                rows: from_json(T, &r.rows)?,
                fetched_at: from_micros(r.fetched_at),
                attempts: u8::try_from(r.attempts).unwrap_or(u8::MAX),
            })
        })
        .collect()
}

/// A fact a feed job remembers between runs.
pub async fn feed_state(conn: &mut SqliteConnection, key: &str) -> StoreResult<Option<String>> {
    Ok(sqlx::query_scalar!("SELECT value FROM feed_state WHERE key = ?", key).fetch_optional(&mut *conn).await?)
}

/// Sets a fact a feed job remembers between runs.
pub async fn set_feed_state(conn: &mut SqliteConnection, key: &str, value: &str) -> StoreResult<()> {
    sqlx::query!(
        "INSERT INTO feed_state (key, value) VALUES (?, ?) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        key,
        value
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

// ───────────── fetched: films ─────────────

/// Inserts or refreshes a film by IMDb id; returns its local id.
pub async fn upsert_film(conn: &mut SqliteConnection, f: &Film) -> StoreResult<Id> {
    f.validate()?;
    let s = &f.source;
    let (integ, ext, call, at) =
        (s.integration_id.id.0, s.external_id.as_str(), s.api_call_id.0, to_micros(s.fetched_at));
    let (imdb, title, year, runtime) =
        (f.imdb_id.as_str(), f.title.as_str(), f.year.map(i64::from), f.runtime_mins.map(i64::from));
    let genres = serde_json::to_string(&f.genres).expect("json");
    let (poster, rating) = (f.poster.as_ref().map(|u| u.as_str()), f.imdb_rating.map(|r| r.to_string()));
    let (kind, seasons, trailer) = (f.kind.as_str(), to_json(&f.seasons), f.trailer.as_ref().map(|u| u.as_str()));
    let id = sqlx::query_scalar!(
        r#"INSERT INTO films (id, source_integration_id, source_external_id, source_api_call_id, source_fetched_at, imdb_id, title, year,
             runtime_mins, genres, poster, imdb_rating, kind, seasons, trailer) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
           ON CONFLICT (imdb_id) DO UPDATE SET source_integration_id = excluded.source_integration_id,
             source_external_id = excluded.source_external_id, source_api_call_id = excluded.source_api_call_id,
             source_fetched_at = excluded.source_fetched_at, title = excluded.title, year = excluded.year,
             runtime_mins = excluded.runtime_mins, genres = excluded.genres, poster = excluded.poster, imdb_rating = excluded.imdb_rating,
             kind = excluded.kind, seasons = excluded.seasons, trailer = coalesce(excluded.trailer, trailer)
           RETURNING id as "id: uuid::Uuid""#,
        f.id.0, integ, ext, call, at, imdb, title, year, runtime, genres, poster, rating, kind,
        seasons, trailer
    )
    .fetch_one(&mut *conn)
    .await?;
    Ok(Id(id))
}

/// Sets where to watch a film's trailer.
pub async fn set_film_trailer(conn: &mut SqliteConnection, imdb: &str, trailer: &str) -> StoreResult<()> {
    sqlx::query!("UPDATE films SET trailer = ? WHERE imdb_id = ?", trailer, imdb).execute(&mut *conn).await?;
    Ok(())
}

/// What the films job needs to know about a stored film.
#[derive(Debug, Clone)]
pub struct FilmState {
    /// IMDb id.
    pub imdb_id: String,
    /// A film or a series.
    pub kind: FilmKind,
    /// Its seasons.
    pub seasons: Vec<Season>,
    /// Whether a trailer is known.
    pub has_trailer: bool,
    /// When its details were fetched.
    pub fetched_at: Timestamp,
}

/// Every stored film, as the films job sees it.
pub async fn film_states(conn: &mut SqliteConnection) -> StoreResult<Vec<FilmState>> {
    const T: &str = "films";
    sqlx::query!("SELECT imdb_id, kind, seasons, trailer, source_fetched_at FROM films")
        .fetch_all(&mut *conn)
        .await?
        .into_iter()
        .map(|r| {
            Ok(FilmState {
                imdb_id: r.imdb_id,
                kind: parse(T, FilmKind::parse(&r.kind))?,
                seasons: from_json(T, &r.seasons)?,
                has_trailer: r.trailer.is_some(),
                fetched_at: from_micros(r.source_fetched_at),
            })
        })
        .collect()
}

// ───────────── curated: tracking lists ─────────────

impl Repo for TrackingList {
    const TABLE: &'static str = "tracking_lists";
    const TYPED_API: Option<&'static str> = Some("create_tracking_list / save_tracking_list");
    async fn insert(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, c, u, a, t) = meta_cols(&v.meta);
        let kind = v.kind.as_str();
        sqlx::query!(
            "INSERT INTO tracking_lists (id, created_at, updated_at, archived_at, trashed_at, kind) VALUES (?, ?, ?, ?, ?, ?)",
            id,
            c,
            u,
            a,
            t,
            kind
        )
        .execute(tx.conn())
        .await?;
        write_list_children(tx.conn(), v).await
    }
    async fn update(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, _, u, a, t) = meta_cols(&v.meta);
        sqlx::query!(
            "UPDATE tracking_lists SET updated_at = ?, archived_at = ?, trashed_at = ? WHERE id = ?",
            u,
            a,
            t,
            id
        )
        .execute(tx.conn())
        .await?;
        write_list_children(tx.conn(), v).await
    }
    async fn get(conn: &mut SqliteConnection, id: Id) -> StoreResult<Option<Self>> {
        const T: &str = "tracking_lists";
        let Some(r) = sqlx::query!(
            r#"SELECT id as "id: uuid::Uuid", created_at, updated_at, archived_at, trashed_at, kind FROM tracking_lists WHERE id = ?"#,
            id.0
        )
        .fetch_optional(&mut *conn)
        .await?
        else {
            return Ok(None);
        };
        let teams = sqlx::query!(
            "SELECT provider_team_id, name, kind FROM tracking_list_teams WHERE list_id = ? ORDER BY position",
            id.0
        )
        .fetch_all(&mut *conn)
        .await?
        .into_iter()
        .map(|x| {
            Ok(ExternalTeamRef {
                provider_id: nes(T, x.provider_team_id)?,
                name: nes(T, x.name)?,
                kind: parse(T, TeamKind::parse(&x.kind))?,
            })
        })
        .collect::<StoreResult<Vec<_>>>()?;
        let missing =
            sqlx::query_scalar!("SELECT name FROM tracking_list_missing WHERE list_id = ? ORDER BY position", id.0)
                .fetch_all(&mut *conn)
                .await?
                .into_iter()
                .map(|n| nes(T, n))
                .collect::<StoreResult<Vec<_>>>()?;
        Ok(Some(TrackingList {
            meta: meta(r.id, r.created_at, r.updated_at, r.archived_at, r.trashed_at),
            kind: parse(T, TrackingListKind::parse(&r.kind))?,
            teams,
            missing,
        }))
    }
}

async fn write_list_children(conn: &mut SqliteConnection, v: &TrackingList) -> StoreResult<()> {
    let id = v.meta.id.0;
    sqlx::query!("DELETE FROM tracking_list_teams WHERE list_id = ?", id).execute(&mut *conn).await?;
    sqlx::query!("DELETE FROM tracking_list_missing WHERE list_id = ?", id).execute(&mut *conn).await?;
    for (i, t) in v.teams.iter().enumerate() {
        let (pos, pid, name, kind) = (i as i64, t.provider_id.as_str(), t.name.as_str(), t.kind.as_str());
        sqlx::query!(
            "INSERT INTO tracking_list_teams (list_id, position, provider_team_id, name, kind) VALUES (?, ?, ?, ?, ?)",
            id,
            pos,
            pid,
            name,
            kind
        )
        .execute(&mut *conn)
        .await?;
    }
    for (i, n) in v.missing.iter().enumerate() {
        let (pos, name) = (i as i64, n.as_str());
        sqlx::query!("INSERT INTO tracking_list_missing (list_id, position, name) VALUES (?, ?, ?)", id, pos, name)
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

/// All Live tracking lists.
pub async fn tracking_lists(conn: &mut SqliteConnection) -> StoreResult<Vec<TrackingList>> {
    let ids = sqlx::query_scalar!(r#"SELECT id as "id: uuid::Uuid" FROM tracking_lists WHERE trashed_at IS NULL"#)
        .fetch_all(&mut *conn)
        .await?;
    let mut out = vec![];
    for id in ids {
        out.extend(TrackingList::get(conn, Id(id)).await?);
    }
    Ok(out)
}

// ───────────── curated: film entries ─────────────

impl Repo for FilmEntry {
    const TABLE: &'static str = "film_entries";
    const TYPED_API: Option<&'static str> = Some("create_film_entry / save_film_entry");
    async fn insert(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, c, u, a, t) = meta_cols(&v.meta);
        let (imdb, status, added, rating, notes) = (
            v.imdb_id.as_str(),
            v.status.as_str(),
            to_micros(v.added_at),
            v.my_rating.map(i64::from),
            v.notes.as_ref().map(|n| n.as_str()),
        );
        sqlx::query!(
            "INSERT INTO film_entries (id, created_at, updated_at, archived_at, trashed_at, imdb_id, status, added_at, my_rating, notes)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            id, c, u, a, t, imdb, status, added, rating, notes
        )
        .execute(tx.conn())
        .await?;
        write_viewings(tx.conn(), v).await
    }
    async fn update(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, _, u, a, t) = meta_cols(&v.meta);
        let (status, rating, notes) =
            (v.status.as_str(), v.my_rating.map(i64::from), v.notes.as_ref().map(|n| n.as_str()));
        sqlx::query!(
            "UPDATE film_entries SET updated_at = ?, archived_at = ?, trashed_at = ?, status = ?, my_rating = ?, notes = ? WHERE id = ?",
            u, a, t, status, rating, notes, id
        )
        .execute(tx.conn())
        .await?;
        write_viewings(tx.conn(), v).await
    }
    async fn get(conn: &mut SqliteConnection, id: Id) -> StoreResult<Option<Self>> {
        const T: &str = "film_entries";
        let Some(r) = sqlx::query!(
            r#"SELECT id as "id: uuid::Uuid", created_at, updated_at, archived_at, trashed_at, imdb_id, status, added_at, my_rating, notes
               FROM film_entries WHERE id = ?"#,
            id.0
        )
        .fetch_optional(&mut *conn)
        .await?
        else {
            return Ok(None);
        };
        let viewings =
            sqlx::query!(r#"SELECT "on" as on_, rating FROM film_viewings WHERE entry_id = ? ORDER BY seq"#, id.0)
                .fetch_all(&mut *conn)
                .await?
                .into_iter()
                .map(|x| {
                    Ok(Viewing {
                        on: parse(
                            T,
                            x.on_.parse().map_err(|e: jiff::Error| DomainError::invalid("date", e.to_string())),
                        )?,
                        rating: x.rating.and_then(|r| u8::try_from(r).ok()),
                    })
                })
                .collect::<StoreResult<Vec<_>>>()?;
        Ok(Some(FilmEntry {
            meta: meta(r.id, r.created_at, r.updated_at, r.archived_at, r.trashed_at),
            imdb_id: nes(T, r.imdb_id)?,
            status: parse(T, FilmEntryStatus::parse(&r.status))?,
            added_at: from_micros(r.added_at),
            viewings,
            my_rating: r.my_rating.and_then(|x| u8::try_from(x).ok()),
            notes: r.notes.map(|n| parse(T, Markdown::parse(n))).transpose()?,
            tags: sel_film_tags(conn, id).await?.into_iter().map(Ref::new).collect(),
            episodes: sqlx::query!(
                "SELECT season, episode FROM film_episodes WHERE entry_id = ? ORDER BY season, episode",
                id.0
            )
            .fetch_all(&mut *conn)
            .await?
            .into_iter()
            .map(|x| Episode {
                season: u16::try_from(x.season).unwrap_or(u16::MAX),
                episode: u16::try_from(x.episode).unwrap_or(u16::MAX),
            })
            .collect(),
        }))
    }
}

async fn write_viewings(conn: &mut SqliteConnection, v: &FilmEntry) -> StoreResult<()> {
    let id = v.meta.id;
    sqlx::query!("DELETE FROM film_viewings WHERE entry_id = ?", id.0).execute(&mut *conn).await?;
    for (i, x) in v.viewings.iter().enumerate() {
        let (seq, on, r) = (i as i64, x.on.to_string(), x.rating.map(i64::from));
        sqlx::query!(
            r#"INSERT INTO film_viewings (entry_id, seq, "on", rating) VALUES (?, ?, ?, ?)"#,
            id.0,
            seq,
            on,
            r
        )
        .execute(&mut *conn)
        .await?;
    }
    sqlx::query!("DELETE FROM film_episodes WHERE entry_id = ?", id.0).execute(&mut *conn).await?;
    for e in &v.episodes {
        let (season, episode) = (i64::from(e.season), i64::from(e.episode));
        sqlx::query!("INSERT INTO film_episodes (entry_id, season, episode) VALUES (?, ?, ?)", id.0, season, episode)
            .execute(&mut *conn)
            .await?;
    }
    del_film_tags(conn, id).await?;
    ins_film_tags(conn, id, &v.tags.iter().map(|t| t.id).collect::<Vec<_>>()).await
}

// ───────────── curated: weather locations ─────────────

impl Repo for WeatherLocation {
    const TABLE: &'static str = "weather_locations";
    const TYPED_API: Option<&'static str> = Some("create_weather_location / set_primary_weather_location");
    async fn insert(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, c, u, a, t) = meta_cols(&v.meta);
        let loc = v.location_id.id.0;
        sqlx::query!(
            "INSERT INTO weather_locations (id, created_at, updated_at, archived_at, trashed_at, location_id, is_primary) VALUES (?, ?, ?, ?, ?, ?, ?)",
            id, c, u, a, t, loc, v.is_primary
        )
        .execute(tx.conn())
        .await?;
        Ok(())
    }
    async fn update(tx: &mut WriteTx<'_>, v: &Self) -> StoreResult<()> {
        let (id, _, u, a, t) = meta_cols(&v.meta);
        sqlx::query!(
            "UPDATE weather_locations SET updated_at = ?, archived_at = ?, trashed_at = ?, is_primary = ? WHERE id = ?",
            u,
            a,
            t,
            v.is_primary,
            id
        )
        .execute(tx.conn())
        .await?;
        Ok(())
    }
    async fn get(conn: &mut SqliteConnection, id: Id) -> StoreResult<Option<Self>> {
        let Some(r) = sqlx::query!(
            r#"SELECT id as "id: uuid::Uuid", created_at, updated_at, archived_at, trashed_at, location_id as "loc: uuid::Uuid",
                 is_primary as "p: bool" FROM weather_locations WHERE id = ?"#,
            id.0
        )
        .fetch_optional(&mut *conn)
        .await?
        else {
            return Ok(None);
        };
        Ok(Some(WeatherLocation {
            meta: meta(r.id, r.created_at, r.updated_at, r.archived_at, r.trashed_at),
            location_id: Ref::new(Id(r.loc)),
            is_primary: r.p,
        }))
    }
}

/// The stored hourly value for a location and hour.
pub async fn get_hourly(conn: &mut SqliteConnection, loc: Id, hour: Timestamp) -> StoreResult<Option<HourlyWeather>> {
    const T: &str = "weather_hourly";
    let h = to_micros(hour);
    let Some(r) = sqlx::query!(
        r#"SELECT temperature_c, precipitation_probability, precipitation_mm, issued_at, source_api_call_id as "call: uuid::Uuid",
             sky, apparent_c, humidity, wind_kmh
           FROM weather_hourly WHERE weather_location_id = ? AND hour = ?"#,
        loc.0,
        h
    )
    .fetch_optional(&mut *conn)
    .await?
    else {
        return Ok(None);
    };
    Ok(Some(HourlyWeather {
        weather_location_id: loc,
        hour,
        temperature_c: dec(T, &r.temperature_c)?,
        precipitation_probability: parse(T, Percent::parse(&r.precipitation_probability))?,
        precipitation_mm: dec(T, &r.precipitation_mm)?,
        sky: r.sky.as_deref().map(|x| parse(T, Sky::parse(x))).transpose()?,
        apparent_c: r.apparent_c.as_deref().map(|x| dec(T, x)).transpose()?,
        humidity: r.humidity.as_deref().map(|x| parse(T, Percent::parse(x))).transpose()?,
        wind_kmh: r.wind_kmh.as_deref().map(|x| dec(T, x)).transpose()?,
        issued_at: from_micros(r.issued_at),
        api_call_id: Id(r.call),
    }))
}

/// Sunrise and sunset of a location for the dates `from..=to` (ISO dates), by date.
pub async fn sun_times(conn: &mut SqliteConnection, loc: Id, from: Date, to: Date) -> StoreResult<Vec<SunTimes>> {
    const T: &str = "weather_sun";
    let (a, b) = (from.to_string(), to.to_string());
    sqlx::query!(
        "SELECT date, sunrise, sunset FROM weather_sun WHERE weather_location_id = ? AND date >= ? AND date <= ? ORDER BY date",
        loc.0,
        a,
        b
    )
    .fetch_all(&mut *conn)
    .await?
    .into_iter()
    .map(|r| {
        Ok(SunTimes {
            date: r.date.parse().map_err(|_| DomainError::invalid(T, r.date.clone()))?,
            sunrise: from_micros(r.sunrise),
            sunset: from_micros(r.sunset),
        })
    })
    .collect()
}

/// Stored precipitation spells of a location, by start.
pub async fn spells(conn: &mut SqliteConnection, loc: Id) -> StoreResult<Vec<PrecipitationSpell>> {
    const T: &str = "weather_spells";
    sqlx::query!(
        r#"SELECT starts_at, ends_at, peak_rate_mm_h, peak_intensity, forecast as "f: bool" FROM weather_spells
           WHERE weather_location_id = ? ORDER BY starts_at"#,
        loc.0
    )
    .fetch_all(&mut *conn)
    .await?
    .into_iter()
    .map(|r| {
        Ok(PrecipitationSpell {
            weather_location_id: loc,
            starts_at: from_micros(r.starts_at),
            ends_at: r.ends_at.map(from_micros),
            peak_rate_mm_h: dec(T, &r.peak_rate_mm_h)?,
            peak_intensity: parse(T, Intensity::parse(&r.peak_intensity))?,
            forecast: r.f,
        })
    })
    .collect()
}

impl<'s> WriteTx<'s> {
    /// **TL1**: one list per kind (unique index).
    pub async fn create_tracking_list(&mut self, l: &TrackingList) -> StoreResult<()> {
        self.create_raw(l).await
    }

    /// Saves a list and re-runs matching over stored fixtures immediately.
    pub async fn save_tracking_list(
        &mut self,
        action: &str,
        b: &TrackingList,
        a: &TrackingList,
    ) -> StoreResult<(usize, usize)> {
        if a.kind != b.kind {
            return Err(DomainError::rule("TL1", "a list's kind can't change").into());
        }
        self.save_raw(action, b, a).await?;
        let lists = tracking_lists(self.conn()).await?;
        retrack_matches(self.conn(), &lists).await
    }

    /// A new film entry: FE1 (one entry per film, unique index).
    pub async fn create_film_entry(&mut self, e: &FilmEntry) -> StoreResult<()> {
        for t in &e.tags {
            self.ensure_ref_active::<Tag>("L4", t.id).await?;
        }
        self.create_raw(e).await
    }

    /// Saves a film entry (L4 on new tags).
    pub async fn save_film_entry(&mut self, action: &str, b: &FilmEntry, a: &FilmEntry) -> StoreResult<()> {
        for t in a.tags.iter().filter(|t| !b.tags.contains(t)) {
            self.ensure_ref_active::<Tag>("L4", t.id).await?;
        }
        self.save_raw(action, b, a).await
    }

    /// Loads a film entry.
    pub async fn load_film_entry(&mut self, id: Id) -> StoreResult<FilmEntry> {
        FilmEntry::get(self.conn(), id).await?.ok_or_else(|| not_found::<FilmEntry>(id))
    }

    /// **W2**: the location must have coordinates; the first weather location becomes primary,
    /// and a new primary replaces the old one.
    pub async fn create_weather_location(&mut self, w: &WeatherLocation) -> StoreResult<WeatherLocation> {
        self.ensure_ref_active::<Location>("L4", w.location_id.id).await?;
        let loc = Location::get(self.conn(), w.location_id.id)
            .await?
            .ok_or_else(|| not_found::<Location>(w.location_id.id))?;
        if loc.coordinates.is_none() {
            return Err(DomainError::rule("W2", format!("{} has no coordinates", loc.name.as_str())).into());
        }
        let current = self.primary_weather_location().await?;
        let mut w = w.clone();
        if current.is_none() {
            w.is_primary = true;
        } else if w.is_primary
            && let Some(old) = current
        {
            let off = old.clone().set_primary(self.clock(), false)?;
            self.save_raw("unset_primary", &old, &off).await?;
        }
        self.create_raw(&w).await?;
        Ok(w)
    }

    async fn primary_weather_location(&mut self) -> StoreResult<Option<WeatherLocation>> {
        let id = sqlx::query_scalar!(
            r#"SELECT id as "id: uuid::Uuid" FROM weather_locations WHERE is_primary = 1 AND trashed_at IS NULL"#
        )
        .fetch_optional(self.conn())
        .await?;
        match id {
            Some(id) => WeatherLocation::get(self.conn(), Id(id)).await,
            None => Ok(None),
        }
    }

    /// Makes `id` the primary weather location (**W2**: exactly one).
    pub async fn set_primary_weather_location(&mut self, id: Id) -> StoreResult<()> {
        let w = WeatherLocation::get(self.conn(), id).await?.ok_or_else(|| not_found::<WeatherLocation>(id))?;
        if let Some(old) = self.primary_weather_location().await?.filter(|o| o.meta.id != id) {
            let off = old.clone().set_primary(self.clock(), false)?;
            self.save_raw("unset_primary", &old, &off).await?;
        }
        if !w.is_primary {
            let on = w.clone().set_primary(self.clock(), true)?;
            self.save_raw("set_primary", &w, &on).await?;
        }
        Ok(())
    }

    /// **W1**: stores fetched hourly values; newer forecasts win, past hours stay frozen.
    /// Returns how many rows changed (for `ApiCall.records_changed`).
    pub async fn store_hourly(&mut self, rows: &[HourlyWeather]) -> StoreResult<u32> {
        let now = self.clock().now();
        let mut changed = 0;
        for r in rows {
            let old = get_hourly(self.conn(), r.weather_location_id, r.hour).await?;
            let Some(new) = merge_hourly(old.as_ref(), r.clone(), now) else { continue };
            let (loc, h, t, p, mm, issued, call) = (
                new.weather_location_id.0,
                to_micros(new.hour),
                new.temperature_c.to_string(),
                new.precipitation_probability.value().to_string(),
                new.precipitation_mm.to_string(),
                to_micros(new.issued_at),
                new.api_call_id.0,
            );
            let (sky, feels, hum, wind) = (
                new.sky.map(Sky::as_str),
                new.apparent_c.map(|d| d.to_string()),
                new.humidity.map(|x| x.value().to_string()),
                new.wind_kmh.map(|d| d.to_string()),
            );
            sqlx::query!(
                "INSERT INTO weather_hourly (weather_location_id, hour, temperature_c, precipitation_probability, precipitation_mm, issued_at,
                   source_api_call_id, sky, apparent_c, humidity, wind_kmh) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                 ON CONFLICT (weather_location_id, hour) DO UPDATE SET temperature_c = excluded.temperature_c,
                   precipitation_probability = excluded.precipitation_probability, precipitation_mm = excluded.precipitation_mm,
                   issued_at = excluded.issued_at, source_api_call_id = excluded.source_api_call_id, sky = excluded.sky,
                   apparent_c = excluded.apparent_c, humidity = excluded.humidity, wind_kmh = excluded.wind_kmh",
                loc, h, t, p, mm, issued, call, sky, feels, hum, wind
            )
            .execute(self.conn())
            .await?;
            changed += 1;
        }
        Ok(changed)
    }

    /// Stores sunrise/sunset times.
    pub async fn store_sun(&mut self, loc: Id, days: &[SunTimes]) -> StoreResult<()> {
        for d in days {
            let (day, rise, set) = (d.date.to_string(), to_micros(d.sunrise), to_micros(d.sunset));
            sqlx::query!(
                "INSERT INTO weather_sun (weather_location_id, date, sunrise, sunset) VALUES (?, ?, ?, ?)
                 ON CONFLICT (weather_location_id, date) DO UPDATE SET sunrise = excluded.sunrise, sunset = excluded.sunset",
                loc.0, day, rise, set
            )
            .execute(self.conn())
            .await?;
        }
        Ok(())
    }

    /// Replaces the spells from `from` onwards with freshly detected ones (**W3** checked over
    /// what is kept plus what is new).
    pub async fn replace_spells(&mut self, loc: Id, from: Timestamp, new: &[PrecipitationSpell]) -> StoreResult<()> {
        let f = to_micros(from);
        // Spells that ended by `from` are history and stay; anything still going at `from`, or
        // later, is replaced by the new forecast (which covers `from` onwards).
        let mut all: Vec<PrecipitationSpell> =
            spells(self.conn(), loc).await?.into_iter().filter(|s| s.ends_at.is_some_and(|e| e <= from)).collect();
        all.extend(new.iter().cloned());
        check_spells(&all)?;
        sqlx::query!(
            "DELETE FROM weather_spells WHERE weather_location_id = ? AND (ends_at IS NULL OR ends_at > ?)",
            loc.0,
            f
        )
        .execute(self.conn())
        .await?;
        for s in new {
            let (st, en, peak, int) = (
                to_micros(s.starts_at),
                s.ends_at.map(to_micros),
                s.peak_rate_mm_h.to_string(),
                s.peak_intensity.as_str(),
            );
            sqlx::query!(
                "INSERT INTO weather_spells (weather_location_id, starts_at, ends_at, peak_rate_mm_h, peak_intensity, forecast) VALUES (?, ?, ?, ?, ?, ?)",
                loc.0, st, en, peak, int, s.forecast
            )
            .execute(self.conn())
            .await?;
        }
        Ok(())
    }
}
