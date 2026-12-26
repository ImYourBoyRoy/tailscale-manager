// ./src-tauri/src/taildrop.rs
/*
 * Taildrop inbox awareness. Files other devices send to this one wait in the Tailscale inbox until
 * someone runs `tailscale file get`; nothing tells the user they are there. This module reads the
 * inbox listing (never the files: reading is `GET /localapi/v0/files/`, which is read-only), decides
 * when an arrival deserves a desktop notification, and keeps the latest listing for the tray and the
 * window. Receiving stays the existing, user-initiated flow (`commands::receive_files_op`); this code
 * never moves a file.
 *
 * Reading: the direct LocalAPI socket where it works (Linux), otherwise the CLI's
 * `tailscale debug localapi GET /localapi/v0/files/` (every OS, prints a leading "# doing request"
 * line). The CLI path spawns a process, so it is throttled far harder than the socket path.
 * Pure: the parser, the throttle rule and the arrival rule. Thin: the poller around them.
 */

use crate::debug_logger::{DebugLogger, LogLevel};
use crate::events::Notice;
use crate::localapi;
use crate::monitor::{self, Monitor};
use crate::settings::SettingsStore;
use crate::tailscale::TailscaleCli;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

/// Event carrying the current listing (`Vec<WaitingFile>`) to the web layer whenever it changes.
pub const FILES_EVENT: &str = "files-waiting";

/// The direct socket is cheap, so it may ride along with every status poll.
const LOCALAPI_MIN_INTERVAL: Duration = Duration::from_secs(4);
/// Every CLI read spawns a process (and on Windows and macOS this is the only path).
const CLI_MIN_INTERVAL: Duration = Duration::from_secs(30);
/// After a failed read (no permission, Taildrop off, ...) stay quiet for a while instead of retrying every cycle.
const FAILURE_BACKOFF: Duration = Duration::from_secs(300);
/// After a LocalAPI failure, use the CLI alone for this long.
const LOCALAPI_COOLDOWN: Duration = Duration::from_secs(60);
/// Arrivals closer together than this are announced as one batch.
pub const MIN_NOTICE_GAP_MS: u64 = 30_000;

/// One file waiting in the Taildrop inbox. Deserialises Tailscale's `{"Name": ..., "Size": ...}` and
/// serialises as `{name, size}` for the web layer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaitingFile {
    #[serde(alias = "Name")]
    pub name: String,
    #[serde(alias = "Size", default)]
    pub size: i64,
}

// ---------------------------------------------------------------------------------------------------------------
// Pure: parsing and rules
// ---------------------------------------------------------------------------------------------------------------

/// Drops entries that are not complete, receivable files and sorts the rest by name.
fn normalize(mut files: Vec<WaitingFile>) -> Vec<WaitingFile> {
    files.retain(|f| !f.name.is_empty() && !f.name.ends_with(".partial"));
    files.sort_by(|a, b| a.name.cmp(&b.name));
    files.dedup_by(|a, b| a.name == b.name);
    files
}

/// Turns the listing the daemon returns into files. `null` (an empty inbox), an empty body and the CLI's
/// leading `# doing request ...` line are all handled. Error text never echoes the body.
pub fn parse_waiting_files(raw: &str) -> Result<Vec<WaitingFile>, String> {
    let body: String = raw.lines().filter(|l| !l.trim_start().starts_with('#')).collect::<Vec<_>>().join("\n");
    let body = body.trim();
    if body.is_empty() {
        return Ok(Vec::new());
    }
    let list: Option<Vec<WaitingFile>> = serde_json::from_str(body).map_err(|e| format!("Could not read the Taildrop inbox listing: {}", e))?;
    Ok(normalize(list.unwrap_or_default()))
}

/// Same normalisation for a listing that arrived already parsed (the LocalAPI path).
pub fn from_listing(list: Option<Vec<WaitingFile>>) -> Vec<WaitingFile> {
    normalize(list.unwrap_or_default())
}

/// "1 file waiting from Taildrop" / "3 files waiting from Taildrop".
pub fn waiting_title(count: usize) -> String {
    format!("{} {} waiting from Taildrop", count, if count == 1 { "file" } else { "files" })
}

/// Tray entry: "Receive 1 waiting file" / "Receive 3 waiting files".
pub fn receive_label(count: usize) -> String {
    format!("Receive {} waiting {}", count, if count == 1 { "file" } else { "files" })
}

/// Whether enough time passed since the last read (`None`: never read yet).
pub fn due(since_last: Option<Duration>, min_interval: Duration) -> bool {
    since_last.is_none_or(|d| d >= min_interval)
}

/// A batch of arrivals worth one notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Arrival {
    /// Files not seen before.
    pub new: usize,
    /// Everything waiting now (what the notification title reports).
    pub total: usize,
}

/// Remembers which files were already seen so each arrival is announced once.
///
/// Rule: a file name that was not in the previous listing is an arrival. Arrivals notify only when the
/// preference is on and at least `MIN_NOTICE_GAP_MS` passed since the last notification; otherwise they
/// stay pending and are folded into the next notification, so a stream of files produces a few notices,
/// not one per file. Receiving files (the listing shrinking) never notifies, and a name that comes back
/// after being received counts as a new arrival. With the preference off the listing is still tracked,
/// so switching it on does not announce old files.
#[derive(Debug, Default)]
pub struct ArrivalWatch {
    known: HashSet<String>,
    last_notice_ms: Option<u64>,
}

impl ArrivalWatch {
    pub fn observe(&mut self, files: &[WaitingFile], now_ms: u64, enabled: bool) -> Option<Arrival> {
        let current: HashSet<&str> = files.iter().map(|f| f.name.as_str()).collect();
        let new = current.iter().filter(|n| !self.known.contains(**n)).count();
        if !enabled {
            self.known = current.into_iter().map(String::from).collect();
            return None;
        }
        if new == 0 {
            // Forget received files so a later file with the same name counts again.
            self.known.retain(|n| current.contains(n.as_str()));
            return None;
        }
        if self.last_notice_ms.is_some_and(|t| now_ms.saturating_sub(t) < MIN_NOTICE_GAP_MS) {
            // Too soon after the last notice: leave the new names unknown so they are announced later.
            self.known.retain(|n| current.contains(n.as_str()));
            return None;
        }
        self.known = current.into_iter().map(String::from).collect();
        self.last_notice_ms = Some(now_ms);
        Some(Arrival { new, total: files.len() })
    }
}

/// The notification for an arrival. File names stay out of it: a notification can be seen by others.
pub fn arrival_notice(a: Arrival) -> Notice {
    Notice { title: waiting_title(a.total), body: "Choose Receive files in Tailscale Manager or from the tray menu to save them to Downloads.".into() }
}

// ---------------------------------------------------------------------------------------------------------------
// Thin: reading and polling
// ---------------------------------------------------------------------------------------------------------------

/// Reads the inbox through the CLI (works on every OS). The arguments are constant and read-only.
async fn read_via_cli(app: &AppHandle, logger: &DebugLogger) -> Result<Vec<WaitingFile>, String> {
    let out = TailscaleCli::run_cmd(&["debug", "localapi", "GET", "/localapi/v0/files/"], Some(app), logger).await?;
    parse_waiting_files(&out)
}

#[derive(Default)]
struct State {
    latest: Vec<WaitingFile>,
    watch: ArrivalWatch,
    last_poll: Option<Instant>,
    /// No reads before this moment (after a failure), unless forced.
    quiet_until: Option<Instant>,
    localapi_retry_at: Option<Instant>,
    failing: bool,
}

/// The shared Taildrop inbox reader owned by the monitor.
#[derive(Clone, Default)]
pub struct FilesMonitor {
    state: Arc<Mutex<State>>,
    /// One read at a time: a slow CLI call must not stack up behind the status loop.
    busy: Arc<tokio::sync::Mutex<()>>,
}

impl FilesMonitor {
    /// The listing from the last successful read (empty until one completed).
    pub fn latest(&self) -> Vec<WaitingFile> {
        self.state.lock().latest.clone()
    }

    /// Reads the inbox when due (or when `force`d after the user received files) and publishes changes:
    /// the `files-waiting` event, a tray rebuild, and at most one notification per batch of arrivals.
    pub async fn poll(&self, app: &AppHandle, logger: &DebugLogger, force: bool) {
        // A read already running may hold the listing from before the files were received: wait, then read again.
        let _one_at_a_time = if force {
            self.busy.lock().await
        } else {
            let Ok(turn) = self.busy.try_lock() else { return };
            turn
        };
        let use_socket = {
            let s = self.state.lock();
            if !force && s.quiet_until.is_some_and(|t| Instant::now() < t) {
                return;
            }
            let use_socket = s.localapi_retry_at.is_none_or(|t| Instant::now() >= t);
            let min = if use_socket { LOCALAPI_MIN_INTERVAL } else { CLI_MIN_INTERVAL };
            if !force && !due(s.last_poll.map(|t| t.elapsed()), min) {
                return;
            }
            use_socket
        };
        self.state.lock().last_poll = Some(Instant::now());

        let mut result = Err(String::new());
        if use_socket {
            match localapi::waiting_files().await {
                Ok(list) => result = Ok(from_listing(list)),
                Err(_) => self.state.lock().localapi_retry_at = Some(Instant::now() + LOCALAPI_COOLDOWN),
            }
        }
        if result.is_err() {
            result = read_via_cli(app, logger).await;
        }

        match result {
            Ok(files) => self.apply(app, logger, files),
            Err(e) => {
                let mut s = self.state.lock();
                s.quiet_until = Some(Instant::now() + FAILURE_BACKOFF);
                let first = !s.failing;
                s.failing = true;
                drop(s);
                if first {
                    logger.log(Some(app), LogLevel::Warn, "Taildrop", &format!("Could not check for waiting files (will retry quietly): {}", e), None);
                }
            }
        }
    }

    fn apply(&self, app: &AppHandle, logger: &DebugLogger, files: Vec<WaitingFile>) {
        let enabled = app.state::<SettingsStore>().get().notifications.files;
        let now_ms = chrono::Utc::now().timestamp_millis().max(0) as u64;
        let (changed, arrival) = {
            let mut s = self.state.lock();
            s.failing = false;
            s.quiet_until = None;
            let arrival = s.watch.observe(&files, now_ms, enabled);
            let changed = s.latest != files;
            s.latest = files.clone();
            (changed, arrival)
        };
        if changed {
            let _ = app.emit(FILES_EVENT, &files);
            crate::tray::set_files_waiting(app, files.len());
            app.state::<Monitor>().republish_tray(app);
        }
        if let Some(a) = arrival {
            monitor::deliver(app, logger, &arrival_notice(a));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(name: &str) -> WaitingFile {
        WaitingFile { name: name.to_string(), size: 10 }
    }

    #[test]
    fn parses_null_empty_and_cli_prefix() {
        assert!(parse_waiting_files("null").unwrap().is_empty());
        assert!(parse_waiting_files("").unwrap().is_empty());
        assert!(parse_waiting_files("# doing request GET /localapi/v0/files/\nnull\n").unwrap().is_empty());
        assert!(parse_waiting_files("# doing request GET /localapi/v0/files/\n[]\n").unwrap().is_empty());
    }

    #[test]
    fn parses_a_listing_sorted_and_without_partials() {
        let raw = "# doing request GET /localapi/v0/files/\n[{\"Name\":\"b.txt\",\"Size\":5},{\"Name\":\"a.pdf\",\"Size\":1048576},{\"Name\":\"c.bin.partial\",\"Size\":3},{\"Name\":\"a.pdf\",\"Size\":1}]";
        let got = parse_waiting_files(raw).unwrap();
        assert_eq!(got.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["a.pdf", "b.txt"]);
        assert_eq!(got[0].size, 1_048_576);
    }

    #[test]
    fn missing_size_defaults_and_errors_do_not_echo_the_body() {
        assert_eq!(parse_waiting_files(r#"[{"Name":"x"}]"#).unwrap()[0].size, 0);
        let e = parse_waiting_files("{\"Name\": \"secret-file-name\"").unwrap_err();
        assert!(!e.contains("secret-file-name"), "{e}");
        assert!(parse_waiting_files("{\"not\":\"a list\"}").is_err());
    }

    #[test]
    fn serialises_for_the_web_layer_in_snake_case() {
        let v = serde_json::to_value(f("x.txt")).unwrap();
        assert_eq!(v, serde_json::json!({"name": "x.txt", "size": 10}));
    }

    #[test]
    fn labels_are_singular_and_plural() {
        assert_eq!(waiting_title(1), "1 file waiting from Taildrop");
        assert_eq!(waiting_title(3), "3 files waiting from Taildrop");
        assert_eq!(receive_label(1), "Receive 1 waiting file");
        assert_eq!(receive_label(2), "Receive 2 waiting files");
    }

    #[test]
    fn throttle_rule() {
        assert!(due(None, CLI_MIN_INTERVAL));
        assert!(!due(Some(Duration::from_secs(29)), CLI_MIN_INTERVAL));
        assert!(due(Some(Duration::from_secs(30)), CLI_MIN_INTERVAL));
        assert!(CLI_MIN_INTERVAL > LOCALAPI_MIN_INTERVAL * 4, "the process-spawning path is throttled much harder");
    }

    #[test]
    fn announces_each_arrival_once() {
        let mut w = ArrivalWatch::default();
        assert_eq!(w.observe(&[], 0, true), None, "empty inbox");
        let one = [f("a")];
        assert_eq!(w.observe(&one, 1_000, true), Some(Arrival { new: 1, total: 1 }));
        assert_eq!(w.observe(&one, 6_000, true), None, "same file, same poll result: no repeat");
        assert_eq!(w.observe(&one, 600_000, true), None, "still no repeat much later");
    }

    #[test]
    fn a_second_file_after_the_gap_notifies_with_the_total() {
        let mut w = ArrivalWatch::default();
        w.observe(&[f("a")], 0, true);
        let two = [f("a"), f("b")];
        assert_eq!(w.observe(&two, MIN_NOTICE_GAP_MS, true), Some(Arrival { new: 1, total: 2 }));
    }

    #[test]
    fn a_stream_of_files_is_batched_not_flooded() {
        let mut w = ArrivalWatch::default();
        assert!(w.observe(&[f("1")], 0, true).is_some());
        let mut now = 4_000;
        let mut list = vec![f("1")];
        let mut notices = 0;
        for i in 2..=6 {
            list.push(f(&i.to_string()));
            if w.observe(&list, now, true).is_some() {
                notices += 1;
            }
            now += 4_000;
        }
        assert_eq!(notices, 0, "five arrivals within the gap stay pending");
        let batch = w.observe(&list, MIN_NOTICE_GAP_MS + 1_000, true).expect("announced after the gap");
        assert_eq!((batch.new, batch.total), (5, 6));
        assert_eq!(w.observe(&list, MIN_NOTICE_GAP_MS * 3, true), None);
    }

    #[test]
    fn receiving_files_never_notifies_and_returning_names_count_again() {
        let mut w = ArrivalWatch::default();
        w.observe(&[f("a"), f("b")], 0, true);
        assert_eq!(w.observe(&[f("b")], 100_000, true), None, "a shrinking inbox is silent");
        assert_eq!(w.observe(&[], 200_000, true), None);
        assert_eq!(w.observe(&[f("a")], 300_000, true), Some(Arrival { new: 1, total: 1 }), "same name, new arrival");
    }

    #[test]
    fn disabled_preference_tracks_silently() {
        let mut w = ArrivalWatch::default();
        assert_eq!(w.observe(&[f("a")], 0, false), None);
        assert_eq!(w.observe(&[f("a")], 100_000, true), None, "turning it on does not announce old files");
        assert!(w.observe(&[f("a"), f("b")], 200_000, true).is_some());
    }

    #[test]
    fn files_waiting_at_startup_are_announced_once() {
        let mut w = ArrivalWatch::default();
        assert_eq!(w.observe(&[f("a"), f("b")], 5_000, true), Some(Arrival { new: 2, total: 2 }));
        let n = arrival_notice(Arrival { new: 2, total: 2 });
        assert_eq!(n.title, "2 files waiting from Taildrop");
    }
}
