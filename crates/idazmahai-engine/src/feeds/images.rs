//! Posters and badges, kept as files beside the database so that they show offline and are
//! fetched once. The network is only used by [`fetch_missing`], which the sync runs.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use super::http::Http;
use crate::data::Db;

/// How many pictures one sync fetches at most.
const AT_ONCE: usize = 40;
/// How long to leave a picture alone that couldn't be fetched.
const RETRY: Duration = Duration::from_secs(24 * 3600);
/// The largest picture that is kept.
const LARGEST: usize = 4 * 1024 * 1024;

fn dir(db: &Db) -> PathBuf {
    db.path().with_file_name("images")
}

/// The file name for a picture: a hash of its address (FNV-1a), the same in every version.
fn name(url: &str) -> String {
    let hash = url.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    format!("{hash:016x}")
}

/// The file of the picture at `url`, if it was fetched.
pub fn find(db: &Db, url: &str) -> Option<Arc<Path>> {
    let p = dir(db).join(name(url));
    // A picture that couldn't be fetched leaves an empty file.
    std::fs::metadata(&p).is_ok_and(|m| m.len() > 0).then(|| p.into())
}

/// Whether `b` starts like a picture the app can draw.
fn is_picture(b: &[u8]) -> bool {
    let webp = b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WEBP");
    let start = b.trim_ascii_start();
    let svg = start.starts_with(b"<svg") || start.starts_with(b"<?xml");
    b.starts_with(b"\x89PNG") || b.starts_with(&[0xff, 0xd8, 0xff]) || b.starts_with(b"GIF8") || webp || svg
}

/// Fetches posters and badges that aren't kept yet, a few at a time. Returns how many came.
pub fn fetch_missing(db: &Db, http: &dyn Http) -> usize {
    let urls: Vec<String> = db
        .read(async |c| {
            Ok(sqlx::query_scalar(
                "SELECT f.poster FROM films f JOIN film_entries e ON e.imdb_id = f.imdb_id WHERE f.poster IS NOT NULL
                 UNION SELECT logo FROM soccer_teams WHERE logo IS NOT NULL AND kind = 'Club'",
            )
            .fetch_all(c)
            .await?)
        })
        .unwrap_or_default();
    let dir = dir(db);
    if urls.is_empty() || std::fs::create_dir_all(&dir).is_err() {
        return 0;
    }
    let wanted = |p: &Path| match std::fs::metadata(p) {
        Ok(m) if m.len() > 0 => false,
        Ok(m) => m.modified().ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age > RETRY),
        Err(_) => true,
    };
    let mut got = 0;
    let missing = urls.iter().filter(|u| u.starts_with("https://")).map(|u| (u, dir.join(name(u))));
    for (url, file) in missing.filter(|(_, p)| wanted(p)).take(AT_ONCE) {
        // Offline: nothing was wrong with the picture, so it is asked for again next time.
        let Ok(r) = http.get(url, &[]) else { break };
        let good = r.status == 200 && r.body.len() <= LARGEST && is_picture(&r.body);
        // Written beside it first, so a half-written picture is never drawn.
        let part = file.with_extension("part");
        let body: &[u8] = if good { &r.body } else { &[] };
        if std::fs::write(&part, body).and_then(|()| std::fs::rename(&part, &file)).is_ok() && good {
            got += 1;
        }
    }
    got
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_never_change_and_only_pictures_are_kept() {
        assert_eq!(name(""), "cbf29ce484222325");
        assert_eq!(name("a"), "af63dc4c8601ec8c");
        assert!(is_picture(b"\x89PNG\r\n") && is_picture(b" <svg xmlns") && is_picture(b"RIFF\0\0\0\0WEBPVP8 "));
        assert!(!is_picture(b"<html>") && !is_picture(b"") && !is_picture(b"RIFF"));
    }
}
