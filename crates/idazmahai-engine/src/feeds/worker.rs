//! The background sync worker: a thread with its own database connection that runs due jobs
//! every 30 s (and on request), so network calls never freeze the UI. It only lives while the
//! app is unlocked (it holds a copy of the data key) and stops when the app locks or quits.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::Duration;

use idazmahai_core::time::Clock;
use idazmahai_vault::DataKey;

use super::call::Net;
use super::call::Source;
use super::http::Http;
use super::jobs::{self, Outcome};
use crate::data::Db;

/// One title search that can be sent to another thread. It opens its own database connection,
/// like the worker, and holds a copy of the data key only until it is done.
pub struct FilmSearch {
    path: PathBuf,
    clock: Arc<dyn Clock>,
    http: Arc<dyn Http>,
    key: DataKey,
}

impl FilmSearch {
    /// A search with the key and transport of `net`.
    pub fn new(db: &Db, clock: Arc<dyn Clock>, net: &Net) -> Self {
        Self { path: db.path().to_path_buf(), clock, http: net.http.clone(), key: net.key.clone() }
    }

    /// Asks the provider and waits for its answer.
    pub fn run(self, title: &str) -> Result<Vec<super::omdb::Hit>, String> {
        let db = Db::open(&self.path, self.clock).map_err(|e| format!("{e:#}"))?;
        jobs::search_films(&db, &Net::new(self.http, self.key), title.trim())
    }
}

/// Requests to the worker.
pub enum Cmd {
    /// Run the jobs of one feed (`Some`) or of all (`None`) now, whatever the schedule.
    Run(Option<Source>),
    /// Stop the thread.
    Stop,
}

/// What the worker reports back.
#[derive(Debug, Clone)]
pub struct Report {
    /// `(job, outcome)` for each job that ran.
    pub runs: Vec<(String, Outcome)>,
    /// True if this was a manual run (always reported, even with nothing to say).
    pub manual: bool,
}

/// A running worker.
pub struct Worker {
    tx: Sender<Cmd>,
    rx: Receiver<Report>,
    handle: Option<JoinHandle<()>>,
}

impl Worker {
    /// Starts the worker on the database at `path`.
    pub fn start(path: PathBuf, clock: Arc<dyn Clock>, http: Arc<dyn Http>, key: DataKey) -> Self {
        let (tx, cmd_rx) = channel();
        let (report_tx, rx) = channel();
        let handle = std::thread::Builder::new()
            .name("sync".into())
            .spawn(move || {
                let Ok(db) = Db::open(&path, clock) else { return };
                let net = Net::new(http, key);
                let _ = jobs::seed(&db);
                loop {
                    let manual = match cmd_rx.recv_timeout(Duration::from_secs(30)) {
                        Ok(Cmd::Stop) | Err(RecvTimeoutError::Disconnected) => return,
                        Ok(Cmd::Run(only)) => Some(only),
                        Err(RecvTimeoutError::Timeout) => None,
                    };
                    let runs = match manual {
                        Some(only) => jobs::run_all(&db, &net, only),
                        None => jobs::run_due(&db, &net),
                    };
                    let manual = manual.is_some();
                    if (manual || !runs.is_empty()) && report_tx.send(Report { runs, manual }).is_err() {
                        return;
                    }
                }
            })
            .ok();
        Self { tx, rx, handle }
    }

    /// Asks for a run of one feed's jobs (`Some`) or every feed's (`None`) now.
    pub fn run(&self, only: Option<Source>) {
        let _ = self.tx.send(Cmd::Run(only));
    }

    /// Reports received since the last call.
    pub fn poll(&self) -> Vec<Report> {
        self.rx.try_iter().collect()
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.tx.send(Cmd::Stop);
        // Don't wait for a slow network call: the thread exits on its own after it.
        drop(self.handle.take());
    }
}
