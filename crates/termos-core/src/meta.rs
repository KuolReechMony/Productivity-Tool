//! Record header and lifecycle (core spec "Record Lifecycle").
//!
//! Rules enforced here: L1, L2, L3 (guard), archive/unarchive/trash/restore state guards, L9.
//! L4–L8 need other records and are enforced by the store.

use serde::{Deserialize, Serialize};

use crate::ids::Id;
use crate::rules::{DomainError, DomainResult};
use crate::time::{Clock, Timestamp};

/// The common header of every record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Meta {
    /// Record id (UUIDv7, time-ordered).
    pub id: Id,
    /// When the record was created.
    pub created_at: Timestamp,
    /// Last successful change (**L9**).
    pub updated_at: Timestamp,
    /// Set while archived; `None` when Active.
    pub archived_at: Option<Timestamp>,
    /// Set while in the trash; `None` when Live.
    pub trashed_at: Option<Timestamp>,
}

/// Lifecycle state derived from [`Meta`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LifecycleState {
    /// Not archived, not trashed: the only state in which data can change (**L3**).
    Active,
    /// Archived (hidden from default lists, read-only) but still Live.
    Archived,
    /// Trashed; `archived` remembers whether it was archived before (restore goes back there).
    Trashed {
        /// Whether the record was archived when it was trashed.
        archived: bool,
    },
}

impl Meta {
    /// A fresh header: `updated_at == created_at == now`.
    pub fn new(clock: &dyn Clock) -> Self {
        let now = clock.now();
        Self { id: clock.new_id(), created_at: now, updated_at: now, archived_at: None, trashed_at: None }
    }

    /// Live = not trashed.
    pub fn is_live(&self) -> bool {
        self.trashed_at.is_none()
    }
    /// Active = Live and not archived.
    pub fn is_active(&self) -> bool {
        self.is_live() && self.archived_at.is_none()
    }
    /// The lifecycle state implied by `archived_at` / `trashed_at`.
    pub fn state(&self) -> LifecycleState {
        match (self.trashed_at, self.archived_at) {
            (Some(_), a) => LifecycleState::Trashed { archived: a.is_some() },
            (None, Some(_)) => LifecycleState::Archived,
            (None, None) => LifecycleState::Active,
        }
    }

    /// **L3**: every data-changing method requires an Active record.
    pub fn ensure_active(&self) -> DomainResult<()> {
        if self.is_active() {
            Ok(())
        } else {
            Err(DomainError::rule("L3", format!("record is {:?}; only Active records can change", self.state())))
        }
    }

    /// **L1**, **L2** against `now`.
    pub fn validate(&self, now: Timestamp) -> DomainResult<()> {
        let mut c = crate::rules::Checks::new();
        c.require(self.created_at <= self.updated_at && self.updated_at <= now, "L1", || {
            "created_at <= updated_at <= now".into()
        });
        for (name, t) in [("archived_at", self.archived_at), ("trashed_at", self.trashed_at)] {
            if let Some(t) = t {
                c.require(self.created_at <= t && t <= now, "L2", || format!("{name} must be within created_at..=now"));
            }
        }
        c.finish()
    }

    /// **L9**: every successful change sets `updated_at = now`.
    pub fn touch(&mut self, clock: &dyn Clock) {
        let now = clock.now();
        if now > self.updated_at {
            self.updated_at = now;
        }
    }

    /// `archive()`: Active → Archived.
    pub fn archive(&mut self, clock: &dyn Clock) -> DomainResult<()> {
        if self.state() != LifecycleState::Active {
            return Err(DomainError::wrong_state(self.state(), "archive"));
        }
        self.archived_at = Some(clock.now());
        self.touch(clock);
        Ok(())
    }

    /// `unarchive()`: Archived and Live → Active.
    pub fn unarchive(&mut self, clock: &dyn Clock) -> DomainResult<()> {
        if self.state() != LifecycleState::Archived {
            return Err(DomainError::wrong_state(self.state(), "unarchive"));
        }
        self.archived_at = None;
        self.touch(clock);
        Ok(())
    }

    /// `trash()`: Live → Trashed. (L5 is checked by the store.)
    pub fn trash(&mut self, clock: &dyn Clock) -> DomainResult<()> {
        if !self.is_live() {
            return Err(DomainError::wrong_state(self.state(), "trash"));
        }
        self.trashed_at = Some(clock.now());
        self.touch(clock);
        Ok(())
    }

    /// `restore()`: Trashed → back to Active or Archived. (L6 is checked by the store.)
    pub fn restore(&mut self, clock: &dyn Clock) -> DomainResult<()> {
        if self.is_live() {
            return Err(DomainError::wrong_state(self.state(), "restore"));
        }
        self.trashed_at = None;
        self.touch(clock);
        Ok(())
    }
}

/// Implemented by every record type (anything with a [`Meta`]).
pub trait Record {
    /// Record type name as used in the change log (`Task`, `Location`, …).
    const RECORD_TYPE: &'static str;
    /// The record's header.
    fn meta(&self) -> &Meta;
    /// Mutable access to the header (used by the generic lifecycle code in the store).
    fn meta_mut(&mut self) -> &mut Meta;
}

/// Runs `f` on an Active record, bumps `updated_at` (**L9**) and re-validates.
/// Shared by record types without typestates.
pub fn edit_record<T: Record>(
    mut v: T,
    clock: &dyn crate::time::Clock,
    validate: impl Fn(&T, &dyn crate::time::Clock) -> crate::rules::DomainResult<()>,
    f: impl FnOnce(&mut T) -> crate::rules::DomainResult<()>,
) -> crate::rules::DomainResult<T> {
    v.meta().ensure_active()?;
    f(&mut v)?;
    v.meta_mut().touch(clock);
    validate(&v, clock)?;
    Ok(v)
}
