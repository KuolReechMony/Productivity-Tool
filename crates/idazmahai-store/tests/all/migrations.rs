//! Released migrations never change: a database records each migration's checksum when it is
//! applied and refuses to open if the file later differs, even by a comment. This pins every
//! migration's checksum; a new migration adds its line here, and an edited one fails.

use idazmahai_store::store::MIGRATOR;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};

/// `(version, SHA-384 of the file, hex)` for every released migration.
const RELEASED: &[(i64, &str)] = &[
    (1, "ab96ef967d3a344a0894e6a90e2b5a2fca8f242cb138b4b2f4115d3018ca5357f29977d14c6927839764dbd31bcbff4b"),
    (2, "ee47492d1ead072bc1d1a58db05b6bbada8255a4fde29ad75ebdfd4b2b8dfae68b77cc509ab2a0e4040953655d64e593"),
    (3, "9dd48a59ad7537e927e4ef0cfa689aa5cf702c193390b336cfb9d8b99e8e42286e561b36892dc47e26d0dbfceb6d9eaa"),
    (4, "6fac1db800e99f8f2a6c13dffc46e4a63baa6c610f2bca0cc8fb16146d66d55b37102ff7b098d4898d3aaeccaa0631ae"),
    (5, "080c641f37c6aa9c0d6de5eb4b50f8b7fa7ccc59fb0ecb54facf9eca7a8271d5f8fb7fa505e1c0c0f2a0a07f66e5808d"),
    (6, "19cef0ad25beb21fec30b46f8b7ca5e0cc35dc0f5bf44a373d389701367ada142e4a4e342753a3cf0cefe02479ca2348"),
    (7, "5b7c7004f58c1a0a637cf198c0de256b39c0ffaf23a191c0c917d40f68c5147062d2c87001bc4b13bd8f6fef06698860"),
    (8, "5965f4972b13b764431b334bdd000b08fdb83164239fec1f660479534508339d4bb80471c73908db6effe50aa00d7845"),
    (9, "1f235faa6217394460a725e65ec21d8a86d4d2f9c8e169806c460d65e71fe64df3f0941af62856ff3f578eeefb5a75ee"),
    (10, "981b5aa43647a0aa84bb6eafac70db25dea926aa5fe7b93be417728c224c45001e304b15e4e1505fc53fb34019b81864"),
    (11, "0227173605a08086bda2830939b4dcede87d22cbf3db122d0d67dcfebe862ec10e74bb425636cac5ba977a095f7b623b"),
    (12, "1d381b5981ad637b3e7a9aebc2662b106068e05a17a3a8ac9684796e147b60743fcb11d7d930b227e7208d5237a31262"),
    (13, "c9c87683451b8d5735c91688ce7a2c6c992cbde524a8997624a4f7738f8b695c5bbf179bc346a6db61e85bfaa6b56f14"),
    (14, "f33fc19456aef7e3706ed78846019de22dca1af104410284b786a19bca3cbd8b5a054cd574ff3cdb2d293f2c6c4bd148"),
    (15, "a97c2a0ab9d8f782c18f4926f4469b367fba3f2b661440eb8f668897a386422f0a8cfa8c1fea391d18f2977e7ea6a01b"),
    (16, "07ea0ecf52fb6a277e022ff1ba691dc6079163b603466c58ea1521cd6b1c0afcb16f4e6b0df7bc9b31d706a80da67472"),
    (17, "283118e9fc366f7cd998a857ed3146ec16714e13b4bd62a450df08b05c8d62db4e1d03bdc301c94835ede54ac21f7f05"),
    (18, "552a433fa7d8fdcee3f646274fd64b9f4892ab785f10596e735a243f3553109139d28717903fca557f211b6e2c1405ad"),
    (19, "fe9ce21291f3a24723a1a685bc465e73a3ec022020a3277acba17990036798d25c1e5f41f4b201903bf8d7b8d5520921"),
    (20, "a93b81073beb14c61d63b7bffc9daa94c90549b9e3d0f1e3a4236cb432de7ed5eb94b82aed0238841978141cfe5d3e35"),
];

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[test]
fn released_migrations_are_unchanged() {
    let now: Vec<(i64, String)> = MIGRATOR.iter().map(|m| (m.version, hex(&m.checksum))).collect();
    if std::env::var("PRINT_CHECKSUMS").is_ok() {
        for (v, c) in &now {
            println!("    ({v}, \"{c}\"),");
        }
    }
    for (v, want) in RELEASED {
        let got = now.iter().find(|(n, _)| n == v).map(|(_, c)| c.as_str());
        assert_eq!(got, Some(*want), "migration {v} was changed or removed after release; add a new migration instead");
    }
    assert_eq!(
        now.len(),
        RELEASED.len(),
        "a new migration: add its checksum to RELEASED (PRINT_CHECKSUMS=1 prints them)"
    );
}

/// The checksums are of the files' bytes, so a checkout that turned `\n` into `\r\n` (Git on
/// Windows) would change them all: `.gitattributes` keeps `*.sql` at LF on every OS.
#[test]
fn migrations_keep_lf_line_endings() {
    for m in MIGRATOR.iter() {
        assert!(
            !m.sql.as_str().contains('\r'),
            "migration {} has CRLF line endings: check that .gitattributes keeps *.sql at LF",
            m.version
        );
    }
}

/// Migration 17 rebuilds the contacts: they and all that points at them stay, and foreign keys are
/// on again after it.
#[tokio::test]
async fn contacts_and_their_uses_survive_the_new_hours_rule() {
    let dir = tempfile::tempdir().unwrap();
    let options = SqliteConnectOptions::new().filename(dir.path().join("x.db")).create_if_missing(true);
    let db = SqlitePoolOptions::new().max_connections(1).connect_with(options.foreign_keys(true)).await.unwrap();
    MIGRATOR.run_to(16, &db).await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO contacts (id, created_at, updated_at, name, email, phone_no, phone_availability)
           VALUES (zeroblob(16), 1, 2, 'Ana', 'ana@example.com', '+13125550100', '24/7');
         INSERT INTO lent_items (id, created_at, updated_at, title, description, direction, contact_id, checked_out_at, tz)
           VALUES (randomblob(16), 1, 2, 'Drill', 'Blue', 'LentOut', zeroblob(16), '2026-12-14T10:00:00', 'UTC');",
    )
    .execute(&db)
    .await
    .unwrap();
    MIGRATOR.run(&db).await.unwrap();
    let kept: (String, String, String, i64) = sqlx::query_as(
        "SELECT c.name, c.phone_no, c.phone_availability, (SELECT count(*) FROM lent_items l WHERE l.contact_id = c.id)
         FROM contacts c",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(kept, ("Ana".into(), "+13125550100".into(), "24/7".into(), 1));
    sqlx::raw_sql("UPDATE contacts SET phone_availability = NULL").execute(&db).await.unwrap();
    let gone = sqlx::raw_sql("DELETE FROM contacts").execute(&db).await;
    assert!(gone.unwrap_err().to_string().contains("FOREIGN KEY"), "foreign keys are on again");
    assert!(sqlx::query("PRAGMA foreign_key_check").fetch_all(&db).await.unwrap().is_empty());
}

/// Migration 18 rebuilds the course sessions: they, their links and what made them stay.
#[tokio::test]
async fn sessions_survive_the_new_kinds() {
    let dir = tempfile::tempdir().unwrap();
    let options = SqliteConnectOptions::new().filename(dir.path().join("x.db")).create_if_missing(true);
    let db = SqlitePoolOptions::new().max_connections(1).connect_with(options.foreign_keys(true)).await.unwrap();
    MIGRATOR.run_to(17, &db).await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO courses (id, created_at, updated_at, code, title, term, start, \"end\")
           VALUES (zeroblob(16), 1, 2, 'CS 1', 'Algorithms', 'Fall', '2026-12-01', '2027-01-31');
         INSERT INTO resources (id, created_at, updated_at, title, link, link_norm)
           VALUES (zeroblob(16), 1, 2, 'Slides', 'https://example.com', 'https://example.com');
         INSERT INTO course_sessions (id, created_at, updated_at, course_id, kind, title, status, start, \"end\", tz, attended, notes)
           VALUES (zeroblob(16), 1, 2, zeroblob(16), 'Tutorial', 'Heaps', 'Scheduled', '2026-12-02T10:00:00',
             '2026-12-02T11:00:00', 'UTC', 1, 'Read ch. 3');
         INSERT INTO course_session_resources VALUES (zeroblob(16), zeroblob(16), 0);",
    )
    .execute(&db)
    .await
    .unwrap();
    assert!(sqlx::raw_sql("UPDATE course_sessions SET kind = 'Recitation'").execute(&db).await.is_err());
    MIGRATOR.run(&db).await.unwrap();
    let kept: (String, String, i64, String, String, i64) = sqlx::query_as(
        "SELECT kind, title, attended, notes, start, (SELECT count(*) FROM course_session_resources) FROM course_sessions",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    let want = ("Tutorial".into(), "Heaps".into(), 1, "Read ch. 3".into(), "2026-12-02T10:00:00".into(), 1);
    assert_eq!(kept, want);
    sqlx::raw_sql("UPDATE course_sessions SET kind = 'Recitation'").execute(&db).await.unwrap();
    assert!(sqlx::raw_sql("DELETE FROM courses").execute(&db).await.is_err(), "foreign keys are on again");
    assert!(sqlx::query("PRAGMA foreign_key_check").fetch_all(&db).await.unwrap().is_empty());
}
