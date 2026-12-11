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
pub struct Wiki {
    pub meta: Meta,
    pub title: NonEmptyString,
    /// Markdown notes (the spec types them `NonEmptyString`; Markdown keeps the text as written).
    pub notes: Markdown,
    pub resources: Vec<Ref<Resource>>,
    pub tags: Vec<Ref<Tag>>,
}
impl_record!(Wiki, "Wiki");

impl Wiki {
    pub fn try_new(clock: &dyn Clock, title: NonEmptyString, notes: Markdown) -> DomainResult<Self> {
        let v = Self { meta: Meta::new(clock), title, notes, resources: vec![], tags: vec![] };
        v.validate(clock)?;
        Ok(v)
    }
    pub fn validate(&self, clock: &dyn Clock) -> DomainResult<()> {
        let mut c = Checks::new();
        c.extend(self.meta.validate(clock.now()));
        c.extend(check_no_duplicate_refs("TG2", &self.resources));
        c.extend(check_no_duplicate_refs("TG2", &self.tags));
        c.finish()
    }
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
