//! Recovery secrets shown once: what they are, saving them to a private file, and the two-factor
//! QR code. Nothing here logs a secret.

use std::io::Write;
use std::path::{Path, PathBuf};

/// What a secret is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretKind {
    /// The 24-word recovery key.
    RecoveryKey,
    /// One-time recovery codes.
    RecoveryCodes,
}

impl SecretKind {
    /// The file name to suggest when saving it.
    pub fn file_name(self) -> &'static str {
        match self {
            SecretKind::RecoveryKey => "idazmahai-recovery-key.txt",
            SecretKind::RecoveryCodes => "idazmahai-recovery-codes.txt",
        }
    }

    /// The text of the saved file.
    pub fn file_text(self, username: &str, secret: &str) -> String {
        let header = match self {
            SecretKind::RecoveryKey => {
                "Idazmahai recovery key. Keep it offline: anyone with these words can reset your password."
            }
            SecretKind::RecoveryCodes => "Idazmahai recovery codes. Each works once. Keep them offline.",
        };
        format!("{header}\nAccount: {username}\n\n{secret}")
    }
}

/// Writes a secret to `path`, readable only by the user on Unix (mode 0600). Refuses to
/// overwrite an existing file.
pub fn write_secret(path: &Path, contents: &str) -> std::io::Result<()> {
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let mut f = o.open(path)?;
    f.write_all(contents.as_bytes())?;
    f.write_all(b"\n")?;
    f.sync_all()
}

/// Expands a leading `~` in a typed path.
pub fn expand_home(p: &str) -> PathBuf {
    match (p.strip_prefix("~/").or(p.strip_prefix("~\\")), directories::UserDirs::new()) {
        (Some(rest), Some(u)) => u.home_dir().join(rest),
        _ => PathBuf::from(p),
    }
}

/// The QR code of `data` as rows of squares (`true` = dark), without a quiet zone. `None` if
/// the data doesn't fit in a QR code.
pub fn qr_squares(data: &str) -> Option<Vec<Vec<bool>>> {
    let code = qrcode::QrCode::new(data.as_bytes()).ok()?;
    let w = code.width();
    Some(code.to_colors().chunks(w).map(|r| r.iter().map(|c| *c == qrcode::Color::Dark).collect()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_files_are_private_and_never_overwritten() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("key.txt");
        write_secret(&p, "one two").unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "one two\n");
        assert!(write_secret(&p, "x").is_err());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }

    #[test]
    fn qr_code_is_square_with_finder_corners() {
        let q = qr_squares("otpauth://totp/x?secret=ABC").unwrap();
        assert!(q.len() >= 21 && q.iter().all(|r| r.len() == q.len()));
        assert!(q[0][..7].iter().all(|d| *d) && !q[0][7], "the top-left finder pattern");
    }
}
