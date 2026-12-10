//! A short record of what agents did through the MCP server: which tool, when, and how it ended. Written to
//! `agent-activity.jsonl` (owner-only) so the app window sees calls made by both the HTTP server and a
//! `--mcp-stdio` subprocess. It never holds argument values or tool output, only the argument *names*
//! and a short outcome note, so it cannot leak what an agent looked at.

use crate::mcp_server::write_private_file;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Entries kept after trimming, and the file size that triggers a trim.
const KEEP: usize = 300;
const TRIM_AT_BYTES: u64 = 256 * 1024;
const NOTE_MAX: usize = 160;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Ok,
    Error,
    /// Refused by the person's own controls (read-only mode or a switched-off tool).
    Blocked,
    /// The controls file was changed by something other than the app, and the app put its own settings back.
    Altered,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Entry {
    /// Milliseconds since the Unix epoch.
    pub time_ms: u64,
    pub tool: String,
    pub write: bool,
    pub outcome: Outcome,
    /// Argument names that were passed (never their values).
    pub arg_names: Vec<String>,
    /// Why it failed or was refused, shortened. Empty on success.
    pub note: String,
}

/// A note that is safe to keep: one line, no control characters, bounded.
pub fn short_note(text: &str) -> String {
    let one: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let one = one.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() > NOTE_MAX {
        format!("{}\u{2026}", one.chars().take(NOTE_MAX - 1).collect::<String>())
    } else {
        one
    }
}

/// The argument names of a call (sorted), without any values.
pub fn arg_names(args: &serde_json::Value) -> Vec<String> {
    let mut v: Vec<String> = args.as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
    v.sort();
    v.truncate(12);
    v
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

#[derive(Clone)]
pub struct ActivityLog {
    path: Option<PathBuf>,
}

impl ActivityLog {
    pub fn new(path: Option<PathBuf>) -> Self {
        Self { path }
    }

    /// Appends one entry. Failures are ignored: a record that cannot be written must never break a tool call.
    pub fn record(&self, entry: &Entry) {
        let Some(path) = &self.path else { return };
        let Ok(line) = serde_json::to_string(entry) else { return };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if std::fs::metadata(path).map(|m| m.len() > TRIM_AT_BYTES).unwrap_or(false) {
            let kept = self.recent(KEEP);
            let body: String = kept.iter().rev().filter_map(|e| serde_json::to_string(e).ok()).map(|l| l + "\n").collect();
            let _ = write_private_file(path, &body);
        }
        use std::io::Write;
        let mut opts = std::fs::OpenOptions::new();
        opts.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        if let Ok(mut f) = opts.open(path) {
            let _ = writeln!(f, "{line}");
        }
    }

    /// The newest `limit` entries, newest first. Unreadable lines are skipped.
    pub fn recent(&self, limit: usize) -> Vec<Entry> {
        let Some(path) = &self.path else { return Vec::new() };
        let Ok(text) = std::fs::read_to_string(path) else { return Vec::new() };
        text.lines().rev().filter_map(|l| serde_json::from_str::<Entry>(l).ok()).take(limit).collect()
    }

    /// Removes the record (the person asked to clear it).
    pub fn clear(&self) -> Result<(), String> {
        match &self.path {
            Some(p) => match std::fs::remove_file(p) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(e.to_string()),
            },
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn entry(tool: &str, outcome: Outcome) -> Entry {
        Entry { time_ms: now_ms(), tool: tool.into(), write: false, outcome, arg_names: vec![], note: String::new() }
    }

    #[test]
    fn notes_are_one_short_line() {
        assert_eq!(short_note("a\nb\tc  d"), "a b c d");
        let long = short_note(&"x".repeat(500));
        assert_eq!(long.chars().count(), NOTE_MAX);
        assert!(long.ends_with('\u{2026}'));
    }

    #[test]
    fn only_argument_names_are_kept_never_values() {
        let names = arg_names(&json!({"target": "secret-device", "limit": 5}));
        assert_eq!(names, vec!["limit", "target"]);
        assert!(!names.iter().any(|n| n.contains("secret")));
        assert!(arg_names(&json!(null)).is_empty());
    }

    #[test]
    fn records_come_back_newest_first_and_survive_garbage_lines() {
        let dir = std::env::temp_dir().join(format!("tsm-activity-{}-{}", std::process::id(), line!()));
        let _ = std::fs::remove_dir_all(&dir);
        let log = ActivityLog::new(Some(dir.join("agent-activity.jsonl")));
        assert!(log.recent(10).is_empty());
        log.record(&entry("get_status", Outcome::Ok));
        std::fs::OpenOptions::new().append(true).open(dir.join("agent-activity.jsonl")).unwrap().write_all_garbage();
        log.record(&entry("set_prefs", Outcome::Blocked));
        let got = log.recent(10);
        assert_eq!(got.iter().map(|e| e.tool.as_str()).collect::<Vec<_>>(), vec!["set_prefs", "get_status"]);
        assert_eq!(got[0].outcome, Outcome::Blocked);
        assert_eq!(log.recent(1).len(), 1);
        log.clear().unwrap();
        assert!(log.recent(10).is_empty());
        log.clear().unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_file_is_trimmed_when_it_grows() {
        let dir = std::env::temp_dir().join(format!("tsm-activity-{}-{}", std::process::id(), line!()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("agent-activity.jsonl");
        let log = ActivityLog::new(Some(path.clone()));
        let mut big = entry("ping", Outcome::Error);
        big.note = "n".repeat(NOTE_MAX);
        for _ in 0..1800 {
            log.record(&big);
        }
        assert!(std::fs::metadata(&path).unwrap().len() < TRIM_AT_BYTES + 4096, "trimmed near the limit");
        assert!(log.recent(1000).len() <= 1800);
        assert!(!log.recent(1).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn with_no_path_everything_is_a_quiet_no_op() {
        let log = ActivityLog::new(None);
        log.record(&entry("x", Outcome::Ok));
        assert!(log.recent(5).is_empty());
        assert!(log.clear().is_ok());
    }

    trait GarbageExt {
        fn write_all_garbage(self);
    }
    impl GarbageExt for std::fs::File {
        fn write_all_garbage(mut self) {
            use std::io::Write;
            let _ = writeln!(self, "this is not json");
        }
    }
}
