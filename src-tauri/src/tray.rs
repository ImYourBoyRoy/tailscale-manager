// ./src-tauri/src/tray.rs
/*
 * System-tray / menu-bar presence: a status-aware icon, a tooltip, and a menu that is rebuilt only
 * when its content changes (status line, connect/disconnect, exit node, accounts). All behaviour is
 * Rust; the web layer never touches the tray.
 */

use crate::accounts::AccountView;
use crate::app_update::AppUpdates;
use crate::insights::{Severity, StatusBundle};
use crate::monitor::Monitor;
use crate::tray_menu::{self, ExitMenu};
use parking_lot::Mutex;
use tauri::image::Image;
use tauri::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, Wry};

const ON: &[u8] = include_bytes!("../icons/tray-on.png");
const OFF: &[u8] = include_bytes!("../icons/tray-off.png");
const ATTENTION: &[u8] = include_bytes!("../icons/tray-attention.png");
const TEMPLATE_ON: &[u8] = include_bytes!("../icons/tray-template.png");
const TEMPLATE_OFF: &[u8] = include_bytes!("../icons/tray-template-off.png");

pub const TRAY_ID: &str = "main";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    On,
    Off,
    Attention,
}

/// Facts the menu shows that do not come from the status itself.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct TrayExtras {
    /// Files waiting in the Taildrop inbox.
    pub files_waiting: usize,
    /// Tailscale's suggested exit node (the name `tailscale exit-node suggest` printed).
    pub suggested_exit: Option<String>,
}

#[derive(Default)]
pub struct TrayState {
    signature: Mutex<String>,
    /// Last icon and tooltip applied, so unchanged values are not re-sent (on Linux every icon set rewrites a file).
    applied: Mutex<(Option<Look>, String)>,
    extras: Mutex<TrayExtras>,
}

/// Records how many Taildrop files are waiting; the next `refresh` shows it.
pub fn set_files_waiting(app: &AppHandle, count: usize) {
    if let Some(state) = app.try_state::<TrayState>() {
        state.extras.lock().files_waiting = count;
    }
}

/// Records Tailscale's suggested exit node (None when it has none); the next `refresh` shows it.
pub fn set_suggested_exit(app: &AppHandle, name: Option<String>) {
    if let Some(state) = app.try_state::<TrayState>() {
        state.extras.lock().suggested_exit = name;
    }
}

/// Makes the next `refresh` rebuild the menu. Native check items flip themselves when clicked, so after an
/// exit-node click the menu must be rebuilt even if the status turns out unchanged.
fn invalidate(app: &AppHandle) {
    if let Some(state) = app.try_state::<TrayState>() {
        state.signature.lock().clear();
    }
}

/// Connected and healthy / needs attention / off.
pub fn look(b: &StatusBundle) -> Look {
    match b.status.backend_state.as_str() {
        "Running" => {
            if b.insights.warnings.iter().any(|w| w.severity != Severity::Info) {
                Look::Attention
            } else {
                Look::On
            }
        }
        "NeedsLogin" | "NeedsMachineAuth" => Look::Attention,
        _ => Look::Off,
    }
}

fn is_macos() -> bool {
    cfg!(target_os = "macos")
}

fn icon_for(look: Look) -> Option<Image<'static>> {
    let bytes = match (is_macos(), look) {
        (true, Look::Off) => TEMPLATE_OFF,
        (true, _) => TEMPLATE_ON,
        (false, Look::On) => ON,
        (false, Look::Off) => OFF,
        (false, Look::Attention) => ATTENTION,
    };
    Image::from_bytes(bytes).ok()
}

fn status_line(b: &StatusBundle) -> String {
    match b.status.backend_state.as_str() {
        "Running" => format!("Connected · {} of {} devices online", b.insights.online, b.insights.total),
        "Stopped" => "Disconnected".into(),
        "NeedsLogin" | "NoState" => "Signed out".into(),
        "NeedsMachineAuth" => "Waiting for approval".into(),
        "Starting" => "Connecting…".into(),
        other => other.to_string(),
    }
}

fn exit_node_name(b: &StatusBundle) -> Option<String> {
    let id = b.insights.exit_node_in_use.as_deref()?;
    b.status.peer.as_ref()?.values().find(|p| p.id == id).map(|p| p.host_name.clone())
}

fn account_label(a: &AccountView) -> String {
    a.label.clone().filter(|l| !l.is_empty()).unwrap_or_else(|| if a.nickname.is_empty() { a.account.clone() } else { a.nickname.clone() })
}

/// The menu entry for an app update, when there is one worth showing.
fn update_label(app: &AppHandle) -> Option<String> {
    let (version, ready) = app.try_state::<AppUpdates>()?.tray_offer()?;
    Some(if ready { format!("Restart to update to {version}") } else { format!("Update available: {version}") })
}

/// The connect/disconnect entry and whether it can be chosen. `None` when Tailscale cannot be reached: neither works.
fn toggle_entry(b: Option<&StatusBundle>) -> Option<(&'static str, bool)> {
    let state = b?.status.backend_state.as_str();
    Some((if state == "Running" { "Disconnect" } else { "Connect" }, !matches!(state, "NeedsLogin" | "NoState")))
}

const UNAVAILABLE: &str = "Tailscale is unavailable";

/// Everything the menu shows, as one string: when it is unchanged the menu is not rebuilt.
/// No bundle means Tailscale cannot be reached.
fn signature(b: Option<&StatusBundle>, accounts: &[AccountView], update: Option<&str>, extras: &TrayExtras) -> String {
    let Some(b) = b else { return format!("{UNAVAILABLE}|{}", update.unwrap_or_default()) };
    let accts: Vec<String> = accounts.iter().map(|a| format!("{}:{}:{}", a.id, a.selected, account_label(a))).collect();
    format!(
        "{}|{}|{:?}|{}|{}|{}|{:?}|{}",
        status_line(b),
        exit_node_name(b).unwrap_or_default(),
        look(b),
        accts.join(","),
        update.unwrap_or_default(),
        extras.files_waiting,
        tray_menu::exit_menu(b, extras.suggested_exit.as_deref()),
        tray_menu::own_ip(b).unwrap_or_default()
    )
}

/// The "Exit node" submenu: "None", then the nodes `tray_menu::exit_menu` chose, in its order.
fn exit_submenu(app: &AppHandle, m: &ExitMenu) -> tauri::Result<Submenu<Wry>> {
    let sub = Submenu::with_id(app, "exit-nodes", &m.title, true)?;
    sub.append(&CheckMenuItem::with_id(app, "exit-off", "None", true, m.none_checked, None::<&str>)?)?;
    for item in &m.items {
        sub.append(&CheckMenuItem::with_id(app, format!("exit:{}", item.target), &item.label, item.enabled, item.checked, None::<&str>)?)?;
    }
    if m.hidden > 0 {
        sub.append(&MenuItem::with_id(app, "exit-more", tray_menu::hidden_label(m.hidden), false, None::<&str>)?)?;
    }
    Ok(sub)
}

/// The menu while Tailscale cannot be reached: nothing in it claims a connection or offers what cannot work.
fn build_unavailable_menu(app: &AppHandle) -> tauri::Result<Menu<Wry>> {
    let menu = Menu::new(app)?;
    menu.append(&MenuItem::with_id(app, "status", UNAVAILABLE, false, None::<&str>)?)?;
    menu.append(&MenuItem::with_id(app, "open", "Open Tailscale Manager", true, None::<&str>)?)?;
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    if let Some(label) = update_label(app) {
        menu.append(&MenuItem::with_id(app, "app-update", label, true, None::<&str>)?)?;
    }
    menu.append(&MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?)?;
    Ok(menu)
}

fn build_menu(app: &AppHandle, b: &StatusBundle, accounts: &[AccountView], extras: &TrayExtras) -> tauri::Result<Menu<Wry>> {
    let (toggle_label, toggle_enabled) = toggle_entry(Some(b)).unwrap_or(("Connect", false));
    let header = MenuItem::with_id(app, "status", status_line(b), false, None::<&str>)?;
    let open = MenuItem::with_id(app, "open", "Open Tailscale Manager", true, None::<&str>)?;
    let toggle = MenuItem::with_id(app, "toggle", toggle_label, toggle_enabled, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let sep1 = PredefinedMenuItem::separator(app)?;
    let sep2 = PredefinedMenuItem::separator(app)?;

    let menu = Menu::new(app)?;
    menu.append(&header)?;
    menu.append(&open)?;
    menu.append(&sep1)?;
    if extras.files_waiting > 0 {
        menu.append(&MenuItem::with_id(app, "receive-files", crate::taildrop::receive_label(extras.files_waiting), true, None::<&str>)?)?;
    }
    menu.append(&toggle)?;
    if let Some(m) = tray_menu::exit_menu(b, extras.suggested_exit.as_deref()) {
        menu.append(&exit_submenu(app, &m)?)?;
    } else if let Some(name) = exit_node_name(b) {
        menu.append(&MenuItem::with_id(app, "exit-off", format!("Stop using exit node ({})", name), true, None::<&str>)?)?;
    }
    if accounts.len() > 1 {
        let sub = Submenu::with_id(app, "accounts", "Switch account", true)?;
        for a in accounts {
            sub.append(&CheckMenuItem::with_id(app, format!("account:{}", a.id), account_label(a), true, a.selected, None::<&str>)?)?;
        }
        menu.append(&sub)?;
    }
    if let Some(ip) = tray_menu::own_ip(b) {
        menu.append(&MenuItem::with_id(app, "copy-ip", tray_menu::copy_ip_label(&ip), true, None::<&str>)?)?;
    }
    menu.append(&sep2)?;
    if let Some(label) = update_label(app) {
        menu.append(&MenuItem::with_id(app, "app-update", label, true, None::<&str>)?)?;
    }
    menu.append(&quit)?;
    Ok(menu)
}

pub fn show_main_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

fn on_menu(app: &AppHandle, event: MenuEvent) {
    let id = event.id().as_ref().to_string();
    match id.as_str() {
        "open" => show_main_window(app),
        "app-update" => {
            show_main_window(app);
            let _ = app.emit("navigate", "updates");
        }
        "quit" => app.exit(0),
        "toggle" => spawn_op(app, |a| async move { crate::commands::toggle_connection(&a).await }),
        "exit-off" => {
            invalidate(app);
            spawn_op(app, |a| async move { crate::commands::stop_exit_node(&a).await });
        }
        "receive-files" => spawn_op(app, |a| async move { crate::commands::receive_files_from_tray(&a).await }),
        "copy-ip" => spawn_op(app, |a| async move { crate::commands::copy_own_ip(&a).await }),
        other => {
            if let Some(target) = other.strip_prefix("exit:") {
                invalidate(app);
                let target = target.to_string();
                spawn_op(app, move |a| async move { crate::commands::set_exit_node_op(&a, &target).await });
            } else if let Some(account_id) = other.strip_prefix("account:") {
                invalidate(app); // the click moved the tick; the switch may still fail
                let account_id = account_id.to_string();
                spawn_op(app, move |a| async move { crate::commands::switch_account_op(&a, &account_id).await.map(|_| ()) });
            }
        }
    }
}

/// Runs a tray action off the UI thread, logs a failure, then asks the monitor for a fresh status.
fn spawn_op<F, Fut>(app: &AppHandle, op: F)
where
    F: FnOnce(AppHandle) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = Result<(), String>> + Send + 'static,
{
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(e) = op(app.clone()).await {
            let state = app.state::<crate::AppState>();
            state.logger.log(Some(&app), crate::debug_logger::LogLevel::Error, "Tray", &e, None);
        }
        app.state::<crate::monitor::Monitor>().wake();
    });
}

/// Creates the tray icon with a minimal menu; `refresh` fills in the real content once a status arrives.
pub fn build(app: &AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Open Tailscale Manager", true, None::<&str>)?;
    let sep = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &sep, &quit])?;

    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip("Tailscale Manager")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(on_menu)
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                show_main_window(tray.app_handle());
            }
        });
    // On macOS the menu-bar icons are monochrome "template" images (adapting to light and dark bars);
    // `icon_templated` is a plain `icon` on Linux and Windows.
    if let Some(icon) = icon_for(Look::Off) {
        builder = builder.icon_templated(icon);
    }
    builder.build(app)?;
    Ok(())
}

/// Brings icon, tooltip and (when its content changed) menu in line with the monitor's latest reading.
///
/// Runs on the main thread, and reads the state there: native menu calls from any other thread wait for the main
/// thread, so a lock held across them would freeze the app when a menu click or a window command needs it too.
/// Reading late also means that updates asked for at the same time cannot leave the older one showing.
pub fn refresh(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || apply(&handle));
}

fn apply(app: &AppHandle) {
    let Some(tray) = app.tray_by_id(TRAY_ID) else { return };
    let monitor = app.state::<Monitor>();
    let Some(latest) = monitor.latest() else { return };
    let b = latest.as_deref().ok();
    let accounts = monitor.accounts();
    apply_look(app, &tray, b.map_or(Look::Off, look), &format!("Tailscale Manager: {}", b.map_or(UNAVAILABLE.to_string(), status_line)));

    let state = app.state::<TrayState>();
    let extras = state.extras.lock().clone();
    let sig = signature(b, &accounts, update_label(app).as_deref(), &extras);
    if *state.signature.lock() == sig {
        return;
    }
    let menu = match b {
        Some(b) => build_menu(app, b, &accounts, &extras),
        None => build_unavailable_menu(app),
    };
    if menu.and_then(|m| tray.set_menu(Some(m))).is_ok() {
        *state.signature.lock() = sig;
    }
}

/// Sets icon and tooltip only when they changed. No lock is held while the tray is touched.
fn apply_look(app: &AppHandle, tray: &tauri::tray::TrayIcon, look: Look, tooltip: &str) {
    let state = app.state::<TrayState>();
    let before = std::mem::replace(&mut *state.applied.lock(), (Some(look), tooltip.to_string()));
    if before.1 != tooltip {
        let _ = tray.set_tooltip(Some(tooltip.to_string()));
    }
    if before.0 != Some(look)
        && let Some(icon) = icon_for(look)
    {
        let _ = tray.set_icon_templated(Some(icon));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::insights::{bundle, tests::{NOW, status}};

    #[test]
    fn look_reflects_state_and_warnings() {
        // The shared fixture carries health warnings, so a running device needs attention.
        assert_eq!(look(&bundle(status("Running", None, true), NOW)), Look::Attention);
        assert_eq!(look(&bundle(status("Stopped", None, true), NOW)), Look::Off);
        assert_eq!(look(&bundle(status("NeedsLogin", None, true), NOW)), Look::Attention);
    }

    #[test]
    fn status_line_and_signature_change_with_content() {
        let a = bundle(status("Running", None, true), NOW);
        let b = bundle(status("Running", Some("b"), true), NOW);
        assert!(status_line(&a).starts_with("Connected · 3 of 4"));
        let none = TrayExtras::default();
        assert_ne!(signature(Some(&a), &[], None, &none), signature(Some(&b), &[], None, &none), "exit node changes the menu");
        assert_eq!(exit_node_name(&b).as_deref(), Some("relay-box"));
        assert_eq!(signature(Some(&a), &[], None, &none), signature(Some(&a), &[], None, &none));
        assert_ne!(signature(Some(&a), &[], None, &none), signature(Some(&a), &[], Some("Update available: 2.0.0"), &none), "an app update changes the menu");
    }

    #[test]
    fn waiting_files_and_the_suggestion_change_the_menu() {
        let a = bundle(status("Running", None, true), NOW);
        let base = TrayExtras::default();
        let files = TrayExtras { files_waiting: 2, ..Default::default() };
        let suggested = TrayExtras { suggested_exit: Some("relay-box".into()), ..Default::default() };
        assert_ne!(signature(Some(&a), &[], None, &base), signature(Some(&a), &[], None, &files));
        assert_ne!(signature(Some(&a), &[], None, &files), signature(Some(&a), &[], None, &TrayExtras { files_waiting: 3, ..Default::default() }));
        assert_ne!(signature(Some(&a), &[], None, &base), signature(Some(&a), &[], None, &suggested), "the suggested node is labelled in the submenu");
    }

    #[test]
    fn an_unreachable_tailscale_is_never_shown_as_connected() {
        let up = bundle(status("Running", None, true), NOW);
        let none = TrayExtras::default();
        let gone = signature(None, &[], None, &none);
        assert_ne!(signature(Some(&up), &[], None, &none), gone, "the menu is rebuilt, and again on recovery");
        assert!(gone.contains("unavailable") && !gone.contains("Connected"));
        assert_ne!(gone, signature(None, &[], Some("Update available: 2.0.0"), &none));
        assert_eq!(toggle_entry(None), None, "neither connecting nor disconnecting can work");
        assert_eq!(toggle_entry(Some(&up)), Some(("Disconnect", true)));
        assert_eq!(toggle_entry(Some(&bundle(status("Stopped", None, true), NOW))), Some(("Connect", true)));
        assert_eq!(toggle_entry(Some(&bundle(status("NeedsLogin", None, true), NOW))), Some(("Connect", false)));
    }

    #[test]
    fn icons_decode() {
        for bytes in [ON, OFF, ATTENTION, TEMPLATE_ON, TEMPLATE_OFF] {
            assert!(Image::from_bytes(bytes).is_ok());
        }
    }
}
