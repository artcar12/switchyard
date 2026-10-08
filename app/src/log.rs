//! A small log: every line goes to stderr and, once `open` has run, to `switchyard.log` in the
//! app's log dir (macOS `~/Library/Logs/com.artcar12.switchyard/`, Linux
//! `~/.local/share/com.artcar12.switchyard/logs/`). Enough to see from outside that the app came
//! up (windows, tray, the api round trip, a second launch).

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

/// Past this size the log is started afresh at launch.
const MAX_BYTES: u64 = 1 << 20;

static FILE: Mutex<Option<File>> = Mutex::new(None);

/// Log one line (see the module docs).
#[macro_export]
macro_rules! log {
    ($($arg:tt)*) => { $crate::log::line(&format!($($arg)*)) };
}

pub fn line(msg: &str) {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let text = format!("{ms} [{}] {msg}\n", std::process::id());
    eprint!("{text}");
    if let Ok(mut f) = FILE.lock()
        && let Some(f) = f.as_mut()
    {
        let _ = f.write_all(text.as_bytes());
    }
}

/// Start writing to `<dir>/switchyard.log`. Returns the file's path.
pub fn open(dir: &Path) -> std::io::Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let path = dir.join("switchyard.log");
    let fresh = fs::metadata(&path)
        .map(|m| m.len() > MAX_BYTES)
        .unwrap_or(false);
    let file = OpenOptions::new()
        .create(true)
        .append(!fresh)
        .write(true)
        .truncate(fresh)
        .open(&path)?;
    if let Ok(mut f) = FILE.lock() {
        *f = Some(file);
    }
    Ok(path)
}
