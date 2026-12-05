// ./src-tauri/src/updater.rs
/*
 * Updates for the Tailscale client itself, through the system package manager (the app's own updates live in app_update.rs).
 * Fully OS-Dynamic across Linux (apt), macOS (brew), and Windows (winget).
 */

use crate::debug_logger::{DebugLogger, LogLevel};
use crate::tailscale::{TailscaleCli, new_command};
use serde::{Deserialize, Serialize};
use std::process::Stdio;
use tauri::AppHandle;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateCheckResult {
    pub is_installed: bool,
    pub installed_version: String,
    pub candidate_version: String,
    pub update_available: bool,
}

pub struct UpdaterManager;

impl UpdaterManager {
    pub async fn check_update(
        app: Option<&AppHandle>,
        logger: &DebugLogger,
    ) -> Result<UpdateCheckResult, String> {
        logger.log(
            app,
            LogLevel::Info,
            "Updater",
            "Checking Tailscale installation and available package updates...",
            None,
        );

        let bin_path = TailscaleCli::get_binary_path();
        let version_output = new_command(&bin_path)
            .arg("version")
            .output()
            .await;

        if version_output.is_err() {
            logger.log(
                app,
                LogLevel::Warn,
                "Updater",
                &format!("Tailscale binary not found at '{}'.", bin_path),
                None,
            );
            return Ok(UpdateCheckResult {
                is_installed: false,
                installed_version: "Not Installed".to_string(),
                candidate_version: "Latest".to_string(),
                update_available: true,
            });
        }

        let installed_ver = String::from_utf8_lossy(&version_output.unwrap().stdout)
            .lines()
            .next()
            .unwrap_or("Unknown")
            .trim()
            .to_string();

        let mut candidate_ver = installed_ver.clone();
        let mut update_available = false;

        // OS-Dynamic Version Policy Check
        #[cfg(target_os = "windows")]
        {
            let winget_out = new_command("powershell.exe")
                .args(["-NoLogo", "-NoProfile", "-Command", "winget search Tailscale.Tailscale"])
                .output()
                .await;

            if let Ok(out) = winget_out {
                let text = String::from_utf8_lossy(&out.stdout);
                for line in text.lines() {
                    if line.contains("Tailscale.Tailscale") {
                        let parts: Vec<&str> = line.split_whitespace().collect();
                        if parts.len() >= 3 {
                            candidate_ver = parts[parts.len() - 2].to_string();
                        }
                    }
                }
            }
        }

        #[cfg(target_os = "macos")]
        {
            let brew_out = new_command("brew")
                .args(["livecheck", "tailscale", "--json"])
                .output()
                .await;

            if let Ok(out) = brew_out {
                let text = String::from_utf8_lossy(&out.stdout);
                if let Ok(json_val) = serde_json::from_str::<serde_json::Value>(&text)
                    && let Some(ver) = json_val[0]["version"]["latest"].as_str()
                {
                    candidate_ver = ver.to_string();
                }
            }
        }

        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            let apt_output = new_command("apt-cache")
                .args(["policy", "tailscale"])
                .output()
                .await;

            if let Ok(apt_res) = apt_output {
                let apt_text = String::from_utf8_lossy(&apt_res.stdout);
                for line in apt_text.lines() {
                    if line.trim().starts_with("Candidate:") {
                        let parts: Vec<&str> = line.split(':').collect();
                        if parts.len() >= 2 {
                            candidate_ver = parts[1].trim().to_string();
                        }
                    }
                }
            }
        }

        if !candidate_ver.is_empty() && candidate_ver != "(none)" && candidate_ver != installed_ver {
            update_available = true;
        }

        let result = UpdateCheckResult {
            is_installed: true,
            installed_version: installed_ver.clone(),
            candidate_version: candidate_ver,
            update_available,
        };

        logger.log(
            app,
            LogLevel::Info,
            "Updater",
            &format!(
                "Update Check Complete: Installed={}, Candidate={}, Available={}",
                result.installed_version, result.candidate_version, result.update_available
            ),
            None,
        );

        Ok(result)
    }

    /// OS-Dynamic Package Upgrade Implementation
    pub async fn upgrade_tailscale(
        app: Option<&AppHandle>,
        logger: &DebugLogger,
    ) -> Result<String, String> {
        logger.log(
            app,
            LogLevel::Info,
            "Updater",
            "Triggering OS-Dynamic Tailscale package upgrade...",
            None,
        );

        #[cfg(target_os = "windows")]
        {
            let output = new_command("powershell.exe")
                .args([
                    "-NoLogo",
                    "-NoProfile",
                    "-Command",
                    "Start-Process winget -ArgumentList 'upgrade --id Tailscale.Tailscale --exact --accept-source-agreements --accept-package-agreements' -Verb RunAs -Wait"
                ])
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .output()
                .await
                .map_err(|e| format!("Failed to run winget upgrade: {}", e))?;

            let stdout = String::from_utf8_lossy(&output.stdout).to_string();
            let stderr = String::from_utf8_lossy(&output.stderr).to_string();

            if output.status.success() {
                logger.log(app, LogLevel::Info, "Updater", "Tailscale package upgraded via winget.", Some(stdout.clone()));
                Ok(stdout)
            } else {
                Err(format!("Winget upgrade failed: {} | {}", stderr, stdout))
            }
        }

        #[cfg(target_os = "macos")]
        {
            let output = new_command("brew")
                .args(["upgrade", "tailscale"])
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .output()
                .await
                .map_err(|e| format!("Failed to run brew upgrade: {}", e))?;

            let stdout = String::from_utf8_lossy(&output.stdout).to_string();
            let stderr = String::from_utf8_lossy(&output.stderr).to_string();

            if output.status.success() {
                logger.log(app, LogLevel::Info, "Updater", "Tailscale package upgraded via brew.", Some(stdout.clone()));
                Ok(stdout)
            } else {
                Err(format!("Brew upgrade failed: {} | {}", stderr, stdout))
            }
        }

        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            let output = new_command("pkexec")
                .args(["sh", "-c", "apt-get update && apt-get install --only-upgrade -y tailscale"])
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .output()
                .await
                .map_err(|e| format!("Failed to launch pkexec apt upgrade: {}", e))?;

            let stdout = String::from_utf8_lossy(&output.stdout).to_string();
            let stderr = String::from_utf8_lossy(&output.stderr).to_string();

            if output.status.success() {
                logger.log(app, LogLevel::Info, "Updater", "Tailscale package upgraded via APT.", Some(stdout.clone()));
                Ok(stdout)
            } else {
                Err(format!("Linux package upgrade failed: {} | {}", stderr, stdout))
            }
        }
    }
}
