//! Builds a scratch SQLite database from `migrations/` and points `DATABASE_URL` at it,
//! so `sqlx::query!` macros are always checked against the current schema at compile time.
//! (design/03-architecture.md §4)

use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=migrations");
    println!("cargo:rerun-if-env-changed=DATABASE_URL");
    if std::env::var("SQLX_OFFLINE").is_ok_and(|v| v == "true") {
        return;
    }
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let db = out.join("idazmahai-schema.db");
    let _ = std::fs::remove_file(&db);
    // `sqlite:` + forward slashes, not `sqlite://` + `db.display()`: on Windows the
    // path is `D:\...`, and the sqlx macros parse DATABASE_URL as a URL, reading
    // `D:` as host:port ("invalid port number").
    let path = db.to_string_lossy().replace('\\', "/");
    let url = format!("sqlite:{path}?mode=rwc");
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(async {
        use sqlx::Connection;
        let mut conn = sqlx::SqliteConnection::connect(&url).await.expect("create schema db");
        let migrator = sqlx::migrate::Migrator::new(PathBuf::from("migrations")).await.expect("read migrations");
        migrator.run(&mut conn).await.expect("apply migrations");
        conn.close().await.ok();
    });
    println!("cargo:rustc-env=DATABASE_URL=sqlite:{path}");
}
