//! What the person has decided agents may do: a read-only mode and a list of switched-off tools. Stored in
//! `agent-controls.json` next to the other settings and re-read when the file changes, so the app window
//! and a `--mcp-stdio` subprocess see the same decision. The rules are pure (`check`, `visible`); the store
//! only loads and saves. Rust enforces; the page only edits.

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
}

/// Whether a call may run. The message is what the agent (and the activity log) sees.
pub fn check(c: &AgentControls, tool: &str, is_write: bool) -> Result<(), String> {
    if c.disabled_tools.contains(tool) {
        return Err(format!("The tool '{tool}' is switched off in Tailscale Manager (AI agents page). Ask the person to turn it on if you need it."));
    }
    if c.read_only && is_write {
        return Err(format!("Read-only mode is on in Tailscale Manager, so '{tool}' (which changes things) is refused. Read-only tools still work."));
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
    c
}

#[derive(Clone)]
pub struct ControlStore {
    path: Option<PathBuf>,
    cache: Arc<Mutex<(Option<SystemTime>, AgentControls)>>,
}

impl ControlStore {
    pub fn new(path: Option<PathBuf>) -> Self {
        Self { path, cache: Arc::new(Mutex::new((None, AgentControls::default()))) }
    }

    fn mtime(&self) -> Option<SystemTime> {
        self.path.as_ref().and_then(|p| std::fs::metadata(p).ok()).and_then(|m| m.modified().ok())
    }

    /// The current controls; the file is re-read only when its modification time changed.
    pub fn get(&self) -> AgentControls {
        let mut cache = self.cache.lock();
        if let Some(path) = &self.path {
            let now = self.mtime();
            if now != cache.0 {
                cache.1 = std::fs::read_to_string(path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
                cache.0 = now;
            }
        }
        cache.1.clone()
    }

    /// Replaces and persists the controls (owner-only, atomic).
    pub fn set(&self, next: AgentControls) -> Result<(), String> {
        let mut cache = self.cache.lock();
        if let Some(path) = &self.path {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            }
            let json = serde_json::to_string_pretty(&next).map_err(|e| e.to_string())?;
            let tmp = path.with_extension("json.tmp");
            write_private_file(&tmp, &json).map_err(|e| e.to_string())?;
            std::fs::rename(&tmp, path).map_err(|e| e.to_string())?;
            cache.0 = self.mtime();
        }
        cache.1 = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn controls(read_only: bool, off: &[&str]) -> AgentControls {
        AgentControls { read_only, disabled_tools: off.iter().map(|s| s.to_string()).collect() }
    }

    #[test]
    fn by_default_everything_is_allowed() {
        let c = AgentControls::default();
        assert!(check(&c, "set_prefs", true).is_ok());
        assert!(check(&c, "get_status", false).is_ok());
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
}
