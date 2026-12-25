// ./src-tauri/src/tailscale_update.rs
/*
 * Updates for the Tailscale client itself (the app's own updates live in app_update.rs).
 *
 * First find out who owns the installed client (apt, dnf, zypper, pacman, Homebrew, winget or nobody we know),
 * then ask that owner for the newest version, or Tailscale itself (`tailscale version --upstream`) when the owner
 * cannot say. Only an owner that can upgrade one package safely and without a terminal is offered as a button;
 * for the rest the user gets the exact step to take. Parsing and wording are pure and unit-tested.
 */

use crate::debug_logger::{DebugLogger, LogLevel};
use crate::diagnostics::parse_version;
use crate::tailscale::{TailscaleCli, new_command};
use serde::Serialize;
use std::process::Stdio;
use std::time::Duration;
use tauri::AppHandle;

/// A package tool that hangs (a lock, a dead mirror) must not leave the page checking forever.
const QUERY_TIMEOUT: Duration = Duration::from_secs(30);
/// Downloads and the administrator prompt take a while; still not forever.
const UPGRADE_TIMEOUT: Duration = Duration::from_secs(900);

#[derive(Debug, Clone, Serialize)]
pub struct UpdateCheckResult {
    pub is_installed: bool,
    pub installed_version: String,
    pub candidate_version: String,
    pub update_available: bool,
    /// Who manages the installed client, for display ("APT", "Homebrew", ...).
    pub manager: String,
    /// The app can run the upgrade itself; otherwise `advice` says what to do.
    pub can_upgrade: bool,
    pub advice: Option<String>,
}

/// Who owns the installed Tailscale client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Manager {
    Apt,
    Dnf,
    Zypper,
    Pacman,
    BrewFormula,
    BrewCask,
    Winget,
    /// Installed some other way (App Store, a downloaded installer, a static binary, Nix, ...).
    Unknown,
}

impl Manager {
    pub fn label(self) -> &'static str {
        match self {
            Manager::Apt => "APT",
            Manager::Dnf => "DNF",
            Manager::Zypper => "Zypper",
            Manager::Pacman => "pacman",
            Manager::BrewFormula => "Homebrew",
            Manager::BrewCask => "Homebrew (cask)",
            Manager::Winget => "winget",
            Manager::Unknown => "Not managed by a known package manager",
        }
    }

    /// The program and arguments that upgrade only Tailscale, or `None` when the app should not do it.
    fn upgrade_command(self, brew: &str) -> Option<(String, Vec<&'static str>)> {
        let pkexec = |script: &'static str| Some(("pkexec".to_string(), vec!["sh", "-c", script]));
        match self {
            Manager::Apt => pkexec("apt-get update && apt-get install --only-upgrade -y tailscale"),
            Manager::Dnf => pkexec("dnf upgrade --refresh -y tailscale"),
            Manager::Zypper => pkexec("zypper --non-interactive refresh && zypper --non-interactive update tailscale"),
            Manager::BrewFormula => Some((brew.to_string(), vec!["upgrade", "--formula", "tailscale"])),
            Manager::Winget => Some(("powershell.exe".to_string(), vec!["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", WINGET_UPGRADE])),
            // pacman: upgrading one package alone is unsupported on Arch. Cask: its installer asks for a password in a terminal.
            Manager::Pacman | Manager::BrewCask | Manager::Unknown => None,
        }
    }

    /// What to do when the app cannot run the upgrade.
    fn advice(self, os: &str) -> Option<&'static str> {
        match (self, os) {
            (Manager::Pacman, _) => Some("Arch does not support upgrading a single package. Run a full system upgrade in a terminal: sudo pacman -Syu"),
            (Manager::BrewCask, _) => Some("Use the update option in the Tailscale menu bar app, or run in a terminal: brew upgrade --cask tailscale-app"),
            (Manager::Unknown, "macos") => Some("Update it where you got it: the App Store, or the update option in the Tailscale menu bar app."),
            (Manager::Unknown, "windows") => Some("Update from the Tailscale icon in the notification area, or install the newest version over this one."),
            (Manager::Unknown, _) => Some("Update it the way you installed it, or run in a terminal: sudo tailscale update"),
            _ => None,
        }
    }
}

/// Runs winget elevated and passes its real exit code on (`Start-Process` alone always looks like success).
const WINGET_UPGRADE: &str = "$ErrorActionPreference='Stop'; $p = Start-Process winget -ArgumentList 'upgrade --id Tailscale.Tailscale --exact --silent --disable-interactivity --accept-source-agreements --accept-package-agreements' -Verb RunAs -WindowStyle Hidden -Wait -PassThru; exit $p.ExitCode";

/// winget's "no applicable update found" (0x8A15002B): Tailscale published a version winget does not have yet.
const WINGET_NOTHING_TO_DO: i32 = 0x8A15_002B_u32 as i32;

/// A distribution's version string reduced to the upstream part: no epoch, no package revision.
fn upstream_part(v: &str) -> &str {
    let v = v.trim();
    let v = v.rsplit_once(':').map_or(v, |(_, rest)| rest);
    v.split(['-', '+', '~']).next().unwrap_or(v)
}

/// Strictly newer. Anything unreadable counts as "no", so the app never offers a downgrade or a guess.
fn is_newer(candidate: &str, installed: &str) -> bool {
    match (parse_version(upstream_part(candidate)), parse_version(upstream_part(installed))) {
        (Some(c), Some(i)) => c > i,
        _ => false,
    }
}

/// The value of a `Key : value` line (`apt-cache policy`, `pacman -Si`, `zypper info`).
fn field(text: &str, key: &str) -> Option<String> {
    text.lines()
        .filter_map(|l| l.split_once(':'))
        .find(|(k, _)| k.trim() == key)
        .map(|(_, v)| v.trim().to_string())
        .filter(|v| !v.is_empty() && v != "(none)")
}

/// The newest version in the owner's own query output.
fn parse_candidate(manager: Manager, text: &str) -> Option<String> {
    match manager {
        Manager::Apt => field(text, "Candidate"),
        Manager::Zypper | Manager::Pacman => field(text, "Version"),
        Manager::Dnf => text.lines().map(str::trim).rfind(|l| parse_version(upstream_part(l)).is_some()).map(str::to_string),
        _ => None,
    }
    .map(|v| upstream_part(&v).to_string())
}

fn parse_upstream(json: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    v["upstream"].as_str().filter(|s| parse_version(s).is_some()).map(str::to_string)
}

/// stdout of a command that succeeded in time. The C locale keeps field names in English.
async fn capture(program: &str, args: &[&str]) -> Option<String> {
    let run = new_command(program).args(args).env("LC_ALL", "C").stdin(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true).output();
    match tokio::time::timeout(QUERY_TIMEOUT, run).await {
        Ok(Ok(out)) if out.status.success() => Some(String::from_utf8_lossy(&out.stdout).into_owned()),
        _ => None,
    }
}

/// Homebrew's own path: an app opened from Finder does not get the shell's PATH.
fn brew_path() -> &'static str {
    ["/opt/homebrew/bin/brew", "/usr/local/bin/brew"].into_iter().find(|p| std::path::Path::new(p).exists()).unwrap_or("brew")
}

async fn detect_manager(os: &str) -> Manager {
    match os {
        "windows" => match capture("winget", &["list", "--id", "Tailscale.Tailscale", "--exact", "--accept-source-agreements", "--disable-interactivity"]).await {
            Some(_) => Manager::Winget,
            None => Manager::Unknown,
        },
        "macos" => {
            let brew = brew_path();
            if capture(brew, &["list", "--versions", "--formula", "tailscale"]).await.is_some_and(|o| !o.trim().is_empty()) {
                return Manager::BrewFormula;
            }
            if capture(brew, &["list", "--versions", "--cask", "tailscale-app"]).await.is_some_and(|o| !o.trim().is_empty()) {
                return Manager::BrewCask;
            }
            Manager::Unknown
        }
        _ => {
            if capture("dpkg-query", &["-W", "-f", "${db:Status-Status}", "tailscale"]).await.is_some_and(|s| s.trim() == "installed") {
                return Manager::Apt;
            }
            if capture("rpm", &["-q", "tailscale"]).await.is_some() {
                // Image-based systems (Silverblue, MicroOS) own the package but cannot change it in place.
                if std::path::Path::new("/run/ostree-booted").exists() {
                    return Manager::Unknown;
                }
                if capture("dnf", &["--version"]).await.is_some() {
                    return Manager::Dnf;
                }
                if capture("zypper", &["--version"]).await.is_some() {
                    return Manager::Zypper;
                }
            }
            if capture("pacman", &["-Q", "tailscale"]).await.is_some() {
                return Manager::Pacman;
            }
            Manager::Unknown
        }
    }
}

async fn query_candidate(manager: Manager) -> Option<String> {
    let text = match manager {
        Manager::Apt => capture("apt-cache", &["policy", "tailscale"]).await,
        Manager::Dnf => capture("dnf", &["-q", "repoquery", "--latest-limit=1", "--qf", "%{version}\n", "tailscale"]).await,
        Manager::Zypper => capture("zypper", &["--non-interactive", "--no-refresh", "info", "tailscale"]).await,
        Manager::Pacman => capture("pacman", &["-Si", "tailscale"]).await,
        _ => None,
    }?;
    parse_candidate(manager, &text)
}

pub struct UpdaterManager;

impl UpdaterManager {
    pub async fn check_update(app: Option<&AppHandle>, logger: &DebugLogger) -> Result<UpdateCheckResult, String> {
        let os = std::env::consts::OS;
        logger.log(app, LogLevel::Info, "Updater", "Checking the Tailscale client version and available updates...", None);

        let bin_path = TailscaleCli::get_binary_path();
        let Some(version_text) = capture(&bin_path, &["version"]).await else {
            logger.log(app, LogLevel::Warn, "Updater", &format!("Could not run '{}'.", bin_path), None);
            return Ok(UpdateCheckResult {
                is_installed: false,
                installed_version: "Not installed".to_string(),
                candidate_version: "Latest".to_string(),
                update_available: false,
                manager: Manager::Unknown.label().to_string(),
                can_upgrade: false,
                advice: None,
            });
        };
        let installed = version_text.lines().next().unwrap_or("Unknown").trim().to_string();

        let manager = detect_manager(os).await;
        let candidate = match query_candidate(manager).await {
            Some(v) => Some(v),
            None => capture(&bin_path, &["version", "--upstream", "--json"]).await.as_deref().and_then(parse_upstream),
        };
        let update_available = candidate.as_deref().is_some_and(|c| is_newer(c, &installed));

        let result = UpdateCheckResult {
            is_installed: true,
            candidate_version: candidate.unwrap_or_else(|| "Unknown".to_string()),
            update_available,
            manager: manager.label().to_string(),
            can_upgrade: manager.upgrade_command(brew_path()).is_some(),
            advice: manager.advice(os).map(str::to_string),
            installed_version: installed,
        };
        logger.log(
            app,
            LogLevel::Info,
            "Updater",
            &format!(
                "Tailscale client: installed {}, newest {}, update available: {}, managed by {}",
                result.installed_version, result.candidate_version, result.update_available, result.manager
            ),
            None,
        );
        Ok(result)
    }

    /// Upgrades the client through its package manager. Every command is fixed text: nothing comes from the user.
    pub async fn upgrade_tailscale(app: Option<&AppHandle>, logger: &DebugLogger) -> Result<String, String> {
        let manager = detect_manager(std::env::consts::OS).await;
        let Some((program, args)) = manager.upgrade_command(brew_path()) else {
            return Err(manager.advice(std::env::consts::OS).unwrap_or("Tailscale cannot be updated from here.").to_string());
        };
        logger.log(app, LogLevel::Info, "Updater", &format!("Upgrading the Tailscale client with {}...", manager.label()), None);

        let run = new_command(&program).args(&args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).output();
        let output = tokio::time::timeout(UPGRADE_TIMEOUT, run)
            .await
            .map_err(|_| format!("{} did not finish within 15 minutes. It may still be running.", manager.label()))?
            .map_err(|e| format!("Could not start {}: {}", program, e))?;
        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();
        let result = upgrade_result(manager, output.status.code(), output.status.success(), &stdout, &stderr);
        match &result {
            Ok(_) => logger.log(app, LogLevel::Info, "Updater", "Tailscale client upgraded.", Some(stdout)),
            Err(e) => logger.log(app, LogLevel::Error, "Updater", e, Some(format!("{stdout}\n{stderr}"))),
        };
        result
    }
}

/// Turns an upgrade's exit into a message a person can act on.
fn upgrade_result(manager: Manager, code: Option<i32>, success: bool, stdout: &str, stderr: &str) -> Result<String, String> {
    if success {
        return Ok("Tailscale is up to date.".to_string());
    }
    if manager == Manager::Winget && code == Some(WINGET_NOTHING_TO_DO) {
        return Err("winget does not offer the newer version yet. Try again later, or update from the Tailscale icon in the notification area.".to_string());
    }
    // pkexec: 126 = the prompt was dismissed, 127 = not authorised (or no polkit agent to ask).
    if matches!(manager, Manager::Apt | Manager::Dnf | Manager::Zypper) {
        match code {
            Some(126) => return Err("The administrator prompt was dismissed, so nothing was changed.".to_string()),
            Some(127) => return Err("Administrator approval was not given. If no prompt appeared, this desktop has no polkit agent running: update from a terminal instead.".to_string()),
            _ => {}
        }
    }
    let text = if stderr.trim().is_empty() { stdout } else { stderr };
    let last = text.lines().map(str::trim).rfind(|l| !l.is_empty()).unwrap_or("no details were given");
    Err(format!("{} could not update Tailscale: {}", manager.label(), last))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_strictly_newer_version_is_an_update() {
        assert!(is_newer("1.106.7", "1.106.6"));
        assert!(is_newer("1.106.10", "1.106.9"), "numbers, not text");
        assert!(!is_newer("1.106.6", "1.106.6"));
        assert!(!is_newer("1.96.0", "1.106.6"), "an older repository copy is not an update");
        assert!(!is_newer("1.106.6-1ubuntu2", "1.106.6"), "a package revision is not a new version");
        assert!(is_newer("1:1.107.0-1.fc44", "1.106.6"));
        assert!(!is_newer("Unknown", "1.106.6") && !is_newer("1.2.3", "Unknown"));
    }

    #[test]
    fn reads_each_package_managers_answer() {
        let apt = "tailscale:\n  Installed: 1.106.6\n  Candidate: 1.106.7\n  Version table:\n     1.106.7 500\n";
        assert_eq!(parse_candidate(Manager::Apt, apt).as_deref(), Some("1.106.7"));
        assert_eq!(parse_candidate(Manager::Apt, "tailscale:\n  Candidate: 1:1.96.2-1ubuntu1\n").as_deref(), Some("1.96.2"), "epoch and revision");
        assert_eq!(parse_candidate(Manager::Apt, "tailscale:\n  Candidate: (none)\n"), None);
        assert_eq!(parse_candidate(Manager::Dnf, "1.106.7\n").as_deref(), Some("1.106.7"));
        assert_eq!(parse_candidate(Manager::Dnf, "Updating repositories\n1.106.7\n\n").as_deref(), Some("1.106.7"));
        assert_eq!(parse_candidate(Manager::Dnf, ""), None);
        assert_eq!(parse_candidate(Manager::Pacman, "Name            : tailscale\nVersion         : 1.106.7-1\n").as_deref(), Some("1.106.7"));
        assert_eq!(parse_candidate(Manager::Zypper, "Name           : tailscale\nVersion        : 1.104.0-1.2\n").as_deref(), Some("1.104.0"));
    }

    #[test]
    fn reads_tailscales_own_upstream_answer() {
        assert_eq!(parse_upstream(r#"{"short":"1.106.6","upstream":"1.106.7"}"#).as_deref(), Some("1.106.7"));
        assert_eq!(parse_upstream(r#"{"short":"1.106.6"}"#), None);
        assert_eq!(parse_upstream("not json"), None);
    }

    #[test]
    fn every_manager_either_upgrades_or_says_what_to_do() {
        for m in [Manager::Apt, Manager::Dnf, Manager::Zypper, Manager::Pacman, Manager::BrewFormula, Manager::BrewCask, Manager::Winget, Manager::Unknown] {
            for os in ["linux", "macos", "windows"] {
                assert!(m.upgrade_command("brew").is_some() != m.advice(os).is_some(), "{m:?} on {os}");
            }
        }
    }

    #[test]
    fn failures_are_explained() {
        assert!(upgrade_result(Manager::Apt, Some(0), true, "", "").is_ok());
        assert!(upgrade_result(Manager::Apt, Some(126), false, "", "").unwrap_err().contains("dismissed"));
        assert!(upgrade_result(Manager::Dnf, Some(127), false, "", "").unwrap_err().contains("polkit"));
        assert!(upgrade_result(Manager::Winget, Some(WINGET_NOTHING_TO_DO), false, "", "").unwrap_err().contains("winget does not offer"));
        let e = upgrade_result(Manager::Apt, Some(100), false, "Reading...\n", "W: slow\nE: Could not get lock\n").unwrap_err();
        assert!(e.ends_with("E: Could not get lock"), "{e}");
        assert!(WINGET_UPGRADE.contains("-PassThru") && WINGET_UPGRADE.contains("exit $p.ExitCode"));
    }
}
