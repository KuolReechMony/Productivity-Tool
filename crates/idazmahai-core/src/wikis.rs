//! Wikis (core spec §6). WI1 (unique titles) is enforced by the store.

use serde::{Deserialize, Serialize};

use crate::ids::Ref;
use crate::meta::{Meta, edit_record};
use crate::primitives::{Resource, Tag, check_no_duplicate_refs};
use crate::rules::{Checks, DomainResult};
use crate::time::Clock;
use crate::types::{Markdown, NonEmptyString};
use crate::{impl_record, setters};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// A note page. Title unique (**WI1**, store).
pub struct Wiki {
    /// Record header.
    pub meta: Meta,
    /// Title; unique case-insensitively (**WI1**).
    pub title: NonEmptyString,
    /// Markdown notes (the spec types them `NonEmptyString`; Markdown keeps the text as written).
    pub notes: Markdown,
    /// Linked resources (no duplicates, **TG2**).
    pub resources: Vec<Ref<Resource>>,
    /// Tags (no duplicates, **TG2**).
    pub tags: Vec<Ref<Tag>>,
}
impl_record!(Wiki, "Wiki");

impl Wiki {
    /// A new wiki page with no resources or tags.
    pub fn try_new(clock: &dyn Clock, title: NonEmptyString, notes: Markdown) -> DomainResult<Self> {
        let v = Self { meta: Meta::new(clock), title, notes, resources: vec![], tags: vec![] };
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
    setters! {
        try_update_title => title: NonEmptyString,
        try_update_notes => notes: Markdown,
        set_resources => resources: Vec<Ref<Resource>>,
        set_tags => tags: Vec<Ref<Tag>>,
    }
}
