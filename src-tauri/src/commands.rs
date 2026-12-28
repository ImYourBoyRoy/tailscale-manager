// ./src-tauri/src/commands.rs
/*
 * Every IPC command exposed to the web layer, in one place. Commands are thin: validation and logic
 * live in the domain modules (tailscale, accounts, insights, diagnostics, settings, monitor), and the
 * shared operations used by both the UI and the tray are plain async functions at the top.
 */

use crate::AppState;
use crate::admin::{AdminHub, ApplyResult, DevicesResult, PendingView, PolicyView, RouteApproval, ValidationView};
use crate::admin_logic::{AdminSettings, AuthKeyRequest, ScopeRow, scope_table};
use crate::tsadmin::{AdminCheck, AuthKeyCreated};
use crate::app_update::{AppUpdateState, AppUpdates};
use crate::accounts::{AccountStore, AccountView, Snapshot, account_key};
use crate::debug_logger::{LogEntry, LogLevel};
use crate::diagnostics::{self, Diagnostics};
use crate::events::Notice;
use crate::favorites::FavoritesStore;
use crate::insights::StatusBundle;
use crate::mcp_server::{self, JsonRpcRequest, MCP_PORT, McpState};
use crate::monitor::{self, Monitor};
use crate::settings::{AppSettings, SettingsStore};
use crate::tailscale::{
    DerpRegion, NetcheckResult, PingResult, TailscaleCli, TailscalePrefs, TailscaleSetOptions, TailscaleUpOptions,
};
use crate::credentials::{CredentialStore, KeyringStore};
use crate::tsapi::{Credential, TsApi, to_snapshot_peers};
use crate::tailscale_update::{UpdateCheckResult, UpdaterManager};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_autostart::ManagerExt as _;
use tauri_plugin_dialog::DialogExt as _;

type Res<T> = Result<T, String>;

// ---------------------------------------------------------------------------
// Shared operations (UI commands and the tray both call these)
// ---------------------------------------------------------------------------

fn poke(app: &AppHandle) {
    app.state::<Monitor>().wake();
}

/// Connects when off, disconnects when on.
pub(crate) async fn toggle_connection(app: &AppHandle) -> Res<()> {
    let state = app.state::<AppState>();
    let running = matches!(app.state::<Monitor>().latest(), Some(Ok(b)) if b.status.backend_state == "Running");
    if running {
        TailscaleCli::down(Some(app), &state.logger).await?;
    } else {
        TailscaleCli::up(TailscaleUpOptions::default(), Some(app), &state.logger).await?;
    }
    Ok(())
}

pub(crate) async fn stop_exit_node(app: &AppHandle) -> Res<()> {
    let state = app.state::<AppState>();
    TailscaleCli::set_exit_node("", Some(app), &state.logger).await.map(|_| ())
}

/// Chooses `target` (a Tailscale IP or host name) as the exit node.
pub(crate) async fn set_exit_node_op(app: &AppHandle, target: &str) -> Res<()> {
    let state = app.state::<AppState>();
    TailscaleCli::set_exit_node(target, Some(app), &state.logger).await.map(|_| ())
}

/// Moves files waiting in the Taildrop inbox into the user's Downloads folder; returns their names. The only
/// place that runs `tailscale file get` (the UI and the tray both call it), and only on a user's request.
pub(crate) async fn receive_files_op(app: &AppHandle) -> Res<Vec<String>> {
    let state = app.state::<AppState>();
    let dir = app.path().download_dir().map_err(|e| format!("No Downloads folder: {}", e))?;
    let list = |d: &std::path::Path| -> HashSet<String> {
        std::fs::read_dir(d)
            .map(|rd| rd.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect())
            .unwrap_or_default()
    };
    let before = list(&dir);
    let result = TailscaleCli::receive_files(&dir.to_string_lossy(), Some(app), &state.logger).await;
    // Whatever happened, look at the inbox again now so the badge, tray and notifications are not stale.
    app.state::<Monitor>().poll_files(app, &state.logger, true).await;
    result?;
    let mut received: Vec<String> = list(&dir).difference(&before).cloned().collect();
    received.sort();
    Ok(received)
}

/// The tray's "Receive N waiting files": receives, then says what happened (nothing else would).
pub(crate) async fn receive_files_from_tray(app: &AppHandle) -> Res<()> {
    let state = app.state::<AppState>();
    let got = receive_files_op(app).await?;
    let title = if got.is_empty() { "No Taildrop files were waiting".to_string() } else { format!("Received {} {}", got.len(), if got.len() == 1 { "file" } else { "files" }) };
    let body = if got.is_empty() { String::new() } else { "Saved to your Downloads folder.".to_string() };
    monitor::deliver(app, &state.logger, &Notice { title, body });
    Ok(())
}

/// The tray's "Copy this device's IP".
pub(crate) async fn copy_own_ip(app: &AppHandle) -> Res<()> {
    let state = app.state::<AppState>();
    let ip = match app.state::<Monitor>().latest() {
        Some(Ok(b)) => crate::tray_menu::own_ip(&b),
        _ => None,
    }
    .ok_or_else(|| "This device has no Tailscale address yet".to_string())?;
    match crate::clipboard::copy_ip(&ip).await {
        Ok(()) => {
            monitor::deliver(app, &state.logger, &Notice { title: "IP address copied".into(), body: ip });
            Ok(())
        }
        Err(e) => {
            // The clipboard is unavailable (no tool installed): show the address instead so the click still helps.
            monitor::deliver(app, &state.logger, &Notice { title: "Could not copy to the clipboard".into(), body: format!("This device's address is {}", ip) });
            Err(e)
        }
    }
}

/// Learns which control server the connected account uses (the daemon reports it for the active
/// account only) so it can still be shown, and its shortcuts adapted, once the account is inactive.
async fn observe_control_server(app: &AppHandle, profiles: &[crate::accounts::Profile]) {
    let state = app.state::<AppState>();
    let prefs = match crate::localapi::prefs().await {
        Ok(p) => Ok(p),
        Err(_) => TailscaleCli::get_prefs(Some(app), &state.logger).await,
    };
    if let Ok(p) = prefs
        && let Err(e) = app.state::<AccountStore>().observe_control(profiles, p.control_url.as_deref().unwrap_or(""))
    {
        state.logger.log(Some(app), LogLevel::Warn, "Accounts", &format!("Could not save the control server: {}", e), None);
    }
}

/// Saves the outgoing account's devices, then switches. `id` is a profile id, tailnet or login name.
pub(crate) async fn switch_account_op(app: &AppHandle, id: &str) -> Res<String> {
    let state = app.state::<AppState>();
    let accounts = app.state::<AccountStore>();
    if let Ok(profiles) = TailscaleCli::list_profiles(Some(app), &state.logger).await {
        observe_control_server(app, &profiles).await;
    }
    if let Ok(st) = TailscaleCli::get_status(Some(app), &state.logger).await
        && let Err(e) = accounts.maybe_snapshot(&st, true)
    {
        state.logger.log(Some(app), LogLevel::Warn, "Accounts", &format!("Could not save account snapshot: {}", e), None);
    }
    let r = TailscaleCli::switch_profile(id, Some(app), &state.logger).await;
    app.state::<Monitor>().accounts_changed();
    r
}

// ---------------------------------------------------------------------------
// Status
// ---------------------------------------------------------------------------

/// The latest status from the shared monitor (fetching once if nothing is cached yet).
#[tauri::command]
pub async fn get_status_bundle(app: AppHandle, state: State<'_, AppState>, monitor: State<'_, Monitor>) -> Res<StatusBundle> {
    match monitor.latest() {
        Some(r) => r,
        None => monitor.refresh(&app, &state.logger).await,
    }
    .map(Arc::unwrap_or_clone)
}

/// Forces a fresh read now (after a user action) and returns it.
#[tauri::command]
pub async fn refresh_status(app: AppHandle, state: State<'_, AppState>, monitor: State<'_, Monitor>) -> Res<StatusBundle> {
    monitor.refresh(&app, &state.logger).await.map(Arc::unwrap_or_clone)
}

/// What happened on the tailnet since the app started, newest first (also pushed as `history-update`).
#[tauri::command]
pub fn get_history(monitor: State<'_, Monitor>) -> Vec<crate::live::HistoryEntry> {
    monitor.history()
}

#[tauri::command]
pub async fn get_prefs(app: AppHandle, state: State<'_, AppState>) -> Res<TailscalePrefs> {
    // Direct daemon read where available (Linux), otherwise the CLI.
    if let Ok(p) = crate::localapi::prefs().await {
        return Ok(p);
    }
    TailscaleCli::get_prefs(Some(&app), &state.logger).await
}

#[tauri::command]
pub async fn get_netcheck(app: AppHandle, state: State<'_, AppState>) -> Res<NetcheckResult> {
    TailscaleCli::get_netcheck(Some(&app), &state.logger).await
}

#[tauri::command]
pub async fn get_derp_regions(app: AppHandle, state: State<'_, AppState>) -> Res<Vec<DerpRegion>> {
    TailscaleCli::get_derp_regions(Some(&app), &state.logger).await
}

#[tauri::command]
pub async fn run_diagnostics(app: AppHandle, state: State<'_, AppState>, mcp: State<'_, McpState>, api: State<'_, ApiState>) -> Res<Diagnostics> {
    // The keychain can block on D-Bus or an unlock prompt: probe it off the async threads.
    let creds = api.creds.clone();
    let keychain_error = tokio::task::spawn_blocking(move || creds.get("diagnostics-probe").err().map(String::from))
        .await
        .unwrap_or_else(|e| Some(e.to_string()));
    Ok(diagnostics::run(Some(&app), &state.logger, mcp.listen_status(), keychain_error).await)
}

// ---------------------------------------------------------------------------
// Connection, preferences, exit nodes
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn tailscale_up(opts: TailscaleUpOptions, app: AppHandle, state: State<'_, AppState>) -> Res<String> {
    let r = TailscaleCli::up(opts, Some(&app), &state.logger).await;
    poke(&app);
    r
}

#[tauri::command]
pub async fn tailscale_down(app: AppHandle, state: State<'_, AppState>) -> Res<String> {
    let r = TailscaleCli::down(Some(&app), &state.logger).await;
    poke(&app);
    r
}

/// Connects when off, disconnects when on (the same action as the tray item).
#[tauri::command]
pub async fn toggle_connection_cmd(app: AppHandle) -> Res<()> {
    let r = toggle_connection(&app).await;
    poke(&app);
    r
}

#[tauri::command]
pub async fn tailscale_set(opts: TailscaleSetOptions, app: AppHandle, state: State<'_, AppState>) -> Res<String> {
    let r = TailscaleCli::set(opts, Some(&app), &state.logger).await;
    poke(&app);
    r
}

#[tauri::command]
pub async fn suggest_exit_node(app: AppHandle, state: State<'_, AppState>) -> Res<Option<String>> {
    TailscaleCli::suggest_exit_node(Some(&app), &state.logger).await
}

#[tauri::command]
pub async fn tailscale_logout(app: AppHandle, state: State<'_, AppState>) -> Res<String> {
    let r = TailscaleCli::logout(Some(&app), &state.logger).await;
    app.state::<Monitor>().accounts_changed();
    poke(&app);
    r
}

/// The operator the daemon reports, read directly where possible and through the CLI otherwise.
async fn current_operator(app: &AppHandle, state: &AppState) -> Option<String> {
    let prefs = match crate::localapi::prefs().await {
        Ok(p) => Ok(p),
        Err(_) => TailscaleCli::get_prefs(Some(app), &state.logger).await,
    };
    prefs.ok().and_then(|p| p.operator_user)
}

/// Whether this user can already control Tailscale without a password prompt (Linux only).
#[tauri::command]
pub async fn get_operator_status(app: AppHandle, state: State<'_, AppState>) -> Res<crate::operator::OperatorStatus> {
    let current = current_operator(&app, &state).await;
    Ok(crate::operator::status(cfg!(target_os = "linux"), &crate::operator::login_user(), current.as_deref()))
}

/// Grants the operator permission if it is missing, then reads it back: success is only reported when the
/// daemon now names this user.
#[tauri::command]
pub async fn grant_operator(app: AppHandle, state: State<'_, AppState>) -> Res<String> {
    let user = crate::operator::login_user();
    if user.is_empty() {
        return Err("Could not tell which user this is, so the operator permission was not changed".to_string());
    }
    let before = crate::operator::status(cfg!(target_os = "linux"), &user, current_operator(&app, &state).await.as_deref());
    if !before.supported {
        return Err("The operator permission only exists on Linux".to_string());
    }
    if before.granted {
        return Ok(format!("{} already has operator permission; nothing was changed", user));
    }
    let msg = TailscaleCli::grant_operator(Some(&app), &state.logger).await?;
    let after = crate::operator::status(true, &user, current_operator(&app, &state).await.as_deref());
    if !after.granted {
        return Err(format!("The change did not take effect: Tailscale reports operator {}", after.current.as_deref().unwrap_or("(none)")));
    }
    Ok(msg)
}

#[tauri::command]
pub async fn get_lock_status(app: AppHandle, state: State<'_, AppState>) -> Res<String> {
    TailscaleCli::lock_status(Some(&app), &state.logger).await
}

#[tauri::command]
pub async fn get_serve_status(app: AppHandle, state: State<'_, AppState>) -> Res<String> {
    TailscaleCli::serve_status(Some(&app), &state.logger).await
}

#[tauri::command]
pub async fn get_funnel_status(app: AppHandle, state: State<'_, AppState>) -> Res<String> {
    TailscaleCli::funnel_status(Some(&app), &state.logger).await
}

// ---------------------------------------------------------------------------
// Devices and files
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn send_file(target: String, file_path: String, app: AppHandle, state: State<'_, AppState>) -> Res<String> {
    TailscaleCli::send_file(&target, &file_path, Some(&app), &state.logger).await
}

/// Moves files waiting in the Taildrop inbox into the user's Downloads folder; returns their names.
#[tauri::command]
pub async fn receive_files(app: AppHandle) -> Res<Vec<String>> {
    receive_files_op(&app).await
}

/// The Taildrop inbox as last read by the monitor (empty until a first read; see the `files-waiting` event).
#[tauri::command]
pub fn get_waiting_files(monitor: State<'_, Monitor>) -> Vec<crate::taildrop::WaitingFile> {
    monitor.waiting_files()
}

#[tauri::command]
pub async fn ping_peer(target: String, app: AppHandle, state: State<'_, AppState>) -> Res<PingResult> {
    TailscaleCli::ping_peer(&target, Some(&app), &state.logger).await
}

/// Opens a terminal with `ssh <host>` for a device that offers Tailscale SSH. The window names the device only.
#[tauri::command]
pub async fn open_ssh(id: String, monitor: State<'_, Monitor>) -> Res<()> {
    let bundle = monitor.latest().ok_or("Tailscale has not been read yet. Try again in a moment.")??;
    crate::terminal::open_ssh(crate::terminal::command_for(&bundle, &id)?)
}

/// A file chooser attached to the main window.
fn chooser(app: &AppHandle, title: &str) -> tauri_plugin_dialog::FileDialogBuilder<tauri::Wry> {
    let dialog = app.dialog().file().set_title(title);
    match app.get_webview_window("main") {
        Some(w) => dialog.set_parent(&w),
        None => dialog,
    }
}

fn chosen_path(p: tauri_plugin_dialog::FilePath) -> Res<String> {
    let path = p.into_path().map_err(|e| e.to_string())?;
    path.into_os_string().into_string().map_err(|_| "The name of this file or folder cannot be used: it is not valid text.".to_string())
}

/// Lets the user choose files (to send). Empty when they cancel.
#[tauri::command]
pub async fn pick_files(app: AppHandle) -> Res<Vec<String>> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    chooser(&app, "Choose files").pick_files(move |files| {
        let _ = tx.send(files);
    });
    let files = rx.await.map_err(|_| "The file chooser could not be opened.".to_string())?;
    files.unwrap_or_default().into_iter().map(chosen_path).collect()
}

/// Lets the user choose a folder. `None` when they cancel.
#[tauri::command]
pub async fn pick_folder(app: AppHandle) -> Res<Option<String>> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    chooser(&app, "Choose a folder").pick_folder(move |folder| {
        let _ = tx.send(folder);
    });
    let folder = rx.await.map_err(|_| "The folder chooser could not be opened.".to_string())?;
    folder.map(chosen_path).transpose()
}

/// Stable IDs of the devices the user starred.
#[tauri::command]
pub fn get_favorites(store: State<'_, FavoritesStore>) -> Vec<String> {
    store.list()
}

/// Stars or unstars a device (by stable node ID) and returns the new list.
#[tauri::command]
pub fn set_favorite(id: String, favorite: bool, store: State<'_, FavoritesStore>) -> Res<Vec<String>> {
    store.set(&id, favorite)
}

// ---------------------------------------------------------------------------
// Accounts
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn generate_auth_url(app: AppHandle, state: State<'_, AppState>) -> Res<String> {
    let (url, child) = TailscaleCli::generate_auth_url(Some(&app), &state.logger).await?;
    *state.login_child.lock().await = child;
    Ok(url)
}

/// Lists accounts signed in on this device, merged with local labels and snapshot summaries.
#[tauri::command]
pub async fn list_accounts(app: AppHandle, state: State<'_, AppState>, accounts: State<'_, AccountStore>, monitor: State<'_, Monitor>) -> Res<Vec<AccountView>> {
    let profiles = TailscaleCli::list_profiles(Some(&app), &state.logger).await?;
    observe_control_server(&app, &profiles).await;
    let views = accounts.views(&profiles);
    monitor.set_accounts(&app, views.clone());
    Ok(views)
}

#[tauri::command]
pub fn get_account_snapshots(accounts: State<'_, AccountStore>) -> HashMap<String, Snapshot> {
    accounts.snapshots()
}

#[tauri::command]
pub async fn switch_account(id: String, app: AppHandle) -> Res<String> {
    let r = switch_account_op(&app, &id).await;
    poke(&app);
    r
}

/// Starts a browser sign-in for an additional account, keeping the current one signed in.
/// `login_server` (optional) is a custom control server such as Headscale; Rust validates it.
#[tauri::command]
pub async fn add_account(login_server: Option<String>, app: AppHandle, state: State<'_, AppState>) -> Res<String> {
    let (url, child) = TailscaleCli::add_account(login_server.as_deref(), Some(&app), &state.logger).await?;
    *state.login_child.lock().await = child;
    Ok(url)
}

#[tauri::command]
pub async fn cancel_login(state: State<'_, AppState>) -> Res<()> {
    state.login_child.lock().await.take();
    Ok(())
}

#[tauri::command]
pub async fn remove_account(id: String, app: AppHandle, state: State<'_, AppState>, accounts: State<'_, AccountStore>, api: State<'_, ApiState>, admin: State<'_, AdminState>) -> Res<String> {
    let key = TailscaleCli::list_profiles(Some(&app), &state.logger)
        .await
        .ok()
        .and_then(|ps| ps.into_iter().find(|p| p.id == id))
        .map(|p| account_key(&p.tailnet, &p.account));
    let out = TailscaleCli::remove_profile(&id, Some(&app), &state.logger).await?;
    if let Some(k) = key {
        // Forget the API credential too: a removed account must not leave a secret behind in the keychain.
        let (creds, ck) = (api.creds.clone(), k.clone());
        let deleted = tokio::task::spawn_blocking(move || creds.delete(&ck)).await;
        if let Ok(Err(e)) = deleted {
            state.logger.log(Some(&app), LogLevel::Warn, "Accounts", &format!("Could not delete the stored API credential: {}", String::from(e)), None);
        }
        // The admin credential (a separate keychain entry) and any pending policy change go too.
        if let Some(hub) = &admin.0
            && let Err(e) = hub.forget_account(&k).await
        {
            state.logger.log(Some(&app), LogLevel::Warn, "Accounts", &format!("Could not delete the stored admin credential: {}", e), None);
        }
        if let Err(e) = accounts.forget(&k) {
            state.logger.log(Some(&app), LogLevel::Warn, "Accounts", &format!("Could not clear stored account data: {}", e), None);
        }
    }
    app.state::<Monitor>().accounts_changed();
    poke(&app);
    Ok(out)
}

// ---------------------------------------------------------------------------
// Live view of other accounts via the Tailscale API (credentials live in the OS keychain only)
// ---------------------------------------------------------------------------

/// Managed state for the control-plane API client and the credential store.
pub struct ApiState {
    pub api: Result<TsApi, String>,
    pub creds: Arc<dyn CredentialStore>,
}

impl ApiState {
    pub fn new() -> Self {
        Self { api: TsApi::new(), creds: Arc::new(KeyringStore::new()) }
    }

    fn client(&self) -> Res<TsApi> {
        self.api.clone()
    }
}

/// What the UI sends when saving a credential. The secret is never stored by the web layer or logged.
#[derive(Deserialize)]
pub struct ApiCredentialInput {
    /// "api_key" or "oauth"
    kind: String,
    /// The API access token, or the OAuth client secret.
    secret: String,
    /// OAuth client id (kind = "oauth").
    client_id: Option<String>,
}

#[derive(Serialize)]
pub struct ApiCheckView {
    device_count: usize,
    online_count: usize,
}

#[derive(Serialize)]
pub struct LiveRefresh {
    key: String,
    ok: bool,
    error: Option<String>,
    devices: usize,
}

/// Validates a credential against the API, stores it in the keychain and flags the account as live-capable.
#[tauri::command]
pub async fn set_account_api(key: String, input: ApiCredentialInput, api: State<'_, ApiState>, accounts: State<'_, AccountStore>) -> Res<ApiCheckView> {
    if let Some(why) = crate::control_server::live_view_blocked(&accounts.control_server(&key)) {
        return Err(why);
    }
    let client = api.client()?;
    let cred = match input.kind.as_str() {
        "api_key" => Credential::api_key(&input.secret)?,
        "oauth" => Credential::oauth_client(input.client_id.as_deref().unwrap_or(""), &input.secret)?,
        _ => return Err("Unknown credential type".to_string()),
    };
    let check = client.validate(&cred).await?;
    let (creds, k) = (api.creds.clone(), key.clone());
    tokio::task::spawn_blocking(move || creds.set(&k, &cred))
        .await
        .map_err(|e| e.to_string())?
        .map_err(String::from)?;
    accounts.set_api_enabled(&key, true)?;
    Ok(ApiCheckView { device_count: check.device_count, online_count: check.online_count })
}

#[tauri::command]
pub async fn remove_account_api(key: String, api: State<'_, ApiState>, accounts: State<'_, AccountStore>) -> Res<()> {
    let (creds, k) = (api.creds.clone(), key.clone());
    tokio::task::spawn_blocking(move || creds.delete(&k))
        .await
        .map_err(|e| e.to_string())?
        .map_err(String::from)?;
    if let Ok(client) = api.client() {
        client.clear_token_cache().await;
    }
    accounts.set_api_enabled(&key, false)
}

/// Re-reads, through the API, the device list of every non-connected account that has a credential.
#[tauri::command]
pub async fn refresh_live_accounts(app: AppHandle, state: State<'_, AppState>, api: State<'_, ApiState>, accounts: State<'_, AccountStore>) -> Res<Vec<LiveRefresh>> {
    let client = api.client()?;
    let profiles = TailscaleCli::list_profiles(Some(&app), &state.logger).await?;
    let mut out = Vec::new();
    for v in accounts.views(&profiles).into_iter().filter(|v| v.api_enabled && !v.selected) {
        let (creds, k) = (api.creds.clone(), v.key.clone());
        let stored = tokio::task::spawn_blocking(move || creds.get(&k)).await.map_err(|e| e.to_string())?;
        let result: Res<usize> = match stored {
            Ok(Some(cred)) => match client.list_devices(&cred, "-").await {
                Ok(devices) => {
                    let n = devices.len();
                    accounts.save_api_snapshot(&v.key, &v.tailnet, &v.account, to_snapshot_peers(&devices)).map(|_| n)
                }
                Err(e) => Err(e),
            },
            Ok(None) => Err("No credential is stored for this account any more.".to_string()),
            Err(e) => Err(String::from(e)),
        };
        out.push(match result {
            Ok(n) => LiveRefresh { key: v.key, ok: true, error: None, devices: n },
            Err(e) => LiveRefresh { key: v.key, ok: false, error: Some(e), devices: 0 },
        });
    }
    Ok(out)
}

#[tauri::command]
pub fn set_account_label(key: String, label: String, accounts: State<'_, AccountStore>) -> Res<()> {
    accounts.set_label(&key, &label)
}

// ---------------------------------------------------------------------------
// App settings and notifications
// ---------------------------------------------------------------------------

#[derive(Serialize)]
pub struct AppSettingsView {
    pub settings: AppSettings,
    /// Whether the OS login item actually exists (can differ from the saved preference).
    pub autostart_enabled: bool,
}

#[tauri::command]
pub fn get_app_settings(app: AppHandle, store: State<'_, SettingsStore>) -> AppSettingsView {
    AppSettingsView { settings: store.get(), autostart_enabled: app.autolaunch().is_enabled().unwrap_or(false) }
}

#[tauri::command]
pub fn set_app_settings(settings: AppSettings, app: AppHandle, store: State<'_, SettingsStore>) -> Res<AppSettingsView> {
    let launcher = app.autolaunch();
    let enabled = launcher.is_enabled().unwrap_or(false);
    if settings.launch_at_login && !enabled {
        launcher.enable().map_err(|e| format!("Could not enable launch at login: {}", e))?;
    } else if !settings.launch_at_login && enabled {
        launcher.disable().map_err(|e| format!("Could not disable launch at login: {}", e))?;
    }
    store.set(settings)?;
    Ok(get_app_settings(app, store))
}

#[tauri::command]
pub fn test_notification(app: AppHandle, state: State<'_, AppState>) {
    monitor::deliver(&app, &state.logger, &Notice { title: "Tailscale Manager".into(), body: "Notifications are working.".into() });
}

// ---------------------------------------------------------------------------
// Updates, links, logs
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn check_update(app: AppHandle, state: State<'_, AppState>) -> Res<UpdateCheckResult> {
    UpdaterManager::check_update(Some(&app), &state.logger).await
}

#[tauri::command]
pub async fn upgrade_tailscale(app: AppHandle, state: State<'_, AppState>) -> Res<String> {
    UpdaterManager::upgrade_tailscale(Some(&app), &state.logger).await
}

#[tauri::command]
pub fn get_app_update(updates: State<'_, AppUpdates>) -> AppUpdateState {
    updates.state()
}

/// `manual` is the user pressing "Check now"; automatic checks use the background loop.
#[tauri::command]
pub async fn check_app_update(app: AppHandle, state: State<'_, AppState>, updates: State<'_, AppUpdates>) -> Res<AppUpdateState> {
    Ok(updates.check(&app, &state.logger, true).await)
}

#[tauri::command]
pub async fn download_app_update(app: AppHandle, state: State<'_, AppState>, updates: State<'_, AppUpdates>) -> Res<AppUpdateState> {
    updates.download(&app, &state.logger).await
}

/// Installs the downloaded update and restarts into it; the call only returns when that failed.
#[tauri::command]
pub async fn install_app_update(app: AppHandle, state: State<'_, AppState>, updates: State<'_, AppUpdates>) -> Res<()> {
    updates.install_and_restart(&app, &state.logger).await
}

#[tauri::command]
pub fn skip_app_update(version: String, app: AppHandle, updates: State<'_, AppUpdates>) -> AppUpdateState {
    updates.skip(&app, &version)
}

#[tauri::command]
pub fn dismiss_app_update_notice(app: AppHandle, updates: State<'_, AppUpdates>) -> AppUpdateState {
    updates.dismiss_just_updated(&app)
}

/// Opens an https URL in the system browser (window.open does nothing inside a Tauri webview).
#[tauri::command]
pub fn open_url(url: String) -> Res<()> {
    TailscaleCli::open_browser(&url)
}

#[tauri::command]
pub fn get_debug_logs(state: State<'_, AppState>) -> Vec<LogEntry> {
    state.logger.get_logs()
}

#[tauri::command]
pub fn clear_debug_logs(state: State<'_, AppState>) {
    state.logger.clear_logs();
}

// ---------------------------------------------------------------------------
// MCP
// ---------------------------------------------------------------------------

#[derive(Serialize)]
pub struct McpInfo {
    endpoint: String,
    port: u16,
    token: String,
    listening: bool,
    error: Option<String>,
    /// The full path that starts this copy of the app, for clients that launch `--mcp-stdio` themselves: only the
    /// .deb and .rpm packages put `tailscale-manager` on the PATH.
    program: String,
}

/// The AppImage file when running from one (its inner path disappears when the app closes), else the executable.
fn program_path(appimage: Option<std::ffi::OsString>, exe: Option<std::path::PathBuf>) -> String {
    appimage
        .filter(|p| !p.is_empty())
        .map(std::path::PathBuf::from)
        .or(exe)
        .map_or_else(|| "tailscale-manager".to_string(), |p| p.to_string_lossy().into_owned())
}

/// Replaces the agent token; agents using the old one must be given the new one.
#[tauri::command]
pub fn rotate_mcp_token(mcp: State<'_, McpState>) -> Res<McpInfo> {
    mcp.rotate_token()?;
    Ok(get_mcp_info(mcp))
}

#[tauri::command]
pub fn get_mcp_info(mcp: State<'_, McpState>) -> McpInfo {
    let l = mcp.listen_status();
    McpInfo {
        endpoint: format!("http://127.0.0.1:{}/mcp", MCP_PORT),
        port: MCP_PORT,
        token: mcp.token(),
        listening: l.listening,
        error: l.error,
        program: program_path(std::env::var_os("APPIMAGE"), std::env::current_exe().ok()),
    }
}

/// All tools, including those switched off or hidden by read-only mode.
#[tauri::command]
pub fn list_all_mcp_tools() -> serde_json::Value {
    mcp_server::tool_definitions()
}

#[derive(serde::Serialize)]
pub struct AgentControlsView {
    read_only: bool,
    disabled_tools: Vec<String>,
    enabled_tools: Vec<String>,
    /// The tools that are off until switched on.
    opt_in_tools: Vec<&'static str>,
}

#[tauri::command]
pub fn get_agent_controls(mcp: State<'_, McpState>) -> AgentControlsView {
    let c = mcp.controls_now();
    AgentControlsView { read_only: c.read_only, disabled_tools: c.disabled_tools.into_iter().collect(), enabled_tools: c.enabled_tools.into_iter().collect(), opt_in_tools: crate::agent_schema::OPT_IN.to_vec() }
}

/// Replaces what agents may do. Names that are not tools are dropped.
#[tauri::command]
pub fn set_agent_controls(read_only: bool, disabled_tools: Vec<String>, enabled_tools: Vec<String>, mcp: State<'_, McpState>) -> Res<AgentControlsView> {
    let known: Vec<String> = mcp_server::tool_names(true).into_iter().chain(mcp_server::tool_names(false)).collect();
    let next = crate::agent_controls::sanitize(crate::agent_controls::AgentControls { read_only, disabled_tools: disabled_tools.into_iter().collect(), enabled_tools: enabled_tools.into_iter().collect() }, &known);
    mcp.controls().set(next)?;
    Ok(get_agent_controls(mcp))
}

#[tauri::command]
pub fn get_agent_activity(limit: Option<usize>, mcp: State<'_, McpState>) -> Vec<crate::agent_activity::Entry> {
    mcp.activity().recent(limit.unwrap_or(50).clamp(1, 300))
}

#[tauri::command]
pub fn clear_agent_activity(mcp: State<'_, McpState>) -> Res<()> {
    mcp.activity().clear()
}

#[derive(serde::Serialize)]
pub struct SkillStatus {
    target: crate::mcp_guide::SkillTarget,
    label: &'static str,
    path: String,
    state: crate::mcp_guide::SkillState,
}

fn home_dir() -> Res<std::path::PathBuf> {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(var).filter(|v| !v.is_empty()).map(std::path::PathBuf::from).ok_or_else(|| "Could not find your home folder".to_string())
}

#[tauri::command]
pub fn get_agent_skill_status() -> Res<Vec<SkillStatus>> {
    let home = home_dir()?;
    Ok(crate::mcp_guide::SkillTarget::ALL
        .into_iter()
        .map(|t| {
            let path = crate::mcp_guide::skill_path(&home, t);
            SkillStatus { target: t, label: t.label(), state: crate::mcp_guide::skill_state(&path), path: path.display().to_string() }
        })
        .collect())
}

/// Installs (or updates) the agent usage skill for one client. Only the skill file is written.
#[tauri::command]
pub fn install_agent_skill(target: crate::mcp_guide::SkillTarget) -> Res<Vec<SkillStatus>> {
    let path = crate::mcp_guide::skill_path(&home_dir()?, target);
    crate::mcp_guide::install_skill(&path)?;
    get_agent_skill_status()
}

/// Runs a JSON-RPC request in-process for the built-in tool tester (no HTTP, no token needed).
#[tauri::command]
pub async fn mcp_local_call(method: String, params: Option<serde_json::Value>, mcp: State<'_, McpState>) -> Res<serde_json::Value> {
    let req = JsonRpcRequest { jsonrpc: Some("2.0".to_string()), id: Some(serde_json::json!(1)), method, params };
    let resp = mcp_server::dispatch_with(&mcp, req, false).await.ok_or_else(|| "No response".to_string())?;
    serde_json::to_value(resp).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------------------
// DNS tools and bug report
// ---------------------------------------------------------------------------

/// `tailscale dns status`: MagicDNS, resolvers, split DNS and search domains (raw text when the format is not understood).
#[tauri::command]
pub async fn get_dns_status(app: AppHandle, state: State<'_, AppState>) -> Res<crate::dns::DnsStatus> {
    TailscaleCli::dns_status(Some(&app), &state.logger).await
}

/// `tailscale dns query`: one lookup through Tailscale's resolver. The name and type are validated in Rust.
#[tauri::command]
pub async fn dns_query(name: String, record_type: Option<String>, app: AppHandle, state: State<'_, AppState>) -> Res<crate::dns::DnsQueryResult> {
    TailscaleCli::dns_query(&name, record_type.as_deref(), Some(&app), &state.logger).await
}

/// `tailscale bugreport`: writes a marker into Tailscale's diagnostic logs and returns its ID. Only on an explicit click.
#[tauri::command]
pub async fn create_bug_report(diagnose: bool, app: AppHandle, state: State<'_, AppState>) -> Res<crate::bugreport::BugReport> {
    TailscaleCli::bugreport(diagnose, Some(&app), &state.logger).await
}

// ---------------------------------------------------------------------------
// Sharing (Tailscale Serve and Funnel): validation and planning live in serve.rs
// ---------------------------------------------------------------------------

/// What this device shares now (entries, Funnel state, Tailscale Services).
#[tauri::command]
pub async fn serve_get(app: AppHandle, state: State<'_, AppState>) -> Res<crate::serve::ServeView> {
    crate::serve::view(Some(&app), &state.logger).await
}

/// Shares a local service on the tailnet only. Returns the refreshed list.
#[tauri::command]
pub async fn serve_add(request: crate::serve::AddRequest, app: AppHandle, state: State<'_, AppState>) -> Res<crate::serve::ServeView> {
    crate::serve::add(&request, crate::serve::Actor::User, Some(&app), &state.logger).await
}

#[tauri::command]
pub async fn serve_remove(entry: crate::serve::EntryRef, app: AppHandle, state: State<'_, AppState>) -> Res<crate::serve::ServeView> {
    crate::serve::remove(&entry, crate::serve::Actor::User, Some(&app), &state.logger).await
}

/// Removes every Serve and Funnel entry (the UI asks for confirmation first).
#[tauri::command]
pub async fn serve_reset(app: AppHandle, state: State<'_, AppState>) -> Res<crate::serve::ServeView> {
    crate::serve::reset(Some(&app), &state.logger).await
}

/// Turns Funnel (public internet) on or off for one entry. Enabling must echo the exact public URL.
#[tauri::command]
pub async fn serve_set_funnel(entry: crate::serve::EntryRef, enable: bool, confirm_url: Option<String>, app: AppHandle, state: State<'_, AppState>) -> Res<crate::serve::ServeView> {
    crate::serve::set_funnel(&entry, enable, confirm_url.as_deref(), Some(&app), &state.logger).await
}

/// Traffic counters of the Tailscale client: direct, relayed, dropped (metrics.rs).
#[tauri::command]
pub async fn get_client_metrics(app: AppHandle, state: State<'_, AppState>) -> Res<crate::metrics::Metrics> {
    crate::metrics::read(Some(&app), &state.logger).await
}

/// Folders this device shares with the tailnet, or why it cannot (drive.rs).
#[tauri::command]
pub async fn drive_get(app: AppHandle, state: State<'_, AppState>) -> Res<crate::drive::DriveView> {
    crate::drive::view(Some(&app), &state.logger).await
}

#[tauri::command]
pub async fn drive_share(name: String, path: String, app: AppHandle, state: State<'_, AppState>) -> Res<crate::drive::DriveView> {
    crate::drive::share(&name, &path, Some(&app), &state.logger).await
}

#[tauri::command]
pub async fn drive_rename(old_name: String, new_name: String, app: AppHandle, state: State<'_, AppState>) -> Res<crate::drive::DriveView> {
    crate::drive::rename(&old_name, &new_name, Some(&app), &state.logger).await
}

#[tauri::command]
pub async fn drive_unshare(name: String, app: AppHandle, state: State<'_, AppState>) -> Res<crate::drive::DriveView> {
    crate::drive::unshare(&name, Some(&app), &state.logger).await
}

/// The names this device can get an HTTPS certificate for (certs.rs).
#[tauri::command]
pub async fn cert_get(app: AppHandle, state: State<'_, AppState>) -> Res<crate::certs::CertView> {
    crate::certs::view(Some(&app), &state.logger).await
}

/// Has Tailscale write the certificate and its private key into a folder. Returns the paths, never the contents.
#[tauri::command]
pub async fn cert_save(domain: String, folder: String, app: AppHandle, state: State<'_, AppState>) -> Res<crate::certs::SavedCert> {
    crate::certs::save(&domain, &folder, Some(&app), &state.logger).await
}

// ---------------------------------------------------------------------------
// Admin layer: managing a tailnet through the Tailscale API (see admin.rs). The admin credential is a
// separate, write-capable secret that lives in the OS keychain only. Everything here is the app
// window acting for a person; agents reach only `admin::AgentAdmin` through MCP.
// ---------------------------------------------------------------------------

/// Managed state of the admin layer; `None` when it could not be set up (no app data folder or no HTTPS client).
pub struct AdminState(pub Option<Arc<AdminHub>>);

impl AdminState {
    fn hub(&self) -> Res<&Arc<AdminHub>> {
        self.0.as_ref().ok_or_else(|| "Admin access is not available: the app data folder or the HTTPS client could not be set up.".to_string())
    }
}

/// Which admin capabilities the user switched on for an account.
#[derive(Deserialize)]
pub struct AdminCapsInput {
    read: bool,
    approve_routes: bool,
    propose_policy: bool,
    devices: bool,
}

fn admin_credential_from(input: &ApiCredentialInput) -> Res<Credential> {
    match input.kind.as_str() {
        "api_key" => Credential::api_key(&input.secret),
        "oauth" => Credential::oauth_client(input.client_id.as_deref().unwrap_or(""), &input.secret),
        _ => Err("Unknown credential type".to_string()),
    }
}

/// Admin flags per account (flags only; never a secret).
#[tauri::command]
pub fn get_admin_settings(admin: State<'_, AdminState>) -> HashMap<String, AdminSettings> {
    admin.0.as_ref().map(|h| h.all_settings().into_iter().collect()).unwrap_or_default()
}

/// The scopes each admin capability needs (the UI shows this instead of keeping its own copy).
#[tauri::command]
pub fn get_admin_scopes() -> Vec<ScopeRow> {
    scope_table()
}

/// Proves the credential works, stores it in the keychain (separate from the live-view credential),
/// and leaves every capability off. Returns which scopes demonstrably work.
#[tauri::command]
pub async fn set_admin_credential(key: String, input: ApiCredentialInput, admin: State<'_, AdminState>) -> Res<AdminCheck> {
    let cred = admin_credential_from(&input)?;
    admin.hub()?.set_credential(&key, cred).await
}

#[tauri::command]
pub async fn remove_admin_credential(key: String, admin: State<'_, AdminState>) -> Res<()> {
    admin.hub()?.remove_credential(&key).await
}

#[tauri::command]
pub fn set_admin_capabilities(key: String, caps: AdminCapsInput, admin: State<'_, AdminState>) -> Res<AdminSettings> {
    admin.hub()?.set_capabilities(&key, caps.read, caps.approve_routes, caps.propose_policy, caps.devices)
}

#[tauri::command]
pub async fn check_admin_access(key: String, admin: State<'_, AdminState>) -> Res<AdminCheck> {
    admin.hub()?.check(&key).await
}

#[tauri::command]
pub async fn admin_list_devices(key: String, admin: State<'_, AdminState>) -> Res<DevicesResult> {
    admin.hub()?.list_devices(&key).await
}

#[tauri::command]
pub async fn admin_approve_routes(key: String, device: String, routes: Vec<String>, admin: State<'_, AdminState>) -> Res<RouteApproval> {
    admin.hub()?.approve_routes(&key, &device, &routes).await
}

#[tauri::command]
pub async fn admin_get_policy(key: String, admin: State<'_, AdminState>) -> Res<PolicyView> {
    admin.hub()?.get_policy(&key).await
}

#[tauri::command]
pub async fn admin_validate_policy(key: String, policy: String, admin: State<'_, AdminState>) -> Res<ValidationView> {
    admin.hub()?.validate_policy(&key, &policy).await
}

/// The change an agent proposed for the account (with the diff and whether the policy has moved on since).
#[tauri::command]
pub async fn admin_get_pending(key: String, admin: State<'_, AdminState>) -> Res<Option<PendingView>> {
    admin.hub()?.pending(&key).await
}

/// Keys of the accounts that have a pending policy change.
#[tauri::command]
pub fn admin_pending_accounts(admin: State<'_, AdminState>) -> Vec<String> {
    admin.0.as_ref().map(|h| h.pending_accounts()).unwrap_or_default()
}

#[tauri::command]
pub fn admin_reject_pending(key: String, id: String, admin: State<'_, AdminState>) -> Res<()> {
    admin.hub()?.reject_pending(&key, &id)
}

/// Applies the pending policy change: re-reads the policy, refuses a stale change, backs up, writes with If-Match.
#[tauri::command]
pub async fn admin_apply_pending(key: String, id: String, admin: State<'_, AdminState>) -> Res<ApplyResult> {
    admin.hub()?.apply_pending(&key, &id).await
}

#[tauri::command]
pub async fn admin_authorize_device(key: String, node_id: String, admin: State<'_, AdminState>) -> Res<()> {
    admin.hub()?.authorize_device(&key, &node_id).await
}

#[tauri::command]
pub async fn admin_expire_device(key: String, node_id: String, admin: State<'_, AdminState>) -> Res<()> {
    admin.hub()?.expire_device(&key, &node_id).await
}

#[tauri::command]
pub async fn admin_delete_device(key: String, node_id: String, admin: State<'_, AdminState>) -> Res<()> {
    admin.hub()?.delete_device(&key, &node_id).await
}

#[tauri::command]
pub async fn admin_set_device_tags(key: String, node_id: String, tags: Vec<String>, admin: State<'_, AdminState>) -> Res<()> {
    admin.hub()?.set_device_tags(&key, &node_id, &tags).await
}

/// Creates an auth key. The secret is returned once to the window; it is never logged or stored.
#[tauri::command]
pub async fn admin_create_auth_key(key: String, request: AuthKeyRequest, admin: State<'_, AdminState>) -> Res<AuthKeyCreated> {
    admin.hub()?.create_auth_key(&key, &request).await
}

#[cfg(test)]
mod tests {
    use super::program_path;
    use std::path::PathBuf;

    #[test]
    fn the_agent_command_names_a_file_that_outlives_the_window() {
        let exe = || Some(PathBuf::from("/tmp/.mount_abc/usr/bin/tailscale-manager"));
        assert_eq!(program_path(Some("/home/a/Apps/tsm.AppImage".into()), exe()), "/home/a/Apps/tsm.AppImage");
        assert_eq!(program_path(None, Some(PathBuf::from("/usr/bin/tailscale-manager"))), "/usr/bin/tailscale-manager");
        assert_eq!(program_path(Some("".into()), None), "tailscale-manager");
    }
}
