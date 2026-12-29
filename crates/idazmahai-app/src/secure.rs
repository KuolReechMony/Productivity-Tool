//! The clipboard and the system's Save dialog, for getting a recovery secret out of the app.
//! Nothing here logs the secret.

use std::io::Write;
use std::path::PathBuf;

/// Copies `text` to the system clipboard. Also sends it through the terminal (OSC 52), which
/// reaches the local clipboard over SSH in terminals that support it. Returns how it was copied.
pub fn copy(text: &str) -> Result<&'static str, String> {
    let osc = osc52(text);
    let terminal = std::io::stdout().write_all(osc.as_bytes()).and_then(|_| std::io::stdout().flush()).is_ok();
    match arboard::Clipboard::new().and_then(|mut c| c.set_text(text.to_string())) {
        Ok(()) => Ok("copied to the clipboard"),
        Err(_) if terminal => Ok("sent to the terminal's clipboard (if your terminal allows it)"),
        Err(e) => Err(format!("no clipboard available ({e})")),
    }
}

/// The OSC 52 "set clipboard" sequence for `text`.
pub fn osc52(text: &str) -> String {
    format!("\x1b]52;c;{}\x07", base64(text.as_bytes()))
}

/// Standard base64 with padding.
pub fn base64(b: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n =
            (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= c.len() {
                out.push(T[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Whether a desktop session is available for the Save dialog.
pub fn has_desktop() -> bool {
    if cfg!(windows) || cfg!(target_os = "macos") {
        return true;
    }
    std::env::var_os("WAYLAND_DISPLAY").is_some() || std::env::var_os("DISPLAY").is_some()
}

/// Opens the system Save dialog. `Ok(None)` = cancelled; `Err` = no dialog could be shown
/// (no desktop, e.g. over SSH): ask for a path on the command line instead.
pub fn save_dialog(suggested: &str) -> Result<Option<PathBuf>, String> {
    if !has_desktop() {
        return Err("no desktop session".into());
    }
    let mut d = rfd::FileDialog::new().set_title("Save recovery secret").set_file_name(suggested);
    if let Some(home) = directories::UserDirs::new() {
        d = d.set_directory(home.document_dir().unwrap_or(home.home_dir()));
    }
    Ok(d.save_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_rfc4648() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(osc52("hi"), "\x1b]52;c;aGk=\x07");
    }
}
