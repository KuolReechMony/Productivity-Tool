//! OMDb (`www.omdbapi.com`), the IMDb-data provider for films. The key goes in the `apikey`
//! query parameter. `?s=<title>&type=movie` searches, `?i=<imdb id>` gives the details.
//! Errors come back as HTTP 200 with `{"Response": "False", "Error": "..."}`.

use idazmahai_core::Id;
use idazmahai_core::feeds::{Film, is_imdb_id};
use idazmahai_core::integrations::SourceRef;
use idazmahai_core::time::Timestamp;
use idazmahai_core::types::NonEmptyString;
use rust_decimal::Decimal;
use serde_json::Value;

use super::json::str_;

/// One search hit: IMDb id, title, year.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    /// IMDb id.
    pub imdb_id: String,
    /// Title.
    pub title: String,
    /// Year as given (`1994`, `2019–2023`).
    pub year: String,
}

/// The provider's error message, if the reply is an error.
pub fn error(v: &Value) -> Option<String> {
    (str_(v, &["Response"]).as_deref() == Some("False"))
        .then(|| str_(v, &["Error"]).unwrap_or_else(|| "no result".into()))
}

/// Reads a search reply.
pub fn search(v: &Value) -> Vec<Hit> {
    v.get("Search")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|h| {
                    let id = str_(h, &["imdbID"])?;
                    is_imdb_id(&id).then(|| Hit {
                        imdb_id: id,
                        title: str_(h, &["Title"]).unwrap_or_default(),
                        year: str_(h, &["Year"]).unwrap_or_default(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn na(s: Option<String>) -> Option<String> {
    s.filter(|x| x != "N/A")
}

/// Reads a details reply into a [`Film`] (the fetched cache record).
pub fn film(v: &Value, integration: Id, call: Id, at: Timestamp) -> Option<Film> {
    let imdb = str_(v, &["imdbID"])?;
    let title = NonEmptyString::parse(str_(v, &["Title"])?).ok()?;
    let year = na(str_(v, &["Year"])).and_then(|y| y.chars().take(4).collect::<String>().parse().ok());
    let runtime = na(str_(v, &["Runtime"])).and_then(|r| r.split_whitespace().next()?.parse().ok());
    let genres = na(str_(v, &["Genre"]))
        .map(|g| g.split(',').filter_map(|x| NonEmptyString::parse(x.trim()).ok()).collect())
        .unwrap_or_default();
    let film = Film {
        id: Id(uuid::Uuid::now_v7()),
        source: SourceRef {
            integration_id: idazmahai_core::Ref::new(integration),
            external_id: NonEmptyString::parse(&imdb).ok()?,
            api_call_id: call,
            fetched_at: at,
        },
        imdb_id: NonEmptyString::parse(imdb).ok()?,
        title,
        year,
        runtime_mins: runtime,
        genres,
        poster: na(str_(v, &["Poster"])).and_then(|p| url::Url::parse(&p).ok()),
        imdb_rating: na(str_(v, &["imdbRating"])).and_then(|r| r.parse::<Decimal>().ok()),
    };
    film.validate().ok()?;
    Some(film)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_search_details_and_errors() {
        let s = json!({"Search": [{"Title": "The Shawshank Redemption", "Year": "1994", "imdbID": "tt0111161", "Type": "movie"}], "Response": "True"});
        assert_eq!(search(&s)[0].imdb_id, "tt0111161");
        assert_eq!(
            error(&json!({"Response": "False", "Error": "Movie not found!"})).as_deref(),
            Some("Movie not found!")
        );
        let d = json!({"Title": "The Shawshank Redemption", "Year": "1994", "Runtime": "142 min", "Genre": "Drama",
                       "Poster": "N/A", "imdbRating": "9.3", "imdbID": "tt0111161", "Response": "True"});
        let id = Id(uuid::Uuid::nil());
        let f = film(&d, id, id, Timestamp::UNIX_EPOCH).unwrap();
        assert_eq!((f.year, f.runtime_mins), (Some(1994), Some(142)));
        assert!(f.poster.is_none());
        assert_eq!(f.genres.len(), 1);
    }
}
