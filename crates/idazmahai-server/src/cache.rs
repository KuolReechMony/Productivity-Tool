//! Answers of the providers, kept for a while, so that the server's own sync and every device
//! together make each request once.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use idazmahai_engine::feeds::http::{Http, Response};

/// How long an answer is good for, by its address: a little less than the time after which the
/// apps ask again. `None` for what isn't kept.
fn good_for(url: &str) -> Option<Duration> {
    let (path, query) = url.split_once('?').unwrap_or((url, ""));
    let mins = |m: u64| Some(Duration::from_secs(m * 60));
    match path {
        p if p.contains("open-meteo.com") => mins(14),
        p if p.contains("omdbapi.com") || p.contains("themoviedb.org/3/") => mins(24 * 60),
        p if p.contains("/ergast/") => mins(3 * 60),
        p if p.ends_with("/v1/teams") => mins(12 * 60),
        p if p.contains("/v1/teams/") => mins(50),
        // What is being played now, by day or by its state.
        p if p.ends_with("/v1/matches") || p.ends_with("/events") || p.ends_with("/statistics") => mins(4),
        // One match or session: the results of a race are asked for every minute.
        p if p.contains("/v1/matches/") => Some(Duration::from_secs(50)),
        // Pictures are kept as files.
        _ => None,
    }
    .filter(|_| !query.contains('#'))
}

type Slot = Arc<Mutex<Option<(Instant, Response)>>>;

/// A transport that remembers.
pub struct Cached {
    inner: Arc<dyn Http>,
    slots: Mutex<HashMap<String, Slot>>,
}

impl Cached {
    /// Remembers the answers `inner` gives.
    pub fn new(inner: Arc<dyn Http>) -> Self {
        Self { inner, slots: Mutex::default() }
    }

    fn slot(&self, url: &str) -> Slot {
        let mut slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
        if slots.len() > 500 {
            // One that is locked is being fetched.
            slots.retain(|url, s| {
                let good = |s: &Option<(Instant, Response)>| {
                    s.as_ref().is_some_and(|(at, _)| good_for(url).is_some_and(|d| at.elapsed() < d))
                };
                s.try_lock().map_or(true, |s| good(&s))
            });
        }
        slots.entry(url.to_string()).or_default().clone()
    }
}

impl Http for Cached {
    fn get(&self, url: &str, headers: &[(String, String)]) -> Result<Response, String> {
        let Some(good) = good_for(url) else { return self.inner.get(url, headers) };
        let slot = self.slot(url);
        // Whoever asks for the same meanwhile waits here for the one answer.
        let mut kept = slot.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((at, r)) = &*kept
            && at.elapsed() < good
        {
            return Ok(r.clone());
        }
        let r = self.inner.get(url, headers)?;
        if r.status == 200 {
            *kept = Some((Instant::now(), r.clone()));
        }
        Ok(r)
    }

    fn send(&self, method: &str, url: &str, headers: &[(String, String)], body: &[u8]) -> Result<Response, String> {
        self.inner.send(method, url, headers, body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use idazmahai_engine::feeds::http::Recorded;

    #[test]
    fn a_good_answer_is_asked_for_once() {
        let inner = Recorded::new().route("open-meteo.com", 200, "{}").route("omdbapi.com", 503, "{}").route(
            "badge.png",
            200,
            "x",
        );
        let cached = Arc::new(Cached::new(Arc::new(inner.clone())));
        let ask = |url: &'static str| {
            let threads: Vec<_> = (0..4)
                .map(|_| {
                    let c = cached.clone();
                    std::thread::spawn(move || c.get(url, &[]).unwrap())
                })
                .collect();
            threads.into_iter().for_each(|t| drop(t.join().unwrap()));
            std::mem::take(&mut *inner.seen.lock().unwrap()).len()
        };
        assert_eq!(ask("https://api.open-meteo.com/v1/forecast?a=1"), 1);
        assert_eq!(ask("https://api.open-meteo.com/v1/forecast?a=1"), 0);
        assert_eq!(ask("https://api.open-meteo.com/v1/forecast?a=2"), 1);
        assert_eq!(ask("https://www.omdbapi.com/?i=1"), 4, "a failure isn't kept");
        assert_eq!(ask("https://example.com/badge.png"), 4);
    }
}
