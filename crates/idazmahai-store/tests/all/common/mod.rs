#![allow(dead_code)]
use idazmahai_core::time::FakeClock;
use idazmahai_store::Store;
use std::sync::Arc;

pub struct TestStore {
    pub store: Store,
    pub clock: Arc<FakeClock>,
    _dir: tempfile::TempDir,
}

pub async fn store() -> TestStore {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(FakeClock::at("2026-12-11T14:00:00", "America/Chicago"));
    let store = Store::open(&dir.path().join("t.db"), clock.clone()).await.unwrap();
    TestStore { store, clock, _dir: dir }
}

pub fn s(x: &str) -> idazmahai_core::types::NonEmptyString {
    idazmahai_core::types::NonEmptyString::parse(x).unwrap()
}
