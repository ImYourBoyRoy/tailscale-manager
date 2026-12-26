// ./src-tauri/src/app_update.rs
/*
 * Updates for Tailscale Manager itself (the Tailscale client is handled in tailscale_update.rs).
 *
 * Rust owns the whole flow and the web layer only presents it: where this copy was installed from
 * (and so whether it can replace itself), the check against the release manifest, the download with
 * progress, signature verification, install and restart, the "skip this version" memory, desktop
 * notifications and the tray entry. Every change is published to the window as an `app-update`
 * event carrying one `AppUpdateState`, so the UI never infers anything.
 *
 * Trust model: releases are signed with a minisign key whose public half is compiled into the app
 * (`plugins.updater.pubkey` in tauri.conf.json). The updater refuses any package that does not
 * verify, and `requireSignedVersion` ties each signature to the version it was made for, so the
 * (unsigned) manifest cannot be used to push an older, validly signed build. Nothing is installed
 * without the user pressing a button.
 */

use crate::debug_logger::{DebugLogger, LogLevel};
use crate::events::Notice;
use crate::mcp_server::write_private_file;
use crate::settings::SettingsStore;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::{Update, UpdaterExt};

pub const RELEASES_URL: &str = "https://github.com/imyourboyroy/tailscale-manager/releases";
const EVENT: &str = "app-update";

/// First automatic check, after startup has settled.
const FIRST_CHECK_DELAY: Duration = Duration::from_secs(45);
/// How often the background loop looks at the clock (cheap; the real cadence is below).
const TICK: Duration = Duration::from_secs(30 * 60);
/// A successful automatic check is repeated after this long.
const CHECK_EVERY_SECS: i64 = 12 * 60 * 60;
/// A failed one (offline, GitHub down) is retried sooner.
const RETRY_AFTER_FAILURE_SECS: i64 = 60 * 60;
const CHECK_TIMEOUT: Duration = Duration::from_secs(20);
/// A download that has neither finished nor failed by now is stuck.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(20 * 60);
const MAX_NOTES_CHARS: usize = 6000;

// ---------------------------------------------------------------------------
// Where this copy came from, and whether it can replace itself
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InstallKind {
    /// Linux AppImage: the file is replaced in place.
    AppImage,
    /// macOS `.app` in a normal location: the bundle is replaced in place.
    MacApp,
    /// Windows installer build: the new installer runs for the current user.
    WindowsInstall,
    /// Linux `.deb` / `.rpm` under /usr or /opt: the package manager owns the files.
    LinuxPackage,
    /// macOS app opened from a disk image or a quarantined temporary location.
    MacTransient,
    /// A debug build from a source checkout.
    Development,
    /// A bare binary or source install with no release bundle to swap.
    Other,
}

impl InstallKind {
    pub fn can_self_update(self) -> bool {
        matches!(self, Self::AppImage | Self::MacApp | Self::WindowsInstall)
    }
}

/// Decides the install kind from facts about the running process. Pure, so it is unit-tested for
/// every platform from any platform.
pub fn classify(os: &str, exe: &Path, appimage: bool, debug: bool) -> InstallKind {
    if debug {
        return InstallKind::Development;
    }
    let path = exe.to_string_lossy();
    match os {
        "linux" => {
            if appimage {
                InstallKind::AppImage
            } else if exe.starts_with("/usr") || exe.starts_with("/opt") {
                InstallKind::LinuxPackage
            } else {
                InstallKind::Other
            }
        }
        "macos" => {
            if path.starts_with("/Volumes/") || path.contains("/AppTranslocation/") {
                InstallKind::MacTransient
            } else if path.contains(".app/Contents/MacOS") {
                InstallKind::MacApp
            } else {
                InstallKind::Other
            }
        }
        "windows" => InstallKind::WindowsInstall,
        _ => InstallKind::Other,
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct InstallInfo {
    pub kind: InstallKind,
    pub self_update: bool,
    /// Plain-language explanation shown next to the update controls.
    pub detail: String,
}

pub fn install_info(kind: InstallKind) -> InstallInfo {
    let detail = match kind {
        InstallKind::AppImage => "Updates replace this AppImage file in place.",
        InstallKind::MacApp => "Updates replace Tailscale Manager.app in place.",
        InstallKind::WindowsInstall => "The installer runs for your user account, then Tailscale Manager reopens.",
        InstallKind::LinuxPackage => {
            "This copy was installed from a .deb or .rpm package, so your package manager owns its files. Download the newer package from the release page and install it over this one."
        }
        InstallKind::MacTransient => {
            "Tailscale Manager is running from a disk image or a temporary location. Move it to the Applications folder and open it from there to turn on updates."
        }
        InstallKind::Development => "This is a development build, so update checks are off.",
        InstallKind::Other => {
            "This copy was not installed from a release bundle, so it cannot replace itself. Install a release, or rebuild from source."
        }
    };
    InstallInfo { kind, self_update: kind.can_self_update(), detail: detail.to_string() }
}

/// Like `install_info`, but knowing which package the release offers for this copy. The updater
/// picks `<os>-<arch>-deb` / `-rpm` entries from the manifest for package installs; when the release
/// has one, the app can install it itself (after the system's administrator prompt). When the
/// manifest only has the generic entry, a package install is still updated by hand.
pub fn install_info_for(kind: InstallKind, package_url: Option<&str>) -> InstallInfo {
    let is_package = |u: &str| {
        let u = u.split(['?', '#']).next().unwrap_or(u).to_ascii_lowercase();
        u.ends_with(".deb") || u.ends_with(".rpm")
    };
    match (kind, package_url) {
        (InstallKind::LinuxPackage, Some(url)) if is_package(url) => InstallInfo {
            kind,
            self_update: true,
            detail: "Installing the update asks for administrator approval, then your package manager replaces this copy.".to_string(),
        },
        _ => install_info(kind),
    }
}

fn detect_kind() -> InstallKind {
    let exe = std::env::current_exe().unwrap_or_default();
    classify(std::env::consts::OS, &exe, std::env::var_os("APPIMAGE").is_some(), cfg!(debug_assertions))
}

// ---------------------------------------------------------------------------
// State published to the window
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Phase {
    /// Nothing checked yet this session.
    Idle,
    Checking,
    UpToDate,
    Available,
    Downloading { received: u64, total: Option<u64>, percent: Option<u8> },
    /// Downloaded and verified; waiting for the user to restart into it.
    Ready,
    Installing,
    Failed { message: String },
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub version: String,
    /// Release notes as plain text (never HTML).
    pub notes: String,
    /// RFC 3339 publication time, when the manifest has one.
    pub published: Option<String>,
    pub url: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct AppUpdateState {
    pub current_version: String,
    pub install: InstallInfo,
    pub phase: Phase,
    pub release: Option<ReleaseInfo>,
    /// Unix seconds of the last successful check.
    pub last_checked: Option<i64>,
    /// The offered version is the one the user chose to skip.
    pub skipped: bool,
    /// Set for one session after an update: the version we came from.
    pub just_updated: Option<String>,
    pub releases_url: String,
}

// ---------------------------------------------------------------------------
// Small pure helpers
// ---------------------------------------------------------------------------

pub fn progress_percent(received: u64, total: Option<u64>) -> Option<u8> {
    let total = total.filter(|t| *t > 0)?;
    Some(((received.min(total) as f64 / total as f64) * 100.0).floor() as u8)
}

/// Release notes arrive from the network: keep text only, drop control characters, collapse long
/// runs of blank lines and cap the length.
pub fn clean_notes(raw: &str) -> String {
    let mut out = String::new();
    let mut blank_run = 0;
    for line in raw.replace("\r\n", "\n").lines() {
        let line: String = line.chars().filter(|c| !c.is_control() || *c == '\t').collect();
        let line = line.trim_end();
        if line.is_empty() {
            blank_run += 1;
            if blank_run > 1 {
                continue;
            }
        } else {
            blank_run = 0;
        }
        out.push_str(line);
        out.push('\n');
    }
    let trimmed = out.trim();
    if trimmed.chars().count() <= MAX_NOTES_CHARS {
        return trimmed.to_string();
    }
    let cut: String = trimmed.chars().take(MAX_NOTES_CHARS).collect();
    format!("{}…", cut.trim_end())
}

/// Whether the background loop should check now.
pub fn check_due(last_attempt: Option<i64>, last_failed: bool, now: i64) -> bool {
    let Some(at) = last_attempt else { return true };
    let wait = if last_failed { RETRY_AFTER_FAILURE_SECS } else { CHECK_EVERY_SECS };
    now - at >= wait
}

/// A found update deserves a desktop notification once per version, unless skipped or disabled.
pub fn should_notify(enabled: bool, version: &str, skipped: Option<&str>, notified: Option<&str>) -> bool {
    enabled && skipped != Some(version) && notified != Some(version)
}

/// Turns the updater's errors into something a person can act on.
pub fn friendly_error(e: &tauri_plugin_updater::Error) -> String {
    use tauri_plugin_updater::Error as E;
    match e {
        E::Reqwest(_) | E::Network(_) => "Could not reach GitHub. Check your internet connection and try again.".to_string(),
        E::ReleaseNotFound | E::TargetNotFound(_) | E::TargetsNotFound(_) => {
            "The release server has no build of Tailscale Manager for this system yet.".to_string()
        }
        E::Minisign(_) | E::Base64(_) | E::SignatureUtf8(_) => {
            "The downloaded update failed its signature check and was not installed.".to_string()
        }
        E::SignedVersionMismatch { .. } | E::MissingSignedVersion => {
            "The update's signature does not match the version it announced, so it was not installed.".to_string()
        }
        E::AuthenticationFailed => "Administrator approval was cancelled, so nothing was installed.".to_string(),
        E::DebInstallFailed | E::PackageInstallFailed => "Your package manager could not install the update.".to_string(),
        E::Io(io) if io.kind() == std::io::ErrorKind::PermissionDenied => {
            "Tailscale Manager cannot replace itself here (permission denied). Move it to a folder you own, or install the new version manually.".to_string()
        }
        other => other.to_string(),
    }
}

// ---------------------------------------------------------------------------
// Small persisted memory: skipped and already-announced versions
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
struct Memory {
    skipped_version: Option<String>,
    notified_version: Option<String>,
}

fn load_memory(path: Option<&Path>) -> Memory {
    path.and_then(|p| std::fs::read_to_string(p).ok()).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn save_memory(path: Option<&Path>, memory: &Memory) {
    let Some(path) = path else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let Ok(json) = serde_json::to_string_pretty(memory) else { return };
    let tmp = path.with_extension("json.tmp");
    if write_private_file(&tmp, &json).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

// ---------------------------------------------------------------------------
// "Just updated" marker: written right before installing, read once after restart
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize, Deserialize)]
struct Marker {
    from: String,
    to: String,
}

fn write_marker(path: Option<&Path>, from: &str, to: &str) {
    let Some(path) = path else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(json) = serde_json::to_string(&Marker { from: from.into(), to: to.into() }) {
        let _ = write_private_file(path, &json);
    }
}

/// Reads and removes the marker. Returns the previous version only when we really are the new one
/// (a failed install leaves the old version running and the marker is just discarded).
fn take_marker(path: Option<&Path>, current: &str) -> Option<String> {
    let path = path?;
    let marker: Marker = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    let _ = std::fs::remove_file(path);
    (marker.to == current && marker.from != current).then_some(marker.from)
}

// ---------------------------------------------------------------------------
// The manager
// ---------------------------------------------------------------------------

struct Inner {
    kind: InstallKind,
    install: InstallInfo,
    phase: Phase,
    release: Option<ReleaseInfo>,
    last_checked: Option<i64>,
    last_attempt: Option<i64>,
    last_failed: bool,
    just_updated: Option<String>,
    memory: Memory,
    /// The pending update and its verified package, held between "Download" and "Restart". A check that replaces the
    /// update drops the package, so the two always belong together.
    update: Option<Update>,
    package: Option<Arc<Vec<u8>>>,
}

impl Inner {
    /// The update to download now; `None` when its verified package is already here.
    fn to_download(&self) -> Result<Option<Update>, String> {
        if !self.install.self_update {
            return Err(self.install.detail.clone());
        }
        if !matches!(self.phase, Phase::Available | Phase::Failed { .. }) {
            return Err("There is no update to download.".to_string());
        }
        let update = self.update.clone().ok_or_else(|| "There is no update to download. Check for updates first.".to_string())?;
        Ok(self.package.is_none().then_some(update))
    }
}

#[derive(Clone)]
pub struct AppUpdates {
    inner: Arc<Mutex<Inner>>,
    /// One step at a time (check, download, install).
    step: Arc<tokio::sync::Mutex<()>>,
    memory_path: Option<PathBuf>,
    marker_path: Option<PathBuf>,
}

impl AppUpdates {
    pub fn load(config_dir: Option<PathBuf>) -> Self {
        Self::with_kind(config_dir, detect_kind())
    }

    fn with_kind(config_dir: Option<PathBuf>, kind: InstallKind) -> Self {
        let memory_path = config_dir.as_ref().map(|d| d.join("app-update.json"));
        let marker_path = config_dir.as_ref().map(|d| d.join("update-marker.json"));
        let just_updated = take_marker(marker_path.as_deref(), env!("CARGO_PKG_VERSION"));
        Self {
            inner: Arc::new(Mutex::new(Inner {
                kind,
                install: install_info(kind),
                phase: Phase::Idle,
                release: None,
                last_checked: None,
                last_attempt: None,
                last_failed: false,
                just_updated,
                memory: load_memory(memory_path.as_deref()),
                update: None,
                package: None,
            })),
            step: Arc::new(tokio::sync::Mutex::new(())),
            memory_path,
            marker_path,
        }
    }

    /// The app was just replaced by an update (so a hidden login start should still show the window).
    pub fn was_just_updated(&self) -> bool {
        self.inner.lock().just_updated.is_some()
    }

    pub fn state(&self) -> AppUpdateState {
        let g = self.inner.lock();
        AppUpdateState {
            current_version: env!("CARGO_PKG_VERSION").to_string(),
            install: g.install.clone(),
            phase: g.phase.clone(),
            skipped: g.release.as_ref().is_some_and(|r| g.memory.skipped_version.as_deref() == Some(r.version.as_str())),
            release: g.release.clone(),
            last_checked: g.last_checked,
            just_updated: g.just_updated.clone(),
            releases_url: RELEASES_URL.to_string(),
        }
    }

    /// Version worth offering in the tray: available (and not skipped) or ready to install.
    pub fn tray_offer(&self) -> Option<(String, bool)> {
        let g = self.inner.lock();
        let release = g.release.as_ref()?;
        match g.phase {
            Phase::Ready => Some((release.version.clone(), true)),
            Phase::Available | Phase::Downloading { .. } if g.memory.skipped_version.as_deref() != Some(release.version.as_str()) => {
                Some((release.version.clone(), false))
            }
            _ => None,
        }
    }

    fn publish(&self, app: &AppHandle) {
        let _ = app.emit(EVENT, self.state());
        app.state::<crate::monitor::Monitor>().republish_tray(app);
    }

    fn set_phase(&self, app: &AppHandle, phase: Phase) {
        self.inner.lock().phase = phase;
        self.publish(app);
    }

    // ----- check -----

    /// Looks for a newer release. `manual` is the user pressing "Check now": it reports failures and
    /// shows a skipped version again. Automatic checks stay quiet unless something new turns up.
    pub async fn check(&self, app: &AppHandle, logger: &DebugLogger, manual: bool) -> AppUpdateState {
        let Ok(_step) = self.step.try_lock() else { return self.state() };
        let (development, holding) = {
            let g = self.inner.lock();
            (
                g.install.kind == InstallKind::Development && !debug_endpoint_override(),
                // A downloaded package is kept until it is installed or the app quits.
                matches!(g.phase, Phase::Downloading { .. } | Phase::Ready | Phase::Installing),
            )
        };
        if development {
            if manual {
                self.set_phase(app, Phase::Failed { message: "Update checks are off in development builds.".to_string() });
            }
            return self.state();
        }
        if holding {
            return self.state();
        }
        if manual {
            self.set_phase(app, Phase::Checking);
        }

        let now = chrono::Utc::now().timestamp();
        let result = match build_updater(app) {
            Ok(updater) => match tokio::time::timeout(CHECK_TIMEOUT, updater.check()).await {
                Ok(r) => r.map_err(|e| friendly_error(&e)),
                Err(_) => Err("The update server did not answer in time.".to_string()),
            },
            Err(e) => Err(e),
        };

        match result {
            Ok(found) => {
                let mut notify: Option<String> = None;
                {
                    let mut g = self.inner.lock();
                    g.last_attempt = Some(now);
                    g.last_checked = Some(now);
                    g.last_failed = false;
                    g.package = None;
                    match found {
                        Some(update) => {
                            let release = release_info(&update);
                            let version = release.version.clone();
                            g.install = install_info_for(g.kind, Some(update.download_url.as_str()));
                            g.release = Some(release);
                            g.update = Some(update);
                            g.phase = Phase::Available;
                            let enabled = app.state::<SettingsStore>().get().notifications.app_update;
                            if !manual && should_notify(enabled, &version, g.memory.skipped_version.as_deref(), g.memory.notified_version.as_deref()) {
                                g.memory.notified_version = Some(version.clone());
                                notify = Some(version);
                            }
                        }
                        None => {
                            g.release = None;
                            g.update = None;
                            g.install = install_info(g.kind);
                            g.phase = Phase::UpToDate;
                        }
                    }
                }
                if notify.is_some() {
                    save_memory(self.memory_path.as_deref(), &self.inner.lock().memory);
                }
                logger.log(Some(app), LogLevel::Info, "AppUpdate", &format!("Update check finished: {}", describe(&self.state())), None);
                self.publish(app);
                if let Some(version) = notify {
                    crate::monitor::deliver(
                        app,
                        logger,
                        &Notice {
                            title: "Tailscale Manager update available".to_string(),
                            body: format!("Version {version} is ready to download. Open Updates to install it."),
                        },
                    );
                }
            }
            Err(message) => {
                logger.log(Some(app), LogLevel::Warn, "AppUpdate", &format!("Update check failed: {message}"), None);
                {
                    let mut g = self.inner.lock();
                    g.last_attempt = Some(now);
                    g.last_failed = true;
                    if manual {
                        g.phase = Phase::Failed { message };
                    }
                }
                if manual {
                    self.publish(app);
                }
            }
        }
        self.state()
    }

    // ----- download -----

    /// Downloads the offered package and verifies its signature. Needs a release the app can install itself.
    pub async fn download(&self, app: &AppHandle, logger: &DebugLogger) -> Result<AppUpdateState, String> {
        let _step = self.step.try_lock().map_err(|_| "Another update step is already running.".to_string())?;
        let Some(update) = self.inner.lock().to_download()? else {
            // After a failed install the verified package is still here: offer it again instead of downloading it twice.
            self.set_phase(app, Phase::Ready);
            return Ok(self.state());
        };
        self.set_phase(app, Phase::Downloading { received: 0, total: None, percent: Some(0) });
        logger.log(Some(app), LogLevel::Info, "AppUpdate", &format!("Downloading version {}", update.version), None);

        let this = self.clone();
        let progress_app = app.clone();
        let mut received: u64 = 0;
        let mut last_percent: Option<u8> = None;
        let download = update.download(
            move |chunk, total| {
                received += chunk as u64;
                let percent = progress_percent(received, total);
                // Publish on whole-percent changes (or every 256 KiB when the size is unknown).
                if percent != last_percent || (percent.is_none() && received % (256 * 1024) < chunk as u64) {
                    last_percent = percent;
                    this.inner.lock().phase = Phase::Downloading { received, total, percent };
                    let _ = progress_app.emit(EVENT, this.state());
                }
            },
            || {},
        );

        match tokio::time::timeout(DOWNLOAD_TIMEOUT, download).await {
            Ok(Ok(bytes)) => {
                {
                    let mut g = self.inner.lock();
                    g.package = Some(Arc::new(bytes));
                    g.phase = Phase::Ready;
                }
                logger.log(Some(app), LogLevel::Info, "AppUpdate", "Update downloaded and its signature verified", None);
                self.publish(app);
                Ok(self.state())
            }
            outcome => {
                let message = match outcome {
                    Ok(Err(e)) => friendly_error(&e),
                    _ => "The download took too long and was stopped.".to_string(),
                };
                logger.log(Some(app), LogLevel::Warn, "AppUpdate", &format!("Download failed: {message}"), None);
                self.set_phase(app, Phase::Failed { message: message.clone() });
                Err(message)
            }
        }
    }

    // ----- install -----

    /// Installs the downloaded package and restarts into it. On Windows the installer takes over
    /// and the process exits; elsewhere the app relaunches itself. Does not return on success.
    pub async fn install_and_restart(&self, app: &AppHandle, logger: &DebugLogger) -> Result<(), String> {
        let _step = self.step.try_lock().map_err(|_| "Another update step is already running.".to_string())?;
        let (update, package) = {
            let g = self.inner.lock();
            if g.phase != Phase::Ready {
                return Err("The update has not been downloaded yet.".to_string());
            }
            match (g.update.clone(), g.package.clone()) {
                (Some(u), Some(p)) => (u, p),
                _ => return Err("The downloaded update is no longer available. Download it again.".to_string()),
            }
        };

        self.set_phase(app, Phase::Installing);
        logger.log(Some(app), LogLevel::Info, "AppUpdate", &format!("Installing version {}", update.version), None);
        write_marker(self.marker_path.as_deref(), env!("CARGO_PKG_VERSION"), &update.version);

        let installing = update.clone();
        let outcome = tokio::task::spawn_blocking(move || installing.install(package.as_slice())).await;
        match outcome {
            Ok(Ok(())) => {
                // Remember the window size for the relaunch, then start the new version.
                use tauri_plugin_window_state::{AppHandleExt, StateFlags};
                let _ = app.save_window_state(StateFlags::all());
                app.restart()
            }
            other => {
                if let Some(p) = &self.marker_path {
                    let _ = std::fs::remove_file(p);
                }
                let message = match other {
                    Ok(Err(e)) => friendly_error(&e),
                    _ => "The installer stopped unexpectedly.".to_string(),
                };
                logger.log(Some(app), LogLevel::Error, "AppUpdate", &format!("Install failed: {message}"), None);
                // The verified package stays in memory: "Try again" (`download`) goes straight back to Ready.
                {
                    let mut g = self.inner.lock();
                    g.phase = Phase::Failed { message: message.clone() };
                }
                self.publish(app);
                Err(message)
            }
        }
    }

    // ----- small actions -----

    /// Stops offering (and notifying about) this version. The next release is offered again.
    pub fn skip(&self, app: &AppHandle, version: &str) -> AppUpdateState {
        {
            let mut g = self.inner.lock();
            g.memory.skipped_version = Some(version.to_string());
        }
        save_memory(self.memory_path.as_deref(), &self.inner.lock().memory);
        self.publish(app);
        self.state()
    }

    /// Clears the one-session "updated from" banner.
    pub fn dismiss_just_updated(&self, app: &AppHandle) -> AppUpdateState {
        self.inner.lock().just_updated = None;
        self.publish(app);
        self.state()
    }

    /// Whether a background check should run now.
    fn due(&self) -> bool {
        let g = self.inner.lock();
        !self.busy_locked(&g) && check_due(g.last_attempt, g.last_failed, chrono::Utc::now().timestamp())
    }

    fn busy_locked(&self, g: &Inner) -> bool {
        matches!(g.phase, Phase::Checking | Phase::Downloading { .. } | Phase::Installing | Phase::Ready)
            || (g.install.kind == InstallKind::Development && !debug_endpoint_override())
    }

    /// Background loop: a first check shortly after launch, then about twice a day, only while the
    /// user keeps "Check for updates automatically" on.
    pub fn spawn(&self, app: AppHandle, logger: DebugLogger) {
        let this = self.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(FIRST_CHECK_DELAY).await;
            loop {
                if app.state::<SettingsStore>().get().updates.check_automatically && this.due() {
                    this.check(&app, &logger, false).await;
                }
                tokio::time::sleep(TICK).await;
            }
        });
    }
}

/// What the window shows about an offered update. Notes come from the network, so they are cleaned.
fn release_info(update: &Update) -> ReleaseInfo {
    ReleaseInfo {
        url: format!("{RELEASES_URL}/tag/v{}", update.version),
        notes: clean_notes(update.body.as_deref().unwrap_or("")),
        published: update.date.and_then(|d| chrono::DateTime::from_timestamp(d.unix_timestamp(), 0)).map(|d| d.to_rfc3339()),
        version: update.version.clone(),
    }
}

fn describe(s: &AppUpdateState) -> String {
    match (&s.phase, &s.release) {
        (Phase::Available, Some(r)) => format!("version {} is available (running {})", r.version, s.current_version),
        _ => format!("running {} is the latest", s.current_version),
    }
}

/// Debug builds may point the check at a local manifest (`TAILSCALE_MANAGER_UPDATE_URL`) to rehearse
/// the flow. Release builds ignore it and only ever use the endpoint compiled into tauri.conf.json.
#[cfg(debug_assertions)]
fn debug_endpoint_override() -> bool {
    std::env::var("TAILSCALE_MANAGER_UPDATE_URL").is_ok_and(|v| !v.trim().is_empty())
}

#[cfg(not(debug_assertions))]
fn debug_endpoint_override() -> bool {
    false
}

fn build_updater<R: tauri::Runtime>(app: &AppHandle<R>) -> Result<tauri_plugin_updater::Updater, String> {
    #[allow(unused_mut)]
    let mut builder = app.updater_builder();
    #[cfg(debug_assertions)]
    if let Ok(url) = std::env::var("TAILSCALE_MANAGER_UPDATE_URL")
        && !url.trim().is_empty()
    {
        let parsed = url.trim().parse().map_err(|e| format!("TAILSCALE_MANAGER_UPDATE_URL is not a URL: {e}"))?;
        builder = builder.endpoints(vec![parsed]).map_err(|e| friendly_error(&e))?;
    }
    builder.build().map_err(|e| friendly_error(&e))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    #[test]
    fn classifies_every_platform() {
        assert_eq!(classify("linux", &p("/tmp/.mount_x/usr/bin/tailscale-manager"), true, false), InstallKind::AppImage);
        assert_eq!(classify("linux", &p("/usr/bin/tailscale-manager"), false, false), InstallKind::LinuxPackage);
        assert_eq!(classify("linux", &p("/opt/Tailscale Manager/tailscale-manager"), false, false), InstallKind::LinuxPackage);
        assert_eq!(classify("linux", &p("/home/u/.local/bin/tailscale-manager"), false, false), InstallKind::Other);
        assert_eq!(classify("macos", &p("/Applications/Tailscale Manager.app/Contents/MacOS/tailscale-manager"), false, false), InstallKind::MacApp);
        assert_eq!(classify("macos", &p("/Volumes/Tailscale Manager/Tailscale Manager.app/Contents/MacOS/x"), false, false), InstallKind::MacTransient);
        assert_eq!(classify("macos", &p("/private/var/folders/AppTranslocation/ABC/d/T.app/Contents/MacOS/x"), false, false), InstallKind::MacTransient);
        assert_eq!(classify("windows", &p(r"C:\Users\u\AppData\Local\Tailscale Manager\tailscale-manager.exe"), false, false), InstallKind::WindowsInstall);
        assert_eq!(classify("freebsd", &p("/usr/local/bin/x"), false, false), InstallKind::Other);
    }

    #[test]
    fn debug_builds_never_self_update() {
        assert_eq!(classify("linux", &p("/usr/bin/x"), true, true), InstallKind::Development);
        assert!(!InstallKind::Development.can_self_update());
    }

    #[test]
    fn only_replaceable_installs_can_self_update() {
        for (kind, expected) in [
            (InstallKind::AppImage, true),
            (InstallKind::MacApp, true),
            (InstallKind::WindowsInstall, true),
            (InstallKind::LinuxPackage, false),
            (InstallKind::MacTransient, false),
            (InstallKind::Development, false),
            (InstallKind::Other, false),
        ] {
            assert_eq!(kind.can_self_update(), expected, "{kind:?}");
            assert_eq!(install_info(kind).self_update, expected);
            assert!(!install_info(kind).detail.is_empty());
        }
    }

    #[test]
    fn package_installs_self_update_only_when_the_release_offers_a_package() {
        let generic = "https://github.com/x/y/releases/download/v2/app_2.0.0_amd64.AppImage.tar.gz";
        let deb = "https://github.com/x/y/releases/download/v2/app_2.0.0_amd64.deb?token=1";
        let rpm = "https://github.com/x/y/releases/download/v2/app-2.0.0-1.x86_64.rpm";
        assert!(!install_info_for(InstallKind::LinuxPackage, Some(generic)).self_update);
        assert!(!install_info_for(InstallKind::LinuxPackage, None).self_update);
        assert!(install_info_for(InstallKind::LinuxPackage, Some(deb)).self_update);
        assert!(install_info_for(InstallKind::LinuxPackage, Some(rpm)).self_update);
        assert!(install_info_for(InstallKind::LinuxPackage, Some(deb)).detail.contains("administrator"));
        // A package URL never changes what other install kinds can do.
        assert!(!install_info_for(InstallKind::Other, Some(deb)).self_update);
        assert!(install_info_for(InstallKind::AppImage, Some(generic)).self_update);
    }

    #[test]
    fn percent_is_clamped_and_unknown_without_a_size() {
        assert_eq!(progress_percent(0, Some(200)), Some(0));
        assert_eq!(progress_percent(100, Some(200)), Some(50));
        assert_eq!(progress_percent(199, Some(200)), Some(99));
        assert_eq!(progress_percent(500, Some(200)), Some(100));
        assert_eq!(progress_percent(10, None), None);
        assert_eq!(progress_percent(10, Some(0)), None);
    }

    #[test]
    fn notes_are_plain_bounded_text() {
        assert_eq!(clean_notes("  Fixed a bug\r\n\r\n\r\n\r\n- one\n- two\x07  \n"), "Fixed a bug\n\n- one\n- two");
        assert_eq!(clean_notes(""), "");
        let long = "x".repeat(MAX_NOTES_CHARS + 50);
        let cleaned = clean_notes(&long);
        assert_eq!(cleaned.chars().count(), MAX_NOTES_CHARS + 1);
        assert!(cleaned.ends_with('…'));
        // Markup is not interpreted here; the web layer renders notes as text.
        assert_eq!(clean_notes("<script>alert(1)</script>"), "<script>alert(1)</script>");
    }

    #[test]
    fn background_checks_back_off_after_failures() {
        let now = 1_000_000;
        assert!(check_due(None, false, now));
        assert!(!check_due(Some(now - 60), false, now));
        assert!(!check_due(Some(now - 11 * 3600), false, now));
        assert!(check_due(Some(now - 12 * 3600), false, now));
        assert!(!check_due(Some(now - 600), true, now));
        assert!(check_due(Some(now - 3600), true, now));
    }

    #[test]
    fn notifies_once_per_version_and_never_for_skipped_ones() {
        assert!(should_notify(true, "1.2.0", None, None));
        assert!(!should_notify(false, "1.2.0", None, None));
        assert!(!should_notify(true, "1.2.0", Some("1.2.0"), None));
        assert!(!should_notify(true, "1.2.0", None, Some("1.2.0")));
        assert!(should_notify(true, "1.3.0", Some("1.2.0"), Some("1.2.0")));
    }

    #[test]
    fn errors_are_translated() {
        use tauri_plugin_updater::Error as E;
        assert!(friendly_error(&E::Network("down".into())).contains("internet"));
        assert!(friendly_error(&E::ReleaseNotFound).contains("no build"));
        assert!(friendly_error(&E::SignatureUtf8("x".into())).contains("signature"));
        let denied = E::Io(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
        assert!(friendly_error(&denied).contains("permission"));
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tsm-app-update-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn memory_round_trips_and_survives_garbage() {
        let dir = temp("memory");
        let path = dir.join("app-update.json");
        assert_eq!(load_memory(Some(&path)), Memory::default());
        let m = Memory { skipped_version: Some("2.0.0".into()), notified_version: Some("2.0.0".into()) };
        save_memory(Some(&path), &m);
        assert_eq!(load_memory(Some(&path)), m);
        std::fs::write(&path, "{nope").unwrap();
        assert_eq!(load_memory(Some(&path)), Memory::default());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn marker_reports_success_only_for_the_new_version() {
        let dir = temp("marker");
        let path = dir.join("update-marker.json");
        write_marker(Some(&path), "1.0.0", "1.1.0");
        assert_eq!(take_marker(Some(&path), "1.1.0").as_deref(), Some("1.0.0"));
        assert!(!path.exists(), "the marker is consumed");
        // The install failed and the old version is still running.
        write_marker(Some(&path), "1.0.0", "1.1.0");
        assert_eq!(take_marker(Some(&path), "1.0.0"), None);
        assert!(!path.exists());
        assert_eq!(take_marker(Some(&path), "1.0.0"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_fresh_manager_is_idle_and_reports_its_install() {
        let dir = temp("fresh");
        let updates = AppUpdates::with_kind(Some(dir.clone()), InstallKind::LinuxPackage);
        let s = updates.state();
        assert_eq!(s.phase, Phase::Idle);
        assert_eq!(s.current_version, env!("CARGO_PKG_VERSION"));
        assert!(!s.install.self_update && s.release.is_none() && !s.skipped && s.just_updated.is_none());
        assert!(updates.tray_offer().is_none());
        assert!(!updates.was_just_updated());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_tray_offers_available_and_ready_versions_unless_skipped() {
        let dir = temp("tray");
        let updates = AppUpdates::with_kind(Some(dir.clone()), InstallKind::AppImage);
        let release = ReleaseInfo { version: "9.9.9".into(), notes: String::new(), published: None, url: String::new() };
        {
            let mut g = updates.inner.lock();
            g.release = Some(release);
            g.phase = Phase::Available;
        }
        assert_eq!(updates.tray_offer(), Some(("9.9.9".to_string(), false)));
        updates.inner.lock().memory.skipped_version = Some("9.9.9".into());
        assert_eq!(updates.tray_offer(), None);
        assert!(updates.state().skipped);
        updates.inner.lock().phase = Phase::Ready;
        assert_eq!(updates.tray_offer(), Some(("9.9.9".to_string(), true)), "a downloaded update is always offered");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn phases_serialise_with_a_kind_tag() {
        let json = serde_json::to_value(Phase::Downloading { received: 5, total: Some(10), percent: Some(50) }).unwrap();
        assert_eq!(json["kind"], "downloading");
        assert_eq!(json["percent"], 50);
        assert_eq!(serde_json::to_value(Phase::UpToDate).unwrap()["kind"], "up_to_date");
        assert_eq!(serde_json::to_value(Phase::Failed { message: "x".into() }).unwrap()["message"], "x");
    }
}

/// The real updater plugin against a local release server: manifest parsing, signature
/// verification, tamper and downgrade rejection. The key in `tests/fixtures/update` is a throwaway
/// that signs nothing but the fixture payload.
#[cfg(test)]
mod flow_tests {
    use super::*;
    use axum::Router;
    use axum::routing::get;
    use serde_json::json;
    use tauri::test::{MockRuntime, mock_builder, mock_context, noop_assets};
    use tauri_plugin_updater::Error;

    const PUBKEY: &str = include_str!("../tests/fixtures/update/pubkey.txt");
    const PAYLOAD: &[u8] = include_bytes!("../tests/fixtures/update/payload.bin");
    const SIG_FOR_V99: &str = include_str!("../tests/fixtures/update/payload-v99.sig");
    const SIG_FOR_V0: &str = include_str!("../tests/fixtures/update/payload-v0.sig");

    /// Serves `/latest.json` (announcing `version` for this platform) and `/payload.bin`.
    async fn serve(version: &str, signature: &str, payload: Vec<u8>) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let target = tauri_plugin_updater::target().expect("a supported platform");
        let manifest = json!({
            "version": version,
            "notes": "Fixed a thing.\r\n\r\n- and another",
            "pub_date": "2026-12-01T12:00:00Z",
            "platforms": { target: { "url": format!("{base}/payload.bin"), "signature": signature.trim() } }
        })
        .to_string();
        let app = Router::new()
            .route("/latest.json", get(move || async move { ([("content-type", "application/json")], manifest) }))
            .route("/payload.bin", get(move || async move { payload }));
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        base
    }

    fn mock_app(endpoint: &str) -> tauri::App<MockRuntime> {
        let mut context = mock_context(noop_assets());
        context.config_mut().plugins.0.insert(
            "updater".into(),
            json!({
                "pubkey": PUBKEY.trim(),
                "endpoints": [endpoint],
                "requireSignedVersion": true,
                "dangerousInsecureTransportProtocol": true
            }),
        );
        mock_builder().plugin(tauri_plugin_updater::Builder::new().build()).build(context).expect("mock app")
    }

    async fn fetch(base: &str) -> Result<Option<(Update, Vec<u8>)>, Error> {
        let app = mock_app(&format!("{base}/latest.json"));
        // The install location only matters when installing; give macOS a bundle-shaped path.
        let exe = if cfg!(target_os = "macos") { "/Applications/Test.app/Contents/MacOS/test" } else { "/opt/test/test" };
        let updater = app.updater_builder().executable_path(exe).build()?;
        match updater.check().await? {
            None => Ok(None),
            Some(update) => {
                let bytes = update.download(|_, _| {}, || {}).await?;
                Ok(Some((update, bytes)))
            }
        }
    }

    #[tokio::test]
    async fn a_newer_signed_release_is_found_downloaded_and_verified() {
        let base = serve("99.0.0", SIG_FOR_V99, PAYLOAD.to_vec()).await;
        let (update, bytes) = fetch(&base).await.expect("fetch").expect("an update");
        assert_eq!(bytes, PAYLOAD);
        let release = release_info(&update);
        assert_eq!(release.version, "99.0.0");
        assert_eq!(release.notes, "Fixed a thing.\n\n- and another");
        assert_eq!(release.published.as_deref(), Some("2026-12-01T12:00:00+00:00"));
        assert!(release.url.ends_with("/releases/tag/v99.0.0"));
        assert!(update.verify(&bytes).is_ok());
    }

    #[tokio::test]
    async fn a_failed_install_is_retried_with_the_package_already_here() {
        let base = serve("99.0.0", SIG_FOR_V99, PAYLOAD.to_vec()).await;
        let (update, bytes) = fetch(&base).await.expect("fetch").expect("an update");
        let updates = AppUpdates::with_kind(None, InstallKind::AppImage);
        let mut g = updates.inner.lock();
        g.phase = Phase::Failed { message: "x".into() };
        assert!(g.to_download().is_err(), "a failed check leaves nothing to download");
        g.update = Some(update);
        assert!(g.to_download().unwrap().is_some(), "a failed download starts again");
        g.package = Some(Arc::new(bytes));
        assert!(g.to_download().unwrap().is_none(), "a failed install does not");
        g.phase = Phase::Installing;
        assert!(g.to_download().is_err());
    }

    #[tokio::test]
    async fn the_same_version_is_not_an_update() {
        // The mock app reports version 0.1.0.
        let base = serve("0.1.0", SIG_FOR_V0, PAYLOAD.to_vec()).await;
        assert!(fetch(&base).await.expect("fetch").is_none());
    }

    #[tokio::test]
    async fn a_tampered_package_is_rejected_with_a_signature_message() {
        let mut tampered = PAYLOAD.to_vec();
        tampered[0] ^= 0xff;
        let base = serve("99.0.0", SIG_FOR_V99, tampered).await;
        let error = fetch(&base).await.err().expect("verification must fail");
        assert!(friendly_error(&error).contains("signature check"), "{error}");
    }

    #[tokio::test]
    async fn an_old_signed_build_cannot_be_passed_off_as_a_new_version() {
        // A manifest claiming 99.0.0 but pointing at a package that was signed for 0.0.1.
        let base = serve("99.0.0", SIG_FOR_V0, PAYLOAD.to_vec()).await;
        let error = fetch(&base).await.err().expect("the version binding must fail");
        assert!(matches!(error, Error::SignedVersionMismatch { .. }), "{error}");
        assert!(friendly_error(&error).contains("does not match the version"), "{error}");
    }

    #[tokio::test]
    async fn an_unreachable_server_gives_a_connection_message() {
        let error = fetch("http://127.0.0.1:1").await.err().expect("nothing listens there");
        assert!(friendly_error(&error).contains("internet"), "{error}");
    }

    #[test]
    fn the_shipped_config_is_complete() {
        let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let updater = &conf["plugins"]["updater"];
        let pubkey = updater["pubkey"].as_str().expect("pubkey");
        assert!(!pubkey.is_empty() && pubkey != PUBKEY.trim(), "the release key is not the test key");
        let endpoints = updater["endpoints"].as_array().expect("endpoints");
        assert!(!endpoints.is_empty());
        for e in endpoints {
            let url = e.as_str().unwrap();
            assert!(url.starts_with("https://github.com/imyourboyroy/tailscale-manager/releases/"), "{url}");
        }
        assert_eq!(updater["requireSignedVersion"], true);
        assert_eq!(conf["bundle"]["createUpdaterArtifacts"], true);
        assert_eq!(conf["version"], env!("CARGO_PKG_VERSION"), "tauri.conf.json and Cargo.toml agree on the version");
    }
}
