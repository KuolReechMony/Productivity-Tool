//! What uses a tag, place, contact or link: every record that points at one, by module.

use std::collections::HashMap;

use idazmahai_core::Id;
use idazmahai_store::StoreResult;

use crate::screen::{Ctx, Detail, Linked};

/// A shared record, by its table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shared {
    /// `tags`.
    Tags,
    /// `locations`.
    Places,
    /// `contacts`.
    Contacts,
    /// `resources`.
    Links,
}

/// How a table points at the shared one.
enum Via {
    /// A table of `(owner_id, target_id)`.
    Join(&'static str),
    /// A column of its own.
    Col(&'static str),
}

/// A table whose records use shared ones.
struct Source {
    /// The heading they are counted under.
    group: &'static str,
    /// What one of them is.
    what: &'static str,
    table: &'static str,
    /// SQL for its title; `o` is the record.
    title: &'static str,
    via: Via,
}

const fn join(
    group: &'static str,
    what: &'static str,
    table: &'static str,
    title: &'static str,
    j: &'static str,
) -> Source {
    Source { group, what, table, title, via: Via::Join(j) }
}
const fn col(
    group: &'static str,
    what: &'static str,
    table: &'static str,
    title: &'static str,
    c: &'static str,
) -> Source {
    Source { group, what, table, title, via: Via::Col(c) }
}

const T: &str = "o.title";
const PROSPECT: &str = "o.role_title || ' at ' || o.company_name";
const APPLICATION: &str = "(SELECT 'Application: ' || p.role_title || ' at ' || p.company_name FROM job_prospects p WHERE p.id = o.job_prospect_id)";
const COURSE: &str = "o.code || ' ' || o.title";
const SESSION: &str =
    "coalesce(o.title, replace(o.kind, 'OfficeHours', 'Office hours') || ' ' || substr(o.start, 1, 10))";
const FILM: &str = "coalesce((SELECT f.title FROM films f WHERE f.imdb_id = o.imdb_id), o.imdb_id)";

const TAGS: &[Source] = &[
    join("Tasks", "Task", "tasks", T, "task_tags"),
    join("Events", "Event", "events", T, "event_tags"),
    join("Money", "Transaction", "finance_transactions", "o.description", "finance_transaction_tags"),
    join("Money", "Account", "finance_accounts", T, "finance_account_tags"),
    join("Money", "Budget", "finance_budgets", T, "finance_budget_tags"),
    join("Money", "Subscription", "subscriptions", T, "subscription_tags"),
    join("Money", "Institute", "finance_institutes", T, "finance_institute_tags"),
    join("Career", "Prospect", "job_prospects", PROSPECT, "job_prospect_tags"),
    join("Career", "Application", "job_applications", APPLICATION, "job_application_tags"),
    join("Career", "Position", "job_positions", T, "job_position_tags"),
    join("School", "Course", "courses", COURSE, "course_tags"),
    join("School", "Assignment", "assignments", T, "assignment_tags"),
    join("Food", "Recipe", "recipes", T, "recipe_tags"),
    join("Food", "Grocery", "groceries", T, "grocery_tags"),
    join("Wikis", "Page", "wikis", T, "wiki_tags"),
    join("Lists", "Template", "checklists", T, "checklist_tags"),
    join("Items", "Belonging", "assets", T, "asset_tags"),
    join("Items", "Document", "documents", T, "document_tags"),
    join("Items", "Lent item", "lent_items", T, "lent_item_tags"),
    join("Films", "Film", "film_entries", FILM, "film_entry_tags"),
];
const PLACES: &[Source] = &[
    join("Tasks", "Task", "tasks", T, "task_locations"),
    col("Events", "Event", "events", T, "location_id"),
    join("Money", "Institute", "finance_institutes", T, "finance_institute_locations"),
    col("Career", "Prospect", "job_prospects", PROSPECT, "location_id"),
    col("Career", "Position", "job_positions", T, "location_id"),
    col("School", "Course", "courses", COURSE, "location_id"),
    col("School", "Session", "course_sessions", SESSION, "location_id"),
    col("Items", "Belonging", "assets", T, "location_id"),
];
const CONTACTS: &[Source] = &[
    join("Jobs", "Prospect", "job_prospects", PROSPECT, "job_prospect_contacts"),
    join("Jobs", "Position", "job_positions", T, "job_position_contacts"),
    join("Courses", "Course", "courses", COURSE, "course_instructors"),
    join("Subscriptions", "Subscription", "subscriptions", T, "subscription_contacts"),
    col("Lent items", "Lent item", "lent_items", T, "contact_id"),
];
const LINKS: &[Source] = &[
    join("Tasks", "Task", "tasks", T, "task_resources"),
    join("Events", "Event", "events", T, "event_resources"),
    join("Money", "Account", "finance_accounts", T, "finance_account_resources"),
    join("Money", "Subscription", "subscriptions", T, "subscription_resources"),
    join("Money", "Institute", "finance_institutes", T, "finance_institute_resources"),
    join("Career", "Prospect", "job_prospects", PROSPECT, "job_prospect_resources"),
    join("Career", "Position", "job_positions", T, "job_position_resources"),
    join("School", "Course", "courses", COURSE, "course_resources"),
    join("School", "Session", "course_sessions", SESSION, "course_session_resources"),
    join("School", "Assignment", "assignments", T, "assignment_resources"),
    join("School", "Requirement", "course_requirements", T, "course_requirement_resources"),
    join("Food", "Recipe", "recipes", T, "recipe_resources"),
    join("Wikis", "Page", "wikis", T, "wiki_resources"),
    join("Items", "Belonging", "assets", T, "asset_resources"),
    join("Items", "Document", "documents", T, "document_resources"),
    join("Items", "Lent item", "lent_items", T, "lent_item_resources"),
];

impl Shared {
    fn sources(self) -> &'static [Source] {
        match self {
            Shared::Tags => TAGS,
            Shared::Places => PLACES,
            Shared::Contacts => CONTACTS,
            Shared::Links => LINKS,
        }
    }
}

/// Which records use each tag, place, contact or link.
#[derive(Debug)]
pub struct Usage {
    of: Shared,
    map: HashMap<Id, Vec<(&'static str, Linked)>>,
}

impl Usage {
    /// Everything that uses records of one kind. Trashed records don't count; archived ones do.
    pub fn load(cx: &Ctx<'_>, of: Shared) -> StoreResult<Self> {
        let map = cx.db.read(async |c| {
            let mut map: HashMap<Id, Vec<(&'static str, Linked)>> = HashMap::new();
            for s in of.sources() {
                let Source { table, title, .. } = s;
                // Only the constants above go into the SQL.
                let sql = match s.via {
                    Via::Join(j) => format!(
                        "SELECT j.target_id, o.id, {title} FROM {j} j JOIN {table} o ON o.id = j.owner_id
                         WHERE o.trashed_at IS NULL ORDER BY o.created_at DESC"
                    ),
                    Via::Col(c) => format!(
                        "SELECT o.{c}, o.id, {title} FROM {table} o
                         WHERE o.{c} IS NOT NULL AND o.trashed_at IS NULL ORDER BY o.created_at DESC"
                    ),
                };
                let rows: Vec<(uuid::Uuid, uuid::Uuid, Option<String>)> =
                    sqlx::query_as(sqlx::AssertSqlSafe(sql)).fetch_all(&mut *c).await?;
                for (target, owner, title) in rows {
                    let one = Linked { id: Id(owner), title: title.unwrap_or_default(), detail: s.what.to_string() };
                    map.entry(Id(target)).or_default().push((s.group, one));
                }
            }
            Ok(map)
        })?;
        Ok(Self { of, map })
    }

    /// How many records use `id`.
    pub fn count(&self, id: Id) -> usize {
        self.map.get(&id).map_or(0, Vec::len)
    }

    /// What uses `id`, one attached list per module, empty ones too.
    pub fn details(&self, id: Id) -> Vec<Detail> {
        let mine = self.map.get(&id).map(Vec::as_slice).unwrap_or_default();
        let mut groups: Vec<&'static str> = vec![];
        for s in self.of.sources() {
            if !groups.contains(&s.group) {
                groups.push(s.group);
            }
        }
        let list = |g: &str| mine.iter().filter(|(x, _)| *x == g).map(|(_, l)| l.clone()).collect();
        groups.into_iter().map(|g| Detail::Attached(g, list(g))).collect()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::sync::Arc;

    use idazmahai_core::time::FakeClock;

    use super::*;
    use crate::data::Db;

    /// A new table that points at a shared record must be added above (weather is shown in a
    /// column of its own).
    #[test]
    fn every_table_that_points_at_a_shared_record_is_counted() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("x.db"), Arc::new(FakeClock::at("2026-12-14T10:00:00", "UTC"))).unwrap();
        for (of, target) in [
            (Shared::Tags, "tags"),
            (Shared::Places, "locations"),
            (Shared::Contacts, "contacts"),
            (Shared::Links, "resources"),
        ] {
            let found: Vec<String> = db
                .read(async |c| {
                    Ok(sqlx::query_scalar(
                        "SELECT m.name FROM sqlite_master m, pragma_foreign_key_list(m.name) f
                         WHERE m.type = 'table' AND f.\"table\" = ? AND m.name <> 'weather_locations'",
                    )
                    .bind(target)
                    .fetch_all(c)
                    .await?)
                })
                .unwrap();
            let known: BTreeSet<String> = of
                .sources()
                .iter()
                .map(|s| match s.via {
                    Via::Join(j) => j.to_string(),
                    Via::Col(_) => s.table.to_string(),
                })
                .collect();
            assert_eq!(found.into_iter().collect::<BTreeSet<_>>(), known, "{target}");
            Usage::load(&Ctx { db: &db, clock: db.clock(), net: None, worker: None, options: &Default::default() }, of)
                .unwrap();
        }
    }
}
