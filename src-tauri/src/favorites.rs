// ./src-tauri/src/favorites.rs
/*
 * Favourite (pinned) devices, kept locally. A device is identified by its stable node ID, so renaming it
 * or changing its address does not lose the star. Persisted as `favorites.json` in the app config
 * directory (owner-only, atomic write; node IDs only, no names, addresses or keys). It is a separate
 * file from settings.json on purpose: the settings page saves the whole settings object, which would
 * otherwise overwrite a star set a moment earlier.
 */

use crate::mcp_server::write_private_file;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;

/// A generous bound: a tailnet this size would not be browsed by starring devices.
pub const MAX_FAVORITES: usize = 500;

#[derive(Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
struct File {
    devices: Vec<String>,
}

/// Stable node IDs look like `nABC123CNTRL`; accept only that shape so nothing odd is stored.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

#[derive(Clone)]
pub struct FavoritesStore {
    path: Option<PathBuf>,
    data: Arc<Mutex<Vec<String>>>,
}

impl FavoritesStore {
    /// Loads from `path`; a missing or unreadable file means no favourites.
    pub fn load(path: Option<PathBuf>) -> Self {
        let mut devices = path
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str::<File>(&s).ok())
            .map(|f| f.devices)
            .unwrap_or_default();
        devices.retain(|d| valid_id(d));
        let mut seen = std::collections::HashSet::new();
        devices.retain(|d| seen.insert(d.clone()));
        devices.truncate(MAX_FAVORITES);
        Self { path, data: Arc::new(Mutex::new(devices)) }
    }

    pub fn list(&self) -> Vec<String> {
        self.data.lock().clone()
    }

    /// Stars or unstars a device and returns the new list. Starring twice is harmless.
    pub fn set(&self, id: &str, favorite: bool) -> Result<Vec<String>, String> {
        if !valid_id(id) {
            return Err("Invalid device ID".to_string());
        }
        let mut data = self.data.lock();
        let before = data.clone();
        data.retain(|d| d != id);
        if favorite {
            if data.len() >= MAX_FAVORITES {
                *data = before;
                return Err(format!("At most {} favourite devices are supported", MAX_FAVORITES));
            }
            data.push(id.to_string());
        }
        if *data != before
            && let Err(e) = self.persist(&data)
        {
            *data = before;
            return Err(e);
        }
        Ok(data.clone())
    }

    fn persist(&self, devices: &[String]) -> Result<(), String> {
        let Some(path) = &self.path else { return Ok(()) };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let json = serde_json::to_string_pretty(&File { devices: devices.to_vec() }).map_err(|e| e.to_string())?;
        let tmp = path.with_extension("json.tmp");
        write_private_file(&tmp, &json).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, path).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("tailscale-manager-favorites-{}-{}.json", tag, std::process::id()));
        let _ = std::fs::remove_file(&p);
        p
    }

    #[test]
    fn star_and_unstar_persist_and_reload() {
        let path = temp("roundtrip");
        let store = FavoritesStore::load(Some(path.clone()));
        assert!(store.list().is_empty());
        assert_eq!(store.set("nAAA", true).unwrap(), ["nAAA"]);
        assert_eq!(store.set("nBBB", true).unwrap(), ["nAAA", "nBBB"]);
        assert_eq!(store.set("nAAA", true).unwrap(), ["nBBB", "nAAA"], "starring again is harmless");
        assert_eq!(FavoritesStore::load(Some(path.clone())).list(), ["nBBB", "nAAA"]);
        assert_eq!(store.set("nBBB", false).unwrap(), ["nAAA"]);
        assert_eq!(store.set("nZZZ", false).unwrap(), ["nAAA"], "unstarring an unknown device is harmless");
        assert_eq!(FavoritesStore::load(Some(path.clone())).list(), ["nAAA"]);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn rejects_odd_ids_and_cleans_a_hand_edited_file() {
        let store = FavoritesStore::load(None);
        assert!(store.set("", true).is_err());
        assert!(store.set("has space", true).is_err());
        assert!(store.set("../etc", true).is_err());
        assert!(store.set(&"x".repeat(65), true).is_err());
        let path = temp("dirty");
        std::fs::write(&path, r#"{"devices": ["nOK", "bad id", "nOK", "n2"], "extra": 1}"#).unwrap();
        assert_eq!(FavoritesStore::load(Some(path.clone())).list(), ["nOK", "n2"]);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn corrupt_file_means_no_favourites() {
        let path = temp("corrupt");
        std::fs::write(&path, "{not json").unwrap();
        assert!(FavoritesStore::load(Some(path.clone())).list().is_empty());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn the_list_is_bounded() {
        let store = FavoritesStore::load(None);
        for n in 0..MAX_FAVORITES {
            store.set(&format!("n{n}"), true).unwrap();
        }
        assert!(store.set("nOneTooMany", true).is_err());
        assert_eq!(store.list().len(), MAX_FAVORITES);
        assert!(store.set("n0", false).is_ok(), "unstarring still works at the limit");
    }

    #[test]
    fn file_is_owner_only_and_holds_ids_only() {
        let path = temp("private");
        let store = FavoritesStore::load(Some(path.clone()));
        store.set("nPRIVATE1", true).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("nPRIVATE1") && text.contains("devices"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o077, 0, "no access for group or others");
        }
        let _ = std::fs::remove_file(&path);
    }
}
