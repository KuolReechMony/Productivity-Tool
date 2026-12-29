//! The production clock: system time and the system time zone.

use idazmahai_core::Id;
use idazmahai_core::time::{Clock, Timestamp, Tz};

/// Reads the system clock; ids are UUID v7 (time-ordered).
#[derive(Debug, Clone)]
pub struct SystemClock {
    tz: Tz,
}

impl SystemClock {
    /// Uses the system time zone (falls back to UTC if it can't be determined).
    pub fn new() -> Self {
        Self { tz: Tz::try_system().unwrap_or(Tz::UTC) }
    }
}

impl Default for SystemClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for SystemClock {
    fn now(&self) -> Timestamp {
        Timestamp::now()
    }
    fn tz(&self) -> Tz {
        self.tz.clone()
    }
    fn new_id(&self) -> Id {
        Id(uuid::Uuid::now_v7())
    }
}
