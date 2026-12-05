// ./src-tauri/src/credentials.rs
// (the lead removes this dead_code allowance when the module is wired into lib.rs)
//! Secure storage for Tailscale API credentials in the operating system keychain.
//!
//! - macOS: Keychain (`apple-native-keyring-store`)
//! - Windows: Credential Manager (`windows-native-keyring-store`)
//! - Linux / BSD: Secret Service over D-Bus, through the pure-Rust zbus client
//!   (`zbus-secret-service-keyring-store`), so building needs no `libdbus` / `libsecret` /
//!   OpenSSL development packages. At run time a Secret Service provider (GNOME Keyring, KeePassXC,
//!   KDE Wallet, ...) must be running; if none is, every operation fails with
//!   [`CredentialError::Unavailable`] and the app keeps working without stored credentials.
//!
//! The store keeps one secret string per account key (see [`Credential::to_secret_string`]). All
//! trait methods are synchronous and may block (D-Bus round trips, or an unlock prompt from the
//! keyring): call them from `tokio::task::spawn_blocking` or a plain thread, never directly on an
//! async worker. Error text never contains a secret.

#[cfg(test)]
use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use keyring_core::Entry;
use parking_lot::Mutex;

use crate::tsapi::Credential;

/// Keychain "service" name under which every entry is stored; the account key is the "user".
pub const SERVICE_NAME: &str = "com.imyourboyroy.tailscale-manager";

/// Why a credential operation failed. `Display` is user presentable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CredentialError {
    /// No usable keychain: no Secret Service running, access denied, locked and dismissed, or an
    /// unsupported platform. Callers should degrade to "credentials cannot be saved".
    Unavailable(String),
    /// The keychain answered but the operation failed.
    Failed(String),
    /// An entry exists but is not a credential written by this app.
    Corrupt,
    /// The account key was empty.
    InvalidKey,
}

impl fmt::Display for CredentialError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CredentialError::Unavailable(why) => write!(
                f,
                "The system keychain is not available ({why}). Start a keyring service such as \
                 GNOME Keyring or KeePassXC, then try again."
            ),
            CredentialError::Failed(why) => write!(f, "The system keychain reported an error: {why}"),
            CredentialError::Corrupt => f.write_str(
                "The saved credential could not be read. Remove it and enter it again.",
            ),
            CredentialError::InvalidKey => f.write_str("The account key is empty."),
        }
    }
}

impl std::error::Error for CredentialError {}

impl From<CredentialError> for String {
    fn from(e: CredentialError) -> String {
        e.to_string()
    }
}

/// Maps a keyring error. These errors describe the platform failure, never the secret.
fn map_keyring_error(e: keyring_core::Error) -> CredentialError {
    use keyring_core::Error as E;
    match e {
        E::PlatformFailure(err) => CredentialError::Unavailable(err.to_string()),
        E::NoStorageAccess(err) => CredentialError::Unavailable(err.to_string()),
        E::NoDefaultStore => CredentialError::Unavailable("no credential store".to_string()),
        E::NotSupportedByStore(_) => {
            CredentialError::Unavailable("not supported on this system".to_string())
        }
        E::BadEncoding(_) | E::BadDataFormat(_, _) | E::BadStoreFormat(_) => {
            CredentialError::Corrupt
        }
        E::Invalid(attr, why) => CredentialError::Failed(format!("invalid {attr}: {why}")),
        E::TooLong(attr, max) => CredentialError::Failed(format!("{attr} is longer than {max}")),
        E::Ambiguous(_) => CredentialError::Failed("several matching entries exist".to_string()),
        // `NoEntry` is handled by callers; anything newly added is surfaced generically.
        other => CredentialError::Failed(other.to_string()),
    }
}

/// Where credentials live, keyed by account key (`accounts::account_key`).
pub trait CredentialStore: Send + Sync {
    /// `Ok(None)` when nothing is stored for the key.
    fn get(&self, account_key: &str) -> Result<Option<Credential>, CredentialError>;
    /// Stores or replaces the credential.
    fn set(&self, account_key: &str, credential: &Credential) -> Result<(), CredentialError>;
    /// Removes the credential; succeeds when there was none.
    fn delete(&self, account_key: &str) -> Result<(), CredentialError>;
}

fn check_key(account_key: &str) -> Result<(), CredentialError> {
    if account_key.trim().is_empty() {
        Err(CredentialError::InvalidKey)
    } else {
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------------
// OS keychain
// ---------------------------------------------------------------------------------------------

/// Opens the platform's native store.
fn open_platform_store() -> Result<Arc<keyring_core::CredentialStore>, CredentialError> {
    #[cfg(target_os = "macos")]
    {
        let store = apple_native_keyring_store::keychain::Store::new().map_err(map_keyring_error)?;
        Ok(store)
    }
    #[cfg(target_os = "windows")]
    {
        let store = windows_native_keyring_store::Store::new().map_err(map_keyring_error)?;
        Ok(store)
    }
    #[cfg(all(
        unix,
        not(any(target_os = "macos", target_os = "ios", target_os = "android"))
    ))]
    {
        let store = zbus_secret_service_keyring_store::Store::new().map_err(map_keyring_error)?;
        Ok(store)
    }
    #[cfg(not(any(
        target_os = "macos",
        target_os = "windows",
        all(
            unix,
            not(any(target_os = "macos", target_os = "ios", target_os = "android"))
        )
    )))]
    {
        Err(CredentialError::Unavailable(
            "this platform has no supported keychain".to_string(),
        ))
    }
}

/// Keychain-backed store. The native store is opened lazily and re-opened on every call until it
/// succeeds, so starting a keyring service after the app does not require a restart (unlike the
/// `keyring` crate's one-time default-store initialisation, which caches a failure).
pub struct KeyringStore {
    service: String,
    store: Mutex<Option<Arc<keyring_core::CredentialStore>>>,
}

impl fmt::Debug for KeyringStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KeyringStore")
            .field("service", &self.service)
            .field("open", &self.store.lock().is_some())
            .finish()
    }
}

impl Default for KeyringStore {
    fn default() -> Self {
        Self::new()
    }
}

impl KeyringStore {
    /// The OS keychain under [`SERVICE_NAME`].
    pub fn new() -> Self {
        KeyringStore {
            service: SERVICE_NAME.to_string(),
            store: Mutex::new(None),
        }
    }

    /// Backed by an explicit `keyring-core` store and service name (tests use the mock store).
    #[cfg(test)]
    pub fn with_store(service: &str, store: Arc<keyring_core::CredentialStore>) -> Self {
        KeyringStore {
            service: service.to_string(),
            store: Mutex::new(Some(store)),
        }
    }

    fn entry(&self, account_key: &str) -> Result<Entry, CredentialError> {
        check_key(account_key)?;
        let store = {
            let mut guard = self.store.lock();
            if guard.is_none() {
                *guard = Some(open_platform_store()?);
            }
            guard.as_ref().cloned()
        };
        let store = store.ok_or_else(|| CredentialError::Unavailable("no credential store".into()))?;
        Entry::new_in_store(&store, &self.service, account_key).map_err(map_keyring_error)
    }
}

impl CredentialStore for KeyringStore {
    fn get(&self, account_key: &str) -> Result<Option<Credential>, CredentialError> {
        let entry = self.entry(account_key)?;
        match entry.get_password() {
            Ok(secret) => Credential::from_secret_string(&secret)
                .map(Some)
                .map_err(|_| CredentialError::Corrupt),
            Err(keyring_core::Error::NoEntry) => Ok(None),
            Err(e) => Err(map_keyring_error(e)),
        }
    }

    fn set(&self, account_key: &str, credential: &Credential) -> Result<(), CredentialError> {
        let entry = self.entry(account_key)?;
        entry
            .set_password(&credential.to_secret_string())
            .map_err(map_keyring_error)
    }

    fn delete(&self, account_key: &str) -> Result<(), CredentialError> {
        let entry = self.entry(account_key)?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
            Err(e) => Err(map_keyring_error(e)),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// In-memory store (tests, and a fallback when no keychain exists if the caller chooses so)
// ---------------------------------------------------------------------------------------------

/// Process-local store. Holds the same serialized secret strings as the keychain implementation.
#[derive(Default)]
#[cfg(test)]
pub struct MemoryStore {
    items: Mutex<HashMap<String, String>>,
}

#[cfg(test)]
impl fmt::Debug for MemoryStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MemoryStore")
            .field("entries", &self.items.lock().len())
            .finish()
    }
}

#[cfg(test)]
impl MemoryStore {
    pub fn new() -> Self {
        Self::default()
    }
}

#[cfg(test)]
impl CredentialStore for MemoryStore {
    fn get(&self, account_key: &str) -> Result<Option<Credential>, CredentialError> {
        check_key(account_key)?;
        match self.items.lock().get(account_key) {
            Some(s) => Credential::from_secret_string(s)
                .map(Some)
                .map_err(|_| CredentialError::Corrupt),
            None => Ok(None),
        }
    }

    fn set(&self, account_key: &str, credential: &Credential) -> Result<(), CredentialError> {
        check_key(account_key)?;
        self.items
            .lock()
            .insert(account_key.to_string(), credential.to_secret_string());
        Ok(())
    }

    fn delete(&self, account_key: &str) -> Result<(), CredentialError> {
        check_key(account_key)?;
        self.items.lock().remove(account_key);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> Credential {
        Credential::ApiKey("tskey-api-kSECRETSECRET1-VERYSECRETVALUE".into())
    }

    fn oauth() -> Credential {
        Credential::OAuthClient {
            client_id: "k9ABCDEFCNTRL".into(),
            client_secret: "tskey-client-k9ABCDEFCNTRL-SUPERSECRET".into(),
        }
    }

    /// The same behaviour must hold for every implementation.
    fn exercise(store: &dyn CredentialStore) {
        let a = "example.com|alice@example.com";
        let b = "bob@example.org|bob@example.org";
        assert_eq!(store.get(a).unwrap(), None);
        store.set(a, &key()).unwrap();
        store.set(b, &oauth()).unwrap();
        assert_eq!(store.get(a).unwrap(), Some(key()));
        assert_eq!(store.get(b).unwrap(), Some(oauth()));
        // Overwrite.
        store.set(a, &oauth()).unwrap();
        assert_eq!(store.get(a).unwrap(), Some(oauth()));
        // Delete is idempotent and isolated per key.
        store.delete(a).unwrap();
        store.delete(a).unwrap();
        assert_eq!(store.get(a).unwrap(), None);
        assert_eq!(store.get(b).unwrap(), Some(oauth()));
        // Empty keys are refused.
        assert_eq!(store.get(" ").unwrap_err(), CredentialError::InvalidKey);
        assert_eq!(store.set("", &key()).unwrap_err(), CredentialError::InvalidKey);
        assert_eq!(store.delete("").unwrap_err(), CredentialError::InvalidKey);
    }

    #[test]
    fn memory_store_behaves() {
        exercise(&MemoryStore::new());
    }

    #[test]
    fn keyring_store_behaves_against_the_mock_store() {
        let mock = keyring_core::mock::Store::new().unwrap();
        exercise(&KeyringStore::with_store("test-service", mock));
    }

    #[test]
    fn keyring_store_reads_what_a_raw_entry_wrote_and_flags_foreign_data() {
        let mock = keyring_core::mock::Store::new().unwrap();
        let store = KeyringStore::with_store("svc", mock.clone());
        store.set("k", &key()).unwrap();
        let raw = Entry::new_in_store(&(mock.clone() as Arc<keyring_core::CredentialStore>), "svc", "k")
            .unwrap();
        assert_eq!(raw.get_password().unwrap(), key().to_secret_string());

        raw.set_password("not a credential written by this app").unwrap();
        let err = store.get("k").unwrap_err();
        assert_eq!(err, CredentialError::Corrupt);
        assert!(!err.to_string().contains("not a credential"));
    }

    #[test]
    fn keychain_errors_map_to_unavailable_and_never_carry_secrets() {
        let mock = keyring_core::mock::Store::new().unwrap();
        let store = KeyringStore::with_store("svc", mock);
        let e = map_keyring_error(keyring_core::Error::NoDefaultStore);
        assert!(matches!(e, CredentialError::Unavailable(_)));
        assert!(e.to_string().contains("keychain is not available"));
        let e = map_keyring_error(keyring_core::Error::NoStorageAccess(
            "locked".to_string().into(),
        ));
        assert!(matches!(e, CredentialError::Unavailable(_)));
        let e = map_keyring_error(keyring_core::Error::BadEncoding(b"tskey-api-SECRET".to_vec()));
        assert_eq!(e, CredentialError::Corrupt);
        assert!(!format!("{e:?}{e}").contains("SECRET"));
        drop(store);
    }

    #[test]
    fn debug_of_stores_has_no_secrets() {
        let mem = MemoryStore::new();
        mem.set("k", &key()).unwrap();
        assert!(!format!("{mem:?}").contains("SECRET"));
        let mock = keyring_core::mock::Store::new().unwrap();
        let ks = KeyringStore::with_store("svc", mock);
        ks.set("k", &key()).unwrap();
        assert!(!format!("{ks:?}").contains("SECRET"));
    }

    /// Real keychain round trip. Writes (and removes) one entry under a throwaway account key in the
    /// user's actual keychain; run manually with `cargo test -- --ignored keychain_smoke`.
    #[test]
    #[ignore = "touches the real OS keychain"]
    fn keychain_smoke_round_trip() {
        let store = KeyringStore::new();
        let account = "tailscale-manager-smoke-test|nobody@example.invalid";
        match store.set(account, &key()) {
            Err(CredentialError::Unavailable(why)) => {
                eprintln!("keychain unavailable here (expected on headless hosts): {why}");
                return;
            }
            other => other.unwrap(),
        }
        assert_eq!(store.get(account).unwrap(), Some(key()));
        store.delete(account).unwrap();
        assert_eq!(store.get(account).unwrap(), None);
    }
}
