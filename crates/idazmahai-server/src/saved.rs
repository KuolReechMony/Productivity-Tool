//! What the server keeps besides the feeds' database: a few files in its folder. `state.json` has
//! the devices, the last snapshot, the phone's changes and the alerts; `password` the hash of the
//! password; `key` the key that encrypts the providers' keys.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result};
use idazmahai_core::Id;
use idazmahai_engine::remote::{Alert, Command, Snapshot};
use idazmahai_vault::DataKey;
use serde::{Deserialize, Serialize};

/// How many alerts are kept for devices that were away.
const ALERTS: usize = 200;
/// How long the keys of alerts are remembered, in seconds.
const REMEMBER: i64 = 30 * 86_400;

/// A device that logged in.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Device {
    /// Its id.
    pub id: Id,
    /// Its name, as it gave it.
    pub name: String,
    /// `desktop` or `phone`.
    pub kind: String,
    /// The hash of its token.
    pub token: String,
    /// The mark of the password it logged in with ([`password_mark`]): another password logs
    /// every device out.
    pub password: String,
    /// Its Firebase installation id, by which it is woken.
    #[serde(default)]
    pub push: Option<String>,
    /// When it logged in, in seconds since 1970.
    pub since: i64,
}

/// Everything in `state.json`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    /// The devices.
    pub devices: Vec<Device>,
    /// What the desktop sent last.
    pub snapshot: Option<Snapshot>,
    /// Changes from the phone that aren't in a snapshot yet.
    pub commands: Vec<Command>,
    /// The number of the last change.
    pub last_command: i64,
    /// The last alerts.
    pub alerts: Vec<Alert>,
    /// The number of the last alert.
    pub last_alert: i64,
    /// What was told, and when.
    pub told: BTreeMap<String, i64>,
}

impl Saved {
    /// Reads the state in `dir`; a new one if there is none.
    pub fn read(dir: &Path) -> Result<Self> {
        match std::fs::read(dir.join("state.json")) {
            Ok(b) => serde_json::from_slice(&b).context("state.json can't be read"),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e).context("state.json can't be read"),
        }
    }

    /// Writes the state to `dir`.
    pub fn write(&self, dir: &Path) -> Result<()> {
        write_private(&dir.join("state.json"), &serde_json::to_vec(self)?)
    }

    /// Adds an alert and returns it, unless its `key` was told before.
    pub fn tell(&mut self, key: &str, now: i64, kind: String, title: String, body: String) -> Option<Alert> {
        if self.told.contains_key(key) {
            return None;
        }
        self.told.retain(|_, at| now - *at < REMEMBER);
        self.told.insert(key.into(), now);
        self.last_alert += 1;
        let a = Alert { id: self.last_alert, at: now, kind, title, body };
        self.alerts.push(a.clone());
        let extra = self.alerts.len().saturating_sub(ALERTS);
        self.alerts.drain(..extra);
        Some(a)
    }

    /// The alerts after number `after`.
    pub fn alerts_after(&self, after: i64) -> Vec<Alert> {
        self.alerts.iter().filter(|a| a.id > after).cloned().collect()
    }
}

/// Writes a file that only this user may read, and never half of it.
pub fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    let part = path.with_extension("part");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut f = options.open(&part).with_context(|| format!("can't write {}", part.display()))?;
    f.write_all(bytes)?;
    f.sync_all()?;
    std::fs::rename(&part, path).with_context(|| format!("can't write {}", path.display()))
}

/// The key that encrypts the providers' keys, made at the first start.
pub fn data_key(dir: &Path) -> Result<DataKey> {
    let path = dir.join("key");
    if !path.exists() {
        write_private(&path, &*idazmahai_vault::random_bytes())?;
    }
    let bytes = std::fs::read(&path).context("the file key can't be read")?;
    let bytes: [u8; 32] = bytes.try_into().ok().context("the file key is damaged")?;
    Ok(DataKey::from_bytes(bytes.into()))
}

/// The hash of the password, if one is set.
pub fn password(dir: &Path) -> Option<String> {
    std::fs::read_to_string(dir.join("password")).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// Keeps the hash of a new password, which logs every device out.
pub fn set_password(dir: &Path, hash: &str) -> Result<()> {
    write_private(&dir.join("password"), hash.as_bytes())
}

/// Tells one password from another without saying anything about it. `None` without a password.
pub fn password_mark(dir: &Path) -> Option<String> {
    password(dir).map(|p| digest(&p))
}

/// SHA-256 in hex. Good enough to keep tokens by, which are as long as the hash.
pub fn digest(s: &str) -> String {
    hex(ring::digest::digest(&ring::digest::SHA256, s.as_bytes()).as_ref())
}

/// Bytes as hex.
pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_alert_is_told_once() {
        let mut s = Saved::default();
        let mut tell = |k: &str| s.tell(k, 100, "x".into(), k.into(), String::new()).map(|a| a.id);
        assert_eq!((tell("a"), tell("a"), tell("b")), (Some(1), None, Some(2)));
        assert_eq!(s.alerts_after(1).len(), 1);
        for i in 0..300 {
            s.tell(&format!("n{i}"), 100, String::new(), String::new(), String::new());
        }
        assert_eq!((s.alerts.len(), s.last_alert), (ALERTS, 302));
        s.tell("later", 100 + REMEMBER, String::new(), String::new(), String::new());
        assert_eq!(s.told.len(), 1, "old keys are forgotten");
    }

    #[test]
    fn files_are_private_and_keys_stay_the_same() {
        let dir = tempfile::tempdir().unwrap();
        let key = data_key(dir.path()).unwrap();
        let sealed = idazmahai_vault::encrypt(&key, b"x");
        assert!(idazmahai_vault::decrypt(&data_key(dir.path()).unwrap(), &sealed).is_ok());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.path().join("key")).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        assert_eq!(password_mark(dir.path()), None);
        set_password(dir.path(), "a").unwrap();
        let a = password_mark(dir.path());
        set_password(dir.path(), "b").unwrap();
        assert!(a.is_some() && a != password_mark(dir.path()));
    }
}
