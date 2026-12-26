// ./src-tauri/src/pending_watch.rs
/*
 * Notices policy changes waiting for approval. An agent may file one through its own `--mcp-stdio` process, which
 * has no window to alert anyone, so the open app looks at the shared file with every status read. The proposals
 * filed through this process take the same way, which is why each is announced exactly once.
 */

use crate::admin_store::AdminFiles;
use crate::events::Notice;
use parking_lot::Mutex;
use std::collections::HashSet;
use std::path::PathBuf;
use std::time::SystemTime;

/// Enough to tell whether the file was written since the last look, without reading it.
type Stamp = Option<(SystemTime, u64)>;

struct Seen {
    stamp: Stamp,
    ids: HashSet<String>,
    /// Proposals from before the app started: the window is told once, without a notification.
    tell_window: bool,
}

pub struct PendingWatch {
    files: AdminFiles,
    seen: Mutex<Seen>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Change {
    /// Account keys with a proposal that was not there before, sorted.
    pub new_accounts: Vec<String>,
}

impl PendingWatch {
    pub fn new(data_dir: PathBuf) -> Self {
        let files = AdminFiles::new(data_dir);
        let stamp = stamp(&files);
        let ids: HashSet<String> = files.pending_all().into_values().map(|p| p.id).collect();
        Self { files, seen: Mutex::new(Seen { stamp, tell_window: !ids.is_empty(), ids }) }
    }

    /// `Some` when the waiting changes are different from the last look.
    pub fn check(&self) -> Option<Change> {
        let mut seen = self.seen.lock();
        let tell_window = std::mem::take(&mut seen.tell_window);
        let now = stamp(&self.files);
        if now == seen.stamp {
            return tell_window.then_some(Change { new_accounts: Vec::new() });
        }
        // Taken before reading: a write in between is seen again next time, never missed.
        seen.stamp = now;
        let waiting = self.files.pending_all();
        let mut new_accounts: Vec<String> = waiting.values().filter(|p| !seen.ids.contains(&p.id)).map(|p| p.account_key.clone()).collect();
        new_accounts.sort();
        let ids: HashSet<String> = waiting.into_values().map(|p| p.id).collect();
        let changed = ids != seen.ids;
        seen.ids = ids;
        (changed || tell_window).then_some(Change { new_accounts })
    }
}

fn stamp(files: &AdminFiles) -> Stamp {
    let meta = std::fs::metadata(files.pending_path()).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// The notification for a new proposal. `account_key` is `tailnet|login`.
pub fn notice(account_key: &str) -> Notice {
    let account = account_key.rsplit('|').next().unwrap_or(account_key);
    Notice { title: "Policy change waiting for approval".into(), body: format!("An agent proposed a policy change for {account}. Review it on the Policy page.") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::admin_logic::PolicyProposal;

    fn proposal(id: &str, account: &str) -> PolicyProposal {
        PolicyProposal { id: id.into(), account_key: account.into(), proposed_at: 1, note: String::new(), policy: format!("{{}} // {id}"), base_etag: String::new(), base_policy: String::new() }
    }

    #[test]
    fn each_proposal_is_announced_once_whoever_files_it() {
        let dir = std::env::temp_dir().join(format!("tailscale-manager-pending-watch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // Another process has its own handle on the same folder.
        let other = AdminFiles::new(dir.clone());
        assert_eq!(PendingWatch::new(dir.clone()).check(), None, "nothing waiting");
        other.put_pending(proposal("old", "t|a")).unwrap();

        let w = PendingWatch::new(dir.clone());
        assert_eq!(w.check(), Some(Change { new_accounts: vec![] }), "waiting since before the start: no notification");
        assert_eq!(w.check(), None);
        other.put_pending(proposal("first", "t|bob")).unwrap();
        assert_eq!(w.check(), Some(Change { new_accounts: vec!["t|bob".into()] }));
        assert_eq!(w.check(), None, "never twice");
        other.put_pending(proposal("second one", "t|bob")).unwrap();
        assert_eq!(w.check(), Some(Change { new_accounts: vec!["t|bob".into()] }), "a replacement is a new proposal");
        other.clear_pending("t|bob", None).unwrap();
        assert_eq!(w.check(), Some(Change { new_accounts: vec![] }), "handled: only the window is told");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_notice_names_the_account() {
        assert!(notice("example.org|bob@example.org").body.contains("for bob@example.org."));
    }
}
