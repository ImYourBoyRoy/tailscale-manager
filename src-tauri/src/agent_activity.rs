//! A short record of what agents did through the MCP server: which tool, when, and how it ended. Written to
//! `agent-activity.jsonl` (owner-only) so the app window sees calls made by both the HTTP server and a
//! `--mcp-stdio` subprocess. It never holds argument values or tool output, only the argument *names*
//! and a note from a fixed list, so it cannot leak what an agent looked at.

use crate::mcp_server::write_private_file;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Entries kept after trimming, and the file size that triggers a trim.
const KEEP: usize = 300;
const TRIM_AT_BYTES: u64 = 256 * 1024;
const NOTE_MAX: usize = 160;
/// How long to wait for another process that is writing the record. A tool call must not hang on it.
const LOCK_TRIES: u32 = 250;
const LOCK_PAUSE: Duration = Duration::from_millis(2);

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

/// Why a call failed, from a fixed list. The error itself often repeats what was asked for (a device name, an
/// address), so it goes to the agent only.
pub fn failure_note(error: &str) -> &'static str {
    let e = error.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| e.contains(w));
    if has(&["unknown tool"]) {
        "There is no such tool."
    } else if has(&["timed out", "did not finish in time", "in time."]) {
        "It took too long."
    } else if has(&["prompt was dismissed"]) {
        "The administrator prompt was dismissed."
    } else if has(&["admin access", "admin credential", "keychain"]) {
        "Admin access is off, or its credential did not work."
    } else if has(&["(http ", "tailscale api"]) {
        "The Tailscale API refused the request or could not be reached."
    } else if has(&["access denied", "permission denied", "may not change", "operator"]) {
        "This user may not change Tailscale."
    } else if has(&["is tailscale installed", "not connected", "not running", "not logged in", "failed to connect to local"]) {
        "Tailscale is not running or not connected."
    } else if has(&["no device", "no account matches", "no such host", "looking up ip", "peer not found", "no longer exists", "does not exist"]) {
        "What it asked for was not found."
    } else if has(&["already shared", "already carries", "shared publicly", "share is public", "refused:", "cannot be changed through", "cannot be sent", "can be sent"]) {
        "Refused by a safety rule."
    } else if has(&["invalid", "missing required", "must be", "must start", "use only", "nothing to change", "at most", "not a cidr", "host bits", "full path", "cannot start with"]) {
        "The arguments were not accepted."
    } else {
        "It failed. The agent was told why."
    }
}

/// The argument names of a call (sorted), without any values. Only names the tool really has (`known`) are kept: the
/// caller writes the others, so they could hold anything.
pub fn arg_names(args: &serde_json::Value, known: &[String]) -> Vec<String> {
    let mut v: Vec<String> = args.as_object().map(|o| o.keys().map(|k| if known.contains(k) { k.clone() } else { "(other)".to_string() }).collect()).unwrap_or_default();
    v.sort();
    v.dedup();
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

    /// Keeps other writers (threads and processes) out until dropped. `None` when that did not work in time.
    fn lock(path: &Path) -> Option<std::fs::File> {
        let mut opts = std::fs::OpenOptions::new();
        // Not `append`: Windows refuses to lock a file that was opened only for appending.
        opts.create(true).truncate(false).read(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let file = opts.open(path.with_extension("lock")).ok()?;
        for _ in 0..LOCK_TRIES {
            match file.try_lock() {
                Ok(()) => return Some(file),
                Err(std::fs::TryLockError::WouldBlock) => std::thread::sleep(LOCK_PAUSE),
                Err(std::fs::TryLockError::Error(_)) => return None,
            }
        }
        None
    }

    /// Appends one entry. Failures are ignored: a record that cannot be written must never break a tool call.
    pub fn record(&self, entry: &Entry) {
        let Some(path) = &self.path else { return };
        let Ok(line) = serde_json::to_string(entry) else { return };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let lock = Self::lock(path);
        // Without the lock another writer may be busy: only append, and leave trimming to a later call.
        if lock.is_some() && std::fs::metadata(path).map(|m| m.len() > TRIM_AT_BYTES).unwrap_or(false) {
            let kept = self.recent(KEEP);
            let body: String = kept.iter().rev().filter_map(|e| serde_json::to_string(e).ok()).map(|l| l + "\n").collect();
            // Replaced in one step, so a crash leaves the old record or the new one, never half of it.
            let tmp = path.with_extension("jsonl.tmp");
            if write_private_file(&tmp, &body).is_ok() {
                let _ = std::fs::rename(&tmp, path);
            }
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
            // One write, so lines of two processes cannot mix.
            let _ = f.write_all(format!("{line}\n").as_bytes());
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
            Some(p) => {
                let _lock = Self::lock(p);
                match std::fs::remove_file(p) {
                    Ok(()) => Ok(()),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                    Err(e) => Err(e.to_string()),
                }
            }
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
        let known = ["limit".to_string(), "target".to_string()];
        let names = arg_names(&json!({"target": "secret-device", "limit": 5, "secret-key": 1, "secret-2": 2}), &known);
        assert_eq!(names, vec!["(other)", "limit", "target"]);
        assert!(arg_names(&json!(null), &known).is_empty());
    }

    #[test]
    fn failures_are_noted_by_kind_never_with_the_error_text() {
        for (error, kind) in [
            ("No device matches 'secret-host'.", "not found"),
            ("No device called 'secret-host' was found.", "not found"),
            ("'10.1.2.3/24' has host bits set: the network address is 10.1.2.0/24", "arguments"),
            ("`tailscale ping` timed out after 30s", "too long"),
            ("Access denied: checkprefs access denied", "may not change"),
            ("Admin access to approve routes is turned off for this account.", "Admin access"),
            ("The Tailscale API rate limit was reached (HTTP 429).", "API"),
            ("https://secret-host/docs is already shared. Remove it first", "safety rule"),
            ("Unknown tool: secret-host", "no such tool"),
            ("secret-host said something new", "told why"),
        ] {
            let note = failure_note(error);
            assert!(note.contains(kind), "{error}: {note}");
            assert!(!note.contains("secret") && !note.contains("10.1"));
        }
    }

    #[test]
    fn two_writers_that_both_trim_lose_no_new_entry() {
        let dir = std::env::temp_dir().join(format!("tsm-activity-{}-{}", std::process::id(), line!()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("agent-activity.jsonl");
        // Just over the limit, so the first writers trim at the same moment.
        let mut old = entry("old", Outcome::Ok);
        old.note = "n".repeat(NOTE_MAX);
        let line = serde_json::to_string(&old).unwrap() + "\n";
        std::fs::write(&path, line.repeat(TRIM_AT_BYTES as usize / line.len() + 2)).unwrap();
        std::thread::scope(|s| {
            for t in 0..4 {
                let log = ActivityLog::new(Some(path.clone()));
                s.spawn(move || (0..20).for_each(|i| log.record(&entry(&format!("new-{t}-{i}"), Outcome::Ok))));
            }
        });
        let all = ActivityLog::new(Some(path.clone())).recent(5000);
        assert_eq!(all.iter().filter(|e| e.tool.starts_with("new-")).count(), 80);
        assert!(all.iter().filter(|e| e.tool == "old").count() <= KEEP, "trimmed");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.lines().all(|l| serde_json::from_str::<Entry>(l).is_ok()), "no torn lines");
        assert!(!path.with_extension("jsonl.tmp").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_trim_that_cannot_be_written_keeps_the_record() {
        let dir = std::env::temp_dir().join(format!("tsm-activity-{}-{}", std::process::id(), line!()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("agent-activity.jsonl");
        std::fs::create_dir_all(path.with_extension("jsonl.tmp")).unwrap();
        let line = serde_json::to_string(&entry("old", Outcome::Ok)).unwrap() + "\n";
        let count = TRIM_AT_BYTES as usize / line.len() + 2;
        std::fs::write(&path, line.repeat(count)).unwrap();
        let log = ActivityLog::new(Some(path));
        log.record(&entry("new", Outcome::Ok));
        assert_eq!(log.recent(usize::MAX).len(), count + 1);
        std::fs::remove_dir_all(&dir).unwrap();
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
