//! TMDB (`api.themoviedb.org`), for trailers. The key goes in the `api_key` query parameter.
//! `/3/find/{imdb id}?external_source=imdb_id` gives TMDB's own id, and
//! `/3/{movie|tv}/{id}/videos` the videos of it.

use idazmahai_core::feeds::FilmKind;
use serde_json::Value;
use url::Url;

use super::json::{at, bool_, str_};

/// TMDB's id for the title that was looked up, and what kind it is.
pub fn found(v: &Value) -> Option<(FilmKind, String)> {
    let first = |list: &str| str_(at(v, list)?.as_array()?.first()?, &["id"]);
    first("movie_results")
        .map(|id| (FilmKind::Movie, id))
        .or_else(|| first("tv_results").map(|id| (FilmKind::Series, id)))
}

/// The path with the videos of a title.
pub fn videos_path(kind: FilmKind, id: &str) -> String {
    let kind = match kind {
        FilmKind::Movie => "movie",
        FilmKind::Series => "tv",
    };
    format!("/3/{kind}/{}/videos", super::call::enc(id))
}

/// The trailer on YouTube: an official one before others, and a teaser only without a trailer.
pub fn trailer(v: &Value) -> Option<Url> {
    let score = |r: &Value| {
        let kind = match str_(r, &["type"])?.as_str() {
            "Trailer" => 2,
            "Teaser" => 0,
            _ => return None,
        };
        (str_(r, &["site"])? == "YouTube").then(|| kind + i32::from(bool_(r, &["official"]).unwrap_or(false)))
    };
    let rows = at(v, "results")?.as_array()?;
    // Of equals, the first.
    let best = rows.iter().rev().filter_map(|r| Some((score(r)?, r))).max_by_key(|(s, _)| *s)?.1;
    let mut url = Url::parse("https://www.youtube.com/watch").ok()?;
    url.query_pairs_mut().append_pair("v", &str_(best, &["key"])?);
    Some(url)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn finds_the_title_and_its_best_trailer() {
        let v = json!({"movie_results": [], "tv_results": [{"id": 1396}]});
        assert_eq!(found(&v), Some((FilmKind::Series, "1396".into())));
        assert_eq!(found(&json!({"movie_results": []})), None);
        assert_eq!(videos_path(FilmKind::Movie, "603"), "/3/movie/603/videos");
        let row = |key: &str, site: &str, kind: &str, official: bool| json!({"key": key, "site": site, "type": kind, "official": official});
        let v = json!({"results": [
            row("teaser", "YouTube", "Teaser", true),
            row("fan", "YouTube", "Trailer", false),
            row("vimeo", "Vimeo", "Trailer", true),
            row("best", "YouTube", "Trailer", true),
            row("second", "YouTube", "Trailer", true),
            row("clip", "YouTube", "Clip", true),
        ]});
        assert_eq!(trailer(&v).unwrap().as_str(), "https://www.youtube.com/watch?v=best");
        assert_eq!(trailer(&json!({"results": []})), None);
    }
}
