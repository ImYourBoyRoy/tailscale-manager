// ./src-tauri/src/admin_store.rs
/*
 * Disk side of the admin layer, kept thin: the pending policy change (one per account) and the
 * policy backups. Both live in the app data directory, owner-only (files 0600, directories 0700 on
 * Unix), and hold policy text only: no credentials, tokens or keys. What the files contain and how
 * backups are named and pruned is decided in `admin_logic.rs`.
 *
 * The agent-facing MCP server can run as a separate process (`--mcp-stdio`), so a proposal is a file,
 * not memory: the app window reads the same file the agent wrote.
 */

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use crate::admin_logic::{BACKUPS_KEPT, PolicyProposal, backup_file_name, backups_to_prune};
use crate::mcp_server::write_private_file;

const PENDING_FILE: &str = "policy-pending.json";
const BACKUP_DIR: &str = "policy-backups";
/// The bundle identifier, which Tauri appends to the platform data directory.
const IDENTIFIER: &str = "com.imyourboyroy.tailscale-manager";

/// The app data directory without a running Tauri app (for the headless `--mcp-stdio` process): the
/// same location Tauri's `app_data_dir` resolves to. Pure over its inputs so it can be tested.
pub fn data_dir_from(os: &str, env: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let non_empty = |k: &str| env(k).filter(|v| !v.trim().is_empty());
    let base = match os {
        "macos" => PathBuf::from(non_empty("HOME")?).join("Library").join("Application Support"),
        "windows" => PathBuf::from(non_empty("APPDATA")?),
        _ => match non_empty("XDG_DATA_HOME") {
            Some(x) => PathBuf::from(x),
            None => PathBuf::from(non_empty("HOME")?).join(".local").join("share"),
        },
    };
    Some(base.join(IDENTIFIER))
}

pub fn default_data_dir() -> Option<PathBuf> {
    data_dir_from(std::env::consts::OS, |k| std::env::var(k).ok())
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct PendingFile {
    version: u32,
    pending: HashMap<String, PolicyProposal>,
}

/// A random identifier for a proposal (so an approval cannot be applied to a different, newer one).
pub fn new_proposal_id() -> String {
    let mut bytes = [0u8; 8];
    if getrandom::fill(&mut bytes).is_err() {
        bytes = chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0).to_le_bytes();
    }
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(dir)
    }
}

#[derive(Clone)]
pub struct AdminFiles {
    dir: PathBuf,
    lock: Arc<Mutex<()>>,
}

impl AdminFiles {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir, lock: Arc::new(Mutex::new(())) }
    }

    pub fn pending_path(&self) -> PathBuf {
        self.dir.join(PENDING_FILE)
    }

    pub fn backup_dir(&self) -> PathBuf {
        self.dir.join(BACKUP_DIR)
    }

    fn read_pending(&self) -> PendingFile {
        std::fs::read_to_string(self.pending_path()).ok().and_then(|raw| serde_json::from_str(&raw).ok()).unwrap_or_default()
    }

    fn write_pending(&self, file: &PendingFile) -> Result<(), String> {
        create_private_dir(&self.dir).map_err(|e| format!("Could not create the app data folder: {e}"))?;
        let json = serde_json::to_string_pretty(file).map_err(|e| e.to_string())?;
        let path = self.pending_path();
        let tmp = path.with_extension("json.tmp");
        write_private_file(&tmp, &json).map_err(|e| format!("Could not save the pending change: {e}"))?;
        std::fs::rename(&tmp, &path).map_err(|e| format!("Could not save the pending change: {e}"))
    }

    pub fn pending_all(&self) -> HashMap<String, PolicyProposal> {
        let _g = self.lock.lock();
        self.read_pending().pending
    }

    pub fn pending(&self, account_key: &str) -> Option<PolicyProposal> {
        self.pending_all().remove(account_key)
    }

    /// Stores a proposal, replacing (and returning) an earlier one of the same account.
    pub fn put_pending(&self, proposal: PolicyProposal) -> Result<Option<PolicyProposal>, String> {
        let _g = self.lock.lock();
        let mut file = self.read_pending();
        file.version = 1;
        let old = file.pending.insert(proposal.account_key.clone(), proposal);
        self.write_pending(&file)?;
        Ok(old)
    }

    /// Removes the account's proposal (only when `id` matches, if one is given). Returns whether one was removed.
    pub fn clear_pending(&self, account_key: &str, id: Option<&str>) -> Result<bool, String> {
        let _g = self.lock.lock();
        let mut file = self.read_pending();
        let matches = file.pending.get(account_key).is_some_and(|p| id.is_none_or(|i| p.id == i));
        if !matches {
            return Ok(false);
        }
        file.pending.remove(account_key);
        self.write_pending(&file)?;
        Ok(true)
    }

    /// Writes the current policy to `policy-backups/` and prunes older backups of the account. An
    /// error here must stop the change that was about to be made.
    pub fn write_backup(&self, account_key: &str, text: &str, at: chrono::DateTime<chrono::Utc>) -> Result<PathBuf, String> {
        let _g = self.lock.lock();
        let dir = self.backup_dir();
        create_private_dir(&dir).map_err(|e| format!("Could not create the policy backup folder: {e}"))?;
        let name = backup_file_name(account_key, at);
        let path = dir.join(&name);
        write_private_file(&path, text).map_err(|e| format!("Could not write the policy backup: {e}"))?;
        // Read back so a short write cannot pass for a backup.
        match std::fs::read_to_string(&path) {
            Ok(back) if back == text => {}
            _ => return Err("The policy backup could not be verified, so nothing was changed.".to_string()),
        }
        let names: Vec<String> = std::fs::read_dir(&dir)
            .map(|rd| rd.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect())
            .unwrap_or_default();
        for old in backups_to_prune(account_key, &names, BACKUPS_KEPT, &name) {
            let _ = std::fs::remove_file(dir.join(old));
        }
        Ok(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("tsm-admin-test-{}-{}", std::process::id(), name));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn proposal(key: &str, id: &str) -> PolicyProposal {
        PolicyProposal {
            id: id.into(),
            account_key: key.into(),
            proposed_at: 1,
            note: "n".into(),
            policy: "{ \"acls\": [] }".into(),
            base_etag: "\"e1\"".into(),
            base_policy: "{}".into(),
        }
    }

    #[test]
    fn data_dir_matches_where_tauri_puts_it() {
        let env = |pairs: &'static [(&'static str, &'static str)]| move |k: &str| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string());
        assert_eq!(data_dir_from("linux", env(&[("HOME", "/home/u")])).unwrap(), PathBuf::from("/home/u/.local/share/com.imyourboyroy.tailscale-manager"));
        assert_eq!(data_dir_from("linux", env(&[("HOME", "/home/u"), ("XDG_DATA_HOME", "/x")])).unwrap(), PathBuf::from("/x/com.imyourboyroy.tailscale-manager"));
        assert_eq!(data_dir_from("macos", env(&[("HOME", "/Users/u")])).unwrap(), PathBuf::from("/Users/u/Library/Application Support/com.imyourboyroy.tailscale-manager"));
        assert_eq!(data_dir_from("windows", env(&[("APPDATA", "C:\\Users\\u\\AppData\\Roaming")])).unwrap(), PathBuf::from("C:\\Users\\u\\AppData\\Roaming").join("com.imyourboyroy.tailscale-manager"));
        assert!(data_dir_from("linux", env(&[])).is_none());
        assert!(data_dir_from("linux", env(&[("HOME", "  ")])).is_none());
    }

    #[test]
    fn pending_changes_persist_replace_and_clear_per_account() {
        let dir = temp_dir("pending");
        let files = AdminFiles::new(dir.clone());
        assert!(files.pending("a|b").is_none());
        assert!(files.put_pending(proposal("a|b", "1")).unwrap().is_none());
        assert!(files.put_pending(proposal("c|d", "2")).unwrap().is_none());
        // A newer proposal for the same account replaces the older one and hands it back.
        let replaced = files.put_pending(proposal("a|b", "3")).unwrap().unwrap();
        assert_eq!(replaced.id, "1");
        // A second handle (another process) sees the same file.
        let other = AdminFiles::new(dir.clone());
        assert_eq!(other.pending("a|b").unwrap().id, "3");
        assert_eq!(other.pending_all().len(), 2);
        // Clearing with a stale id does nothing.
        assert!(!files.clear_pending("a|b", Some("1")).unwrap());
        assert!(files.clear_pending("a|b", Some("3")).unwrap());
        assert!(files.pending("a|b").is_none());
        assert!(files.pending("c|d").is_some());
        assert!(!files.clear_pending("nope", None).unwrap());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(files.pending_path()).unwrap().permissions().mode() & 0o777, 0o600);
            assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_corrupt_pending_file_reads_as_empty() {
        let dir = temp_dir("corrupt");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(PENDING_FILE), "not json").unwrap();
        let files = AdminFiles::new(dir.clone());
        assert!(files.pending_all().is_empty());
        files.put_pending(proposal("a|b", "1")).unwrap();
        assert_eq!(files.pending_all().len(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn backups_are_private_verified_and_pruned_per_account() {
        let dir = temp_dir("backups");
        let files = AdminFiles::new(dir.clone());
        let t0 = chrono::DateTime::parse_from_rfc3339("2026-12-08T10:00:00Z").unwrap().with_timezone(&chrono::Utc);
        let mut last = PathBuf::new();
        for i in 0..(BACKUPS_KEPT as i64 + 5) {
            last = files.write_backup("a.org|ann@a.org", &format!("policy {i}"), t0 + chrono::Duration::seconds(i)).unwrap();
        }
        files.write_backup("b.org|bob@b.org", "other account", t0).unwrap();
        let names: Vec<String> = std::fs::read_dir(files.backup_dir()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names.iter().filter(|n| n.starts_with("a.org_ann@a.org-")).count(), BACKUPS_KEPT);
        assert_eq!(names.iter().filter(|n| n.starts_with("b.org_bob@b.org-")).count(), 1, "pruning never touches another account");
        assert_eq!(std::fs::read_to_string(&last).unwrap(), format!("policy {}", BACKUPS_KEPT + 4), "the newest backup is kept");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&last).unwrap().permissions().mode() & 0o777, 0o600);
            assert_eq!(std::fs::metadata(files.backup_dir()).unwrap().permissions().mode() & 0o777, 0o700);
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn proposal_ids_are_unique_hex() {
        let a = new_proposal_id();
        assert_eq!(a.len(), 16);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, new_proposal_id());
    }
}
