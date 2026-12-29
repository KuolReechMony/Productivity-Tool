//! Inventory store tests: round trips, AS1, DO1/LI1 backstops, LI2, contact required ref.

use crate::common;

use common::{s, store};
use idazmahai_core::Ref;
use idazmahai_core::inventory::*;
use idazmahai_core::primitives::Contact;
use idazmahai_store::{Repo, StoreError};
use jiff::civil::date;

fn dt(x: &str) -> jiff::civil::DateTime {
    x.parse().unwrap()
}

#[tokio::test]
async fn inventory_round_trips() {
    let t = store().await;
    let st = &t.store;
    let mut tx = st.write().await.unwrap();
    let asset = Asset::try_new(st.clock(), s("Drill"), s("cordless")).unwrap();
    tx.create_asset(&asset).await.unwrap();
    let doc = Document::try_new(st.clock(), s("Warranty"), date(2026, 1, 5), Some(date(2028, 1, 5))).unwrap();
    let doc = doc.set_asset(st.clock(), Some(Ref::new(asset.meta.id))).unwrap();
    tx.create_document(&doc).await.unwrap();
    let ct = Contact::try_new(st.clock(), s("Bo"), None, None).unwrap();
    tx.create(&ct).await.unwrap();
    let item = LentItem::try_new(
        st.clock(),
        NewLentItem {
            title: s("Drill"),
            description: s("to Bo"),
            direction: LendDirection::LentOut,
            contact: Ref::new(ct.meta.id),
            asset_id: Some(Ref::new(asset.meta.id)),
            checked_out_at: dt("2026-12-10T10:00"),
            due_date: Some(dt("2026-12-20T10:00")),
        },
    )
    .unwrap();
    tx.create_lent_item(item.data()).await.unwrap();
    assert_eq!(Asset::get(tx.conn(), asset.meta.id).await.unwrap().unwrap(), asset);
    assert_eq!(Document::get(tx.conn(), doc.meta.id).await.unwrap().unwrap(), doc);
    assert_eq!(&LentItemData::get(tx.conn(), item.data().meta.id).await.unwrap().unwrap(), item.data());

    // LI2: the same asset can't be lent out twice at once
    let twice = LentItem::try_new(
        st.clock(),
        NewLentItem {
            title: s("Drill"),
            description: s("again"),
            direction: LendDirection::LentOut,
            contact: Ref::new(ct.meta.id),
            asset_id: Some(Ref::new(asset.meta.id)),
            checked_out_at: dt("2026-12-11T10:00"),
            due_date: None,
        },
    )
    .unwrap();
    assert!(tx.create_lent_item(twice.data()).await.unwrap_err().has_rule("LI2"));
    // the contact is a required ref: it can't be trashed while the loan is live (L5)
    assert!(tx.trash::<Contact>(ct.meta.id).await.unwrap_err().has_rule("L5"));
}

#[tokio::test]
async fn rule_as1_asset_titles_unique() {
    let t = store().await;
    let st = &t.store;
    let mut tx = st.write().await.unwrap();
    tx.create_asset(&Asset::try_new(st.clock(), s("Drill"), s("a")).unwrap()).await.unwrap();
    assert!(
        tx.create_asset(&Asset::try_new(st.clock(), s("drill"), s("b")).unwrap()).await.unwrap_err().has_rule("AS1")
    );
}

#[tokio::test]
async fn rule_li2_return_frees_the_asset() {
    let t = store().await;
    let st = &t.store;
    let mut tx = st.write().await.unwrap();
    let asset = Asset::try_new(st.clock(), s("Saw"), s("a")).unwrap();
    tx.create_asset(&asset).await.unwrap();
    let ct = Contact::try_new(st.clock(), s("Cy"), None, None).unwrap();
    tx.create(&ct).await.unwrap();
    let n = |co: &str| NewLentItem {
        title: s("Saw"),
        description: s("x"),
        direction: LendDirection::LentOut,
        contact: Ref::new(ct.meta.id),
        asset_id: Some(Ref::new(asset.meta.id)),
        checked_out_at: dt(co),
        due_date: None,
    };
    let first = LentItem::try_new(st.clock(), n("2026-12-01T10:00")).unwrap();
    tx.create_lent_item(first.data()).await.unwrap();
    let back = first.clone().try_mark_returned(st.clock(), dt("2026-12-05T10:00")).unwrap();
    tx.save_lent_item("mark_returned", first.data(), back.data()).await.unwrap();
    let second = LentItem::try_new(st.clock(), n("2026-12-06T10:00")).unwrap();
    tx.create_lent_item(second.data()).await.unwrap();
    // undoing the first return would lend the asset out twice
    let undo = back.clone().try_undo_return(st.clock()).unwrap();
    assert!(tx.save_lent_item("undo_return", back.data(), undo.data()).await.unwrap_err().has_rule("LI2"));
}

#[tokio::test]
async fn rule_do1_li1_db_backstops() {
    let t = store().await;
    let st = &t.store;
    let id = st.clock().new_id();
    let e = StoreError::from(
        sqlx::query("INSERT INTO documents (id, created_at, updated_at, title, received, expires) VALUES (?, 0, 0, 'x', '2026-01-02', '2026-01-01')")
            .bind(id.0)
            .execute(st.raw_writer())
            .await
            .unwrap_err(),
    );
    assert!(e.has_rule("DO1"), "{e}");
    let ct = Contact::try_new(st.clock(), s("Di"), None, None).unwrap();
    let mut tx = st.write().await.unwrap();
    tx.create(&ct).await.unwrap();
    tx.commit().await.unwrap();
    let e = StoreError::from(
        sqlx::query(
            "INSERT INTO lent_items (id, created_at, updated_at, title, description, direction, contact_id, checked_out_at, due_date, tz)
             VALUES (?, 0, 0, 'x', 'x', 'Borrowed', ?, '2026-12-10T10:00:00', '2026-12-09T10:00:00', 'UTC')",
        )
        .bind(id.0)
        .bind(ct.meta.id.0)
        .execute(st.raw_writer())
        .await
        .unwrap_err(),
    );
    assert!(e.has_rule("LI1"), "{e}");
}
