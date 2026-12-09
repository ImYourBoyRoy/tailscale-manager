// ./src-tauri/src/settings.rs
/*
 * App-level preferences owned by Rust (not by the web layer): launch at login, tray behaviour and
 * which desktop notifications to show. Persisted as JSON in the app config directory with an
 * owner-only atomic write. Tailscale's own preferences live in the daemon and are handled in tailscale.rs.
 */

use crate::mcp_server::write_private_file;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct NotificationPrefs {
    /// A node key (this device or a peer) is about to expire.
    pub key_expiry: bool,
    /// Tailscale connected / disconnected / signed out.
    pub connection: bool,
    /// The exit node in use went offline.
    pub exit_node: bool,
    /// Any peer device came online or went offline (noisy; off by default).
    pub devices: bool,
    /// A new version of Tailscale Manager itself is available.
    pub app_update: bool,
    /// Taildrop files are waiting to be received on this device.
    pub files: bool,
    /// A short "opening" notice when the app is started by hand, since the window can take a moment.
    pub starting: bool,
}

impl Default for NotificationPrefs {
    fn default() -> Self {
        Self { key_expiry: true, connection: true, exit_node: true, devices: false, app_update: true, files: true, starting: true }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct UpdatePrefs {
    /// Look for a new Tailscale Manager release at startup and about twice a day. Only the
    /// release manifest is fetched from GitHub; nothing about this device or tailnet is sent.
    pub check_automatically: bool,
}

impl Default for UpdatePrefs {
    fn default() -> Self {
        Self { check_automatically: true }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct AppSettings {
    /// Start the app when the user logs in (applied through the autostart plugin).
    pub launch_at_login: bool,
    /// When started at login, stay in the tray instead of opening the window.
    pub start_minimized: bool,
    /// Closing the window hides it to the tray instead of quitting. Needs a tray area to be useful.
    pub close_to_tray: bool,
    pub notifications: NotificationPrefs,
    pub updates: UpdatePrefs,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            launch_at_login: false,
            start_minimized: true,
            close_to_tray: false,
            notifications: NotificationPrefs::default(),
            updates: UpdatePrefs::default(),
        }
    }
}

#[derive(Clone)]
pub struct SettingsStore {
    path: Option<PathBuf>,
    data: Arc<Mutex<AppSettings>>,
}

impl SettingsStore {
    /// Loads settings from `path`; a missing or unreadable file yields the defaults.
    pub fn load(path: Option<PathBuf>) -> Self {
        let data = path
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str::<AppSettings>(&s).ok())
            .unwrap_or_default();
        Self { path, data: Arc::new(Mutex::new(data)) }
    }

    pub fn get(&self) -> AppSettings {
        self.data.lock().clone()
    }

    /// Replaces and persists the settings.
    pub fn set(&self, next: AppSettings) -> Result<(), String> {
        let mut data = self.data.lock();
        *data = next;
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let json = serde_json::to_string_pretty(&*data).map_err(|e| e.to_string())?;
        let tmp = path.with_extension("json.tmp");
        write_private_file(&tmp, &json).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, path).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_conservative() {
        let d = AppSettings::default();
        assert!(!d.launch_at_login && !d.close_to_tray);
        assert!(d.start_minimized);
        assert!(d.notifications.key_expiry && d.notifications.connection && d.notifications.exit_node);
        assert!(!d.notifications.devices, "per-device chatter is opt-in");
        assert!(d.notifications.app_update && d.updates.check_automatically);
        assert!(d.notifications.files, "waiting Taildrop files are announced by default");
    }

    #[test]
    fn partial_and_unknown_json_fall_back_to_defaults() {
        let s: AppSettings = serde_json::from_str(r#"{"close_to_tray": true, "mystery": 1}"#).unwrap();
        assert!(s.close_to_tray);
        assert!(s.start_minimized);
        assert!(s.notifications.key_expiry);
        assert!(s.updates.check_automatically, "settings written before updates existed keep the default");
        assert!(s.notifications.app_update);
        assert!(s.notifications.files, "settings written before Taildrop awareness keep the default");
    }

    #[test]
    fn files_preference_round_trips() {
        let s: AppSettings = serde_json::from_str(r#"{"notifications": {"files": false}}"#).unwrap();
        assert!(!s.notifications.files);
        assert!(s.notifications.key_expiry, "the other toggles keep their defaults");
        let json = serde_json::to_value(AppSettings::default()).unwrap();
        assert_eq!(json["notifications"]["files"], serde_json::json!(true));
    }

    #[test]
    fn persists_and_reloads() {
        let path = std::env::temp_dir().join(format!("tailscale-manager-settings-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let store = SettingsStore::load(Some(path.clone()));
        let mut s = store.get();
        s.launch_at_login = true;
        s.notifications.devices = true;
        store.set(s.clone()).unwrap();
        assert_eq!(SettingsStore::load(Some(path.clone())).get(), s);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn corrupt_file_does_not_crash() {
        let path = std::env::temp_dir().join(format!("tailscale-manager-settings-bad-{}.json", std::process::id()));
        std::fs::write(&path, "{not json").unwrap();
        assert_eq!(SettingsStore::load(Some(path.clone())).get(), AppSettings::default());
        let _ = std::fs::remove_file(&path);
    }
}
