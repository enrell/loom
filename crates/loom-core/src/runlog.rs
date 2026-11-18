//! A plain-text log that survives crashes: one line per event, appended to
//! `logs/<name>.log` under a library folder. The desktop app's stderr goes
//! nowhere on Windows, so without this a crash leaves nothing to read.

use std::io::Write;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// Appends `line`, prefixed with the Unix time, to `dir/name.log`. Logging
/// never fails the operation it describes, so errors are ignored.
pub fn append(dir: &Path, name: &str, line: &str) {
    let _ = std::fs::create_dir_all(dir);
    let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join(format!("{name}.log"))) else {
        return;
    };
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let _ = writeln!(f, "[{now}] {line}");
}

/// An exit code as the Windows tools print it (`0xC0000005` for a crash).
pub fn code(c: Option<i32>) -> String {
    match c {
        Some(c) => format!("0x{:08X}", c as u32),
        None => "none".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_appended_and_codes_are_hex() {
        let dir = tempfile::tempdir().unwrap();
        append(&dir.path().join("logs"), "runs", "first");
        append(&dir.path().join("logs"), "runs", "second");
        let text = std::fs::read_to_string(dir.path().join("logs").join("runs.log")).unwrap();
        assert_eq!(text.lines().count(), 2);
        assert!(text.lines().all(|l| l.starts_with('[') && l.contains("] ")));
        assert_eq!(code(Some(-1_073_741_819)), "0xC0000005");
        assert_eq!(code(Some(0)), "0x00000000");
        assert_eq!(code(None), "none");
    }
}
