//! Minimal logging to stderr, which the LaunchAgent sends to
//! `~/Library/Logs/Mirrorfox.log`.

use std::path::PathBuf;

/// Local wall-clock time as `(hour, minute, second)`.
fn local_hms() -> (i32, i32, i32) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0) as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&now, &mut tm) };
    (tm.tm_hour, tm.tm_min, tm.tm_sec)
}

/// "HH:MM", for the menu.
pub fn hhmm() -> String {
    let (h, m, _) = local_hms();
    format!("{h:02}:{m:02}")
}

pub fn line(msg: &str) {
    let (h, m, s) = local_hms();
    eprintln!("[{h:02}:{m:02}:{s:02}] {msg}");
}

pub fn path() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    home.join("Library/Logs/Mirrorfox.log")
}

/// Keeps the log from growing forever: empties it when it passes 1 MB.
/// (launchd opens it in append mode, so truncating in place is safe.)
pub fn trim() {
    let p = path();
    if std::fs::metadata(&p).map(|m| m.len() > 1_000_000).unwrap_or(false) {
        if let Ok(f) = std::fs::OpenOptions::new().write(true).open(&p) {
            let _ = f.set_len(0);
        }
    }
}

macro_rules! log {
    ($($arg:tt)*) => { $crate::log::line(&format!($($arg)*)) };
}
pub(crate) use log;
