//! Inventory (core spec §8): assets, documents, lent items.
//! AS1 (unique asset titles) and LI2 (one open loan per lent-out asset) are enforced by the store.

use std::marker::PhantomData;

use serde::{Deserialize, Serialize};

use crate::ids::Ref;
use crate::meta::{Meta, edit_record};
use crate::primitives::{Contact, Location, Resource, Tag, check_no_duplicate_refs};
use crate::rules::{Checks, DomainError, DomainResult};
use crate::tasks::TzName;
use crate::time::{Clock, Date, DateTime, Timestamp, instant};
use crate::types::NonEmptyString;
use crate::{impl_record, setters, str_enum};

// ───────────── Asset ─────────────

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// Something the user owns. Title unique (**AS1**, store).
pub struct Asset {
    /// Record header.
    pub meta: Meta,
    /// Title; unique case-insensitively (**AS1**).
    pub title: NonEmptyString,
    /// Description.
    pub description: NonEmptyString,
    /// Where it is kept.
    pub location: Option<Ref<Location>>,
    /// Linked resources (no duplicates, **TG2**).
    pub resources: Vec<Ref<Resource>>,
    /// Tags (no duplicates, **TG2**).
    pub tags: Vec<Ref<Tag>>,
}
impl_record!(Asset, "Asset");

impl Asset {
    /// A new asset with no location, resources or tags.
    pub fn try_new(clock: &dyn Clock, title: NonEmptyString, description: NonEmptyString) -> DomainResult<Self> {
        let v = Self { meta: Meta::new(clock), title, description, location: None, resources: vec![], tags: vec![] };
        v.validate(clock)?;
        Ok(v)
    }
    /// Single-record rules: **L1**/**L2**, **TG2**.
    pub fn validate(&self, clock: &dyn Clock) -> DomainResult<()> {
        let mut c = Checks::new();
        c.extend(self.meta.validate(clock.now()));
        c.extend(check_no_duplicate_refs("TG2", &self.resources));
        c.extend(check_no_duplicate_refs("TG2", &self.tags));
        c.finish()
    }
    /// Applies `f`, then bumps `updated_at` and re-validates; only on an Active record (**L3**, **L9**).
    fn edit(self, clock: &dyn Clock, f: impl FnOnce(&mut Self) -> DomainResult<()>) -> DomainResult<Self> {
        edit_record(self, clock, Self::validate, f)
    }
    /// Changes title and description.
    pub fn try_update(
        self,
        clock: &dyn Clock,
        title: NonEmptyString,
        description: NonEmptyString,
    ) -> DomainResult<Self> {
        self.edit(clock, |v| {
            v.title = title;
            v.description = description;
            Ok(())
        })
    }
    setters! {
        set_location => location: Option<Ref<Location>>,
        set_resources => resources: Vec<Ref<Resource>>,
        set_tags => tags: Vec<Ref<Tag>>,
    }
}

// ───────────── Document ─────────────

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// A paper or file the user keeps (warranty, passport, contract), optionally tied to an asset.
pub struct Document {
    /// Record header.
    pub meta: Meta,
    /// Title.
    pub title: NonEmptyString,
    /// When it was received; not in the future (**DO1**).
    pub received: Date,
    /// Expiry date; after `received` (**DO1**). See [`Document::validity`].
    pub expires: Option<Date>,
    /// The asset it belongs to (e.g. a warranty).
    pub asset_id: Option<Ref<Asset>>,
    /// Where the file lives (no duplicates, **TG2**).
    pub resources: Vec<Ref<Resource>>,
    /// Tags (no duplicates, **TG2**).
    pub tags: Vec<Ref<Tag>>,
}
impl_record!(Document, "Document");

/// Derived validity (spec §8 `Document.status`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocumentValidity {
    /// No expiry, or the expiry is after today.
    Valid,
    /// `expires <= today`.
    Expired,
}

impl Document {
    /// A new document; checks **DO1**.
    pub fn try_new(
        clock: &dyn Clock,
        title: NonEmptyString,
        received: Date,
        expires: Option<Date>,
    ) -> DomainResult<Self> {
        let v =
            Self { meta: Meta::new(clock), title, received, expires, asset_id: None, resources: vec![], tags: vec![] };
        v.validate(clock)?;
        Ok(v)
    }
    /// **DO1**: received ≤ today; expires after received.
    pub fn validate(&self, clock: &dyn Clock) -> DomainResult<()> {
        let mut c = Checks::new();
        c.extend(self.meta.validate(clock.now()));
        c.require(self.received <= clock.today(), "DO1", || "received date can't be in the future".into());
        c.require(self.expires.is_none_or(|e| e > self.received), "DO1", || {
            "expiry must be after the received date".into()
        });
        c.extend(check_no_duplicate_refs("TG2", &self.resources));
        c.extend(check_no_duplicate_refs("TG2", &self.tags));
        c.finish()
    }
    /// **DO2**: Valid or Expired relative to the clock's today.
    pub fn validity(&self, clock: &dyn Clock) -> DocumentValidity {
        if self.expires.is_some_and(|e| e <= clock.today()) {
            DocumentValidity::Expired
        } else {
            DocumentValidity::Valid
        }
    }
    /// Applies `f`, then bumps `updated_at` and re-validates; only on an Active record (**L3**, **L9**).
    fn edit(self, clock: &dyn Clock, f: impl FnOnce(&mut Self) -> DomainResult<()>) -> DomainResult<Self> {
        edit_record(self, clock, Self::validate, f)
    }
    /// Changes title, received and expiry dates (**DO1**).
    pub fn try_update(
        self,
        clock: &dyn Clock,
        title: NonEmptyString,
        received: Date,
        expires: Option<Date>,
    ) -> DomainResult<Self> {
        self.edit(clock, |v| {
            v.title = title;
            v.received = received;
            v.expires = expires;
            Ok(())
        })
    }
    setters! {
        set_asset => asset_id: Option<Ref<Asset>>,
        set_resources => resources: Vec<Ref<Resource>>,
        set_tags => tags: Vec<Ref<Tag>>,
    }
}

// ───────────── LentItem ─────────────

str_enum! {
    /// Which way an item went.
    pub enum LendDirection {
        /// The user lent it to someone.
        LentOut,
        /// The user borrowed it from someone.
        Borrowed,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// The stored record of an item lent to or borrowed from someone (Out until `returned_at` is set).
pub struct LentItemData {
    /// Record header.
    pub meta: Meta,
    /// Title.
    pub title: NonEmptyString,
    /// Description.
    pub description: NonEmptyString,
    /// Lent out or borrowed.
    pub direction: LendDirection,
    /// The other person. A required ref: the contact can't be trashed while this item is Live (**L5**).
    pub contact: Ref<Contact>,
    /// The asset lent out, if it is one; one open loan per asset (**LI2**, store).
    pub asset_id: Option<Ref<Asset>>,
    /// When it changed hands (wall-clock in `tz`; not in the future, **LI1**).
    pub checked_out_at: DateTime,
    /// When it should come back; after `checked_out_at` (**LI1**).
    pub due_date: Option<DateTime>,
    /// When it came back; `None` while Out (**LI1**).
    pub returned_at: Option<DateTime>,
    /// Effective time zone when the record was created.
    pub tz: TzName,
    /// Linked resources (no duplicates, **TG2**).
    pub resources: Vec<Ref<Resource>>,
    /// Tags (no duplicates, **TG2**).
    pub tags: Vec<Ref<Tag>>,
}
impl_record!(LentItemData, "LentItem");

impl LentItemData {
    /// **LI1**.
    pub fn validate(&self, now: Timestamp) -> DomainResult<()> {
        let mut c = Checks::new();
        c.extend(self.meta.validate(now));
        c.require(self.due_date.is_none_or(|d| d > self.checked_out_at), "LI1", || {
            "due date must be after check-out".into()
        });
        c.require(self.returned_at.is_none_or(|r| r >= self.checked_out_at), "LI1", || {
            "return can't be before check-out".into()
        });
        let tz = self.tz.tz();
        for t in [Some(self.checked_out_at), self.returned_at].into_iter().flatten() {
            c.require(instant(t, &tz) <= now, "LI1", || "check-out and return times can't be in the future".into());
        }
        c.extend(check_no_duplicate_refs("TG2", &self.resources));
        c.extend(check_no_duplicate_refs("TG2", &self.tags));
        c.finish()
    }
    /// Derived: still out after the due date.
    pub fn overdue(&self, clock: &dyn Clock) -> bool {
        self.returned_at.is_none() && self.due_date.is_some_and(|d| instant(d, &self.tz.tz()) < clock.now())
    }
}

/// Typestate marker for [`LentItem`]: [`Out`] or [`Returned`].
pub trait LendState {
    /// Whether `returned_at` is set in this state.
    const RETURNED: bool;
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Typestate marker: not returned yet.
pub struct Out;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Typestate marker: returned.
pub struct Returned;
impl LendState for Out {
    const RETURNED: bool = false;
}
impl LendState for Returned {
    const RETURNED: bool = true;
}

#[derive(Debug, Clone, PartialEq)]
/// A lent/borrowed item in state `S`.
pub struct LentItem<S: LendState> {
    data: LentItemData,
    _s: PhantomData<S>,
}

#[derive(Debug, Clone)]
/// Input for [`LentItem::try_new`].
pub struct NewLentItem {
    /// Title.
    pub title: NonEmptyString,
    /// Description.
    pub description: NonEmptyString,
    /// Lent out or borrowed.
    pub direction: LendDirection,
    /// The other person.
    pub contact: Ref<Contact>,
    /// The asset involved, if any.
    pub asset_id: Option<Ref<Asset>>,
    /// When it changed hands (not in the future).
    pub checked_out_at: DateTime,
    /// When it should come back.
    pub due_date: Option<DateTime>,
}

impl<S: LendState> LentItem<S> {
    /// Wraps a record whose status already matches `S` (no checks; callers guarantee it).
    fn wrap(data: LentItemData) -> Self {
        Self { data, _s: PhantomData }
    }
    /// The underlying record.
    pub fn data(&self) -> &LentItemData {
        &self.data
    }
    /// Unwraps the record (for saving).
    pub fn into_data(self) -> LentItemData {
        self.data
    }
    /// Applies `f`, sets the status to `T`, bumps `updated_at` and re-validates (**L3**, **L9**).
    fn to<T: LendState>(
        self,
        clock: &dyn Clock,
        f: impl FnOnce(&mut LentItemData) -> DomainResult<()>,
    ) -> DomainResult<LentItem<T>> {
        self.data.meta.ensure_active()?;
        let mut d = self.data;
        f(&mut d)?;
        if d.returned_at.is_some() != T::RETURNED {
            return Err(DomainError::wrong_state(d.returned_at, "change lend state"));
        }
        d.meta.touch(clock);
        d.validate(clock.now())?;
        Ok(LentItem::wrap(d))
    }
    /// Replaces the resources (**TG2**).
    pub fn set_resources(self, clock: &dyn Clock, x: Vec<Ref<Resource>>) -> DomainResult<Self> {
        self.to(clock, |d| {
            d.resources = x;
            Ok(())
        })
    }
    /// Replaces the tags (**TG2**).
    pub fn set_tags(self, clock: &dyn Clock, x: Vec<Ref<Tag>>) -> DomainResult<Self> {
        self.to(clock, |d| {
            d.tags = x;
            Ok(())
        })
    }
}

impl LentItem<Out> {
    /// A new Out item; checks **LI1**. `tz` = the effective tz. (**LI2** is checked by the store.)
    pub fn try_new(clock: &dyn Clock, n: NewLentItem) -> DomainResult<Self> {
        let d = LentItemData {
            meta: Meta::new(clock),
            title: n.title,
            description: n.description,
            direction: n.direction,
            contact: n.contact,
            asset_id: n.asset_id,
            checked_out_at: n.checked_out_at,
            due_date: n.due_date,
            returned_at: None,
            tz: TzName::from_tz(&clock.tz()),
            resources: vec![],
            tags: vec![],
        };
        d.validate(clock.now())?;
        Ok(Self::wrap(d))
    }
    /// Changes title, description, due date and contact (**LI1**).
    pub fn try_update(
        self,
        clock: &dyn Clock,
        title: NonEmptyString,
        description: NonEmptyString,
        due_date: Option<DateTime>,
        contact: Ref<Contact>,
    ) -> DomainResult<Self> {
        self.to(clock, |d| {
            d.title = title;
            d.description = description;
            d.due_date = due_date;
            d.contact = contact;
            Ok(())
        })
    }
    /// `mark_returned(at)` (**LI1**).
    pub fn try_mark_returned(self, clock: &dyn Clock, at: DateTime) -> DomainResult<LentItem<Returned>> {
        self.to(clock, |d| {
            d.returned_at = Some(at);
            Ok(())
        })
    }
}

impl LentItem<Returned> {
    /// `undo_return()` (**LI2** is rechecked by the store).
    pub fn try_undo_return(self, clock: &dyn Clock) -> DomainResult<LentItem<Out>> {
        self.to(clock, |d| {
            d.returned_at = None;
            Ok(())
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
/// A lent item loaded from storage; the state comes from `returned_at`.
pub enum AnyLentItem {
    /// Not returned.
    Out(LentItem<Out>),
    /// Returned.
    Returned(LentItem<Returned>),
}

impl AnyLentItem {
    /// Wraps stored data after re-checking **LI1** (the state is derived from `returned_at`).
    pub fn from_data(d: LentItemData) -> DomainResult<Self> {
        d.validate(Timestamp::MAX)?;
        Ok(if d.returned_at.is_some() { Self::Returned(LentItem::wrap(d)) } else { Self::Out(LentItem::wrap(d)) })
    }
    /// The underlying record, whatever the state.
    pub fn data(&self) -> &LentItemData {
        match self {
            Self::Out(x) => x.data(),
            Self::Returned(x) => x.data(),
        }
    }
}
