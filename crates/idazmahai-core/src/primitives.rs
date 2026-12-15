//! Shared primitive records: Location, Tag, Contact, Resource (core spec "Primitives").
//!
//! Uniqueness rules (LO1, LO2, TG1, C2–C4, RS1) span records and are enforced by the
//! store (unique indexes). The normalisation used by those indexes lives here so the
//! store and the UI agree.

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::meta::{Meta, Record};
use crate::rules::{DomainError, DomainResult};
use crate::time::{Clock, Date};
use crate::types::{Availability, Email, NonEmptyString, PhoneNumber};

/// Lower-cases, trims and collapses inner whitespace; strips trailing `.`/`,`.
pub fn normalize_text(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").trim_end_matches(['.', ',']).to_lowercase()
}

/// Latitude/longitude in degrees.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LatLon {
    lat: Decimal,
    lon: Decimal,
}

impl LatLon {
    /// Checks the ranges (lat −90..=90, lon −180..=180).
    pub fn new(lat: Decimal, lon: Decimal) -> DomainResult<Self> {
        let ok = (Decimal::from(-90)..=Decimal::from(90)).contains(&lat)
            && (Decimal::from(-180)..=Decimal::from(180)).contains(&lon);
        if ok {
            Ok(Self { lat, lon })
        } else {
            Err(DomainError::invalid("coordinates", "lat -90..=90, lon -180..=180"))
        }
    }
    /// Latitude in degrees (north positive).
    pub fn lat(&self) -> Decimal {
        self.lat
    }
    /// Longitude in degrees (east positive).
    pub fn lon(&self) -> Decimal {
        self.lon
    }
}

// ───────────────────────────── Location ─────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// A place (core spec Primitives §1). Unique by normalised address + unit (**LO1**) and by lower-cased name (**LO2**), both enforced by the store.
pub struct Location {
    /// Record header.
    pub meta: Meta,
    /// Display name; unique case-insensitively (**LO2**).
    pub name: NonEmptyString,
    /// Street address.
    pub address: NonEmptyString,
    /// Apartment/suite/room, so one address can hold several locations.
    pub unit: Option<NonEmptyString>,
    /// Needed for weather; looked up or entered by hand.
    pub coordinates: Option<LatLon>,
}

impl Record for Location {
    const RECORD_TYPE: &'static str = "Location";
    fn meta(&self) -> &Meta {
        &self.meta
    }
    fn meta_mut(&mut self) -> &mut Meta {
        &mut self.meta
    }
}

impl Location {
    /// A new Location. No rule needs checking here (uniqueness is the store's job).
    pub fn try_new(
        clock: &dyn Clock,
        name: NonEmptyString,
        address: NonEmptyString,
        unit: Option<NonEmptyString>,
        coordinates: Option<LatLon>,
    ) -> DomainResult<Self> {
        Ok(Self { meta: Meta::new(clock), name, address, unit, coordinates })
    }
    /// Normalised address used by the LO1 unique index.
    pub fn address_norm(&self) -> String {
        normalize_text(self.address.as_str())
    }
    /// Normalised unit used by the LO1 unique index.
    pub fn unit_norm(&self) -> Option<String> {
        self.unit.as_ref().map(|u| normalize_text(u.as_str()))
    }
    /// Changes the name (**LO2** is rechecked by the store's unique index).
    pub fn rename(mut self, clock: &dyn Clock, name: NonEmptyString) -> DomainResult<Self> {
        self.meta.ensure_active()?;
        self.name = name;
        self.meta.touch(clock);
        Ok(self)
    }
    /// Changes address and unit together (LO1 is rechecked by the store).
    pub fn set_address(
        mut self,
        clock: &dyn Clock,
        address: NonEmptyString,
        unit: Option<NonEmptyString>,
    ) -> DomainResult<Self> {
        self.meta.ensure_active()?;
        self.address = address;
        self.unit = unit;
        self.meta.touch(clock);
        Ok(self)
    }
    /// Sets or clears the coordinates.
    pub fn set_coordinates(mut self, clock: &dyn Clock, c: Option<LatLon>) -> DomainResult<Self> {
        self.meta.ensure_active()?;
        self.coordinates = c;
        self.meta.touch(clock);
        Ok(self)
    }
}

// ───────────────────────────── Tag ─────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// A label attached to records through `tags: Vec<Ref<Tag>>`. Name unique case-insensitively (**TG1**, store).
pub struct Tag {
    /// Record header.
    pub meta: Meta,
    /// Tag name.
    pub name: NonEmptyString,
}

impl Record for Tag {
    const RECORD_TYPE: &'static str = "Tag";
    fn meta(&self) -> &Meta {
        &self.meta
    }
    fn meta_mut(&mut self) -> &mut Meta {
        &mut self.meta
    }
}

impl Tag {
    /// A new Tag (**TG1** is checked by the store).
    pub fn try_new(clock: &dyn Clock, name: NonEmptyString) -> DomainResult<Self> {
        Ok(Self { meta: Meta::new(clock), name })
    }
    /// Changes the name (**TG1** is rechecked by the store).
    pub fn rename(mut self, clock: &dyn Clock, name: NonEmptyString) -> DomainResult<Self> {
        self.meta.ensure_active()?;
        self.name = name;
        self.meta.touch(clock);
        Ok(self)
    }
}

/// **TG2**: no duplicate ids inside a `tags` vec (or any `Vec<Ref<_>>`).
pub fn check_no_duplicate_refs<T>(rule: &'static str, refs: &[crate::ids::Ref<T>]) -> DomainResult<()> {
    let mut seen = std::collections::HashSet::new();
    for r in refs {
        if !seen.insert(r.id) {
            return Err(DomainError::rule(rule, format!("duplicate reference {}", r.id)));
        }
    }
    Ok(())
}

// ───────────────────────────── Contact ─────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// A person. **C1** (phone + availability together) is kept by construction: the two phone fields are private and only set as a pair. **C2**–**C4** (unique name, email, phone) are store-enforced.
pub struct Contact {
    /// Record header.
    pub meta: Meta,
    /// Name; unique case-insensitively (**C2**).
    pub name: NonEmptyString,
    /// Email; unique when set (**C3**).
    pub email: Option<Email>,
    phone_no: Option<PhoneNumber>,
    phone_availability: Option<Availability>,
}

impl Record for Contact {
    const RECORD_TYPE: &'static str = "Contact";
    fn meta(&self) -> &Meta {
        &self.meta
    }
    fn meta_mut(&mut self) -> &mut Meta {
        &mut self.meta
    }
}

impl Contact {
    /// **C1**: phone number and its availability are set together.
    pub fn try_new(
        clock: &dyn Clock,
        name: NonEmptyString,
        email: Option<Email>,
        phone: Option<(PhoneNumber, Availability)>,
    ) -> DomainResult<Self> {
        let (phone_no, phone_availability) = phone.map_or((None, None), |(p, a)| (Some(p), Some(a)));
        Ok(Self { meta: Meta::new(clock), name, email, phone_no, phone_availability })
    }
    /// Rebuilds from stored columns, checking **C1**.
    pub fn from_parts(
        meta: Meta,
        name: NonEmptyString,
        email: Option<Email>,
        phone_no: Option<PhoneNumber>,
        phone_availability: Option<Availability>,
    ) -> DomainResult<Self> {
        if phone_no.is_some() != phone_availability.is_some() {
            return Err(DomainError::rule("C1", "phone number and phone availability must be set together"));
        }
        Ok(Self { meta, name, email, phone_no, phone_availability })
    }
    /// Phone number (E.164); unique when set (**C4**).
    pub fn phone_no(&self) -> Option<&PhoneNumber> {
        self.phone_no.as_ref()
    }
    /// When the contact can be phoned; always set together with the number (**C1**).
    pub fn phone_availability(&self) -> Option<&Availability> {
        self.phone_availability.as_ref()
    }
    /// Changes the name (**C2** is rechecked by the store).
    pub fn rename(mut self, clock: &dyn Clock, name: NonEmptyString) -> DomainResult<Self> {
        self.meta.ensure_active()?;
        self.name = name;
        self.meta.touch(clock);
        Ok(self)
    }
    /// Sets or clears the email (**C3** is rechecked by the store).
    pub fn set_email(mut self, clock: &dyn Clock, email: Option<Email>) -> DomainResult<Self> {
        self.meta.ensure_active()?;
        self.email = email;
        self.meta.touch(clock);
        Ok(self)
    }
    /// Sets or clears the phone number and its availability together (**C1**).
    pub fn set_phone(mut self, clock: &dyn Clock, phone: Option<(PhoneNumber, Availability)>) -> DomainResult<Self> {
        self.meta.ensure_active()?;
        (self.phone_no, self.phone_availability) = phone.map_or((None, None), |(p, a)| (Some(p), Some(a)));
        self.meta.touch(clock);
        Ok(self)
    }
}

// ───────────────────────────── Resource ─────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// A link to something outside Idazmahai (a document, a page), optionally with an expiry. Link unique after normalisation (**RS1**, store).
pub struct Resource {
    /// Record header.
    pub meta: Meta,
    /// Display title.
    pub title: NonEmptyString,
    /// The URL.
    pub link: Url,
    /// Date after which the resource is considered expired (see [`Resource::is_expired`]).
    pub expiry: Option<Date>,
}

impl Record for Resource {
    const RECORD_TYPE: &'static str = "Resource";
    fn meta(&self) -> &Meta {
        &self.meta
    }
    fn meta_mut(&mut self) -> &mut Meta {
        &mut self.meta
    }
}

/// Normalised link for **RS1**: lower-case host (done by `Url`), no fragment, no trailing `/`.
pub fn normalize_link(url: &Url) -> String {
    let mut u = url.clone();
    u.set_fragment(None);
    let s = u.to_string();
    s.trim_end_matches('/').to_string()
}

impl Resource {
    /// **RS2**: an expiry, if given, must be after today.
    pub fn try_new(clock: &dyn Clock, title: NonEmptyString, link: Url, expiry: Option<Date>) -> DomainResult<Self> {
        check_future_expiry("RS2", clock, expiry)?;
        Ok(Self { meta: Meta::new(clock), title, link, expiry })
    }
    /// Normalised link used by the **RS1** unique index.
    pub fn link_norm(&self) -> String {
        normalize_link(&self.link)
    }
    /// Derived: `expiry <= today`.
    pub fn is_expired(&self, clock: &dyn Clock) -> bool {
        self.expiry.is_some_and(|e| e <= clock.today())
    }
    /// Changes the title.
    pub fn retitle(mut self, clock: &dyn Clock, title: NonEmptyString) -> DomainResult<Self> {
        self.meta.ensure_active()?;
        self.title = title;
        self.meta.touch(clock);
        Ok(self)
    }
    /// Changes the URL (**RS1** is rechecked by the store).
    pub fn relink(mut self, clock: &dyn Clock, link: Url) -> DomainResult<Self> {
        self.meta.ensure_active()?;
        self.link = link;
        self.meta.touch(clock);
        Ok(self)
    }
    /// **RS3**: a new expiry must be after today.
    pub fn set_expiry(mut self, clock: &dyn Clock, expiry: Option<Date>) -> DomainResult<Self> {
        self.meta.ensure_active()?;
        check_future_expiry("RS3", clock, expiry)?;
        self.expiry = expiry;
        self.meta.touch(clock);
        Ok(self)
    }
}

/// **RS2**/**RS3**: an expiry, if set, must be after today.
fn check_future_expiry(rule: &'static str, clock: &dyn Clock, expiry: Option<Date>) -> DomainResult<()> {
    match expiry {
        Some(e) if e <= clock.today() => Err(DomainError::rule(rule, format!("expiry {e} must be after today"))),
        _ => Ok(()),
    }
}
