// ./src-tauri/src/monitor.rs
/*
 * The single status poller shared by everything: the window, the tray and desktop notifications.
 * It reads Tailscale status on an adaptive cadence (fast while the window is visible, slow in the
 * tray), derives insights, saves account snapshots, sends notifications and pushes `status-update`
 * events to the web layer, so no one else polls the CLI.
 */

use crate::accounts::{AccountStore, AccountView};
use crate::debug_logger::{DebugLogger, LogLevel};
use crate::events::{self, Notice};
use crate::insights::{self, StatusBundle};
use crate::live::{HistoryEntry, Live};
use crate::localapi;
use crate::pending_watch::PendingWatch;
use crate::settings::SettingsStore;
use crate::taildrop::{FilesMonitor, WaitingFile};
use crate::tailscale::TailscaleCli;
use crate::tray;
use crate::tray_menu;
use parking_lot::{Mutex, RwLock};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_notification::NotificationExt;
use tokio::sync::Notify;

const VISIBLE_INTERVAL: Duration = Duration::from_secs(4);
const HIDDEN_INTERVAL: Duration = Duration::from_secs(30);
const ACCOUNTS_INTERVAL: Duration = Duration::from_secs(30);
/// After a LocalAPI failure, use the CLI alone for this long (each failed connect costs time).
const LOCALAPI_COOLDOWN: Duration = Duration::from_secs(60);

type Latest = Option<Result<Arc<StatusBundle>, String>>;

struct Inner {
    latest: RwLock<Latest>,
    prev: Mutex<Option<Arc<StatusBundle>>>,
    memory: Mutex<events::Memory>,
    /// Traffic rates and the history of what happened.
    live: Mutex<Live>,
    /// Policy changes waiting for approval, filed by this process or by an agent's own `--mcp-stdio` one.
    pending: OnceLock<PendingWatch>,
    accounts: RwLock<Vec<AccountView>>,
    accounts_at: Mutex<Option<Instant>>,
    /// Separate cooldowns: failing to list profiles (needs more permission) must not disable status reads.
    status_retry_at: Mutex<Option<Instant>>,
    profiles_retry_at: Mutex<Option<Instant>>,
    /// Serialises refreshes so the loop and an on-demand refresh never diff against the same previous status
    /// (which would send a notification twice).
    refresh_lock: tokio::sync::Mutex<()>,
    wake: Notify,
    /// Taildrop inbox reader (waiting files: notification, tray entry, "Receive files" badge).
    files: FilesMonitor,
    /// When Tailscale's suggested exit node was last asked for (shown first in the tray's exit-node menu).
    suggest_at: Mutex<Option<Instant>>,
}

#[derive(Clone)]
pub struct Monitor {
    inner: Arc<Inner>,
}

impl Default for Monitor {
    fn default() -> Self {
        Self::new()
    }
}

impl Monitor {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Inner {
                latest: RwLock::new(None),
                prev: Mutex::new(None),
                memory: Mutex::default(),
                live: Mutex::default(),
                pending: OnceLock::new(),
                accounts: RwLock::new(Vec::new()),
                accounts_at: Mutex::new(None),
                status_retry_at: Mutex::new(None),
                profiles_retry_at: Mutex::new(None),
                refresh_lock: tokio::sync::Mutex::new(()),
                wake: Notify::new(),
                files: FilesMonitor::default(),
                suggest_at: Mutex::new(None),
            }),
        }
    }

    /// The most recent result (a bundle or the last error), if any poll has completed.
    pub fn latest(&self) -> Latest {
        self.inner.latest.read().clone()
    }

    /// The accounts as last read (for the tray).
    pub fn accounts(&self) -> Vec<AccountView> {
        self.inner.accounts.read().clone()
    }

    /// Takes over an account list that was just read for the window, so the tray agrees with it.
    pub fn set_accounts(&self, app: &AppHandle, views: Vec<AccountView>) {
        *self.inner.accounts_at.lock() = Some(Instant::now());
        *self.inner.accounts.write() = views;
        tray::refresh(app);
    }

    /// The account list changed or may have: read it again with the next status.
    pub fn accounts_changed(&self) {
        *self.inner.accounts_at.lock() = None;
    }

    /// What happened since the app started, newest first.
    pub fn history(&self) -> Vec<HistoryEntry> {
        self.inner.live.lock().history()
    }

    /// Starts watching the policy changes waiting in the app data folder. Those there now are not news.
    pub fn watch_pending(&self, data_dir: PathBuf) {
        let _ = self.inner.pending.set(PendingWatch::new(data_dir));
    }

    /// Announces policy changes that were filed since the last look, whichever process filed them.
    pub fn check_pending(&self, app: &AppHandle, logger: &DebugLogger) {
        let Some(change) = self.inner.pending.get().and_then(PendingWatch::check) else { return };
        for account in &change.new_accounts {
            deliver(app, logger, &crate::pending_watch::notice(account));
        }
        let _ = app.emit("admin-pending", ());
    }

    /// Files waiting in the Taildrop inbox as of the last read.
    pub fn waiting_files(&self) -> Vec<WaitingFile> {
        self.inner.files.latest()
    }

    /// Reads the Taildrop inbox now (`force`, after the user received files) or when its throttle allows.
    pub async fn poll_files(&self, app: &AppHandle, logger: &DebugLogger, force: bool) {
        self.inner.files.poll(app, logger, force).await;
    }

    /// Asks Tailscale for its suggested exit node (at most every few minutes, and only while connected with exit
    /// nodes on offer) and gives it to the tray, which lists it first.
    async fn refresh_suggestion(&self, app: &AppHandle, logger: &DebugLogger, bundle: &StatusBundle) {
        let since = self.inner.suggest_at.lock().map(|t| t.elapsed());
        let running = bundle.status.backend_state == "Running";
        if !tray_menu::suggestion_due(running, bundle.insights.exit_nodes_available, since) {
            if !running || bundle.insights.exit_nodes_available == 0 {
                tray::set_suggested_exit(app, None);
            }
            return;
        }
        *self.inner.suggest_at.lock() = Some(Instant::now());
        // "No suggestion available" is an ordinary answer, not an error worth logging.
        let name = TailscaleCli::suggest_exit_node(Some(app), logger).await.ok().flatten();
        tray::set_suggested_exit(app, name);
        tray::refresh(app);
    }

    /// Everything that follows a status read but must not delay it: the inbox, policy changes waiting for
    /// approval and the exit-node suggestion.
    fn spawn_follow_ups(&self, app: &AppHandle, logger: &DebugLogger, bundle: Arc<StatusBundle>) {
        let (this, app, logger) = (self.clone(), app.clone(), logger.clone());
        tauri::async_runtime::spawn(async move {
            this.check_pending(&app, &logger);
            this.poll_files(&app, &logger, false).await;
            this.refresh_suggestion(&app, &logger, &bundle).await;
        });
    }

    /// Ask for an immediate refresh (after a user action).
    pub fn wake(&self) {
        self.inner.wake.notify_one();
    }

    fn window_active(app: &AppHandle) -> bool {
        app.get_webview_window("main")
            .map(|w| w.is_visible().unwrap_or(true) && !w.is_minimized().unwrap_or(false))
            .unwrap_or(false)
    }

    async fn refresh_accounts_if_stale(&self, app: &AppHandle, logger: &DebugLogger) {
        let stale = self.inner.accounts_at.lock().is_none_or(|t| t.elapsed() >= ACCOUNTS_INTERVAL);
        if !stale {
            return;
        }
        *self.inner.accounts_at.lock() = Some(Instant::now());
        let profiles = match self.fast_profiles().await {
            Some(p) => Ok(p),
            None => TailscaleCli::list_profiles(Some(app), logger).await,
        };
        if let Ok(profiles) = profiles {
            let views = app.state::<AccountStore>().views(&profiles);
            *self.inner.accounts.write() = views;
        }
    }

    fn allowed(slot: &Mutex<Option<Instant>>) -> bool {
        slot.lock().is_none_or(|t| Instant::now() >= t)
    }

    fn cool_down(slot: &Mutex<Option<Instant>>) {
        *slot.lock() = Some(Instant::now() + LOCALAPI_COOLDOWN);
    }

    async fn fast_profiles(&self) -> Option<Vec<crate::accounts::Profile>> {
        if !Self::allowed(&self.inner.profiles_retry_at) {
            return None;
        }
        match localapi::profiles().await {
            Ok(p) => Some(p),
            Err(_) => {
                Self::cool_down(&self.inner.profiles_retry_at);
                None
            }
        }
    }

    /// Reads status straight from the daemon's LocalAPI when possible (no process spawn), else via the CLI.
    async fn read_status(&self, app: &AppHandle, logger: &DebugLogger) -> Result<crate::tailscale::TailscaleStatus, String> {
        if Self::allowed(&self.inner.status_retry_at) {
            match localapi::status().await {
                Ok(s) => return Ok(s),
                Err(_) => Self::cool_down(&self.inner.status_retry_at),
            }
        }
        TailscaleCli::get_status(Some(app), logger).await
    }

    /// One poll cycle: read, derive, snapshot, notify, publish. Also used for on-demand refreshes.
    pub async fn refresh(&self, app: &AppHandle, logger: &DebugLogger) -> Result<Arc<StatusBundle>, String> {
        let _serialised = self.inner.refresh_lock.lock().await;
        self.refresh_accounts_if_stale(app, logger).await;
        match self.read_status(app, logger).await {
            Ok(status) => {
                let mut bundle = insights::bundle(status, chrono::Utc::now().timestamp_millis());
                bundle.live = self.inner.live.lock().throughput(&bundle);
                let bundle = Arc::new(bundle);
                self.process(app, logger, &bundle);
                self.spawn_follow_ups(app, logger, bundle.clone());
                Ok(bundle)
            }
            Err(e) => {
                *self.inner.latest.write() = Some(Err(e.clone()));
                let _ = app.emit("status-error", &e);
                tray::refresh(app);
                Err(e)
            }
        }
    }

    /// Rebuilds the tray from the last status (used when something other than Tailscale changed it,
    /// such as an app update becoming available).
    pub fn republish_tray(&self, app: &AppHandle) {
        tray::refresh(app);
    }

    fn process(&self, app: &AppHandle, logger: &DebugLogger, bundle: &Arc<StatusBundle>) {
        // Keep a throttled snapshot of the active account for the all-accounts view.
        if let Err(e) = app.state::<AccountStore>().maybe_snapshot(&bundle.status, false) {
            logger.log(Some(app), LogLevel::Warn, "Accounts", &format!("Could not save account snapshot: {}", e), None);
        }

        let prefs = app.state::<SettingsStore>().get().notifications;
        let prev = self.inner.prev.lock().replace(bundle.clone());
        let notices = events::diff(prev.as_deref(), bundle, &prefs, &mut self.inner.memory.lock());
        for n in &notices {
            deliver(app, logger, n);
        }

        let history = {
            let mut live = self.inner.live.lock();
            live.record(prev.as_deref(), bundle).then(|| live.history())
        };
        if let Some(h) = history {
            let _ = app.emit("history-update", h);
        }

        *self.inner.latest.write() = Some(Ok(bundle.clone()));
        let _ = app.emit("status-update", bundle.as_ref());
        tray::refresh(app);
    }

    /// Starts the background loop. Polls immediately, then on the adaptive cadence or when woken.
    pub fn spawn(&self, app: AppHandle, logger: DebugLogger) {
        let this = self.clone();

        // Wake the poller the moment the daemon reports a change (Linux; elsewhere this returns at once).
        let waker = self.clone();
        tauri::async_runtime::spawn(async move {
            let (_keep_alive, stop) = tokio::sync::watch::channel(false);
            let _ = localapi::watch_ipn_bus(
                move |change| {
                    // Signing in and switching (also from a terminal) change which accounts there are.
                    if change.login || change.state {
                        waker.accounts_changed();
                    }
                    waker.wake();
                },
                stop,
            )
            .await;
        });

        tauri::async_runtime::spawn(async move {
            loop {
                let _ = this.refresh(&app, &logger).await;
                let wait = if Self::window_active(&app) { VISIBLE_INTERVAL } else { HIDDEN_INTERVAL };
                let _ = tokio::time::timeout(wait, this.inner.wake.notified()).await;
            }
        });
    }
}

/// Shows a desktop notification, asking for permission first where the OS requires it.
pub fn deliver(app: &AppHandle, logger: &DebugLogger, notice: &Notice) {
    let n = app.notification();
    if let Ok(state) = n.permission_state()
        && state != tauri_plugin_notification::PermissionState::Granted
        && n.request_permission().ok() != Some(tauri_plugin_notification::PermissionState::Granted)
    {
        logger.log(Some(app), LogLevel::Warn, "Notifications", "Notification permission was not granted", None);
        return;
    }
    if let Err(e) = n.builder().title(&notice.title).body(&notice.body).show() {
        logger.log(Some(app), LogLevel::Warn, "Notifications", &format!("Could not show notification: {}", e), None);
    }
}
