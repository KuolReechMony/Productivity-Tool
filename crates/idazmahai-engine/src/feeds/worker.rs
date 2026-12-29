//! The background sync worker: a thread with its own database connection that runs due jobs
//! every 30 s (and on request), so network calls never freeze the UI. It only lives while the
//! app is unlocked (it holds a copy of the data key) and stops when the app locks or quits. It
//! also keeps in touch with the server ([`crate::remote`]), if there is one.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use idazmahai_core::time::Clock;
use idazmahai_vault::DataKey;

use super::call::Net;
use super::call::Source;
use super::http::Http;
use super::jobs::{self, Outcome};
use crate::data::Db;
use crate::options::Options;
use crate::remote::Alert;
use crate::remote::client::{Shared, Sync, Through};

/// How often the due jobs are looked for.
const JOBS: Duration = Duration::from_secs(30);
/// How often the server is.
const TICK: Duration = Duration::from_secs(5);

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
    /// The settings changed.
    Options(Box<Options>),
    /// Stop the thread.
    Stop,
}

/// What the worker reports back.
#[derive(Debug, Clone, Default)]
pub struct Report {
    /// `(job, outcome)` for each job that ran.
    pub runs: Vec<(String, Outcome)>,
    /// True if this was a manual run (always reported, even with nothing to say).
    pub manual: bool,
    /// Alerts from the server to show.
    pub alerts: Vec<Alert>,
    /// The server changed something here.
    pub changed: bool,
    /// Why the server can't be talked to, the first time it can't.
    pub trouble: Option<String>,
}

/// A running worker.
pub struct Worker {
    tx: Sender<Cmd>,
    rx: Receiver<Report>,
    handle: Option<JoinHandle<()>>,
}

impl Worker {
    /// Starts the worker on the database at `path`. `shared` is the server to use, which the
    /// worker keeps up to date.
    pub fn start(
        path: PathBuf,
        clock: Arc<dyn Clock>,
        http: Arc<dyn Http>,
        key: DataKey,
        options: Options,
        shared: Shared,
    ) -> Self {
        let (tx, cmd_rx) = channel();
        let (report_tx, rx) = channel();
        let handle = std::thread::Builder::new()
            .name("sync".into())
            .spawn(move || {
                let Ok(db) = Db::open(&path, clock) else { return };
                let net = Net::new(Arc::new(Through::new(http.clone(), shared.clone())), key.clone());
                let mut server = Sync::new(http, key, shared);
                let mut options = options;
                let _ = jobs::seed(&db);
                let mut ran = Instant::now();
                loop {
                    let mut report = Report::default();
                    match cmd_rx.recv_timeout(TICK) {
                        Ok(Cmd::Stop) | Err(RecvTimeoutError::Disconnected) => return,
                        Ok(Cmd::Run(only)) => {
                            report.runs = jobs::run_all(&db, &net, only);
                            report.manual = true;
                        }
                        Ok(Cmd::Options(o)) => {
                            options = *o;
                            server.stale();
                        }
                        Err(RecvTimeoutError::Timeout) => {}
                    }
                    let round = server.round(&db, &options);
                    (report.alerts, report.changed, report.trouble) = (round.alerts, round.changed, round.error);
                    if ran.elapsed() >= JOBS {
                        report.runs.extend(jobs::run_due(&db, &net));
                        ran = Instant::now();
                    }
                    let quiet = report.runs.is_empty() && report.alerts.is_empty() && report.trouble.is_none();
                    if (report.manual || report.changed || !quiet) && report_tx.send(report).is_err() {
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

    /// Tells the worker the settings, which decide what the phone is shown.
    pub fn set_options(&self, options: &Options) {
        let _ = self.tx.send(Cmd::Options(Box::new(options.clone())));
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
