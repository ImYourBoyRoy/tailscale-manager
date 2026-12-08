// ./src-tauri/src/accounts.rs
/*
 * Multi-account support.
 *
 * Tailscale's "fast user switching" keeps several accounts (profiles) signed in on one machine, but
 * the daemon is connected to exactly one of them at a time. Switching needs no password because the
 * client remembers each profile's node key itself. This module adds what the CLI does not:
 *  - parsing of `tailscale switch --list` into typed profiles,
 *  - friendly per-account labels,
 *  - a local snapshot of each account's devices, captured while that account is the active one, so
 *    the UI can show every account's devices side by side (inactive accounts are marked as snapshots).
 *
 * The store lives in the app data directory (owner-only file). It holds device names and addresses
 * of the user's own tailnets; it never holds keys, tokens or passwords.
 */

use crate::control_server::{AdminConsole, ControlServer, admin_console, describe, live_view_blocked, normalize_reported};
use crate::admin_logic::AdminSettings;
use crate::mcp_server::write_private_file;
use crate::tailscale::{TailscalePeer, TailscaleStatus};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

/// Minimum time between snapshot writes for one account while it is active.
const SNAPSHOT_INTERVAL_MS: i64 = 60_000;
const MAX_LABEL_CHARS: usize = 40;

/// One signed-in account as reported by `tailscale switch --list --json`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub id: String,
    pub nickname: String,
    pub tailnet: String,
    pub account: String,
    pub selected: bool,
}

pub fn parse_profiles_json(raw: &str) -> Result<Vec<Profile>, String> {
    serde_json::from_str::<Vec<Profile>>(raw.trim())
        .map_err(|e| format!("Failed to parse account list: {}", e))
}

/// Fallback for CLIs without `--json`: a header row, then `ID  Tailnet  Account` with `*` on the active one.
pub fn parse_profiles_text(raw: &str) -> Vec<Profile> {
    raw.lines()
        .skip(1)
        .filter_map(|line| {
            let cols: Vec<&str> = line.split_whitespace().collect();
            if cols.len() < 3 {
                return None;
            }
            let last = cols[cols.len() - 1];
            let tailnet = cols[1..cols.len() - 1].join(" ");
            Some(Profile {
                id: cols[0].to_string(),
                nickname: tailnet.clone(),
                tailnet,
                account: last.trim_end_matches('*').to_string(),
                selected: last.ends_with('*'),
            })
        })
        .collect()
}

/// Stable identity of an account across profile-id changes: tailnet + login name.
pub fn account_key(tailnet: &str, account: &str) -> String {
    format!("{}|{}", tailnet, account)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SnapshotPeer {
    pub host_name: String,
    pub dns_name: String,
    pub os: String,
    pub tailscale_ips: Vec<String>,
    pub tags: Vec<String>,
    pub primary_routes: Vec<String>,
    pub online: bool,
    pub exit_node_option: bool,
    pub expired: bool,
    pub key_expiry: Option<String>,
    pub last_seen: Option<String>,
}

fn local_source() -> String {
    "local".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Snapshot {
    /// Where the data came from: "local" (captured while the account was connected) or "api"
    /// (read from the Tailscale control-plane API with a stored credential).
    #[serde(default = "local_source")]
    pub source: String,
    /// Unix milliseconds when the snapshot was taken.
    pub taken_at: i64,
    pub tailnet: String,
    pub account: String,
    pub self_name: String,
    pub self_ips: Vec<String>,
    pub peers: Vec<SnapshotPeer>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct AccountRecord {
    label: Option<String>,
    snapshot: Option<Snapshot>,
    /// A control-plane API credential is stored in the OS keychain for this account (never the secret itself).
    #[serde(default)]
    api_enabled: bool,
    /// The control server last seen for this account while it was connected (normalised). Absent until observed.
    #[serde(default)]
    control_url: Option<String>,
    /// Admin layer: whether an admin credential exists and which capabilities are on (flags only).
    #[serde(default)]
    admin: AdminSettings,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct AccountsFile {
    version: u32,
    accounts: HashMap<String, AccountRecord>,
}

/// What the UI needs to render one account row.
#[derive(Debug, Clone, Serialize)]
pub struct AccountView {
    pub key: String,
    pub id: String,
    pub nickname: String,
    pub tailnet: String,
    pub account: String,
    pub selected: bool,
    pub label: Option<String>,
    pub synced_at: Option<i64>,
    pub device_count: usize,
    pub online_count: usize,
    /// Live device list for this account via the Tailscale API (a credential is stored).
    pub api_enabled: bool,
    /// Source of the stored snapshot ("local" or "api").
    pub snapshot_source: Option<String>,
    /// Which control server the account signs in to (Tailscale's own service or a custom one such as Headscale).
    pub control: ControlServer,
    /// Tailscale admin-console shortcuts; `None` for a custom control server, where they would point at the wrong place.
    pub admin_console: Option<AdminConsole>,
    /// Why the Tailscale API live view cannot be used for this account (custom control server); `None` when it can.
    pub live_view_blocked: Option<String>,
}

fn snapshot_peer(p: &TailscalePeer) -> SnapshotPeer {
    SnapshotPeer {
        host_name: p.host_name.clone(),
        dns_name: p.dns_name.clone(),
        os: p.os.clone(),
        tailscale_ips: p.tailscale_ips.clone().unwrap_or_default(),
        tags: p.tags.clone().unwrap_or_default(),
        primary_routes: p.primary_routes.clone().unwrap_or_default(),
        online: p.online == Some(true),
        exit_node_option: p.exit_node_option == Some(true),
        expired: p.expired == Some(true),
        key_expiry: p.key_expiry.clone(),
        last_seen: p.last_seen.clone(),
    }
}

/// Builds a snapshot of the active account from a live status. Returns None unless the daemon is
/// running and the account can be identified, so a stopped or signed-out state never overwrites a
/// good snapshot with an empty one.
pub fn snapshot_from_status(status: &TailscaleStatus) -> Option<(String, Snapshot)> {
    if status.backend_state != "Running" {
        return None;
    }
    let tailnet = status.current_tailnet.as_ref()?.name.clone();
    let me = status.self_node.as_ref()?;
    let account = status
        .user
        .as_ref()?
        .get(&me.user_id?.to_string())?
        .login_name
        .clone();

    let mut peers: Vec<SnapshotPeer> = status
        .peer
        .as_ref()
        .map(|m| m.values().map(snapshot_peer).collect())
        .unwrap_or_default();
    peers.sort_by_key(|p| p.host_name.to_lowercase());

    let key = account_key(&tailnet, &account);
    Some((
        key,
        Snapshot {
            source: local_source(),
            taken_at: chrono::Utc::now().timestamp_millis(),
            tailnet,
            account,
            self_name: me.host_name.clone(),
            self_ips: me.tailscale_ips.clone().unwrap_or_default(),
            peers,
        },
    ))
}

#[derive(Clone)]
pub struct AccountStore {
    path: Option<PathBuf>,
    data: Arc<Mutex<AccountsFile>>,
    last_saved: Arc<Mutex<HashMap<String, i64>>>,
}

impl AccountStore {
    /// Loads the store from `path`; a missing or unreadable file starts empty.
    pub fn load(path: Option<PathBuf>) -> Self {
        let raw = path.as_ref().and_then(|p| std::fs::read_to_string(p).ok());
        let data = match raw.as_deref().map(serde_json::from_str::<AccountsFile>) {
            Some(Ok(d)) => d,
            Some(Err(_)) => {
                // Unreadable store: keep the file as .bak so labels and flags are not silently lost on the next write.
                if let Some(p) = &path {
                    let _ = std::fs::copy(p, p.with_extension("json.bak"));
                }
                AccountsFile::default()
            }
            None => AccountsFile::default(),
        };
        Self {
            path,
            data: Arc::new(Mutex::new(data)),
            last_saved: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    fn persist(&self, data: &AccountsFile) -> Result<(), String> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let json = serde_json::to_string_pretty(data).map_err(|e| e.to_string())?;
        // Write-then-rename so a crash can never leave a half-written store behind.
        let tmp = path.with_extension("json.tmp");
        write_private_file(&tmp, &json).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, path).map_err(|e| e.to_string())
    }

    /// Records the active account's devices. Throttled per account unless `force`.
    /// Returns whether a snapshot was written.
    pub fn maybe_snapshot(&self, status: &TailscaleStatus, force: bool) -> Result<bool, String> {
        let Some((key, snap)) = snapshot_from_status(status) else {
            return Ok(false);
        };
        let now = snap.taken_at;
        {
            let last = self.last_saved.lock();
            if !force && last.get(&key).is_some_and(|t| now - t < SNAPSHOT_INTERVAL_MS) {
                return Ok(false);
            }
        }
        let mut data = self.data.lock();
        data.version = 1;
        data.accounts.entry(key.clone()).or_default().snapshot = Some(snap);
        self.persist(&data)?;
        self.last_saved.lock().insert(key, now);
        Ok(true)
    }

    pub fn views(&self, profiles: &[Profile]) -> Vec<AccountView> {
        let data = self.data.lock();
        profiles
            .iter()
            .map(|p| {
                let key = account_key(&p.tailnet, &p.account);
                let rec = data.accounts.get(&key);
                let snap = rec.and_then(|r| r.snapshot.as_ref());
                let control = describe(rec.and_then(|r| r.control_url.as_deref()));
                AccountView {
                    key,
                    id: p.id.clone(),
                    nickname: p.nickname.clone(),
                    tailnet: p.tailnet.clone(),
                    account: p.account.clone(),
                    selected: p.selected,
                    label: rec.and_then(|r| r.label.clone()),
                    synced_at: snap.map(|s| s.taken_at),
                    device_count: snap.map(|s| s.peers.len()).unwrap_or(0),
                    online_count: snap
                        .map(|s| s.peers.iter().filter(|p| p.online).count())
                        .unwrap_or(0),
                    api_enabled: rec.is_some_and(|r| r.api_enabled),
                    snapshot_source: snap.map(|s| s.source.clone()),
                    admin_console: admin_console(&control),
                    live_view_blocked: live_view_blocked(&control),
                    control,
                }
            })
            .collect()
    }

    /// Remembers the control server of the connected account. The daemon reports it only for the
    /// active account (`ControlURL` in the preferences), so it is learned while an account is active and
    /// kept for the time it is not. Returns whether anything changed.
    pub fn observe_control(&self, profiles: &[Profile], reported_url: &str) -> Result<bool, String> {
        let Some(active) = profiles.iter().find(|p| p.selected) else {
            return Ok(false);
        };
        let key = account_key(&active.tailnet, &active.account);
        let url = normalize_reported(reported_url);
        let mut data = self.data.lock();
        if data.accounts.get(&key).and_then(|r| r.control_url.as_deref()) == Some(url.as_str()) {
            return Ok(false);
        }
        data.version = 1;
        data.accounts.entry(key).or_default().control_url = Some(url);
        self.persist(&data).map(|_| true)
    }

    /// The control server known for an account key (unknown servers report `known: false`).
    pub fn control_server(&self, key: &str) -> ControlServer {
        describe(self.data.lock().accounts.get(key).and_then(|r| r.control_url.as_deref()))
    }

    pub fn snapshots(&self) -> HashMap<String, Snapshot> {
        self.data
            .lock()
            .accounts
            .iter()
            .filter_map(|(k, r)| r.snapshot.clone().map(|s| (k.clone(), s)))
            .collect()
    }

    /// Sets (or, when blank, clears) the friendly name shown for an account.
    pub fn set_label(&self, key: &str, label: &str) -> Result<(), String> {
        let label: String = label.trim().chars().take(MAX_LABEL_CHARS).collect();
        let mut data = self.data.lock();
        data.version = 1;
        let rec = data.accounts.entry(key.to_string()).or_default();
        rec.label = if label.is_empty() { None } else { Some(label) };
        self.persist(&data)
    }

    /// Records whether an API credential exists for the account (the secret itself lives in the keychain).
    pub fn set_api_enabled(&self, key: &str, on: bool) -> Result<(), String> {
        let mut data = self.data.lock();
        data.version = 1;
        data.accounts.entry(key.to_string()).or_default().api_enabled = on;
        self.persist(&data)
    }

    /// Admin-layer flags of one account (all off when nothing is stored).
    pub fn admin_settings(&self, key: &str) -> AdminSettings {
        self.data.lock().accounts.get(key).map(|r| r.admin.normalized()).unwrap_or_default()
    }

    /// Stores the admin-layer flags of one account (normalised: no capability without a credential
    /// and "read"). Flags only; the credential itself is in the OS keychain.
    pub fn set_admin_settings(&self, key: &str, settings: AdminSettings) -> Result<AdminSettings, String> {
        let settings = settings.normalized();
        let mut data = self.data.lock();
        data.version = 1;
        data.accounts.entry(key.to_string()).or_default().admin = settings;
        self.persist(&data)?;
        Ok(settings)
    }

    /// Every account with admin flags that say a credential exists, and those flags.
    pub fn admin_accounts(&self) -> Vec<(String, AdminSettings)> {
        let data = self.data.lock();
        let mut v: Vec<(String, AdminSettings)> =
            data.accounts.iter().filter(|(_, r)| r.admin.credential).map(|(k, r)| (k.clone(), r.admin.normalized())).collect();
        v.sort_by(|a, b| a.0.cmp(&b.0));
        v
    }

    /// Stores a device list read through the API as the account's snapshot.
    pub fn save_api_snapshot(&self, key: &str, tailnet: &str, account: &str, peers: Vec<SnapshotPeer>) -> Result<(), String> {
        let mut data = self.data.lock();
        data.version = 1;
        data.accounts.entry(key.to_string()).or_default().snapshot = Some(Snapshot {
            source: "api".to_string(),
            taken_at: chrono::Utc::now().timestamp_millis(),
            tailnet: tailnet.to_string(),
            account: account.to_string(),
            self_name: String::new(),
            self_ips: Vec::new(),
            peers,
        });
        self.persist(&data)
    }

    /// Drops everything stored for an account (after it is removed from this device).
    pub fn forget(&self, key: &str) -> Result<(), String> {
        let mut data = self.data.lock();
        data.accounts.remove(key);
        self.last_saved.lock().remove(key);
        self.persist(&data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status_json(backend: &str, login: &str, tailnet: &str) -> TailscaleStatus {
        let raw = format!(
            r#"{{
              "BackendState": "{backend}",
              "CurrentTailnet": {{ "Name": "{tailnet}", "MagicDNSSuffix": "x.ts.net", "MagicDNSEnabled": true }},
              "Self": {{ "ID": "s", "PublicKey": "k", "HostName": "me", "DNSName": "me.x.ts.net.", "OS": "linux", "UserID": 7, "TailscaleIPs": ["100.64.0.1"] }},
              "User": {{ "7": {{ "ID": 7, "LoginName": "{login}", "DisplayName": "Me" }} }},
              "Peer": {{
                "a": {{ "ID": "a", "PublicKey": "ka", "HostName": "Zed", "DNSName": "zed.x.ts.net.", "OS": "macOS", "Online": true, "TailscaleIPs": ["100.64.0.2"] }},
                "b": {{ "ID": "b", "PublicKey": "kb", "HostName": "alpha", "DNSName": "alpha.x.ts.net.", "OS": "linux", "Online": false, "Tags": ["tag:server"] }}
              }}
            }}"#
        );
        serde_json::from_str(&raw).expect("status fixture parses")
    }

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("tailscale-manager-test-{}-{}", std::process::id(), name))
    }

    #[test]
    fn parses_real_json_shape() {
        let raw = r#"[{"id":"5708","nickname":"a@example.com","tailnet":"a@example.com","account":"a@example.com","selected":true},
                      {"id":"9001","nickname":"Acme","tailnet":"acme.org","account":"b@acme.org","selected":false}]"#;
        let p = parse_profiles_json(raw).unwrap();
        assert_eq!(p.len(), 2);
        assert!(p[0].selected && !p[1].selected);
        assert_eq!(p[1].tailnet, "acme.org");
        assert!(parse_profiles_json("not json").is_err());
    }

    #[test]
    fn parses_text_table_with_active_marker() {
        let raw = "ID    Tailnet            Account\n5708  a@example.com  a@example.com*\n9001  acme.org  b@acme.org\n";
        let p = parse_profiles_text(raw);
        assert_eq!(p.len(), 2);
        assert!(p[0].selected);
        assert_eq!(p[0].account, "a@example.com");
        assert!(!p[1].selected);
        assert_eq!(p[1].id, "9001");
    }

    #[test]
    fn snapshot_requires_running_and_identifiable_account() {
        let s = status_json("Running", "me@example.com", "example.com");
        let (key, snap) = snapshot_from_status(&s).unwrap();
        assert_eq!(key, "example.com|me@example.com");
        assert_eq!(snap.peers.len(), 2);
        assert_eq!(snap.peers[0].host_name, "alpha", "peers are sorted case-insensitively");
        assert_eq!(snap.peers[0].tags, vec!["tag:server".to_string()]);
        assert!(snapshot_from_status(&status_json("Stopped", "me@example.com", "example.com")).is_none());
    }

    #[test]
    fn store_throttles_persists_labels_and_forgets() {
        let path = temp_path("store.json");
        let _ = std::fs::remove_file(&path);
        let store = AccountStore::load(Some(path.clone()));
        let s = status_json("Running", "me@example.com", "example.com");

        assert!(store.maybe_snapshot(&s, false).unwrap(), "first snapshot is written");
        assert!(!store.maybe_snapshot(&s, false).unwrap(), "second is throttled");
        assert!(store.maybe_snapshot(&s, true).unwrap(), "force bypasses the throttle");

        let profiles = vec![Profile {
            id: "1".into(),
            nickname: "n".into(),
            tailnet: "example.com".into(),
            account: "me@example.com".into(),
            selected: true,
        }];
        store.set_label("example.com|me@example.com", "  Personal  ").unwrap();
        let v = store.views(&profiles);
        assert_eq!(v[0].label.as_deref(), Some("Personal"));
        assert_eq!((v[0].device_count, v[0].online_count), (2, 1));

        // A fresh store loads what was persisted.
        let again = AccountStore::load(Some(path.clone()));
        assert_eq!(again.views(&profiles)[0].label.as_deref(), Some("Personal"));
        assert_eq!(again.snapshots().len(), 1);

        again.set_label("example.com|me@example.com", "   ").unwrap();
        assert!(again.views(&profiles)[0].label.is_none(), "blank label clears it");
        again.forget("example.com|me@example.com").unwrap();
        assert!(again.snapshots().is_empty());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn admin_flags_persist_normalised_and_old_files_still_load() {
        let path = temp_path("admin-flags.json");
        // An accounts.json written before the admin layer existed has no `admin` field.
        std::fs::write(&path, r#"{"version":1,"accounts":{"a.org|x@a.org":{"label":"A"}}}"#).unwrap();
        let store = AccountStore::load(Some(path.clone()));
        assert_eq!(store.admin_settings("a.org|x@a.org"), AdminSettings::default());
        assert!(store.admin_accounts().is_empty());

        // Capabilities without a credential are dropped; with one they are kept and persisted.
        let want = AdminSettings { credential: false, read: true, approve_routes: true, propose_policy: true, devices: true };
        assert_eq!(store.set_admin_settings("a.org|x@a.org", want).unwrap(), AdminSettings::default());
        let on = AdminSettings { credential: true, read: true, approve_routes: true, propose_policy: false, devices: false };
        store.set_admin_settings("a.org|x@a.org", on).unwrap();
        let again = AccountStore::load(Some(path.clone()));
        assert_eq!(again.admin_settings("a.org|x@a.org"), on);
        assert_eq!(again.admin_accounts().len(), 1);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("approve_routes") && !text.to_lowercase().contains("secret"));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn api_snapshots_and_flag_round_trip() {
        let store = AccountStore::load(None);
        let key = account_key("acme.org", "a@acme.org");
        let p = Profile { id: "9".into(), nickname: "".into(), tailnet: "acme.org".into(), account: "a@acme.org".into(), selected: false };
        assert!(!store.views(std::slice::from_ref(&p))[0].api_enabled);
        store.set_api_enabled(&key, true).unwrap();
        let peer = SnapshotPeer {
            host_name: "db".into(), dns_name: "db.acme.ts.net.".into(), os: "linux".into(), tailscale_ips: vec![], tags: vec![],
            primary_routes: vec![], online: true, exit_node_option: false, expired: false, key_expiry: None, last_seen: None,
        };
        store.save_api_snapshot(&key, "acme.org", "a@acme.org", vec![peer]).unwrap();
        let v = &store.views(&[p])[0];
        assert!(v.api_enabled);
        assert_eq!((v.device_count, v.online_count), (1, 1));
        assert_eq!(v.snapshot_source.as_deref(), Some("api"));
        assert_eq!(store.snapshots()[&key].source, "api");
    }

    #[test]
    fn control_server_is_learned_from_the_active_account_and_kept() {
        let path = temp_path("control.json");
        let _ = std::fs::remove_file(&path);
        let store = AccountStore::load(Some(path.clone()));
        let hs = Profile { id: "7".into(), nickname: "".into(), tailnet: "home".into(), account: "me@hs.example.com".into(), selected: true };
        let ts = Profile { id: "8".into(), nickname: "".into(), tailnet: "example.com".into(), account: "me@example.com".into(), selected: false };

        // Nothing observed yet: unknown, and the Tailscale shortcuts stay available.
        let v = store.views(&[hs.clone(), ts.clone()]);
        assert!(!v[0].control.known && v[0].admin_console.is_some() && v[0].live_view_blocked.is_none());

        assert!(store.observe_control(&[hs.clone(), ts.clone()], "https://Headscale.example.com/").unwrap());
        assert!(!store.observe_control(&[hs.clone(), ts.clone()], "https://headscale.example.com").unwrap(), "unchanged: no write");
        let v = store.views(&[hs.clone(), ts.clone()]);
        assert!(v[0].control.known && v[0].control.custom);
        assert_eq!(v[0].control.host, "headscale.example.com");
        assert!(v[0].admin_console.is_none(), "no login.tailscale.com shortcuts for a custom server");
        assert!(v[0].live_view_blocked.as_deref().unwrap().contains("headscale.example.com"));
        assert!(!v[1].control.known, "the other account is still unknown");

        // Switching: the other account becomes active and reports Tailscale's default; the first keeps its server.
        let (hs_off, ts_on) = (Profile { selected: false, ..hs.clone() }, Profile { selected: true, ..ts.clone() });
        assert!(store.observe_control(&[hs_off.clone(), ts_on.clone()], "").unwrap());
        let v = store.views(&[hs_off.clone(), ts_on.clone()]);
        assert!(v[0].control.custom && v[1].control.known && !v[1].control.custom);
        assert!(v[1].admin_console.is_some());
        assert!(store.control_server(&account_key("home", "me@hs.example.com")).custom);

        // Persisted, and forgotten with the account.
        let again = AccountStore::load(Some(path.clone()));
        assert!(again.views(std::slice::from_ref(&hs_off))[0].control.custom);
        again.forget(&account_key("home", "me@hs.example.com")).unwrap();
        assert!(!again.views(&[hs_off])[0].control.known);
        assert!(!again.observe_control(&[], "https://x.example.com").unwrap(), "no active account: nothing recorded");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn labels_are_length_limited() {
        let store = AccountStore::load(None);
        store.set_label("k", &"x".repeat(200)).unwrap();
        let p = Profile { id: "1".into(), nickname: "".into(), tailnet: "t".into(), account: "a".into(), selected: false };
        store.set_label(&account_key("t", "a"), &"y".repeat(200)).unwrap();
        assert_eq!(store.views(&[p])[0].label.as_deref().map(|l| l.chars().count()), Some(MAX_LABEL_CHARS));
    }
}
