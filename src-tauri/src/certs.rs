//! HTTPS certificates for this device's own tailnet name (`tailscale cert`), saved as files for a web server.
//! Tailscale writes the files itself, so the private key never passes through this app or its debug log.

use crate::debug_logger::DebugLogger;
use crate::tailscale::TailscaleCli;
use serde::Serialize;
use std::path::{Path, PathBuf};
use tauri::AppHandle;

#[derive(Debug, Clone, Serialize)]
pub struct CertView {
    /// Names this device can get a certificate for; empty when HTTPS is off for the tailnet.
    pub domains: Vec<String>,
    pub connected: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SavedCert {
    pub cert_file: String,
    pub key_file: String,
}

/// The names Tailscale itself gives the two files.
fn file_names(domain: &str) -> (String, String) {
    let base = domain.replacen("*.", "wildcard_.", 1);
    (format!("{base}.crt"), format!("{base}.key"))
}

/// Where the files go, once the name is one of this device's own and the folder exists.
fn plan(domain: &str, folder: &str, domains: &[String], home: Option<&Path>) -> Result<(PathBuf, PathBuf), String> {
    if !domains.iter().any(|d| d == domain) {
        return Err("Tailscale does not offer a certificate for that name on this device.".to_string());
    }
    let folder = folder.trim();
    let dir = match (folder.strip_prefix("~/").or((folder == "~").then_some("")), home) {
        (Some(rest), Some(h)) => h.join(rest),
        _ => PathBuf::from(folder),
    };
    if !dir.is_absolute() {
        return Err("Give the full path of the folder.".to_string());
    }
    if !dir.is_dir() {
        return Err("That folder does not exist.".to_string());
    }
    let (cert, key) = file_names(domain);
    Ok((dir.join(cert), dir.join(key)))
}

fn friendly_error(e: &str) -> String {
    let low = e.to_lowercase();
    if low.contains("access denied") || low.contains("sudo") {
        "This user may not get certificates. On Linux, grant operator permission on the Accounts page and try again.".to_string()
    } else if low.contains("timed out") {
        "The certificate is taking longer than two minutes. Tailscale keeps working on it; try again shortly.".to_string()
    } else if low.contains("permission denied") || low.contains("access is denied") {
        "The files could not be written to that folder. Pick one you can write to.".to_string()
    } else {
        e.trim().to_string()
    }
}

pub async fn view(app: Option<&AppHandle>, logger: &DebugLogger) -> Result<CertView, String> {
    let s = TailscaleCli::get_status(app, logger).await?;
    Ok(CertView { connected: s.backend_state == "Running", domains: s.cert_domains.unwrap_or_default() })
}

pub async fn save(domain: &str, folder: &str, app: Option<&AppHandle>, logger: &DebugLogger) -> Result<SavedCert, String> {
    let domains = view(app, logger).await?.domains;
    let (cert, key) = plan(domain, folder, &domains, std::env::home_dir().as_deref())?;
    let (cert_file, key_file) = (cert.to_string_lossy().into_owned(), key.to_string_lossy().into_owned());
    let out = TailscaleCli::run_cmd(&["cert", &format!("--cert-file={cert_file}"), &format!("--key-file={key_file}"), domain], app, logger)
        .await
        .map_err(|e| friendly_error(&e))?;
    if !cert.is_file() || !key.is_file() {
        // The sandboxed macOS app writes into its own container and says so.
        let place = out.lines().find(|l| l.contains("sandbox")).unwrap_or("The files are not where they should be.");
        return Err(format!("Tailscale made the certificate but did not write it to that folder. {}", place.trim()));
    }
    Ok(SavedCert { cert_file, key_file })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_this_devices_names_and_existing_folders() {
        let own = vec!["laptop.tail1234.ts.net".to_string()];
        let tmp = std::env::temp_dir();
        let dir = tmp.to_str().unwrap();
        let (cert, key) = plan(&own[0], dir, &own, None).unwrap();
        assert!(cert.ends_with("laptop.tail1234.ts.net.crt") && key.ends_with("laptop.tail1234.ts.net.key"));
        assert!(plan("--serve-demo", dir, &own, None).is_err());
        assert!(plan("other.tail1234.ts.net", dir, &own, None).is_err());
        assert!(plan(&own[0], "relative", &own, None).unwrap_err().contains("full path"));
        assert!(plan(&own[0], tmp.join("tsm-no-such-folder").to_str().unwrap(), &own, None).unwrap_err().contains("does not exist"));
        assert!(plan(&own[0], "~", &own, Some(&tmp)).is_ok());
    }

    #[test]
    fn a_wildcard_name_makes_a_valid_file_name() {
        assert_eq!(file_names("*.x.ts.net").0, "wildcard_.x.ts.net.crt");
    }

    #[test]
    fn errors_say_what_to_do() {
        assert!(friendly_error("Access denied: cert access denied\nUse 'sudo tailscale cert'").contains("operator"));
        assert!(friendly_error("open /x/y.crt: permission denied").contains("folder"));
        assert!(friendly_error("`tailscale cert` timed out after 120s").contains("two minutes"));
    }
}
