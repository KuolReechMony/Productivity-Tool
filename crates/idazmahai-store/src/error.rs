//! Store errors. Database constraint failures are mapped back to core rule IDs, because
//! every CHECK constraint, unique index and trigger is named after the rule it enforces
//! (design/02-db-schema.md §3).

use idazmahai_core::{DomainError, Id, Violation};

/// Everything a store call can fail with. Rule violations, whether caught in Rust or by the
/// database, arrive as [`StoreError::Domain`] carrying the rule ID.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// A rule was violated (checked in `idazmahai-core`, by the store, or by a named DB constraint).
    #[error(transparent)]
    Domain(#[from] DomainError),
    /// The record doesn't exist (or was purged).
    #[error("{record_type} {id} not found")]
    NotFound {
        /// Record type name (`Task`, …).
        record_type: &'static str,
        /// The id looked up.
        id: Id,
    },
    /// A stored value failed to parse back into its domain type. Indicates a bug or a
    /// hand-edited database.
    #[error("corrupt row in {table}: {message}")]
    Corrupt {
        /// Table the row came from.
        table: &'static str,
        /// The parse error.
        message: String,
    },
    /// Any other SQLite/sqlx error (I/O, busy, a constraint not named after a rule).
    #[error("database error: {0}")]
    Db(sqlx::Error),
    /// Applying migrations failed.
    #[error("migration error: {0}")]
    Migrate(#[from] sqlx::migrate::MigrateError),
}

/// Result alias used by every store call.
pub type StoreResult<T> = Result<T, StoreError>;

impl StoreError {
    /// Rule IDs this error carries (domain rules or mapped DB constraints).
    pub fn rule_ids(&self) -> Vec<&'static str> {
        match self {
            StoreError::Domain(d) => d.rule_ids(),
            _ => vec![],
        }
    }
    /// True if this error carries a violation of `rule`.
    pub fn has_rule(&self, rule: &str) -> bool {
        self.rule_ids().contains(&rule)
    }
    /// Shorthand for [`StoreError::Corrupt`].
    pub fn corrupt(table: &'static str, message: impl ToString) -> Self {
        StoreError::Corrupt { table, message: message.to_string() }
    }
}

impl From<sqlx::Error> for StoreError {
    fn from(e: sqlx::Error) -> Self {
        if let sqlx::Error::Database(db) = &e
            && let Some(rule) = rule_from_message(db.message())
        {
            return StoreError::Domain(DomainError::Violations(vec![Violation::new(rule, db.message().to_string())]));
        }
        StoreError::Db(e)
    }
}

/// Extracts a rule ID from an SQLite error message.
///
/// - `CHECK constraint failed: FT2_a` → `FT2`
/// - `UNIQUE constraint failed: index 'TG1'` → `TG1`
/// - `CH1: change_log is append-only` (trigger RAISE) → `CH1`
/// - `FOREIGN KEY constraint failed` → `L7`
pub fn rule_from_message(msg: &str) -> Option<&'static str> {
    let candidate = if let Some(rest) = msg.strip_prefix("CHECK constraint failed: ") {
        rest.split('_').next().unwrap_or(rest)
    } else if let Some(rest) = msg.strip_prefix("UNIQUE constraint failed: index '") {
        rest.trim_end_matches('\'').split('_').next().unwrap_or(rest)
    } else if let Some(cols) = msg.strip_prefix("UNIQUE constraint failed: ") {
        // Column-based unique indexes are reported by column list, e.g. `contacts.phone_no`.
        return unique_cols_rule(cols.trim());
    } else if msg.starts_with("FOREIGN KEY constraint failed") {
        "L7"
    } else if let Some((prefix, _)) = msg.split_once(':') {
        prefix
    } else {
        return None;
    };
    intern_rule(candidate.trim())
}

/// Rule IDs must be `&'static str`; only well-formed IDs (letters then digits/dash) are accepted.
fn intern_rule(s: &str) -> Option<&'static str> {
    let letters = s.chars().take_while(|c| c.is_ascii_alphabetic()).count();
    let ok = letters > 0
        && letters < s.len()
        && s[letters..].chars().all(|c| c.is_ascii_digit() || c == '-')
        && s.chars().next().is_some_and(|c| c.is_ascii_uppercase());
    if !ok {
        return None;
    }
    // Interned once per distinct ID, so repeated errors don't leak.
    use std::collections::HashSet;
    use std::sync::{Mutex, OnceLock};
    /// Every rule ID seen so far, leaked once each so they can be `&'static str`.
    static IDS: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
    let mut set = IDS.get_or_init(Default::default).lock().unwrap();
    if let Some(found) = set.get(s) {
        return Some(found);
    }
    let leaked: &'static str = Box::leak(s.to_string().into_boxed_str());
    set.insert(leaked);
    Some(leaked)
}

/// `"table.col, table.col2"` → index name, filled from the schema when the store opens.
static UNIQUE_COLS: std::sync::OnceLock<std::sync::RwLock<std::collections::HashMap<String, String>>> =
    std::sync::OnceLock::new();

/// Registers that the unique index `index` covers `cols` (formatted like SQLite's message).
pub(crate) fn register_unique(cols: String, index: String) {
    UNIQUE_COLS.get_or_init(Default::default).write().unwrap().insert(cols, index);
}

/// Rule of a column-style UNIQUE error, looked up in the map filled by `RefMap::load`.
fn unique_cols_rule(cols: &str) -> Option<&'static str> {
    let map = UNIQUE_COLS.get()?.read().unwrap();
    let index = map.get(cols)?;
    intern_rule(index.split('_').next().unwrap_or(index))
}

#[cfg(test)]
mod tests {
    use super::rule_from_message;
    #[test]
    fn maps_sqlite_messages_to_rules() {
        assert_eq!(rule_from_message("CHECK constraint failed: C1"), Some("C1"));
        assert_eq!(rule_from_message("CHECK constraint failed: L2_b"), Some("L2"));
        assert_eq!(rule_from_message("UNIQUE constraint failed: index 'TG1'"), Some("TG1"));
        assert_eq!(rule_from_message("CH1: change_log is append-only"), Some("CH1"));
        assert_eq!(rule_from_message("FOREIGN KEY constraint failed"), Some("L7"));
        assert_eq!(rule_from_message("CHECK constraint failed: length(trim(name)) > 0"), None);
        assert_eq!(rule_from_message("no such table: x"), None);
    }
}
