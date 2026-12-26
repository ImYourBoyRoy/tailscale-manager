// ./src-tauri/src/lib.rs
/*
 * Tailscale Manager backend. This file only wires things together: plugins, managed state, the tray,
 * the shared status monitor and the MCP server. Logic lives in the modules below; IPC commands live
 * in commands.rs; all styling and presentation live in the web layer (src/), never here.
 */

#![deny(clippy::all, warnings)]

mod accounts;
mod admin;
mod admin_logic;
mod admin_store;
mod agent_activity;
mod agent_controls;
mod agent_schema;
mod agent_tools;
mod app_update;
mod bugreport;
mod certs;
mod cli;
mod clipboard;
mod commands;
mod control_server;
mod credentials;
mod debug_logger;
mod diagnostics;
mod dns;
#[cfg(test)]
mod docs_check;
mod drive;
mod events;
mod favorites;
#[cfg(test)]
mod fake_http;
mod insights;
mod live;
mod localapi;
mod mcp_guide;
mod mcp_server;
mod metrics;
mod monitor;
mod operator;
mod pending_watch;
mod serve;
mod settings;
mod taildrop;
mod tailscale;
mod tailscale_update;
mod terminal;
mod tray;
mod tray_menu;
mod tsadmin;
mod tsapi;
#[cfg(target_os = "linux")]
mod window_buttons;

use debug_logger::{DebugLogger, LogLevel};
use mcp_server::{MCP_PORT, McpServer, McpState};
use tailscale::TailscaleCli;
use tauri::{Manager, WindowEvent};

pub struct AppState {
    pub logger: DebugLogger,
    /// The in-flight `tailscale up|login` process while a browser sign-in is pending. Dropping it cancels the sign-in.
    pub login_child: tokio::sync::Mutex<Option<tokio::process::Child>>,
}

/// Handles the command line (see `cli.rs`). `None` means: open the window.
pub fn run_cli(args: &[String]) -> Option<i32> {
    cli::run(args)
}

/// Runs the MCP server over stdin/stdout (`tailscale-manager --mcp-stdio`) with no window.
/// stdout carries protocol messages only.
pub(crate) fn run_mcp_stdio() -> std::io::Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    rt.block_on(async {
        let logger = DebugLogger::new(200);
        // The admin layer needs the app data folder and the keychain; without them the tools say so.
        let mut state = McpState::new(logger.clone(), None);
        if let Some(dir) = admin_store::default_data_dir() {
            state = state.with_agent_files(dir);
        }
        if let Ok(hub) = admin::AdminHub::headless(logger) {
            state = state.with_admin(admin::AgentAdmin::new(std::sync::Arc::new(hub)));
        }
        let stdin = tokio::io::BufReader::new(tokio::io::stdin());
        mcp_server::run_stdio(&state, stdin, tokio::io::stdout()).await
    })
}

pub fn run() {
    let logger = DebugLogger::new(500);

    tauri::Builder::default()
        // Must be first: a second launch focuses the running window instead of starting another app
        // (which would also fail to bind the MCP port).
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| tray::show_main_window(app)))
        .plugin(tauri_plugin_window_state::Builder::default().build())
        // Signed in-app updates. Used from Rust only (src/app_update.rs): the window gets no updater permissions.
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        // File and folder choosers. Used from Rust only (commands.rs): the window gets no dialog permissions.
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec!["--minimized"]),
        ))
        .manage(AppState { logger, login_child: Default::default() })
        .manage(monitor::Monitor::new())
        .manage(commands::ApiState::new())
        .on_window_event(|window, event| {
            // Optional "close to tray": hide instead of quitting. Off by default (a tray may not be visible).
            if let WindowEvent::CloseRequested { api, .. } = event
                && window.label() == "main"
                && window.app_handle().state::<settings::SettingsStore>().get().close_to_tray
            {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_status_bundle,
            commands::refresh_status,
            commands::get_history,
            commands::get_prefs,
            commands::get_netcheck,
            commands::get_derp_regions,
            commands::run_diagnostics,
            commands::tailscale_up,
            commands::tailscale_down,
            commands::tailscale_set,
            commands::toggle_connection_cmd,
            commands::suggest_exit_node,
            commands::tailscale_logout,
            commands::grant_operator,
            commands::get_operator_status,
            commands::get_lock_status,
            commands::get_serve_status,
            commands::get_funnel_status,
            commands::send_file,
            commands::receive_files,
            commands::get_waiting_files,
            commands::ping_peer,
            commands::open_ssh,
            commands::pick_files,
            commands::pick_folder,
            commands::get_favorites,
            commands::set_favorite,
            commands::generate_auth_url,
            commands::list_accounts,
            commands::get_account_snapshots,
            commands::switch_account,
            commands::add_account,
            commands::cancel_login,
            commands::remove_account,
            commands::set_account_label,
            commands::set_account_api,
            commands::remove_account_api,
            commands::refresh_live_accounts,
            commands::get_admin_settings,
            commands::get_admin_scopes,
            commands::set_admin_credential,
            commands::remove_admin_credential,
            commands::set_admin_capabilities,
            commands::check_admin_access,
            commands::admin_list_devices,
            commands::admin_approve_routes,
            commands::admin_get_policy,
            commands::admin_validate_policy,
            commands::admin_get_pending,
            commands::admin_pending_accounts,
            commands::admin_reject_pending,
            commands::admin_apply_pending,
            commands::admin_authorize_device,
            commands::admin_expire_device,
            commands::admin_delete_device,
            commands::admin_set_device_tags,
            commands::admin_create_auth_key,
            commands::get_app_settings,
            commands::set_app_settings,
            commands::test_notification,
            commands::check_update,
            commands::upgrade_tailscale,
            commands::get_app_update,
            commands::check_app_update,
            commands::download_app_update,
            commands::install_app_update,
            commands::skip_app_update,
            commands::dismiss_app_update_notice,
            commands::open_url,
            commands::get_debug_logs,
            commands::clear_debug_logs,
            commands::get_mcp_info,
            commands::rotate_mcp_token,
            commands::list_all_mcp_tools,
            commands::get_agent_controls,
            commands::set_agent_controls,
            commands::get_agent_activity,
            commands::clear_agent_activity,
            commands::get_agent_skill_status,
            commands::install_agent_skill,
            commands::mcp_local_call,
            commands::get_dns_status,
            commands::dns_query,
            commands::create_bug_report,
            commands::serve_get,
            commands::serve_add,
            commands::serve_remove,
            commands::serve_reset,
            commands::serve_set_funnel,
            commands::get_client_metrics,
            commands::drive_get,
            commands::drive_share,
            commands::drive_rename,
            commands::drive_unshare,
            commands::cert_get,
            commands::cert_save,
        ])
        .setup(|app| {
            let handle = app.handle();
            let state = handle.state::<AppState>();

            // AppImage on Linux: use the desktop's real titlebar buttons (minimize, maximize), not the bundled default.
            #[cfg(target_os = "linux")]
            if let Some(layout) = window_buttons::apply_if_appimage() {
                state.logger.log(Some(handle), debug_logger::LogLevel::Info, "Window", &format!("Titlebar buttons follow the desktop: {}", layout), None);
            }

            // Persistent, Rust-owned state.
            handle.manage(accounts::AccountStore::load(handle.path().app_data_dir().ok().map(|d| d.join("accounts.json"))));
            let settings = settings::SettingsStore::load(handle.path().app_config_dir().ok().map(|d| d.join("settings.json")));
            // After an update the app relaunches with the old arguments: show the window so the user sees it worked.
            let updates = app_update::AppUpdates::load(handle.path().app_config_dir().ok());
            let start_hidden = settings.get().start_minimized && std::env::args().any(|a| a == "--minimized") && !updates.was_just_updated();
            handle.manage(settings);
            handle.manage(favorites::FavoritesStore::load(handle.path().app_config_dir().ok().map(|d| d.join("favorites.json"))));
            handle.manage(updates.clone());

            // MCP server (loopback, token-protected). A taken port is surfaced in the setup check, not fatal.
            let mut mcp_state = McpState::new(state.logger.clone(), handle.path().app_config_dir().ok());
            if let Ok(dir) = handle.path().app_data_dir() {
                mcp_state = mcp_state.with_agent_files(dir).guard_controls();
            }

            // Admin layer (Tailscale API with a separate admin credential, opt-in per account). The
            // window gets the full hub; MCP gets only the agent-safe wrapper.
            let api_state = handle.state::<commands::ApiState>();
            let admin_hub = match (api_state.api.clone(), handle.path().app_data_dir()) {
                (Ok(api), Ok(dir)) => {
                    handle.state::<monitor::Monitor>().watch_pending(dir.clone());
                    let accounts = handle.state::<accounts::AccountStore>().inner().clone();
                    let hub = std::sync::Arc::new(admin::AdminHub::new(api, api_state.creds.clone(), accounts, dir, state.logger.clone()));
                    let (app, logger) = (handle.clone(), state.logger.clone());
                    // A proposal filed here is announced the same way as one from another process, so never twice.
                    hub.set_notifier(std::sync::Arc::new(move |_: &str, _: &str| app.state::<monitor::Monitor>().check_pending(&app, &logger)));
                    mcp_state = mcp_state.with_admin(admin::AgentAdmin::new(hub.clone()));
                    Some(hub)
                }
                _ => None,
            };
            handle.manage(commands::AdminState(admin_hub));
            handle.manage(mcp_state.clone());
            McpServer::start(mcp_state, MCP_PORT);

            // The tray is optional: a desktop without a tray area must not stop the app from starting.
            handle.manage(tray::TrayState::default());
            if let Err(e) = tray::build(handle) {
                state.logger.log(Some(handle), LogLevel::Warn, "Tray", &format!("Could not create the tray icon: {}", e), None);
            }

            state.logger.log(
                Some(handle),
                LogLevel::Info,
                "System",
                &format!("Tailscale Manager v{} on {}/{}", env!("CARGO_PKG_VERSION"), std::env::consts::OS, std::env::consts::ARCH),
                Some(format!("Resolved Tailscale binary: {}\nMCP endpoint: http://127.0.0.1:{}/mcp (bearer token required)", TailscaleCli::get_binary_path(), MCP_PORT)),
            );

            // Started by hand: say so right away, the window can take a moment to appear. Not for the login item.
            if !start_hidden && handle.state::<settings::SettingsStore>().get().notifications.starting {
                let (app, logger) = (handle.clone(), state.logger.clone());
                std::thread::spawn(move || {
                    monitor::deliver(&app, &logger, &events::Notice { title: "Opening Tailscale Manager\u{2026}".into(), body: "The window will appear in a moment.".into() });
                });
            }

            // Started by the login item: stay in the tray.
            if start_hidden && let Some(w) = handle.get_webview_window("main") {
                let _ = w.hide();
            }

            // One shared poller for the window, tray and notifications.
            handle.state::<monitor::Monitor>().spawn(handle.clone(), state.logger.clone());
            updates.spawn(handle.clone(), state.logger.clone());
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running Tailscale Manager");
}
