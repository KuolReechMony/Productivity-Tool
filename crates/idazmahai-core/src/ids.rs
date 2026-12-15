//! Record ids (UUIDv7) and typed references.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::marker::PhantomData;

use jiff::Timestamp;

/// A record id: a UUIDv7 (time-ordered).
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Id(pub uuid::Uuid);

impl Id {
    /// A UUIDv7 for `ts` with random bits taken from `rand`.
    pub fn v7(ts: Timestamp, rand: [u8; 10]) -> Self {
        let ms = ts.as_millisecond().max(0) as u64;
        let mut b = [0u8; 16];
        b[0..6].copy_from_slice(&ms.to_be_bytes()[2..8]);
        b[6..16].copy_from_slice(&rand);
        b[6] = (b[6] & 0x0F) | 0x70; // version 7
        b[8] = (b[8] & 0x3F) | 0x80; // RFC 4122 variant
        Self(uuid::Uuid::from_bytes(b))
    }
    /// Deterministic id for tests: timestamp + counter.
    pub fn deterministic(ts: Timestamp, n: u64) -> Self {
        let mut r = [0u8; 10];
        r[2..10].copy_from_slice(&n.to_be_bytes());
        Self::v7(ts, r)
    }
    /// The 16 raw bytes (the DB stores ids as BLOBs).
    pub fn as_bytes(&self) -> &[u8; 16] {
        self.0.as_bytes()
    }
    /// Parses 16 raw bytes; `None` if the slice has the wrong length.
    pub fn from_slice(b: &[u8]) -> Option<Self> {
        uuid::Uuid::from_slice(b).ok().map(Self)
    }
}

impl fmt::Debug for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Id({})", self.0)
    }
}
impl fmt::Display for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

/// `Ref<T>`: an id that must point to a record of type `T`.
#[derive(Serialize, Deserialize)]
#[serde(transparent)]
pub struct Ref<T> {
    /// The referenced record's id.
    pub id: Id,
    #[serde(skip)]
    _t: PhantomData<fn() -> T>,
}

impl<T> Ref<T> {
    /// Wraps an id. Nothing checks here that `id` really is a `T`; the store checks it with FKs and **L4**.
    pub fn new(id: Id) -> Self {
        Self { id, _t: PhantomData }
    }
}
impl<T> Clone for Ref<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for Ref<T> {}
impl<T> PartialEq for Ref<T> {
    fn eq(&self, o: &Self) -> bool {
        self.id == o.id
    }
}
impl<T> Eq for Ref<T> {}
impl<T> std::hash::Hash for Ref<T> {
    fn hash<H: std::hash::Hasher>(&self, h: &mut H) {
        self.id.hash(h)
    }
}
impl<T> fmt::Debug for Ref<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Ref({})", self.id)
    }
}
impl<T> From<Id> for Ref<T> {
    fn from(id: Id) -> Self {
        Self::new(id)
    }
}
