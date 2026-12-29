//! What the server knows and does. Everything here waits for the database, so requests call it
//! on a thread where waiting is fine.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use idazmahai_core::Id;
use idazmahai_core::time::{Clock, Timestamp, Tz};
use idazmahai_engine::data::Db;
use idazmahai_engine::feeds::call::{Net, Source, integration, pass_on};
use idazmahai_engine::feeds::http::{Http, Response};
use idazmahai_engine::feeds::{jobs, omdb};
use idazmahai_engine::modules::integrations::{revoke_key, save_key};
use idazmahai_engine::options::Options;
use idazmahai_engine::remote::{Alert, Command, FilmChange, News, Snapshot, alerts, apply, phone, take};
use idazmahai_engine::screen::Ctx;
use idazmahai_store::integrations::default_credential;
use idazmahai_vault::{DataKey, KdfParams};
use secrecy::{ExposeSecret, SecretString};
use tokio::sync::watch;

use crate::cache::Cached;
use crate::push::Push;
use crate::saved::{self, Device, Saved, digest};

/// How often to look for something to tell.
const LOOK: Duration = Duration::from_secs(20);
/// How often the due jobs are looked for.
const JOBS: Duration = Duration::from_secs(30);
/// How often what the phone shows is put together again when nothing happened, for what changes
/// with time.
const REFRESH: Duration = Duration::from_secs(300);
/// How many wrong passwords there may be before each one costs time.
const TRIES: u32 = 5;

/// The time now, in the time zone of the desktop.
pub struct HomeClock {
    base: Arc<dyn Clock>,
    tz: RwLock<Option<Tz>>,
}

impl HomeClock {
    /// `base`, until the desktop says which time zone it is in.
    pub fn new(base: Arc<dyn Clock>) -> Self {
        Self { base, tz: RwLock::new(None) }
    }
    fn set(&self, name: &str) {
        if let Ok(tz) = Tz::get(name) {
            *self.tz.write().unwrap_or_else(PoisonError::into_inner) = Some(tz);
        }
    }
}

impl Clock for HomeClock {
    fn now(&self) -> Timestamp {
        self.base.now()
    }
    fn tz(&self) -> Tz {
        self.tz.read().unwrap_or_else(PoisonError::into_inner).clone().unwrap_or_else(|| self.base.tz())
    }
    fn new_id(&self) -> Id {
        self.base.new_id()
    }
}

/// What the phone shows, ready to send.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct State {
    /// Changes when the rest does.
    pub mark: String,
    /// The JSON.
    pub body: Vec<u8>,
}

#[derive(Default)]
struct Lockout {
    wrong: u32,
    until: Option<Instant>,
}

/// Why a login failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// No password is set yet.
    NotSetUp,
    /// The password is wrong.
    Wrong,
    /// Too many wrong ones: wait this many seconds.
    Wait(u64),
    /// The login couldn't be kept.
    Broken,
}

/// The server.
pub struct App {
    dir: PathBuf,
    clock: Arc<HomeClock>,
    net: Net,
    saved: Mutex<Saved>,
    db: Mutex<Db>,
    lockout: Mutex<Lockout>,
    push: Option<Push>,
    /// Feeds with something new to fetch.
    fetch: Sender<Source>,
    /// What the phone shows.
    pub state: watch::Sender<Arc<State>>,
    /// The number of the last alert.
    pub alerted: watch::Sender<i64>,
    /// Shows an alert on this computer.
    show: Option<fn(&Alert)>,
}

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl App {
    /// Opens the server's folder `dir`. The receiver is for [`App::sync_forever`].
    pub fn open(
        dir: &Path,
        clock: Arc<dyn Clock>,
        http: Arc<dyn Http>,
        show: Option<fn(&Alert)>,
    ) -> Result<(Arc<Self>, Receiver<Source>)> {
        std::fs::create_dir_all(dir).with_context(|| format!("can't make {}", dir.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        }
        let key: DataKey = saved::data_key(dir)?;
        let clock = Arc::new(HomeClock::new(clock));
        let db = Db::open(&dir.join("feeds.db"), clock.clone())?;
        jobs::seed(&db).map_err(|e| anyhow!(e))?;
        let saved = Saved::read(dir)?;
        if let Some(s) = &saved.snapshot {
            clock.set(&s.tz);
        }
        let push = Push::read(dir, http.clone())?;
        let (fetch, rx) = channel();
        let app = Arc::new(Self {
            dir: dir.to_path_buf(),
            clock,
            net: Net::new(Arc::new(Cached::new(http)), key),
            alerted: watch::Sender::new(saved.last_alert),
            saved: Mutex::new(saved),
            db: Mutex::new(db),
            lockout: Mutex::default(),
            push,
            fetch,
            state: watch::Sender::default(),
            show,
        });
        app.rebuild()?;
        Ok((app, rx))
    }

    /// The server's folder.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Whether alerts go through Firebase.
    pub fn pushes(&self) -> bool {
        self.push.is_some()
    }

    fn cx<T>(&self, db: &Db, f: impl FnOnce(&Ctx<'_>) -> T) -> T {
        let options = Options::default();
        f(&Ctx { db, clock: db.clock(), net: Some(&self.net), options: &options, worker: None })
    }

    fn keep<T>(&self, f: impl FnOnce(&mut Saved) -> T) -> Result<T> {
        let mut s = locked(&self.saved);
        let out = f(&mut s);
        s.write(&self.dir)?;
        Ok(out)
    }

    /// Puts together what the phone shows, and says so if it changed.
    pub fn rebuild(&self) -> Result<()> {
        let Some(snapshot) = locked(&self.saved).snapshot.clone() else { return Ok(()) };
        let db = locked(&self.db);
        let all = self.cx(&db, |cx| phone::phone(cx, &snapshot))?;
        drop(db);
        let body = serde_json::to_vec(&all)?;
        let hash = ring::digest::digest(&ring::digest::SHA256, &body);
        let mark = saved::hex(&hash.as_ref()[..16]);
        self.state.send_if_modified(|s| {
            let new = s.mark != mark;
            if new {
                *s = Arc::new(State { mark, body });
            }
            new
        });
        Ok(())
    }

    // ───────────────────────────── devices ─────────────────────────────

    /// Checks the password and gives the device a token of its own.
    pub fn login(&self, password: &SecretString, name: &str, kind: &str) -> Result<String, Refused> {
        // One at a time: checking a password takes much memory on purpose.
        let mut lockout = locked(&self.lockout);
        if let Some(left) = lockout.until.and_then(|t| t.checked_duration_since(Instant::now())) {
            return Err(Refused::Wait(left.as_secs() + 1));
        }
        let hash = saved::password(&self.dir).ok_or(Refused::NotSetUp)?;
        if !idazmahai_vault::password_matches(&hash, password) {
            lockout.wrong += 1;
            if lockout.wrong >= TRIES {
                let secs = 30 << (lockout.wrong - TRIES).min(7);
                lockout.until = Some(Instant::now() + Duration::from_secs(secs));
            }
            return Err(Refused::Wrong);
        }
        *lockout = Lockout::default();
        drop(lockout);
        let token = saved::hex(&*idazmahai_vault::random_bytes());
        let device = Device {
            id: self.clock.new_id(),
            name: name.chars().take(80).collect(),
            kind: kind.chars().take(20).collect(),
            token: digest(&token),
            password: digest(&hash),
            push: None,
            since: self.clock.now().as_second(),
        };
        self.keep(|s| {
            // Those with an older password can't come back.
            s.devices.retain(|d| d.password == device.password);
            s.devices.push(device);
        })
        .map_err(|_| Refused::Broken)?;
        Ok(token)
    }

    /// Sets the password, which logs every device out.
    pub fn set_password(dir: &Path, kdf: KdfParams, password: &SecretString) -> Result<()> {
        if password.expose_secret().chars().count() < 12 {
            return Err(anyhow!("the password needs at least 12 characters: the server can be reached from anywhere"));
        }
        saved::set_password(dir, &idazmahai_vault::hash_password(kdf, password))
    }

    /// The device a token belongs to.
    pub fn device(&self, token: &str) -> Option<Id> {
        let (token, password) = (digest(token), saved::password_mark(&self.dir)?);
        locked(&self.saved).devices.iter().find(|d| d.token == token && d.password == password).map(|d| d.id)
    }

    /// Forgets a device.
    pub fn logout(&self, device: Id) -> Result<()> {
        self.keep(|s| s.devices.retain(|d| d.id != device))
    }

    /// Where Firebase reaches a phone.
    pub fn set_push(&self, device: Id, token: &str) -> Result<()> {
        self.keep(|s| {
            for d in &mut s.devices {
                if d.id == device {
                    d.push = Some(token.into());
                } else if d.push.as_deref() == Some(token) {
                    d.push = None;
                }
            }
        })
    }

    // ───────────────────────────── the desktop ─────────────────────────────

    /// Takes in what the desktop has. Changes from the phone that it doesn't have yet are made
    /// again on top.
    pub fn snapshot(&self, s: Snapshot) -> Result<()> {
        self.clock.set(&s.tz);
        let db = locked(&self.db);
        let news = take(&db, &s).map_err(|e| anyhow!(e))?;
        let left = self.keep(|saved| {
            saved.commands.retain(|c| c.seq > s.applied_through);
            saved.snapshot = Some(s);
            saved.commands.clone()
        })?;
        for c in left {
            let _ = apply(&db, &c.change);
        }
        drop(db);
        for source in news {
            let _ = self.fetch.send(source);
        }
        self.rebuild()
    }

    /// Takes the providers' keys, by [`Source::slug`]. A provider that isn't there has none.
    pub fn keys(&self, keys: &std::collections::BTreeMap<String, SecretString>) -> Result<()> {
        let db = locked(&self.db);
        let mut new = vec![];
        for source in Source::ALL.into_iter().filter(|s| *s != Source::Weather) {
            let Some(i) = integration(&db, source).map_err(|e| anyhow!(e))? else { continue };
            let now = self.clock.now();
            let kept = db.read(async |c| default_credential(c, i.meta.id, now).await)?;
            let kept = kept.and_then(|c| idazmahai_vault::reveal(&self.net.key, &c).ok());
            let same = |k: &SecretString| kept.is_some_and(|o| o.expose_secret() == k.expose_secret());
            let done = self.cx(&db, |cx| match keys.get(source.slug()) {
                Some(k) if i.enabled && same(k) => Ok(()),
                Some(k) => save_key(cx, i.meta.id, k).map(|()| new.push(source)),
                None if i.enabled => revoke_key(cx, i.meta.id),
                None => Ok(()),
            });
            done.map_err(|e| anyhow!("{}: {e}", source.name()))?;
        }
        drop(db);
        for source in new {
            let _ = self.fetch.send(source);
        }
        Ok(())
    }

    /// What there is for a desktop that has everything up to `commands` and `alerts`.
    pub fn news(&self, commands: i64, alerts: i64) -> News {
        let s = locked(&self.saved);
        News {
            commands: s.commands.iter().filter(|c| c.seq > commands).cloned().collect(),
            alerts: s.alerts_after(alerts),
            last_alert: s.last_alert,
        }
    }

    /// Asks a provider for the desktop, or answers from what was asked before.
    pub fn provider(&self, slug: &str, path: &str, query: Vec<(String, String)>) -> Result<Response, String> {
        let source = Source::ALL.into_iter().find(|s| s.slug() == slug).ok_or("no such provider")?;
        // A connection of its own: the answer may take a while.
        let db = self.own_db().map_err(|e| e.to_string())?;
        pass_on(&db, &self.net, source, path, query)
    }

    fn own_db(&self) -> Result<Db> {
        Db::open(&self.dir.join("feeds.db"), self.clock.clone())
    }

    // ───────────────────────────── the phone ─────────────────────────────

    /// Makes a change from the phone, and keeps it for the desktop.
    pub fn change(&self, change: FilmChange) -> Result<(), String> {
        let db = locked(&self.db);
        apply(&db, &change)?;
        let add = matches!(change, FilmChange::Add { .. });
        let kept = self.keep(|s| {
            s.last_command += 1;
            s.commands.push(Command { seq: s.last_command, change });
        });
        drop(db);
        kept.map_err(|e| e.to_string())?;
        if add {
            let _ = self.fetch.send(Source::Films);
            let _ = self.fetch.send(Source::Trailers);
        }
        self.rebuild().map_err(|e| e.to_string())
    }

    /// Looks films up by title.
    pub fn search(&self, title: &str) -> Result<Vec<omdb::Hit>, String> {
        let db = self.own_db().map_err(|e| e.to_string())?;
        jobs::search_films(&db, &self.net, title.trim())
    }

    /// A picture the feeds fetched. Names are what [`phone::Phone`] has: 16 hex digits.
    pub fn image(&self, name: &str) -> Option<Vec<u8>> {
        let good = name.len() == 16 && name.bytes().all(|b| b.is_ascii_hexdigit());
        good.then(|| std::fs::read(self.dir.join("images").join(name)).ok()).flatten().filter(|b| !b.is_empty())
    }

    // ───────────────────────────── in the background ─────────────────────────────

    /// Tells what there is to tell now and wasn't told yet. Returns the new alerts.
    pub fn look(&self) -> Result<Vec<Alert>> {
        let Some(snapshot) = locked(&self.saved).snapshot.clone() else { return Ok(vec![]) };
        let db = locked(&self.db);
        let told = self.cx(&db, |cx| alerts::now(cx, &snapshot))?;
        drop(db);
        let now = self.clock.now().as_second();
        let old = |s: &Saved| told.iter().all(|t| s.told.contains_key(&t.key));
        if old(&locked(&self.saved)) {
            return Ok(vec![]);
        }
        let new: Vec<Alert> =
            self.keep(|s| told.into_iter().filter_map(|t| s.tell(&t.key, now, t.kind, t.title, t.body)).collect())?;
        if let Some(last) = new.last() {
            self.alerted.send_replace(last.id);
            for a in &new {
                if let Some(show) = self.show {
                    show(a);
                }
            }
            self.wake(last.id);
        }
        Ok(new)
    }

    /// Wakes the phones for alert `id`.
    fn wake(&self, id: i64) {
        let Some(push) = &self.push else { return };
        let mark = saved::password_mark(&self.dir);
        let devices = locked(&self.saved).devices.clone();
        for d in devices.iter().filter(|d| Some(&d.password) == mark.as_ref()) {
            let Some(token) = &d.push else { continue };
            match push.wake(token, id) {
                Ok(true) => {}
                Ok(false) => {
                    let _ = self.keep(|s| s.devices.iter_mut().filter(|x| x.id == d.id).for_each(|x| x.push = None));
                }
                Err(e) => eprintln!("alert {id} didn't reach {}: {e:#}", d.name),
            }
        }
    }

    /// Looks for something to tell, for as long as the server runs.
    pub fn alerts_forever(&self) {
        loop {
            if let Err(e) = self.look() {
                eprintln!("alerts: {e:#}");
            }
            std::thread::sleep(LOOK);
        }
    }

    /// Keeps the feeds up to date, for as long as the server runs. `fetch` is what
    /// [`App::open`] gave.
    pub fn sync_forever(&self, fetch: &Receiver<Source>) -> Result<()> {
        let db = self.own_db()?;
        let (mut looked, mut built) = (None::<Instant>, Instant::now());
        loop {
            let mut runs = vec![];
            match fetch.recv_timeout(Duration::from_secs(5)) {
                Ok(source) => runs = jobs::run_all(&db, &self.net, Some(source)),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            }
            if looked.is_none_or(|t| t.elapsed() >= JOBS) {
                runs.extend(jobs::run_due(&db, &self.net));
                looked = Some(Instant::now());
            }
            for (job, outcome) in &runs {
                if let Err(e) = outcome {
                    eprintln!("{job}: {e}");
                }
            }
            if !runs.is_empty() || built.elapsed() >= REFRESH {
                if let Err(e) = self.rebuild() {
                    eprintln!("the phone's page: {e:#}");
                }
                built = Instant::now();
            }
        }
    }
}
