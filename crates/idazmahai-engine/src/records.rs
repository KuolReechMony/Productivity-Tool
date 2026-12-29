//! Lifecycle operations by record-type name, so the generic `d` (trash), `u` (undo), archive,
//! the cross-module Trash view and the History pane work for every module.

use idazmahai_core::career::{JobApplicationData, JobPosition, JobProspectData};
use idazmahai_core::checklists::{Checklist, ChecklistRunData};
use idazmahai_core::college::{AssignmentData, Course, CourseRequirementData, CourseSessionData};
use idazmahai_core::events::EventData;
use idazmahai_core::feeds::FilmEntry;
use idazmahai_core::finance::{
    FinanceAccount, FinanceBudget, FinanceInstitute, FinanceTransactionData, SubscriptionData,
};
use idazmahai_core::inventory::{Asset, Document, LentItemData};
use idazmahai_core::nutrition::{Grocery, Recipe};
use idazmahai_core::primitives::{Contact, Location, Resource, Tag};
use idazmahai_core::recurrence::{Series, SeriesTarget};
use idazmahai_core::tasks::TaskData;
use idazmahai_core::wikis::Wiki;
use idazmahai_core::{DomainError, Id, Record};
use idazmahai_store::queries::trashed_ids;
use idazmahai_store::{Repo, StoreResult, WriteTx};
use sqlx::SqliteConnection;

/// A trashed record for the Trash view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trashed {
    /// Record type (`Task`).
    pub record: &'static str,
    /// Id.
    pub id: Id,
    /// Title.
    pub title: String,
    /// When it was trashed (µs).
    pub at: i64,
    /// The record as saved, by field name.
    pub saved: serde_json::Value,
}

/// A lifecycle operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    /// Move to trash.
    Trash,
    /// Back from trash.
    Restore,
    /// Delete forever (from trash).
    Purge,
    /// Hide from lists.
    Archive,
    /// Show again.
    Unarchive,
}

macro_rules! registry {
    ($($ty:ty => |$v:ident| $title:expr;)*) => {
        /// Runs a lifecycle operation on any registered record type.
        pub async fn apply(tx: &mut WriteTx<'_>, op: Op, record: &str, id: Id) -> StoreResult<()> {
            // Types whose store has module-specific lifecycle methods go through them.
            match (record, op) {
                ("JobApplication", Op::Trash) => return tx.trash_application(id).await,
                ("JobApplication", Op::Restore) => return tx.restore_application(id).await,
                ("JobApplication", Op::Purge) => return tx.purge_application(id).await,
                ("FinanceTransaction", Op::Trash) => return tx.trash_transaction(id).await.map(|_| ()),
                ("FinanceTransaction", Op::Purge) => return tx.purge_transaction(id).await,
                ("Course", Op::Trash) => return tx.trash_course_with_children(id).await,
                ("Course", Op::Restore) => return tx.restore_course(id).await,
                ("Series", Op::Trash) => return tx.trash_ended_series(id).await,
                ("Assignment", Op::Restore) => return tx.restore_assignment(id).await,
                _ => {}
            }
            $(
                if record == <$ty as Record>::RECORD_TYPE {
                    return match op {
                        Op::Trash => tx.trash::<$ty>(id).await.map(|_| ()),
                        Op::Restore => tx.restore::<$ty>(id).await.map(|_| ()),
                        Op::Purge => tx.purge::<$ty>(id).await,
                        Op::Archive => tx.archive::<$ty>(id).await.map(|_| ()),
                        Op::Unarchive => tx.unarchive::<$ty>(id).await.map(|_| ()),
                    };
                }
            )*
            Err(DomainError::invalid("record", format!("{record} has no lifecycle actions")).into())
        }

        /// Everything in the trash, most recent first.
        pub async fn trashed(conn: &mut SqliteConnection) -> StoreResult<Vec<Trashed>> {
            let mut out = vec![];
            $(
                for (id, at) in trashed_ids::<$ty>(conn).await? {
                    if let Some($v) = <$ty as Repo>::get(conn, id).await? {
                        let saved = serde_json::to_value(&$v).unwrap_or_default();
                        out.push(Trashed { record: <$ty as Record>::RECORD_TYPE, id, title: $title, at, saved });
                    }
                }
            )*
            // The series of a course goes with the course.
            let own = [SeriesTarget::Task, SeriesTarget::Event].map(|t| t.as_str());
            out.retain(|t| t.record != Series::RECORD_TYPE || t.saved["target"].as_str().is_some_and(|x| own.contains(&x)));
            out.sort_by_key(|t| std::cmp::Reverse(t.at));
            Ok(out)
        }
    };
}

registry! {
    TaskData => |v| v.title.as_str().into();
    EventData => |v| v.title.as_str().into();
    Wiki => |v| v.title.as_str().into();
    FinanceInstitute => |v| v.title.as_str().into();
    FinanceAccount => |v| v.title.as_str().into();
    FinanceTransactionData => |v| v.description.as_str().into();
    FinanceBudget => |v| v.title.as_str().into();
    SubscriptionData => |v| v.title.as_str().into();
    JobProspectData => |v| format!("{} at {}", v.role_title.as_str(), v.company_name.as_str());
    JobApplicationData => |v| format!("application of {}", v.applied_at.date());
    JobPosition => |v| v.title.as_str().into();
    Course => |v| format!("{} {}", v.code.as_str(), v.title.as_str());
    CourseSessionData => |v| v.title.as_ref().map_or_else(|| format!("{:?} {}", v.kind, v.start.date()), |t| t.as_str().into());
    AssignmentData => |v| v.title.as_str().into();
    CourseRequirementData => |v| v.title.as_str().into();
    Recipe => |v| v.title.as_str().into();
    Grocery => |v| v.title.as_str().into();
    Checklist => |v| v.title.as_str().into();
    ChecklistRunData => |v| format!("run started {}", v.started_at);
    Asset => |v| v.title.as_str().into();
    Document => |v| v.title.as_str().into();
    LentItemData => |v| v.title.as_str().into();
    FilmEntry => |v| v.imdb_id.as_str().into();
    Location => |v| v.name.as_str().into();
    Tag => |v| v.name.as_str().into();
    Contact => |v| v.name.as_str().into();
    Series => |v| v.template.get("title").and_then(|t| t.as_str()).unwrap_or("sessions").into();
    Resource => |v| v.title.as_str().into();
}

/// The last `limit` change-log actions of a record, newest first: `(action, µs)`.
pub async fn history(conn: &mut SqliteConnection, record: &str, id: Id, limit: i64) -> StoreResult<Vec<(String, i64)>> {
    let rows: Vec<(String, i64)> = sqlx::query_as(
        "SELECT action, at FROM change_log WHERE record_type = ? AND record_id = ? ORDER BY seq DESC LIMIT ?",
    )
    .bind(record)
    .bind(id.0)
    .bind(limit)
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows)
}

/// How often `action` is in the change log of a record.
pub async fn times(conn: &mut SqliteConnection, record: &str, id: Id, action: &str) -> StoreResult<i64> {
    let n: (i64,) =
        sqlx::query_as("SELECT count(*) FROM change_log WHERE record_type = ? AND record_id = ? AND action = ?")
            .bind(record)
            .bind(id.0)
            .bind(action)
            .fetch_one(&mut *conn)
            .await?;
    Ok(n.0)
}
