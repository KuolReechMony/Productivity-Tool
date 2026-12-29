//! Wiki store tests: round trip, WI1, edits.

use crate::common;

use common::{s, store};
use idazmahai_core::types::Markdown;
use idazmahai_core::wikis::Wiki;
use idazmahai_store::Repo;

fn md(x: &str) -> Markdown {
    Markdown::parse(x).unwrap()
}

#[tokio::test]
async fn wiki_round_trip_and_edit() {
    let t = store().await;
    let st = &t.store;
    let w = Wiki::try_new(st.clock(), s("Router setup"), md("# Steps\n1. reset\n")).unwrap();
    let mut tx = st.write().await.unwrap();
    tx.create_wiki(&w).await.unwrap();
    assert_eq!(Wiki::get(tx.conn(), w.meta.id).await.unwrap().unwrap(), w);
    let w2 = w.clone().try_update_notes(st.clock(), md("# Steps\n1. reset\n2. login\n")).unwrap();
    tx.save_wiki("update_notes", &w, &w2).await.unwrap();
    assert_eq!(Wiki::get(tx.conn(), w.meta.id).await.unwrap().unwrap().notes, w2.notes);
}

#[tokio::test]
async fn rule_wi1_wiki_titles_unique() {
    let t = store().await;
    let st = &t.store;
    let mut tx = st.write().await.unwrap();
    tx.create_wiki(&Wiki::try_new(st.clock(), s("Router"), md("x")).unwrap()).await.unwrap();
    let e = tx.create_wiki(&Wiki::try_new(st.clock(), s("ROUTER"), md("y")).unwrap()).await.unwrap_err();
    assert!(e.has_rule("WI1"), "{e}");
}
