//! List queries for the UI: ids in display order (records are then loaded with `Repo::get`),
//! plus the cross-module trash list.

use idazmahai_core::Id;
use idazmahai_core::feeds::TeamKind;
use idazmahai_core::time::{DateTime, fmt_datetime};
use sqlx::SqliteConnection;

use crate::error::StoreResult;

/// Task sub-views.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskView {
    /// Todo, InProgress, Waiting — by due date.
    Open,
    /// Done, most recent first.
    Done,
    /// Cancelled, most recent first.
    Cancelled,
    /// Everything not trashed, by due date.
    All,
}

/// Event sub-views.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventView {
    /// Planned and not yet ended, soonest first.
    Upcoming,
    /// Planned and ended, most recent first.
    Past,
    /// Cancelled, most recent first.
    Cancelled,
}

fn ids(v: Vec<uuid::Uuid>) -> Vec<Id> {
    v.into_iter().map(Id).collect()
}

/// Live (not archived, not trashed) task ids of a sub-view.
pub async fn task_ids(conn: &mut SqliteConnection, view: TaskView) -> StoreResult<Vec<Id>> {
    let v = match view {
        TaskView::Open => sqlx::query_scalar!(
            r#"SELECT id as "id: uuid::Uuid" FROM tasks WHERE trashed_at IS NULL AND archived_at IS NULL
                 AND status IN ('Todo', 'InProgress', 'Waiting') ORDER BY due_date, created_at"#
        )
        .fetch_all(&mut *conn)
        .await?,
        TaskView::Done => sqlx::query_scalar!(
            r#"SELECT id as "id: uuid::Uuid" FROM tasks WHERE trashed_at IS NULL AND archived_at IS NULL AND status = 'Done'
               ORDER BY completed_at DESC"#
        )
        .fetch_all(&mut *conn)
        .await?,
        TaskView::Cancelled => sqlx::query_scalar!(
            r#"SELECT id as "id: uuid::Uuid" FROM tasks WHERE trashed_at IS NULL AND archived_at IS NULL AND status = 'Cancelled'
               ORDER BY cancelled_at DESC"#
        )
        .fetch_all(&mut *conn)
        .await?,
        TaskView::All => sqlx::query_scalar!(
            r#"SELECT id as "id: uuid::Uuid" FROM tasks WHERE trashed_at IS NULL AND archived_at IS NULL ORDER BY due_date, created_at"#
        )
        .fetch_all(&mut *conn)
        .await?,
    };
    Ok(ids(v))
}

/// Live event ids of a sub-view; `now` is the local date-time the events are compared with.
pub async fn event_ids(conn: &mut SqliteConnection, view: EventView, now: DateTime) -> StoreResult<Vec<Id>> {
    let n = fmt_datetime(now);
    let v = match view {
        EventView::Upcoming => sqlx::query_scalar!(
            r#"SELECT id as "id: uuid::Uuid" FROM events WHERE trashed_at IS NULL AND archived_at IS NULL AND status = 'Planned'
                 AND "end" >= ? ORDER BY start"#,
            n
        )
        .fetch_all(&mut *conn)
        .await?,
        EventView::Past => sqlx::query_scalar!(
            r#"SELECT id as "id: uuid::Uuid" FROM events WHERE trashed_at IS NULL AND archived_at IS NULL AND status = 'Planned'
                 AND "end" < ? ORDER BY start DESC"#,
            n
        )
        .fetch_all(&mut *conn)
        .await?,
        EventView::Cancelled => sqlx::query_scalar!(
            r#"SELECT id as "id: uuid::Uuid" FROM events WHERE trashed_at IS NULL AND archived_at IS NULL AND status = 'Cancelled'
               ORDER BY start DESC"#
        )
        .fetch_all(&mut *conn)
        .await?,
    };
    Ok(ids(v))
}

/// Live wiki ids, by title.
pub async fn wiki_ids(conn: &mut SqliteConnection) -> StoreResult<Vec<Id>> {
    Ok(ids(sqlx::query_scalar!(
        r#"SELECT id as "id: uuid::Uuid" FROM wikis WHERE trashed_at IS NULL AND archived_at IS NULL ORDER BY lower(title)"#
    )
    .fetch_all(&mut *conn)
    .await?))
}

/// One row of the cross-module trash list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrashItem {
    /// `Task`, `Event` or `Wiki`.
    pub record_type: &'static str,
    /// Record id.
    pub id: Id,
    /// Title.
    pub title: String,
    /// When it was trashed (µs since the epoch).
    pub trashed_at: i64,
}

/// Trashed tasks, events and wikis, most recently trashed first.
pub async fn trash_items(conn: &mut SqliteConnection) -> StoreResult<Vec<TrashItem>> {
    let mut out = vec![];
    for r in sqlx::query!(
        r#"SELECT id as "id: uuid::Uuid", title, trashed_at as "t!" FROM tasks WHERE trashed_at IS NOT NULL"#
    )
    .fetch_all(&mut *conn)
    .await?
    {
        out.push(TrashItem { record_type: "Task", id: Id(r.id), title: r.title, trashed_at: r.t });
    }
    for r in sqlx::query!(
        r#"SELECT id as "id: uuid::Uuid", title, trashed_at as "t!" FROM events WHERE trashed_at IS NOT NULL"#
    )
    .fetch_all(&mut *conn)
    .await?
    {
        out.push(TrashItem { record_type: "Event", id: Id(r.id), title: r.title, trashed_at: r.t });
    }
    for r in sqlx::query!(
        r#"SELECT id as "id: uuid::Uuid", title, trashed_at as "t!" FROM wikis WHERE trashed_at IS NOT NULL"#
    )
    .fetch_all(&mut *conn)
    .await?
    {
        out.push(TrashItem { record_type: "Wiki", id: Id(r.id), title: r.title, trashed_at: r.t });
    }
    out.sort_by_key(|t| std::cmp::Reverse(t.trashed_at));
    Ok(out)
}

/// Record counts for `idazmahai doctor`.
pub async fn stats(conn: &mut SqliteConnection) -> StoreResult<Vec<(&'static str, i64)>> {
    let tasks = sqlx::query_scalar!("SELECT count(*) FROM tasks").fetch_one(&mut *conn).await?;
    let events = sqlx::query_scalar!("SELECT count(*) FROM events").fetch_one(&mut *conn).await?;
    let wikis = sqlx::query_scalar!("SELECT count(*) FROM wikis").fetch_one(&mut *conn).await?;
    let changes = sqlx::query_scalar!("SELECT count(*) FROM change_log").fetch_one(&mut *conn).await?;
    Ok(vec![("tasks", tasks), ("events", events), ("wikis", wikis), ("change log rows", changes)])
}

/// Ids of live records of `T`, oldest first; with `archived`, archived ones too (never trashed).
/// Modules sort the loaded records themselves.
pub async fn live_ids<T: crate::Repo>(conn: &mut SqliteConnection, archived: bool) -> StoreResult<Vec<Id>> {
    let extra = if archived { "" } else { " AND archived_at IS NULL" };
    let sql = format!("SELECT id FROM {} WHERE trashed_at IS NULL{extra} ORDER BY created_at", T::TABLE);
    let rows: Vec<uuid::Uuid> = sqlx::query_scalar(sqlx::AssertSqlSafe(sql)).fetch_all(&mut *conn).await?;
    Ok(ids(rows))
}

/// Ids of trashed records of `T` with their trash time (µs), most recent first.
pub async fn trashed_ids<T: crate::Repo>(conn: &mut SqliteConnection) -> StoreResult<Vec<(Id, i64)>> {
    let sql = format!("SELECT id, trashed_at FROM {} WHERE trashed_at IS NOT NULL ORDER BY trashed_at DESC", T::TABLE);
    let rows: Vec<(uuid::Uuid, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(sql)).fetch_all(&mut *conn).await?;
    Ok(rows.into_iter().map(|(u, t)| (Id(u), t)).collect())
}

/// Records of `T`, loaded: live ones (plus archived with `archived`).
pub async fn live<T: crate::Repo>(conn: &mut SqliteConnection, archived: bool) -> StoreResult<Vec<T>> {
    let mut out = vec![];
    for id in live_ids::<T>(conn, archived).await? {
        out.extend(T::get(conn, id).await?);
    }
    Ok(out)
}

// ───────────────────────────── feeds (fetched caches) ─────────────────────────────

/// Soccer match ids from `from` (µs) on, by kickoff. Load each with [`crate::feeds::get_match`].
pub async fn match_ids(conn: &mut SqliteConnection, from: i64) -> StoreResult<Vec<Id>> {
    Ok(ids(sqlx::query_scalar!(
        r#"SELECT id as "id: uuid::Uuid" FROM soccer_matches WHERE kickoff >= ? ORDER BY kickoff"#,
        from
    )
    .fetch_all(&mut *conn)
    .await?))
}

/// A stored match with the provider ids and names of its teams.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchLine {
    /// Local id.
    pub id: Id,
    /// The provider's match id.
    pub ext: String,
    /// Kickoff (µs).
    pub kickoff: i64,
    /// Home team provider id and name.
    pub home: (String, String),
    /// Away team provider id and name.
    pub away: (String, String),
}

/// Matches with `status` that a list `kind` tracks (`None`: any list), kicked off in
/// `from..to` (µs), latest first.
pub async fn match_lines(
    conn: &mut SqliteConnection,
    status: &str,
    kind: Option<&str>,
    from: i64,
    to: i64,
) -> StoreResult<Vec<MatchLine>> {
    Ok(sqlx::query!(
        r#"SELECT m.id as "id: uuid::Uuid", m.source_external_id as ext, m.kickoff,
             h.source_external_id as home_ext, h.name as home, a.source_external_id as away_ext, a.name as away
           FROM soccer_matches m JOIN soccer_teams h ON h.id = m.home_team_id JOIN soccer_teams a ON a.id = m.away_team_id
           WHERE m.status = ?1 AND m.kickoff >= ?3 AND m.kickoff < ?4
             AND (?2 IS NULL OR EXISTS (SELECT 1 FROM soccer_match_tracked_by t WHERE t.match_id = m.id AND t.list_kind = ?2))
           ORDER BY m.kickoff DESC"#,
        status,
        kind,
        from,
        to
    )
    .fetch_all(&mut *conn)
    .await?
    .into_iter()
    .map(|r| MatchLine {
        id: Id(r.id),
        ext: r.ext,
        kickoff: r.kickoff,
        home: (r.home_ext, r.home),
        away: (r.away_ext, r.away),
    })
    .collect())
}

/// Ids of the matches that have stored details (**MD1**).
pub async fn matches_with_details(conn: &mut SqliteConnection) -> StoreResult<Vec<Id>> {
    Ok(ids(sqlx::query_scalar!(r#"SELECT match_id as "id: uuid::Uuid" FROM soccer_match_details"#)
        .fetch_all(&mut *conn)
        .await?))
}

/// Soccer teams: local id, name and short name.
pub async fn team_labels(conn: &mut SqliteConnection) -> StoreResult<Vec<TeamLabel>> {
    Ok(sqlx::query!(r#"SELECT id as "id: uuid::Uuid", name, short_name, kind, logo FROM soccer_teams"#)
        .fetch_all(&mut *conn)
        .await?
        .into_iter()
        .map(|r| TeamLabel {
            id: Id(r.id),
            name: r.name,
            short: r.short_name,
            national: r.kind == TeamKind::National.as_str(),
            logo: r.logo,
        })
        .collect())
}

/// What a stored soccer team is shown by.
#[derive(Debug, Clone)]
pub struct TeamLabel {
    /// Local id.
    pub id: Id,
    /// Its name.
    pub name: String,
    /// Its short name, when the provider has one.
    pub short: Option<String>,
    /// Whether it is a national team.
    pub national: bool,
    /// Where its badge is.
    pub logo: Option<String>,
}

/// Soccer team names by id.
pub async fn team_names(conn: &mut SqliteConnection) -> StoreResult<Vec<(Id, String)>> {
    Ok(sqlx::query!(r#"SELECT id as "id: uuid::Uuid", name FROM soccer_teams"#)
        .fetch_all(&mut *conn)
        .await?
        .into_iter()
        .map(|r| (Id(r.id), r.name))
        .collect())
}

/// Soccer competition names by id.
pub async fn competition_names(conn: &mut SqliteConnection) -> StoreResult<Vec<(Id, String)>> {
    Ok(sqlx::query!(r#"SELECT id as "id: uuid::Uuid", name FROM soccer_competitions"#)
        .fetch_all(&mut *conn)
        .await?
        .into_iter()
        .map(|r| (Id(r.id), r.name))
        .collect())
}

/// F1 weekend ids by season and round. Load each with [`crate::feeds::get_f1_weekend`].
pub async fn f1_weekend_ids(conn: &mut SqliteConnection) -> StoreResult<Vec<Id>> {
    Ok(ids(sqlx::query_scalar!(r#"SELECT id as "id: uuid::Uuid" FROM f1_weekends ORDER BY season, round"#)
        .fetch_all(&mut *conn)
        .await?))
}

/// The primary weather location: its id and the location's name.
pub async fn primary_weather_location(conn: &mut SqliteConnection) -> StoreResult<Option<(Id, String)>> {
    Ok(sqlx::query!(
        r#"SELECT w.id as "id: uuid::Uuid", l.name FROM weather_locations w JOIN locations l ON l.id = w.location_id
           WHERE w.is_primary = 1 AND w.trashed_at IS NULL"#
    )
    .fetch_optional(&mut *conn)
    .await?
    .map(|r| (Id(r.id), r.name)))
}

/// Hours (µs) with a stored forecast for `loc` in `from..to`, ascending. Load each with
/// [`crate::feeds::get_hourly`].
pub async fn weather_hours(conn: &mut SqliteConnection, loc: Id, from: i64, to: i64) -> StoreResult<Vec<i64>> {
    Ok(sqlx::query_scalar!(
        "SELECT hour FROM weather_hourly WHERE weather_location_id = ? AND hour >= ? AND hour < ? ORDER BY hour",
        loc.0,
        from,
        to
    )
    .fetch_all(&mut *conn)
    .await?)
}

/// Cached film titles by IMDb id: `(title, year, runtime in minutes)`.
pub async fn film_titles(conn: &mut SqliteConnection) -> StoreResult<Vec<(String, String, Option<i64>, Option<i64>)>> {
    Ok(sqlx::query!("SELECT imdb_id, title, year, runtime_mins FROM films")
        .fetch_all(&mut *conn)
        .await?
        .into_iter()
        .map(|r| (r.imdb_id, r.title, r.year, r.runtime_mins))
        .collect())
}

/// How many change-log rows each `(record type, action)` has in `from..to` (µs), for statistics.
pub async fn change_counts(conn: &mut SqliteConnection, from: i64, to: i64) -> StoreResult<Vec<(String, String, i64)>> {
    Ok(sqlx::query!(
        "SELECT record_type, action, count(*) as n FROM change_log WHERE at >= ? AND at < ? GROUP BY record_type, action",
        from,
        to
    )
    .fetch_all(&mut *conn)
    .await?
    .into_iter()
    .map(|r| (r.record_type, r.action, r.n))
    .collect())
}

/// How many distinct records of `record_type` were changed (other than created) in `from..to` (µs).
pub async fn records_changed(conn: &mut SqliteConnection, record_type: &str, from: i64, to: i64) -> StoreResult<i64> {
    Ok(sqlx::query_scalar!(
        "SELECT count(DISTINCT record_id) FROM change_log WHERE record_type = ? AND action <> 'create' AND at >= ? AND at < ?",
        record_type,
        from,
        to
    )
    .fetch_one(&mut *conn)
    .await?)
}

/// App sessions (unlocks) started in `from..to` (µs).
pub async fn sessions_started(conn: &mut SqliteConnection, from: i64, to: i64) -> StoreResult<i64> {
    Ok(sqlx::query_scalar!("SELECT count(*) FROM app_sessions WHERE started_at >= ? AND started_at < ?", from, to)
        .fetch_one(&mut *conn)
        .await?)
}

/// Weather at `loc` over `from..to` (µs): `(hours with data, total precipitation mm, hours with
/// precipitation, highest °C, lowest °C)`. Past hours hold the last forecast before the hour.
pub async fn weather_summary(
    conn: &mut SqliteConnection,
    loc: Id,
    from: i64,
    to: i64,
) -> StoreResult<(i64, f64, i64, Option<f64>, Option<f64>)> {
    let r = sqlx::query!(
        r#"SELECT count(*) as "hours!: i64",
             coalesce(sum(CAST(precipitation_mm AS REAL)), 0.0) as "mm!: f64",
             coalesce(sum(CAST(precipitation_mm AS REAL) > 0), 0) as "wet!: i64",
             max(CAST(temperature_c AS REAL)) as "hi: f64",
             min(CAST(temperature_c AS REAL)) as "lo: f64"
           FROM weather_hourly WHERE weather_location_id = ? AND hour >= ? AND hour < ?"#,
        loc.0,
        from,
        to
    )
    .fetch_one(&mut *conn)
    .await?;
    Ok((r.hours, r.mm, r.wet, r.hi, r.lo))
}
