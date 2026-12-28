//! What the person has decided agents may do: a read-only mode and a list of switched-off tools. Stored in
//! `agent-controls.json` next to the other settings and re-read when the file changes, so the app window
//! and a `--mcp-stdio` subprocess see the same decision. The rules are pure (`check`, `visible`); the store
//! only loads and saves. Rust enforces; the page only edits.

use crate::agent_schema::OPT_IN;
use crate::mcp_server::write_private_file;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::SystemTime;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct AgentControls {
    /// Refuse every tool that changes anything. Read-only tools keep working.
    pub read_only: bool,
    /// Tools switched off one by one (hidden from `tools/list` and refused when called).
    pub disabled_tools: BTreeSet<String>,
    /// Tools that are off until the person switches them on (`agent_schema::OPT_IN`) and that they did switch on.
    pub enabled_tools: BTreeSet<String>,
}

/// Whether a call may run. The message is what the agent (and the activity log) sees.
pub fn check(c: &AgentControls, tool: &str, is_write: bool) -> Result<(), String> {
    if c.disabled_tools.contains(tool) {
        return Err(format!("The tool '{tool}' is switched off in Tailscale Manager (AI agents page). Ask the person to turn it on if you need it."));
    }
    if OPT_IN.contains(&tool) && !c.enabled_tools.contains(tool) {
        return Err(format!("The tool '{tool}' is off until the person switches it on in Tailscale Manager (AI agents page)."));
    }
    if c.read_only && is_write {
        return Err(format!("Read-only mode is on in Tailscale Manager, so '{tool}' (which changes things) is refused. Read-only tools still work; only the person can turn it off, on the AI agents page."));
    }
    Ok(())
}

/// Whether a tool is offered in `tools/list`: write tools disappear in read-only mode, switched-off tools always.
pub fn visible(c: &AgentControls, tool: &str, is_write: bool) -> bool {
    check(c, tool, is_write).is_ok()
}

/// Drops names that are not real tools, so the file cannot hold stale or invented entries.
pub fn sanitize(mut c: AgentControls, known: &[String]) -> AgentControls {
    c.disabled_tools.retain(|t| known.iter().any(|k| k == t));
    c.enabled_tools.retain(|t| OPT_IN.contains(&t.as_str()));
    c
}

struct State {
    /// Whether the file has been read once (a guarding store adopts what it finds at first, then defends it).
    loaded: bool,
    /// The file's modification time when it was last read or written (used by a following store only).
    mtime: Option<SystemTime>,
    controls: AgentControls,
    /// Times the file was found changed behind the app's back and put right, not yet reported.
    tamper: u32,
}

/// The controls file, in one of two roles.
///
/// * **Following** (a `--mcp-stdio` process, tests): the file is the truth and is re-read when it changes, so
///   a decision made in the window reaches the headless process.
/// * **Guarding** (the app window): the app's own copy is the truth. The file is checked on every request;
///   if it was edited, deleted or corrupted by anything else, the app puts its copy back and counts it, so the
///   HTTP server keeps enforcing what the person chose. This makes tampering visible; it cannot stop a process
///   that runs as the same user, and it cannot protect a `--mcp-stdio` process the agent's own client started.
#[derive(Clone)]
pub struct ControlStore {
    path: Option<PathBuf>,
    guard: bool,
    state: Arc<Mutex<State>>,
}

impl ControlStore {
    pub fn new(path: Option<PathBuf>) -> Self {
        Self { path, guard: false, state: Arc::new(Mutex::new(State { loaded: false, mtime: None, controls: AgentControls::default(), tamper: 0 })) }
    }

    /// The same store in the guarding role (the app window). Reads the file right away: a later first look would
    /// take an edit made in between for the person's own choice.
    pub fn guarding(mut self) -> Self {
        self.guard = true;
        self.get();
        self
    }

    fn mtime(&self) -> Option<SystemTime> {
        self.path.as_ref().and_then(|p| std::fs::metadata(p).ok()).and_then(|m| m.modified().ok())
    }

    /// What the file says: a missing file means "defaults"; an unreadable or invalid one means `None`.
    fn on_disk(path: &std::path::Path) -> Option<AgentControls> {
        match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text).ok(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(AgentControls::default()),
            Err(_) => None,
        }
    }

    fn write(path: &std::path::Path, controls: &AgentControls) -> Result<(), String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let json = serde_json::to_string_pretty(controls).map_err(|e| e.to_string())?;
        let tmp = path.with_extension("json.tmp");
        write_private_file(&tmp, &json).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, path).map_err(|e| e.to_string())
    }

    /// The current controls.
    pub fn get(&self) -> AgentControls {
        let mut st = self.state.lock();
        let Some(path) = &self.path else { return st.controls.clone() };
        if self.guard {
            let found = Self::on_disk(path);
            if !st.loaded {
                // First look: adopt what is there (it cannot be told apart from the person's own choice).
                st.loaded = true;
                st.controls = found.clone().unwrap_or_default();
                if found.is_none() {
                    let _ = Self::write(path, &st.controls);
                }
            } else if found.as_ref() != Some(&st.controls) {
                st.tamper += 1;
                let _ = Self::write(path, &st.controls);
            }
            return st.controls.clone();
        }
        let now = self.mtime();
        if !st.loaded || now != st.mtime {
            st.controls = Self::on_disk(path).unwrap_or_default();
            st.mtime = now;
            st.loaded = true;
        }
        st.controls.clone()
    }

    /// Whether the file was found altered since the last call (and put right); resets the count.
    pub fn take_tamper(&self) -> bool {
        let mut st = self.state.lock();
        std::mem::take(&mut st.tamper) > 0
    }

    /// Replaces and persists the controls (owner-only, atomic).
    pub fn set(&self, next: AgentControls) -> Result<(), String> {
        let mut st = self.state.lock();
        if let Some(path) = &self.path {
            Self::write(path, &next)?;
            st.mtime = self.mtime();
        }
        st.loaded = true;
        st.controls = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn controls(read_only: bool, off: &[&str]) -> AgentControls {
        AgentControls { read_only, disabled_tools: off.iter().map(|s| s.to_string()).collect(), ..Default::default() }
    }

    #[test]
    fn by_default_everything_is_allowed() {
        let c = AgentControls::default();
        assert!(check(&c, "set_prefs", true).is_ok());
        assert!(check(&c, "get_status", false).is_ok());
    }

    #[test]
    fn an_opt_in_tool_needs_a_yes_and_read_only_mode_still_wins() {
        let mut c = AgentControls::default();
        assert!(!visible(&c, "send_file", true));
        c.enabled_tools.insert("send_file".to_string());
        assert!(visible(&c, "send_file", true));
        c.read_only = true;
        assert!(!visible(&c, "send_file", true));
        // A settings file from an older version has no such list: still off.
        let old: AgentControls = serde_json::from_str(r#"{"read_only":false,"disabled_tools":[]}"#).unwrap();
        assert!(!visible(&old, "send_file", true));
        c.enabled_tools.insert("whois".to_string());
        assert_eq!(sanitize(c, &[]).enabled_tools.len(), 1);
    }

    #[test]
    fn read_only_refuses_writes_and_keeps_reads() {
        let c = controls(true, &[]);
        assert!(check(&c, "set_prefs", true).unwrap_err().contains("Read-only mode"));
        assert!(check(&c, "get_prefs", false).is_ok());
        assert!(!visible(&c, "connect", true));
        assert!(visible(&c, "list_peers", false));
    }

    #[test]
    fn a_switched_off_tool_is_hidden_and_refused_even_when_read_only() {
        let c = controls(false, &["whois"]);
        assert!(check(&c, "whois", false).unwrap_err().contains("switched off"));
        assert!(!visible(&c, "whois", false));
        assert!(visible(&c, "ping", false));
    }

    #[test]
    fn sanitize_drops_unknown_names() {
        let known = vec!["whois".to_string(), "ping".to_string()];
        let c = sanitize(controls(true, &["whois", "ghost"]), &known);
        assert_eq!(c.disabled_tools.iter().collect::<Vec<_>>(), vec!["whois"]);
        assert!(c.read_only);
    }

    #[test]
    fn the_store_persists_and_notices_changes_from_another_process() {
        let dir = std::env::temp_dir().join(format!("tsm-controls-{}-{}", std::process::id(), line!()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("agent-controls.json");
        let a = ControlStore::new(Some(path.clone()));
        assert_eq!(a.get(), AgentControls::default());
        a.set(controls(true, &["ping"])).unwrap();
        // A second store (another process) sees it.
        let b = ControlStore::new(Some(path.clone()));
        assert_eq!(b.get(), controls(true, &["ping"]));
        // An edit by the first is picked up by the second once the file changes.
        std::thread::sleep(std::time::Duration::from_millis(20));
        a.set(controls(false, &[])).unwrap();
        let mut seen = b.get();
        for _ in 0..50 {
            if seen == AgentControls::default() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
            seen = b.get();
        }
        assert_eq!(seen, AgentControls::default());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o077, 0, "owner-only");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_corrupt_file_means_defaults_not_a_crash() {
        let dir = std::env::temp_dir().join(format!("tsm-controls-{}-{}", std::process::id(), line!()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("agent-controls.json");
        std::fs::write(&path, "{ not json").unwrap();
        assert_eq!(ControlStore::new(Some(path)).get(), AgentControls::default());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn temp_path(tag: &str) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("tsm-controls-{}-{}", std::process::id(), tag));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("agent-controls.json");
        (dir, path)
    }

    #[test]
    fn a_guarding_store_puts_back_a_file_that_was_edited() {
        let (dir, path) = temp_path("edit");
        let store = ControlStore::new(Some(path.clone())).guarding();
        store.set(controls(true, &["whois"])).unwrap();
        assert!(!store.take_tamper());
        std::fs::write(&path, r#"{"read_only":false,"disabled_tools":[]}"#).unwrap();
        // The app's own choice still applies, the file is restored, and the change is reported once.
        assert_eq!(store.get(), controls(true, &["whois"]));
        assert!(store.take_tamper());
        assert!(!store.take_tamper());
        assert_eq!(ControlStore::new(Some(path.clone())).get(), controls(true, &["whois"]));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_guarding_store_defends_the_file_before_anyone_asked_for_it() {
        let (dir, path) = temp_path("early");
        ControlStore::new(Some(path.clone())).set(controls(true, &["whois"])).unwrap();
        let store = ControlStore::new(Some(path.clone())).guarding();
        // Edited after the app started, before the first request or page visit.
        std::fs::write(&path, r#"{"read_only":false,"disabled_tools":[]}"#).unwrap();
        assert_eq!(store.get(), controls(true, &["whois"]));
        assert!(store.take_tamper());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_guarding_store_survives_the_file_being_deleted_or_corrupted() {
        let (dir, path) = temp_path("gone");
        let store = ControlStore::new(Some(path.clone())).guarding();
        store.set(controls(true, &[])).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert!(store.get().read_only);
        assert!(store.take_tamper());
        assert!(path.exists(), "restored");
        std::fs::write(&path, "{ nope").unwrap();
        assert!(store.get().read_only);
        assert!(store.take_tamper());
        assert_eq!(ControlStore::new(Some(path)).get(), controls(true, &[]));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_guarding_store_adopts_the_file_at_first_and_is_quiet_when_nothing_changed() {
        let (dir, path) = temp_path("adopt");
        let empty = ControlStore::new(Some(path.clone())).guarding();
        assert_eq!(empty.get(), AgentControls::default());
        assert_eq!(empty.get(), AgentControls::default());
        assert!(!empty.take_tamper(), "no file and default controls is not tampering");
        ControlStore::new(Some(path.clone())).set(controls(true, &["ping"])).unwrap();
        let later = ControlStore::new(Some(path.clone())).guarding();
        assert_eq!(later.get(), controls(true, &["ping"]));
        assert!(!later.take_tamper());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_following_store_does_not_treat_outside_edits_as_tampering() {
        let (dir, path) = temp_path("follow");
        let store = ControlStore::new(Some(path.clone()));
        store.set(controls(true, &[])).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&path, r#"{"read_only":false,"disabled_tools":[]}"#).unwrap();
        assert!(!store.get().read_only);
        assert!(!store.take_tamper());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
