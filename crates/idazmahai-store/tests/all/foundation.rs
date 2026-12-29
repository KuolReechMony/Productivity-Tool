//! Store rule tests for the foundation: lifecycle (L4–L8), change log (CH1–CH3),
//! uniqueness (LO1, LO2, TG1, C2–C4, RS1) and DB-level CHECKs (C1, L1, L2).

use crate::common;

use common::{s, store};
use idazmahai_core::primitives::{Contact, Location, Resource, Tag};
use idazmahai_core::types::{Availability, Email, PhoneNumber};
use idazmahai_core::{Clock, Id, LifecycleState, Record};
use idazmahai_store::{Repo, StoreError};
use jiff::ToSpan;

async fn new_tag(st: &idazmahai_store::Store, name: &str) -> Tag {
    let t = Tag::try_new(st.clock(), s(name)).unwrap();
    let mut tx = st.write().await.unwrap();
    tx.create(&t).await.unwrap();
    tx.commit().await.unwrap();
    t
}

async fn get<T: Repo>(st: &idazmahai_store::Store, id: Id) -> Option<T> {
    T::get(&mut st.read().await.unwrap(), id).await.unwrap()
}

async fn log_rows(st: &idazmahai_store::Store, id: Id) -> Vec<(String, Option<String>, Option<String>)> {
    sqlx::query_as::<_, (String, Option<String>, Option<String>)>(
        "SELECT action, before, after FROM change_log WHERE record_id = ? ORDER BY seq",
    )
    .bind(id.0)
    .fetch_all(st.raw_writer())
    .await
    .unwrap()
}

// ── Round trips ─────────────────────────────────────────────────

#[tokio::test]
async fn primitives_round_trip() {
    let t = store().await;
    let st = &t.store;
    let c = st.clock();
    let loc = Location::try_new(c, s("Home"), s("12 Main St"), Some(s("4B")), None).unwrap();
    let ct = Contact::try_new(
        c,
        s("Ana"),
        Some(Email::parse("ana@example.com").unwrap()),
        Some((PhoneNumber::parse("+13125550100").unwrap(), Some(Availability::parse("Mo-Fr 09:00-17:00").unwrap()))),
    )
    .unwrap();
    let res = Resource::try_new(c, s("Docs"), url::Url::parse("https://example.com/x").unwrap(), None).unwrap();
    let tag = Tag::try_new(c, s("admin")).unwrap();
    let mut tx = st.write().await.unwrap();
    tx.create(&loc).await.unwrap();
    tx.create(&ct).await.unwrap();
    tx.create(&res).await.unwrap();
    tx.create(&tag).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(get::<Location>(st, loc.meta.id).await.unwrap(), loc);
    assert_eq!(get::<Contact>(st, ct.meta.id).await.unwrap(), ct);
    assert_eq!(get::<Resource>(st, res.meta.id).await.unwrap(), res);
    assert_eq!(get::<Tag>(st, tag.meta.id).await.unwrap(), tag);
}

// ── Change log ──────────────────────────────────────────────────

#[tokio::test]
async fn change_log_records_only_changed_fields() {
    let t = store().await;
    let st = &t.store;
    let tag = new_tag(st, "admin").await;
    t.clock.advance(1.minute());
    let after = tag.clone().rename(st.clock(), s("gov")).unwrap();
    let mut tx = st.write().await.unwrap();
    tx.save("rename", &tag, &after).await.unwrap();
    tx.commit().await.unwrap();
    let rows = log_rows(st, tag.meta.id).await;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].0, "create");
    assert_eq!(rows[1].0, "rename");
    let before: serde_json::Value = serde_json::from_str(rows[1].1.as_ref().unwrap()).unwrap();
    let after: serde_json::Value = serde_json::from_str(rows[1].2.as_ref().unwrap()).unwrap();
    let keys: Vec<_> = after.as_object().unwrap().keys().cloned().collect();
    assert_eq!(keys, vec!["name", "updated_at"]);
    assert_eq!(before["name"], "admin");
    assert_eq!(after["name"], "gov");
}

#[tokio::test]
async fn dropped_transaction_rolls_back_rows_and_log() {
    let t = store().await;
    let st = &t.store;
    let tag = Tag::try_new(st.clock(), s("x")).unwrap();
    {
        let mut tx = st.write().await.unwrap();
        tx.create(&tag).await.unwrap();
        // dropped without commit
    }
    assert!(get::<Tag>(st, tag.meta.id).await.is_none());
    assert!(log_rows(st, tag.meta.id).await.is_empty());
}

#[tokio::test]
async fn rule_ch1_change_log_is_append_only() {
    let t = store().await;
    let tag = new_tag(&t.store, "a").await;
    let e = sqlx::query("UPDATE change_log SET action = 'x' WHERE record_id = ?")
        .bind(tag.meta.id.0)
        .execute(t.store.raw_writer())
        .await
        .unwrap_err();
    assert!(StoreError::from(e).has_rule("CH1"));
}

#[tokio::test]
async fn rule_ch2_change_log_time_never_decreases() {
    let t = store().await;
    new_tag(&t.store, "a").await;
    t.clock.advance((-1).hours());
    let tag = Tag::try_new(t.store.clock(), s("b")).unwrap();
    let mut tx = t.store.write().await.unwrap();
    tx.create(&tag).await.unwrap_or(()); // insert of the row itself is fine…
    let e = tx.log("Tag", tag.meta.id, "x", None::<&Tag>, Some(&tag)).await.unwrap_err();
    assert!(e.has_rule("CH2"), "{e}");
}

#[tokio::test]
async fn rule_ch3_change_log_rows_deleted_only_by_purge() {
    let t = store().await;
    let st = &t.store;
    let tag = new_tag(st, "a").await;
    let e = sqlx::query("DELETE FROM change_log WHERE record_id = ?")
        .bind(tag.meta.id.0)
        .execute(st.raw_writer())
        .await
        .unwrap_err();
    assert!(StoreError::from(e).has_rule("CH3"));
    // purge deletes the history and leaves a tombstone
    let mut tx = st.write().await.unwrap();
    tx.purge::<Tag>(tag.meta.id).await.unwrap();
    tx.commit().await.unwrap();
    assert!(log_rows(st, tag.meta.id).await.is_empty());
    assert!(get::<Tag>(st, tag.meta.id).await.is_none());
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM purged_tombstones WHERE record_id = ?")
        .bind(tag.meta.id.0)
        .fetch_one(st.raw_writer())
        .await
        .unwrap();
    assert_eq!(n, 1);
}

// ── Lifecycle ───────────────────────────────────────────────────

#[tokio::test]
async fn rule_ch4_trash_and_archive_are_ordinary_log_entries() {
    let t = store().await;
    let st = &t.store;
    let tag = new_tag(st, "a").await;
    let mut tx = st.write().await.unwrap();
    let x: Tag = tx.archive(tag.meta.id).await.unwrap();
    assert_eq!(x.meta.state(), LifecycleState::Archived);
    let x: Tag = tx.trash(tag.meta.id).await.unwrap();
    assert_eq!(x.meta.state(), LifecycleState::Trashed { archived: true });
    let x: Tag = tx.restore(tag.meta.id).await.unwrap();
    assert_eq!(x.meta.state(), LifecycleState::Archived);
    let x: Tag = tx.unarchive(tag.meta.id).await.unwrap();
    assert_eq!(x.meta.state(), LifecycleState::Active);
    tx.commit().await.unwrap();
    let actions: Vec<String> = log_rows(st, tag.meta.id).await.into_iter().map(|r| r.0).collect();
    assert_eq!(actions, ["create", "archive", "trash", "restore", "unarchive"]);
}

/// Adds a test-only table holding a required (RESTRICT) and an optional (SET NULL) ref to tags.
async fn add_holder_table(t: &mut common::TestStore) {
    sqlx::query(
        "CREATE TABLE holders (id BLOB PRIMARY KEY, trashed_at INTEGER,
           tag_id BLOB NOT NULL REFERENCES tags(id) ON DELETE RESTRICT,
           opt_tag BLOB REFERENCES tags(id) ON DELETE SET NULL) STRICT",
    )
    .execute(t.store.raw_writer())
    .await
    .unwrap();
    t.store.reload_refs().await.unwrap();
}

#[tokio::test]
async fn rule_l5_trash_blocked_by_live_required_ref() {
    let mut t = store().await;
    add_holder_table(&mut t).await;
    let st = &t.store;
    let tag = new_tag(st, "a").await;
    let holder = st.clock().new_id();
    sqlx::query("INSERT INTO holders (id, tag_id) VALUES (?, ?)")
        .bind(holder.0)
        .bind(tag.meta.id.0)
        .execute(st.raw_writer())
        .await
        .unwrap();
    let mut tx = st.write().await.unwrap();
    let e = tx.trash::<Tag>(tag.meta.id).await.unwrap_err();
    assert!(e.has_rule("L5"), "{e}");
    drop(tx);
    // a trashed holder no longer blocks
    sqlx::query("UPDATE holders SET trashed_at = 1 WHERE id = ?")
        .bind(holder.0)
        .execute(st.raw_writer())
        .await
        .unwrap();
    let mut tx = st.write().await.unwrap();
    tx.trash::<Tag>(tag.meta.id).await.unwrap();
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn rule_l7_purge_blocked_by_any_required_ref_and_nulls_optional_refs() {
    let mut t = store().await;
    add_holder_table(&mut t).await;
    let st = &t.store;
    let tag = new_tag(st, "a").await;
    let other = new_tag(st, "b").await;
    let holder = st.clock().new_id();
    sqlx::query("INSERT INTO holders (id, trashed_at, tag_id, opt_tag) VALUES (?, 1, ?, ?)")
        .bind(holder.0)
        .bind(tag.meta.id.0)
        .bind(other.meta.id.0)
        .execute(st.raw_writer())
        .await
        .unwrap();
    let mut tx = st.write().await.unwrap();
    let e = tx.purge::<Tag>(tag.meta.id).await.unwrap_err();
    assert!(e.has_rule("L7"), "even a trashed holder blocks purge: {e}");
    // optional ref is cleared on purge
    tx.purge::<Tag>(other.meta.id).await.unwrap();
    tx.commit().await.unwrap();
    let opt: Option<Vec<u8>> = sqlx::query_scalar("SELECT opt_tag FROM holders WHERE id = ?")
        .bind(holder.0)
        .fetch_one(st.raw_writer())
        .await
        .unwrap();
    assert!(opt.is_none());
}

#[tokio::test]
async fn rule_l6_restore_needs_required_parents() {
    // With FK enforcement a required parent can't be purged while referenced, so the
    // check passes in normal operation; prove it runs and allows a valid restore.
    let mut t = store().await;
    add_holder_table(&mut t).await;
    let st = &t.store;
    let tag = new_tag(st, "a").await;
    let mut tx = st.write().await.unwrap();
    tx.trash::<Tag>(tag.meta.id).await.unwrap();
    let r: Tag = tx.restore(tag.meta.id).await.unwrap();
    assert!(r.meta.is_active());
    tx.commit().await.unwrap();
    // simulate a broken parent with FKs off, then restore must fail with L6
    sqlx::query(
        "CREATE TABLE kids (id BLOB PRIMARY KEY, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL,
           archived_at INTEGER, trashed_at INTEGER, parent BLOB NOT NULL REFERENCES tags(id) ON DELETE RESTRICT) STRICT",
    )
    .execute(st.raw_writer())
    .await
    .unwrap();
    let _ = st;
    t.store.reload_refs().await.unwrap();
    let missing = t.store.clock().new_id();
    let kid = t.store.clock().new_id();
    let mut conn = t.store.raw_writer().acquire().await.unwrap();
    sqlx::query("PRAGMA foreign_keys = OFF").execute(&mut *conn).await.unwrap();
    sqlx::query("INSERT INTO kids VALUES (?, 0, 0, NULL, 5, ?)")
        .bind(kid.0)
        .bind(missing.0)
        .execute(&mut *conn)
        .await
        .unwrap();
    sqlx::query("PRAGMA foreign_keys = ON").execute(&mut *conn).await.unwrap();
    drop(conn);
    // restore() is generic over Repo; use the L6 path through a tiny Repo for `kids`.
    let mut tx = t.store.write().await.unwrap();
    let e = tx.restore::<kids::Kid>(kid).await.unwrap_err();
    assert!(e.has_rule("L6"), "{e}");
}

mod kids {
    use idazmahai_core::{Id, Meta, Record};
    use idazmahai_store::{Repo, StoreResult, WriteTx};
    use serde::Serialize;
    use sqlx::SqliteConnection;

    #[derive(Clone, Debug, Serialize)]
    pub struct Kid {
        pub meta: Meta,
    }
    impl Record for Kid {
        const RECORD_TYPE: &'static str = "Kid";
        fn meta(&self) -> &Meta {
            &self.meta
        }
        fn meta_mut(&mut self) -> &mut Meta {
            &mut self.meta
        }
    }
    impl Repo for Kid {
        const TABLE: &'static str = "kids";
        async fn insert(_: &mut WriteTx<'_>, _: &Self) -> StoreResult<()> {
            unreachable!()
        }
        async fn update(_: &mut WriteTx<'_>, _: &Self) -> StoreResult<()> {
            Ok(())
        }
        async fn get(_: &mut SqliteConnection, _: Id) -> StoreResult<Option<Self>> {
            unreachable!("L6 must fail before loading")
        }
    }
}

#[tokio::test]
async fn rule_l4_new_refs_only_to_active_records() {
    let t = store().await;
    let st = &t.store;
    let tag = new_tag(st, "a").await;
    let mut tx = st.write().await.unwrap();
    tx.ensure_ref_active::<Tag>("L4", tag.meta.id).await.unwrap();
    let _: Tag = tx.archive(tag.meta.id).await.unwrap();
    assert!(tx.ensure_ref_active::<Tag>("L4", tag.meta.id).await.unwrap_err().has_rule("L4"));
    assert!(tx.ensure_ref_active::<Tag>("L4", st.clock().new_id()).await.unwrap_err().has_rule("L4"));
}

#[tokio::test]
async fn rule_l8_uniqueness_includes_trashed_rows() {
    let t = store().await;
    let st = &t.store;
    let tag = new_tag(st, "Admin").await;
    let mut tx = st.write().await.unwrap();
    let _: Tag = tx.trash(tag.meta.id).await.unwrap();
    tx.commit().await.unwrap();
    let dup = Tag::try_new(st.clock(), s("admin")).unwrap();
    let mut tx = st.write().await.unwrap();
    let e = tx.create(&dup).await.unwrap_err();
    assert!(e.has_rule("TG1"), "{e}");
}

// ── Uniqueness rules ────────────────────────────────────────────

async fn create_err<T: Repo>(st: &idazmahai_store::Store, v: &T) -> StoreError {
    let mut tx = st.write().await.unwrap();
    tx.create(v).await.unwrap_err()
}
async fn create_ok<T: Repo>(st: &idazmahai_store::Store, v: &T) {
    let mut tx = st.write().await.unwrap();
    tx.create(v).await.unwrap();
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn rule_tg1_tag_names_unique_case_insensitive() {
    let t = store().await;
    new_tag(&t.store, "Travel").await;
    let e = create_err(&t.store, &Tag::try_new(t.store.clock(), s("travel")).unwrap()).await;
    assert!(e.has_rule("TG1"));
}

#[tokio::test]
async fn rule_lo1_address_and_unit_unique() {
    let t = store().await;
    let st = &t.store;
    let c = st.clock();
    create_ok(st, &Location::try_new(c, s("Home"), s("12 Main St"), None, None).unwrap()).await;
    // same address with a unit, and with a different unit: allowed
    create_ok(st, &Location::try_new(c, s("Flat A"), s("12 main st."), Some(s("A")), None).unwrap()).await;
    create_ok(st, &Location::try_new(c, s("Flat B"), s("12 Main St"), Some(s("B")), None).unwrap()).await;
    // same normalised address + unit: rejected
    let e = create_err(st, &Location::try_new(c, s("Other"), s("  12  MAIN st "), Some(s("a")), None).unwrap()).await;
    assert!(e.has_rule("LO1"), "{e}");
    let e = create_err(st, &Location::try_new(c, s("Other2"), s("12 Main St"), None, None).unwrap()).await;
    assert!(e.has_rule("LO1"), "{e}");
}

#[tokio::test]
async fn rule_lo2_location_names_unique() {
    let t = store().await;
    let c = t.store.clock();
    create_ok(&t.store, &Location::try_new(c, s("Home"), s("1 A St"), None, None).unwrap()).await;
    let e = create_err(&t.store, &Location::try_new(c, s("HOME"), s("2 B St"), None, None).unwrap()).await;
    assert!(e.has_rule("LO2"));
}

fn contact(c: &dyn Clock, name: &str, email: Option<&str>, phone: Option<&str>) -> Contact {
    Contact::try_new(
        c,
        s(name),
        email.map(|e| Email::parse(e).unwrap()),
        phone.map(|p| (PhoneNumber::parse(p).unwrap(), None)),
    )
    .unwrap()
}

#[tokio::test]
async fn rule_c2_contact_names_unique() {
    let t = store().await;
    let c = t.store.clock();
    create_ok(&t.store, &contact(c, "Ana", None, None)).await;
    assert!(create_err(&t.store, &contact(c, "ana", None, None)).await.has_rule("C2"));
}

#[tokio::test]
async fn rule_c3_contact_emails_unique() {
    let t = store().await;
    let c = t.store.clock();
    create_ok(&t.store, &contact(c, "Ana", Some("a@x.com"), None)).await;
    create_ok(&t.store, &contact(c, "Bo", None, None)).await; // NULLs don't collide
    create_ok(&t.store, &contact(c, "Cy", None, None)).await;
    assert!(create_err(&t.store, &contact(c, "Di", Some("A@X.com"), None)).await.has_rule("C3"));
}

#[tokio::test]
async fn rule_c4_contact_phones_unique() {
    let t = store().await;
    let c = t.store.clock();
    create_ok(&t.store, &contact(c, "Ana", None, Some("+13125550100"))).await;
    assert!(create_err(&t.store, &contact(c, "Bo", None, Some("+1 312 555 0100"))).await.has_rule("C4"));
}

#[tokio::test]
async fn rule_rs1_resource_links_unique_after_normalisation() {
    let t = store().await;
    let c = t.store.clock();
    let r = |u: &str| Resource::try_new(c, s("x"), url::Url::parse(u).unwrap(), None).unwrap();
    create_ok(&t.store, &r("https://example.com/a")).await;
    assert!(create_err(&t.store, &r("https://EXAMPLE.com/a/#top")).await.has_rule("RS1"));
}

// ── DB backstops (raw SQL bypassing Rust) ───────────────────────

#[tokio::test]
async fn rule_c1_db_rejects_hours_without_a_phone_number() {
    let t = store().await;
    let id = t.store.clock().new_id();
    let e = sqlx::query(
        "INSERT INTO contacts (id, created_at, updated_at, name, phone_availability) VALUES (?, 0, 0, 'x', '24/7')",
    )
    .bind(id.0)
    .execute(t.store.raw_writer())
    .await
    .unwrap_err();
    assert!(StoreError::from(e).has_rule("C1"));
}

#[tokio::test]
async fn rule_l1_l2_db_rejects_bad_header_times() {
    let t = store().await;
    let id = t.store.clock().new_id();
    let e = sqlx::query("INSERT INTO tags (id, created_at, updated_at, name) VALUES (?, 10, 5, 'x')")
        .bind(id.0)
        .execute(t.store.raw_writer())
        .await
        .unwrap_err();
    assert!(StoreError::from(e).has_rule("L1"));
    let e = sqlx::query("INSERT INTO tags (id, created_at, updated_at, trashed_at, name) VALUES (?, 10, 10, 5, 'x')")
        .bind(id.0)
        .execute(t.store.raw_writer())
        .await
        .unwrap_err();
    assert!(StoreError::from(e).has_rule("L2"));
}

#[tokio::test]
async fn migrations_leave_no_foreign_key_violations() {
    let t = store().await;
    let rows = sqlx::query("PRAGMA foreign_key_check").fetch_all(t.store.raw_writer()).await.unwrap();
    assert!(rows.is_empty());
    let ok: String = sqlx::query_scalar("PRAGMA integrity_check").fetch_one(t.store.raw_writer()).await.unwrap();
    assert_eq!(ok, "ok");
}

#[tokio::test]
async fn sessions_tag_change_log_rows() {
    let mut t = store().await;
    let sid = t.store.start_session("Terminal").await.unwrap();
    let tag = new_tag(&t.store, "a").await;
    let got: Vec<u8> = sqlx::query_scalar("SELECT session_id FROM change_log WHERE record_id = ?")
        .bind(tag.meta.id.0)
        .fetch_one(t.store.raw_writer())
        .await
        .unwrap();
    assert_eq!(got, sid.as_bytes().to_vec());
    let _ = tag.meta();
}

#[tokio::test(flavor = "multi_thread")]
async fn two_stores_on_one_file_wait_for_each_other() {
    let a = store().await;
    let b = idazmahai_store::Store::open(&a.dir.path().join("t.db"), a.store.clock_arc()).await.unwrap();
    let first = Tag::try_new(b.clock(), s("first")).unwrap();
    let mut tx = a.store.write().await.unwrap();
    tx.create(&first).await.unwrap();
    let other = tokio::spawn(async move {
        // Reads before it writes, which can't be put off to later by SQLite.
        let mut tx = b.write().await?;
        let n: i64 = sqlx::query_scalar("SELECT count(*) FROM tags").fetch_one(tx.conn()).await?;
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        tx.create(&Tag::try_new(b.clock(), s("second")).unwrap()).await?;
        tx.commit().await?;
        Ok::<_, StoreError>(n)
    });
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    tx.commit().await.unwrap();
    assert_eq!(other.await.unwrap().unwrap(), 1, "it saw what the other one wrote");
}
