// ./src-tauri/src/tailscale.rs
/*
 * Tailscale CLI Wrapper & Data Structure Definitions
 * Provides typed Rust interfaces for Tailscale status, peers, netcheck, up/down, serve, lock, and file operations.
 * Fully OS-Dynamic across Linux, macOS, and Windows.
 */

use crate::accounts::{Profile, parse_profiles_json, parse_profiles_text};
use crate::debug_logger::{DebugLogger, LogLevel};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::process::Stdio;
use std::time::{Duration, Instant};
use tauri::AppHandle;
use tokio::io::AsyncBufReadExt;
use tokio::process::{Child, Command};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "PascalCase")]
pub struct TailscaleStatus {
    pub version: Option<String>,
    #[serde(rename = "TUN")]
    pub tun: Option<bool>,
    pub backend_state: String,
    pub have_node_key: Option<bool>,
    #[serde(rename = "AuthURL")]
    pub auth_url: Option<String>,
    #[serde(rename = "TailscaleIPs")]
    pub tailscale_ips: Option<Vec<String>>,
    #[serde(rename = "Self")]
    pub self_node: Option<TailscalePeer>,
    pub health: Option<Vec<String>>,
    pub magic_dns_suffix: Option<String>,
    pub current_tailnet: Option<TailnetInfo>,
    pub peer: Option<HashMap<String, TailscalePeer>>,
    pub user: Option<HashMap<String, TailscaleUser>>,
    pub client_version: Option<serde_json::Value>,
    pub cert_domains: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct TailnetInfo {
    pub name: String,
    #[serde(rename = "MagicDNSSuffix")]
    pub magic_dns_suffix: String,
    #[serde(rename = "MagicDNSEnabled")]
    pub magic_dns_enabled: bool,
    #[serde(rename = "StableID")]
    pub stable_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "PascalCase")]
pub struct TailscalePeer {
    #[serde(rename = "ID")]
    pub id: String,
    #[serde(rename = "NodeID")]
    pub node_id: Option<serde_json::Value>,
    pub public_key: String,
    pub host_name: String,
    #[serde(rename = "DNSName")]
    pub dns_name: String,
    #[serde(rename = "OS")]
    pub os: String,
    #[serde(rename = "UserID")]
    pub user_id: Option<u64>,
    #[serde(rename = "TailscaleIPs")]
    pub tailscale_ips: Option<Vec<String>>,
    pub allowed_ips: Option<Vec<String>>,
    pub addrs: Option<Vec<String>>,
    pub cur_addr: Option<String>,
    pub relay: Option<String>,
    pub peer_relay: Option<String>,
    pub tags: Option<Vec<String>>,
    pub primary_routes: Option<Vec<String>>,
    pub rx_bytes: Option<u64>,
    pub tx_bytes: Option<u64>,
    pub last_write: Option<String>,
    pub last_handshake: Option<String>,
    #[serde(rename = "PeerAPIURL")]
    pub peer_api_url: Option<Vec<String>>,
    pub taildrop_target: Option<i64>,
    pub no_file_sharing_reason: Option<String>,
    pub in_network_map: Option<bool>,
    pub in_magic_sock: Option<bool>,
    pub in_engine: Option<bool>,
    pub location: Option<PeerLocation>,
    pub online: Option<bool>,
    pub exit_node: Option<bool>,
    pub exit_node_option: Option<bool>,
    pub active: Option<bool>,
    pub expired: Option<bool>,
    pub key_expiry: Option<String>,
    pub created: Option<String>,
    pub last_seen: Option<String>,
    /// SSH host keys of a peer that runs Tailscale SSH (`sshHostKeys` in the status JSON). Only used to derive
    /// `PeerInsight::ssh_command`; never sent to the web layer.
    #[serde(default, rename = "sshHostKeys", alias = "SSH_HostKeys", skip_serializing)]
    pub ssh_host_keys: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct PeerLocation {
    pub country: Option<String>,
    pub country_code: Option<String>,
    pub city: Option<String>,
    pub city_code: Option<String>,
    pub priority: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct TailscaleUser {
    #[serde(rename = "ID")]
    pub id: u64,
    pub login_name: String,
    pub display_name: String,
    #[serde(rename = "ProfilePicURL")]
    pub profile_pic_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "PascalCase")]
pub struct NetcheckResult {
    #[serde(rename = "UDP")]
    pub udp: Option<bool>,
    #[serde(rename = "IPv4")]
    pub ipv4: Option<bool>,
    #[serde(rename = "IPv6")]
    pub ipv6: Option<bool>,
    pub mapping_varies_by_dest_ip: Option<bool>,
    pub hairpinning: Option<bool>,
    #[serde(rename = "PreferredDERP")]
    pub preferred_derp: Option<i32>,
    #[serde(rename = "DERPLatency")]
    pub derp_latency: Option<HashMap<String, serde_json::Value>>,
    #[serde(rename = "RegionLatency")]
    pub region_latency: Option<HashMap<String, serde_json::Value>>,
    pub global_config: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TailscaleUpOptions {
    pub accept_dns: Option<bool>,
    pub accept_routes: Option<bool>,
    pub advertise_routes: Option<String>,
    pub advertise_exit_node: Option<bool>,
    pub exit_node: Option<String>,
    pub exit_node_allow_lan_access: Option<bool>,
    pub shields_up: Option<bool>,
    pub ssh: Option<bool>,
    pub operator: Option<String>,
    pub auth_key: Option<String>,
    pub force_reauth: Option<bool>,
    pub reset: Option<bool>,
}

/// Subset of `tailscale debug prefs` (never includes key material).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct TailscalePrefs {
    /// The control server this account uses (`https://controlplane.tailscale.com` unless a custom one was given at login).
    #[serde(rename = "ControlURL")]
    pub control_url: Option<String>,
    pub route_all: Option<bool>,
    #[serde(rename = "ExitNodeID")]
    pub exit_node_id: Option<String>,
    #[serde(rename = "ExitNodeIP")]
    pub exit_node_ip: Option<String>,
    #[serde(rename = "ExitNodeAllowLANAccess")]
    pub exit_node_allow_lan_access: Option<bool>,
    #[serde(rename = "CorpDNS")]
    pub corp_dns: Option<bool>,
    #[serde(rename = "RunSSH")]
    pub run_ssh: Option<bool>,
    pub run_web_client: Option<bool>,
    pub want_running: Option<bool>,
    pub logged_out: Option<bool>,
    pub shields_up: Option<bool>,
    pub advertise_routes: Option<Vec<String>>,
    pub hostname: Option<String>,
    pub operator_user: Option<String>,
    pub auto_update: Option<AutoUpdatePrefs>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct AutoUpdatePrefs {
    pub check: Option<bool>,
    pub apply: Option<bool>,
}

/// Options for `tailscale set` (live preference changes; unlike `up`, no need to restate every flag).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TailscaleSetOptions {
    pub accept_dns: Option<bool>,
    pub accept_routes: Option<bool>,
    pub advertise_routes: Option<String>,
    pub advertise_exit_node: Option<bool>,
    pub exit_node: Option<String>,
    pub exit_node_allow_lan_access: Option<bool>,
    pub shields_up: Option<bool>,
    pub ssh: Option<bool>,
    pub webclient: Option<bool>,
    pub auto_update: Option<bool>,
    pub hostname: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PingResult {
    pub raw: String,
    pub latency_ms: Option<f64>,
    /// `direct` when answered over a direct UDP path, `relay` when via DERP / peer relay.
    pub path: Option<String>,
    pub via: Option<String>,
}

/// Parses the last "pong from ... via X in 12ms" line of `tailscale ping` output.
pub fn parse_ping(raw: &str) -> PingResult {
    let mut latency_ms = None;
    let mut path = None;
    let mut via = None;
    for line in raw.lines().filter(|l| l.contains("pong from")) {
        if let Some(idx) = line.find(" via ") {
            let rest = &line[idx + 5..];
            if let Some(end) = rest.find(" in ") {
                let v = rest[..end].trim().to_string();
                path = Some(if v.starts_with("DERP") || v.starts_with("peer-relay") { "relay" } else { "direct" }.to_string());
                via = Some(v);
                let t = rest[end + 4..].trim();
                let num: String = t.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
                let unit = t[num.len()..].trim();
                if let Ok(n) = num.parse::<f64>() {
                    latency_ms = Some(match unit {
                        u if u.starts_with("µs") || u.starts_with("us") => n / 1000.0,
                        u if u.starts_with("ms") => n,
                        u if u.starts_with('s') => n * 1000.0,
                        _ => n,
                    });
                }
            }
        }
    }
    PingResult { raw: raw.trim().to_string(), latency_ms, path, via }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DerpRegion {
    pub id: i64,
    pub code: String,
    pub name: String,
}

/// Read-only invocations never need elevation: polling and listing must not raise a password prompt.
pub fn is_read_only(args: &[&str]) -> bool {
    match args.first().copied() {
        Some("status" | "netcheck" | "version" | "ping" | "debug" | "exit-node" | "ip" | "whois") => true,
        Some("lock" | "serve" | "funnel") => args.get(1) == Some(&"status"),
        Some("dns") => matches!(args.get(1), Some(&("status" | "query"))),
        Some("switch") => args.contains(&"--list"),
        Some("metrics") => args.get(1) == Some(&"print"),
        Some("drive") => args.get(1) == Some(&"list"),
        _ => false,
    }
}

/// Serve and Funnel changes never go through the elevation fallback: a missing operator permission
/// is reported with the fix instead of raising a password prompt for a command that can publish services.
/// The same goes for shared folders and certificates: run as administrator they would act as root (a folder shared
/// with root's file access, a key file the user cannot read, received files that belong to root).
pub fn never_elevates(args: &[&str]) -> bool {
    matches!(args.first().copied(), Some("serve" | "funnel" | "drive" | "cert" | "file"))
}

/// Whether a failed command is worth repeating as administrator: only when Tailscale refused it for lack of
/// permission. The "service is not running" message also mentions `sudo`, but no password fixes that.
fn should_elevate(args: &[&str], err: &str) -> bool {
    let denied = ["Access denied", "write access denied", "profiles access denied", "checkprefs access denied"].iter().any(|m| err.contains(m));
    denied && !is_read_only(args) && !never_elevates(args)
}

/// What the background poller runs every few seconds where there is no direct socket. Logging each success would
/// bury everything else; failures are still logged.
fn is_background_read(args: &[&str]) -> bool {
    matches!(args, ["status", "--json"] | ["switch", "--list", "--json"] | ["debug", "localapi", "GET", "/localapi/v0/files/"])
}

/// A stand-in `tailscale` for tests (a script in a temp directory). Tests only.
#[cfg(test)]
pub(crate) static TEST_CLI: parking_lot::Mutex<Option<String>> = parking_lot::Mutex::new(None);
/// Held for a whole test that installs a stand-in, so two of them never swap each other's.
#[cfg(all(test, unix))]
pub(crate) static TEST_CLI_TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// A wedged CLI must not stall the poller forever.
const CLI_TIMEOUT: Duration = Duration::from_secs(30);
const CLI_TIMEOUT_CERT: Duration = Duration::from_secs(120);
/// A large file over a home connection (or a full inbox copied to a slow disk) takes far longer than two minutes.
/// An unreachable device ends by itself.
const CLI_TIMEOUT_FILES: Duration = Duration::from_secs(60 * 60);

fn time_limit(args: &[&str]) -> Duration {
    match args {
        ["file", ..] => CLI_TIMEOUT_FILES,
        ["cert", ..] => CLI_TIMEOUT_CERT,
        _ => CLI_TIMEOUT,
    }
}

/// The client could not find a device by that name.
pub fn is_unknown_device(e: &str) -> bool {
    e.contains("error looking up IP") || e.contains("no such host")
}

/// How long `tailscale up|login` may take to print its sign-in link (it asks the control server first).
const LOGIN_LINK_WAIT: Duration = Duration::from_secs(15);

/// Moving files never asks for an administrator password (see `never_elevates`): say how to get the permission.
fn file_permission_error(e: &str) -> Option<String> {
    e.contains("Access denied").then(|| {
        let fix = if cfg!(target_os = "linux") { "Open Accounts and choose Grant under Permissions, then try again." } else { "Run this app as the user who is signed in to Tailscale." };
        format!("Tailscale does not let your user send or receive files. {fix}")
    })
}

/// `tailscale file cp` draws progress with terminal codes and ends with bare HTTP errors: say what happened.
fn send_error(target: &str, e: &str) -> String {
    if let Some(why) = file_permission_error(e) {
        return why;
    }
    if is_unknown_device(e) {
        return format!("No device called '{target}' was found.");
    }
    if e.contains("502 Bad Gateway") {
        let why = if e.contains("is reportedly offline") { "is offline" } else { "could not be reached" };
        return format!("The device {why}, so the file was not sent. Try again when it is connected.");
    }
    // Drops `ESC [ ... letter` sequences and redrawn progress, keeping the last thing that was said.
    let mut plain = String::new();
    let mut chars = e.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' && chars.next_if_eq(&'[').is_some() {
            for c in chars.by_ref() {
                if c.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            plain.push(c);
        }
    }
    let last = plain.split(['\n', '\r']).map(str::trim).rfind(|l| !l.is_empty()).unwrap_or_default();
    if last.is_empty() { format!("The file was not sent to '{target}'.") } else { last.to_string() }
}

/// What an AppImage's launcher sets so the app finds its bundled libraries. System tools started from the app
/// must not inherit it: they would load the bundle's libraries (or Python modules) instead of their own.
const APPIMAGE_ENV: [&str; 7] = ["LD_LIBRARY_PATH", "LD_PRELOAD", "PYTHONHOME", "PYTHONPATH", "GSETTINGS_SCHEMA_DIR", "GIO_MODULE_DIR", "GDK_PIXBUF_MODULE_FILE"];

/// Spawns a child process that behaves the same on every OS: no console window flashing on Windows (this is a
/// GUI app that shells out every few seconds), the Tailscale app binary acting as the command-line tool on
/// macOS, and no AppImage library paths leaking into system tools on Linux.
pub fn new_command<S: AsRef<std::ffi::OsStr>>(program: S) -> Command {
    let mut cmd = Command::new(program);
    // The CLI inside Tailscale.app is the app itself: without this, started from another app, it opens its
    // window instead of answering. Ignored everywhere else.
    if cfg!(target_os = "macos") {
        cmd.env("TAILSCALE_BE_CLI", "1");
    }
    if cfg!(target_os = "linux") && std::env::var_os("APPIMAGE").is_some() {
        for name in APPIMAGE_ENV {
            cmd.env_remove(name);
        }
    }
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Truncates captured output stored in the debug log so one large response cannot flood it.
fn clip(s: &str) -> String {
    const MAX: usize = 4096;
    if s.len() <= MAX {
        return s.to_string();
    }
    let mut end = MAX;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n… ({} more bytes)", &s[..end], s.len() - end)
}

/// Extracts the suggested node from `tailscale exit-node suggest` ("Suggested exit node: name.ts.net.").
pub fn parse_exit_node_suggestion(out: &str) -> Option<String> {
    out.lines()
        .find_map(|l| l.trim().strip_prefix("Suggested exit node:"))
        .map(|v| v.trim().trim_end_matches('.').to_string())
        .filter(|v| !v.is_empty())
}

pub struct TailscaleCli;

/// Characters allowed in any argument that is handed to an elevation helper (pkexec / osascript / PowerShell).
/// Anything else is refused rather than escaped, because the macOS and Windows helpers re-parse a shell string.
fn is_elevation_safe(arg: &str) -> bool {
    !arg.is_empty()
        && arg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '/' | '=' | ',' | '@' | '+' | '-'))
}

/// The PowerShell line that runs `bin` elevated and passes on its real exit code. `Start-Process` on its own
/// reports success whatever the elevated program did. Both values are already limited to safe characters or fixed paths.
#[cfg(any(windows, test))]
fn elevated_powershell(bin: &str, arg_list: &str) -> String {
    format!(
        "$ErrorActionPreference='Stop'; $p = Start-Process -FilePath '{}' -ArgumentList '{}' -Verb RunAs -WindowStyle Hidden -Wait -PassThru; exit $p.ExitCode",
        bin, arg_list
    )
}

/// Explains a failed administrator prompt: every OS reports "cancelled" its own way, sometimes with no text at all.
fn elevation_failure(code: Option<i32>, stderr: &str) -> String {
    let text = stderr.trim();
    let lower = text.to_lowercase();
    // pkexec exits with 126 when the prompt is dismissed; osascript says -128; Windows says the operation was canceled.
    if code == Some(126) || lower.contains("(-128)") || lower.contains("canceled by the user") || lower.contains("cancelled by the user") {
        return "The administrator prompt was dismissed, so nothing was changed.".to_string();
    }
    if !text.is_empty() {
        return text.to_string();
    }
    match code {
        Some(c) => format!("The command failed with administrator rights (exit code {c})."),
        None => "The command was stopped before it finished.".to_string(),
    }
}

/// Validates a peer / exit-node reference (IP, hostname, MagicDNS name or node ID).
/// Rejects flag-looking values so user input can never become a CLI option.
pub fn validate_target(value: &str, what: &str) -> Result<(), String> {
    let ok = !value.is_empty()
        && value.len() <= 253
        && !value.starts_with('-')
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '-' | '%'));
    if ok {
        Ok(())
    } else {
        Err(format!("Invalid {}: use only letters, digits, '.', '_', ':' and '-' (no leading '-')", what))
    }
}

fn validate_charset(value: &str, what: &str, extra: &[char]) -> Result<(), String> {
    let ok = !value.is_empty()
        && value.len() <= 512
        && !value.starts_with('-')
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || extra.contains(&c));
    if ok { Ok(()) } else { Err(format!("Invalid {}", what)) }
}

/// Arguments for `tailscale login|up`. `login_server` must already be validated and normalised; it is
/// passed as one `--login-server=<url>` argument, never through a shell.
fn login_args(login_cmd: &str, login_server: Option<&str>) -> Vec<String> {
    let mut args = vec![login_cmd.to_string()];
    if let Some(url) = login_server {
        args.push(format!("--login-server={}", url));
    }
    args
}

/// Renders a command line for logging with secrets (auth keys) masked.
fn redact_args(args: &[&str]) -> String {
    args.iter()
        .map(|a| {
            if a.starts_with("--auth-key=") {
                "--auth-key=********"
            } else {
                a
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

impl TailscaleCli {
    /// Discovers binary path dynamically for Linux, macOS, or Windows
    pub fn get_binary_path() -> String {
        #[cfg(test)]
        if let Some(p) = TEST_CLI.lock().clone() {
            return p;
        }
        #[cfg(target_os = "windows")]
        {
            let paths = [
                r"C:\Program Files\Tailscale\tailscale.exe",
                r"C:\Program Files (x86)\Tailscale\tailscale.exe",
            ];
            for p in &paths {
                if std::path::Path::new(p).exists() {
                    return p.to_string();
                }
            }
            "tailscale.exe".to_string()
        }
        #[cfg(target_os = "macos")]
        {
            let paths = [
                "/usr/local/bin/tailscale",
                "/opt/homebrew/bin/tailscale",
                "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
            ];
            for p in &paths {
                if std::path::Path::new(p).exists() {
                    return p.to_string();
                }
            }
            "tailscale".to_string()
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            let paths = [
                "/usr/bin/tailscale",
                "/usr/local/bin/tailscale",
                "/bin/tailscale",
            ];
            for p in &paths {
                if std::path::Path::new(p).exists() {
                    return p.to_string();
                }
            }
            "tailscale".to_string()
        }
    }

    /// OS-Dynamic Elevated Command Execution
    pub async fn run_cmd_elevated(
        args: &[&str],
        app: Option<&AppHandle>,
        logger: &DebugLogger,
    ) -> Result<String, String> {
        let bin_path = Self::get_binary_path();

        if let Some(bad) = args.iter().find(|a| !is_elevation_safe(a)) {
            let msg = format!(
                "Refusing to run an elevated command with an unsafe argument ({} chars, contains characters outside [A-Za-z0-9._:/=,@+-])",
                bad.len()
            );
            logger.log(app, LogLevel::Error, "TailscaleCLI", &msg, None);
            return Err(msg);
        }

        #[cfg(target_os = "windows")]
        {
            let arg_list = args.join(" ");
            let pwsh_script = elevated_powershell(&bin_path, &arg_list);
            logger.log(
                app,
                LogLevel::Warn,
                "TailscaleCLI",
                &format!("Triggering Windows UAC elevation via PowerShell: {} {}", bin_path, redact_args(args)),
                None,
            );

            let output = new_command("powershell.exe")
                .args(["-NoLogo", "-NoProfile", "-Command", &pwsh_script])
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .output()
                .await;

            match output {
                Ok(out) if out.status.success() => Ok(String::from_utf8_lossy(&out.stdout).to_string()),
                Ok(out) => Err(elevation_failure(out.status.code(), &String::from_utf8_lossy(&out.stderr))),
                Err(e) => Err(format!("Elevation error on Windows: {}", e)),
            }
        }

        #[cfg(target_os = "macos")]
        {
            let full_cmd = format!("TAILSCALE_BE_CLI=1 {} {}", bin_path, args.join(" "));
            let log_cmd = format!("{} {}", bin_path, redact_args(args));
            let osa_script = format!("do shell script \"{}\" with administrator privileges", full_cmd);
            logger.log(
                app,
                LogLevel::Warn,
                "TailscaleCLI",
                &format!("Triggering macOS authorization dialog: {}", log_cmd),
                None,
            );

            let output = new_command("osascript")
                .args(["-e", &osa_script])
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .output()
                .await;

            match output {
                Ok(out) if out.status.success() => Ok(String::from_utf8_lossy(&out.stdout).to_string()),
                Ok(out) => Err(elevation_failure(out.status.code(), &String::from_utf8_lossy(&out.stderr))),
                Err(e) => Err(format!("Elevation error on macOS: {}", e)),
            }
        }

        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            logger.log(
                app,
                LogLevel::Warn,
                "TailscaleCLI",
                &format!("Triggering Linux GUI elevation via pkexec: {} {}", bin_path, redact_args(args)),
                None,
            );

            let mut pk_args = vec![bin_path.as_str()];
            pk_args.extend_from_slice(args);

            let output = new_command("pkexec")
                .args(&pk_args)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .output()
                .await;

            match output {
                Ok(out) if out.status.success() => Ok(String::from_utf8_lossy(&out.stdout).to_string()),
                Ok(out) => Err(elevation_failure(out.status.code(), &String::from_utf8_lossy(&out.stderr))),
                Err(e) => Err(format!("Elevation error on Linux: {}", e)),
            }
        }
    }

    pub async fn run_cmd(
        args: &[&str],
        app: Option<&AppHandle>,
        logger: &DebugLogger,
    ) -> Result<String, String> {
        let start = Instant::now();
        let bin_path = Self::get_binary_path();
        let cmd_str = format!("{} {}", bin_path, redact_args(args));
        let quiet = is_background_read(args);

        if !quiet {
            logger.log(
                app,
                LogLevel::Query,
                "TailscaleCLI",
                &format!("Executing: {}", cmd_str),
                None,
            );
        }

        let limit = time_limit(args);
        let output_res = match tokio::time::timeout(
            limit,
            new_command(&bin_path).args(args).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true).output(),
        )
        .await
        {
            Ok(res) => res,
            Err(_) => Err(std::io::Error::new(std::io::ErrorKind::TimedOut, format!("timed out after {}s", limit.as_secs()))),
        };

        let duration = start.elapsed();

        let primary_result = match output_res {
            Ok(output) => {
                let stdout = String::from_utf8_lossy(&output.stdout).to_string();
                let stderr = String::from_utf8_lossy(&output.stderr).to_string();

                if output.status.success() {
                    if !quiet {
                        logger.log(
                            app,
                            LogLevel::Info,
                            "TailscaleCLI",
                            &format!("Completed in {:?}: {}", duration, cmd_str),
                            Some(clip(&stdout)),
                        );
                    }
                    Ok(stdout)
                } else {
                    let err_msg = if !stderr.trim().is_empty() {
                        stderr.trim().to_string()
                    } else if !stdout.trim().is_empty() {
                        stdout.trim().to_string()
                    } else {
                        format!("Command failed with exit code: {:?}", output.status.code())
                    };
                    Err(err_msg)
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut => Err(format!("`tailscale {}` {}", args.first().unwrap_or(&""), e)),
            Err(e) => Err(format!("Failed to spawn '{}': {}. Is Tailscale installed?", bin_path, e)),
        };

        // Fallback to OS-Dynamic elevation if permission is denied (never for read-only calls)
        if let Err(ref err_msg) = primary_result {
            if should_elevate(args, err_msg) {
                return Self::run_cmd_elevated(args, app, logger).await;
            } else {
                logger.log(
                    app,
                    LogLevel::Error,
                    "TailscaleCLI",
                    &format!("Error running '{}': {}", cmd_str, err_msg),
                    Some(err_msg.clone()),
                );
            }
        }

        primary_result
    }

    /// Starts `tailscale <login_cmd>` (`up` or `login`) and returns the browser sign-in URL plus the
    /// still-running child. The CLI blocks until sign-in completes, so the caller keeps the child
    /// alive (and may drop it to cancel: it is killed on drop). `login_server` is a validated custom
    /// control server (see `control_server.rs`), or `None` for Tailscale's own service.
    async fn begin_login(
        login_cmd: &str,
        login_server: Option<&str>,
        app: Option<&AppHandle>,
        logger: &DebugLogger,
    ) -> Result<(String, Option<Child>), String> {
        let args = login_args(login_cmd, login_server);
        Self::begin_login_with(&Self::get_binary_path(), login_cmd, &args, login_server, true, app, logger).await
    }

    /// The part of `begin_login` that spawns `bin_path` with `args` (a seam so tests can run a
    /// stand-in script instead of the real client; `open` is false there so no browser is launched).
    async fn begin_login_with(
        bin_path: &str,
        login_cmd: &str,
        args: &[String],
        login_server: Option<&str>,
        open: bool,
        app: Option<&AppHandle>,
        logger: &DebugLogger,
    ) -> Result<(String, Option<Child>), String> {
        let login_cmd = login_cmd.to_string();
        let allow_http = login_server.is_some_and(|s| s.starts_with("http://"));
        let mut child = new_command(bin_path)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| format!("Failed to start '{} {}': {}", bin_path, login_cmd, e))?;

        let mut found_url: Option<String> = None;
        let mut last_line = String::new();
        if let Some(stderr) = child.stderr.take() {
            let mut reader = tokio::io::BufReader::new(stderr).lines();
            let deadline = tokio::time::Instant::now() + LOGIN_LINK_WAIT;
            // Ends early when the program closes its output, usually because it is ending.
            while let Ok(Ok(Some(line))) = tokio::time::timeout_at(deadline, reader.next_line()).await {
                logger.log(app, LogLevel::Info, "TailscaleCLI", &format!("{} output: {}", login_cmd, line), None);
                if !line.trim().is_empty() {
                    last_line = line.trim().to_string();
                }
                if let Some(candidate) = crate::control_server::extract_sign_in_url(&line, allow_http) {
                    found_url = Some(candidate);
                    break;
                }
            }
            // Keep draining stderr so the CLI never blocks on a full pipe while waiting for sign-in.
            let logger_bg = logger.clone();
            let app_bg = app.cloned();
            let cmd_name = login_cmd.clone();
            tauri::async_runtime::spawn(async move {
                while let Ok(Some(line)) = reader.next_line().await {
                    logger_bg.log(app_bg.as_ref(), LogLevel::Info, "TailscaleCLI", &format!("{} output: {}", cmd_name, line), None);
                }
            });
        }

        // The CLI may have died at once (e.g. "Access denied"): report that, not a fake sign-in link.
        // Its output can close a moment before it has ended, so give it that moment.
        let mut finished = false;
        if found_url.is_none()
            && let Ok(Ok(status)) = tokio::time::timeout(Duration::from_secs(1), child.wait()).await
        {
            if !status.success() {
                return Err(if last_line.is_empty() { format!("`tailscale {}` exited with {}", login_cmd, status) } else { last_line });
            }
            finished = true;
        }

        let final_url = match (found_url, login_server) {
            (Some(url), _) => url,
            // A custom server that printed no link: never fall back to Tailscale's own sign-in page.
            (None, Some(server)) => {
                return Err(format!(
                    "{} did not give a sign-in link. Check the address and that the server is reachable from this computer.",
                    server
                ));
            }
            // It succeeded without asking for a sign-in: nothing to open, the next status shows the connection.
            (None, None) if finished => "https://login.tailscale.com".to_string(),
            // Tailscale's plain sign-in page would not register this device, so it is no substitute for the link.
            (None, None) => return Err("Tailscale did not give a sign-in link. Check the internet connection of this computer and try again.".to_string()),
        };

        // A link that points somewhere other than the server the user typed is shown but not opened for them.
        let opens = open && !finished && login_server.is_none_or(|s| crate::control_server::sign_in_link_matches(s, &final_url));
        if opens {
            let _ = Self::open_browser(&final_url);
        }
        logger.log(
            app,
            LogLevel::Info,
            "TailscaleCLI",
            &format!("Sign-in URL ready{}: {}", if opens { " & browser opened" } else { " (not opened automatically)" }, final_url),
            None,
        );
        Ok((final_url, Some(child)))
    }

    /// Sign-in for a signed-out device (`tailscale up`). Reuses an already-pending AuthURL if there is one.
    pub async fn generate_auth_url(
        app: Option<&AppHandle>,
        logger: &DebugLogger,
    ) -> Result<(String, Option<Child>), String> {
        // Linux only: lets this user control tailscaled without root. Not supported (and would
        // trigger needless elevation prompts) on macOS and Windows. Skipped when the user is unknown,
        // so the permission is never given to a made-up name.
        #[cfg(target_os = "linux")]
        {
            let user = crate::operator::login_user();
            if !user.is_empty() {
                let _ = Self::run_cmd(&["set", &format!("--operator={user}")], app, logger).await;
            }
        }

        logger.log(app, LogLevel::Info, "TailscaleCLI", "Generating Tailscale authentication URL...", None);

        if let Ok(st) = Self::get_status(app, logger).await
            && let Some(url) = st.auth_url.filter(|u| !u.trim().is_empty())
        {
            logger.log(app, LogLevel::Info, "TailscaleCLI", &format!("Found active AuthURL: {}", url), None);
            let _ = Self::open_browser(&url);
            return Ok((url, None));
        }

        Self::begin_login("up", None, app, logger).await
    }

    /// Adds another account without signing out of the current one (`tailscale login` creates a new profile).
    ///
    /// `login_server` is an optional custom control server (Headscale and similar). It is validated
    /// strictly here, before anything is started; Tailscale's own address is treated as "no custom server".
    pub async fn add_account(
        login_server: Option<&str>,
        app: Option<&AppHandle>,
        logger: &DebugLogger,
    ) -> Result<(String, Option<Child>), String> {
        let server = match login_server.map(str::trim).filter(|s| !s.is_empty()) {
            Some(raw) => {
                let url = crate::control_server::validate_login_server(raw)?;
                (!crate::control_server::is_tailscale_hosted(&url)).then_some(url)
            }
            None => None,
        };
        Self::begin_login("login", server.as_deref(), app, logger).await
    }

    /// Lists accounts signed in on this device (`tailscale switch --list`).
    pub async fn list_profiles(app: Option<&AppHandle>, logger: &DebugLogger) -> Result<Vec<Profile>, String> {
        if let Ok(raw) = Self::run_cmd(&["switch", "--list", "--json"], app, logger).await
            && let Ok(profiles) = parse_profiles_json(&raw)
        {
            return Ok(profiles);
        }
        // Older CLIs have no --json for `switch`.
        let raw = Self::run_cmd(&["switch", "--list"], app, logger).await?;
        Ok(parse_profiles_text(&raw))
    }

    /// Switches the active account. `account` is a profile id, tailnet, login name or nickname.
    pub async fn switch_profile(account: &str, app: Option<&AppHandle>, logger: &DebugLogger) -> Result<String, String> {
        validate_charset(account, "account", &['.', '_', '@', ':', '-'])?;
        Self::run_cmd(&["switch", account], app, logger).await
    }

    /// Removes an account from this device (does not delete the account itself).
    pub async fn remove_profile(id: &str, app: Option<&AppHandle>, logger: &DebugLogger) -> Result<String, String> {
        validate_charset(id, "account id", &['.', '_', '@', ':', '-'])?;
        Self::run_cmd(&["switch", "remove", id], app, logger).await
    }

    /// Opens an https URL in the default browser (cross-platform via the opener plugin).
    pub fn open_browser(url: &str) -> Result<(), String> {
        if !url.starts_with("https://") && !crate::control_server::is_loopback_http(url) {
            return Err("Only https:// URLs may be opened".to_string());
        }
        tauri_plugin_opener::open_url(url, None::<&str>).map_err(|e| e.to_string())
    }

    pub async fn grant_operator(app: Option<&AppHandle>, logger: &DebugLogger) -> Result<String, String> {
        let user = crate::operator::login_user();
        if user.is_empty() {
            return Err("Could not tell which user this is, so the operator permission was not changed".to_string());
        }
        let op_flag = format!("--operator={}", user);
        
        logger.log(
            app,
            LogLevel::Info,
            "TailscaleCLI",
            &format!("Granting Tailscale operator permissions to user '{}'...", user),
            None,
        );

        let res = Self::run_cmd_elevated(&["set", &op_flag], app, logger).await;
        match res {
            Ok(stdout) => {
                logger.log(
                    app,
                    LogLevel::Info,
                    "TailscaleCLI",
                    &format!("User '{}' granted Tailscale operator permissions successfully.", user),
                    Some(stdout.clone()),
                );
                Ok(format!("Operator permission granted to {}", user))
            }
            Err(e) => {
                let err_msg = format!("Failed to grant operator: {}", e);
                logger.log(app, LogLevel::Error, "TailscaleCLI", &err_msg, None);
                Err(err_msg)
            }
        }
    }

    pub async fn get_status(app: Option<&AppHandle>, logger: &DebugLogger) -> Result<TailscaleStatus, String> {
        let stdout = Self::run_cmd(&["status", "--json"], app, logger).await?;
        serde_json::from_str::<TailscaleStatus>(&stdout)
            .map_err(|e| format!("Failed to parse status JSON: {} | Raw output: {}", e, stdout))
    }

    pub async fn get_netcheck(app: Option<&AppHandle>, logger: &DebugLogger) -> Result<NetcheckResult, String> {
        let stdout = Self::run_cmd(&["netcheck", "--format=json"], app, logger).await?;

        let json_start = stdout.find('{').unwrap_or(0);
        let json_end = stdout.rfind('}').map(|i| i + 1).unwrap_or(stdout.len());
        let clean_json = &stdout[json_start..json_end];

        serde_json::from_str::<NetcheckResult>(clean_json)
            .map_err(|e| format!("Failed to parse netcheck JSON: {} | Raw output: {}", e, stdout))
    }

    pub async fn up(opts: TailscaleUpOptions, app: Option<&AppHandle>, logger: &DebugLogger) -> Result<String, String> {
        if let Some(ref en) = opts.exit_node
            && !en.is_empty() {
                validate_target(en, "exit node")?;
            }
        if let Some(ref r) = opts.advertise_routes
            && !r.is_empty() {
                validate_charset(r, "advertise-routes value", &['.', ':', '/', ','])?;
            }
        if let Some(ref op) = opts.operator
            && !op.is_empty() {
                validate_charset(op, "operator name", &['.', '_', '-'])?;
            }
        if let Some(ref ak) = opts.auth_key
            && !ak.is_empty() {
                validate_charset(ak, "auth key", &['_', '-'])?;
            }

        let mut args = vec!["up"];

        let accept_dns_str;
        if let Some(v) = opts.accept_dns {
            accept_dns_str = format!("--accept-dns={}", v);
            args.push(&accept_dns_str);
        }

        let accept_routes_str;
        if let Some(v) = opts.accept_routes {
            accept_routes_str = format!("--accept-routes={}", v);
            args.push(&accept_routes_str);
        }

        let adv_exit_str;
        if let Some(v) = opts.advertise_exit_node {
            adv_exit_str = format!("--advertise-exit-node={}", v);
            args.push(&adv_exit_str);
        }

        let adv_routes_str;
        if let Some(ref r) = opts.advertise_routes {
            adv_routes_str = format!("--advertise-routes={}", r);
            args.push(&adv_routes_str);
        }

        let exit_node_str;
        if let Some(ref en) = opts.exit_node {
            exit_node_str = format!("--exit-node={}", en);
            args.push(&exit_node_str);
        }

        let lan_str;
        if let Some(v) = opts.exit_node_allow_lan_access {
            lan_str = format!("--exit-node-allow-lan-access={}", v);
            args.push(&lan_str);
        }

        let shields_str;
        if let Some(v) = opts.shields_up {
            shields_str = format!("--shields-up={}", v);
            args.push(&shields_str);
        }

        let ssh_str;
        if let Some(v) = opts.ssh {
            ssh_str = format!("--ssh={}", v);
            args.push(&ssh_str);
        }

        let op_str;
        if let Some(ref op) = opts.operator {
            op_str = format!("--operator={}", op);
            args.push(&op_str);
        }

        let auth_str;
        if let Some(ref ak) = opts.auth_key {
            auth_str = format!("--auth-key={}", ak);
            args.push(&auth_str);
        }

        if opts.force_reauth.unwrap_or(false) {
            args.push("--force-reauth");
        }

        if opts.reset.unwrap_or(false) {
            args.push("--reset");
        }

        Self::run_cmd(&args, app, logger).await
    }

    pub async fn get_prefs(app: Option<&AppHandle>, logger: &DebugLogger) -> Result<TailscalePrefs, String> {
        let stdout = Self::run_cmd(&["debug", "prefs"], app, logger).await?;
        serde_json::from_str::<TailscalePrefs>(&stdout).map_err(|e| format!("Failed to parse prefs JSON: {}", e))
    }

    /// Applies preferences with `tailscale set`. Only fields that are `Some` are touched.
    pub async fn set(opts: TailscaleSetOptions, app: Option<&AppHandle>, logger: &DebugLogger) -> Result<String, String> {
        if let Some(ref en) = opts.exit_node
            && !en.is_empty()
        {
            validate_target(en, "exit node")?;
        }
        if let Some(ref r) = opts.advertise_routes
            && !r.is_empty()
        {
            validate_charset(r, "advertise-routes value", &['.', ':', '/', ','])?;
        }
        if let Some(ref h) = opts.hostname
            && !h.is_empty()
        {
            validate_charset(h, "hostname", &['.', '-'])?;
        }

        let mut flags: Vec<String> = Vec::new();
        let mut push_bool = |name: &str, v: Option<bool>| {
            if let Some(v) = v {
                flags.push(format!("--{}={}", name, v));
            }
        };
        push_bool("accept-dns", opts.accept_dns);
        push_bool("accept-routes", opts.accept_routes);
        push_bool("advertise-exit-node", opts.advertise_exit_node);
        push_bool("exit-node-allow-lan-access", opts.exit_node_allow_lan_access);
        push_bool("shields-up", opts.shields_up);
        push_bool("ssh", opts.ssh);
        push_bool("webclient", opts.webclient);
        push_bool("auto-update", opts.auto_update);
        if let Some(ref r) = opts.advertise_routes {
            flags.push(format!("--advertise-routes={}", r));
        }
        if let Some(ref en) = opts.exit_node {
            flags.push(format!("--exit-node={}", en));
        }
        if let Some(ref h) = opts.hostname {
            flags.push(format!("--hostname={}", h));
        }
        if flags.is_empty() {
            return Err("No settings to apply".to_string());
        }

        let mut args: Vec<&str> = vec!["set"];
        args.extend(flags.iter().map(|f| f.as_str()));
        Self::run_cmd(&args, app, logger).await
    }

    /// Region id -> code/name from the live DERP map, so names are never hard-coded or stale.
    pub async fn get_derp_regions(app: Option<&AppHandle>, logger: &DebugLogger) -> Result<Vec<DerpRegion>, String> {
        let stdout = Self::run_cmd(&["debug", "derp-map"], app, logger).await?;
        let v: serde_json::Value = serde_json::from_str(&stdout).map_err(|e| format!("Failed to parse DERP map: {}", e))?;
        let mut out: Vec<DerpRegion> = v["Regions"]
            .as_object()
            .map(|m| {
                m.values()
                    .filter_map(|r| {
                        Some(DerpRegion {
                            id: r["RegionID"].as_i64()?,
                            code: r["RegionCode"].as_str()?.to_string(),
                            name: r["RegionName"].as_str()?.to_string(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        out.sort_by_key(|r| r.id);
        Ok(out)
    }

    /// Moves every file waiting in the Taildrop inbox into `dir`, renaming on conflicts.
    pub async fn receive_files(dir: &str, app: Option<&AppHandle>, logger: &DebugLogger) -> Result<String, String> {
        if dir.is_empty() || dir.starts_with('-') {
            return Err("Invalid download folder".to_string());
        }
        Self::run_cmd(&["file", "get", "--conflict=rename", dir], app, logger).await.map_err(|e| file_permission_error(&e).unwrap_or(e))
    }

    /// Asks Tailscale for the best exit node; None when it has no suggestion.
    pub async fn suggest_exit_node(app: Option<&AppHandle>, logger: &DebugLogger) -> Result<Option<String>, String> {
        let out = Self::run_cmd(&["exit-node", "suggest"], app, logger).await?;
        Ok(parse_exit_node_suggestion(&out))
    }

    pub async fn down(app: Option<&AppHandle>, logger: &DebugLogger) -> Result<String, String> {
        Self::run_cmd(&["down"], app, logger).await
    }

    pub async fn logout(app: Option<&AppHandle>, logger: &DebugLogger) -> Result<String, String> {
        Self::run_cmd(&["logout"], app, logger).await
    }

    pub async fn lock_status(app: Option<&AppHandle>, logger: &DebugLogger) -> Result<String, String> {
        Self::run_cmd(&["lock", "status", "--json"], app, logger).await
    }

    pub async fn serve_status(app: Option<&AppHandle>, logger: &DebugLogger) -> Result<String, String> {
        Self::run_cmd(&["serve", "status", "--json"], app, logger).await
    }

    pub async fn funnel_status(app: Option<&AppHandle>, logger: &DebugLogger) -> Result<String, String> {
        Self::run_cmd(&["funnel", "status", "--json"], app, logger).await
    }

    pub async fn send_file(target: &str, file_path: &str, app: Option<&AppHandle>, logger: &DebugLogger) -> Result<String, String> {
        validate_target(target, "file target")?;
        if file_path.is_empty() || file_path.starts_with('-') {
            return Err("Invalid file path".to_string());
        }
        Self::run_cmd(&["file", "cp", file_path, &format!("{}:", target)], app, logger).await.map_err(|e| send_error(target, &e))
    }

    pub async fn ping_peer(target: &str, app: Option<&AppHandle>, logger: &DebugLogger) -> Result<PingResult, String> {
        validate_target(target, "ping target")?;
        let raw = Self::run_cmd(&["ping", "--c=3", "--until-direct=false", "--timeout=5s", target], app, logger).await?;
        Ok(parse_ping(&raw))
    }

    /// `tailscale whois --json` for a tailnet IP, `ip:port` or name: which device and user it belongs to.
    pub async fn whois(target: &str, app: Option<&AppHandle>, logger: &DebugLogger) -> Result<String, String> {
        validate_target(target, "whois target")?;
        Self::run_cmd(&["whois", "--json", target], app, logger).await
    }

    /// Sets (or, with an empty string, clears) the exit node via `tailscale set`.
    pub async fn set_exit_node(node: &str, app: Option<&AppHandle>, logger: &DebugLogger) -> Result<String, String> {
        if node.is_empty() {
            return Self::run_cmd(&["set", "--exit-node="], app, logger).await;
        }
        validate_target(node, "exit node")?;
        Self::run_cmd(&["set", &format!("--exit-node={}", node)], app, logger).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_send_says_what_happened() {
        // Both recorded from client 1.106.6.
        let offline = "\u{1b}[K# warning: laptop is reportedly offline; trying anyway\n502 Bad Gateway:";
        assert!(send_error("laptop", offline).starts_with("The device is offline"));
        assert_eq!(send_error("nsa", "error looking up IP of \"nsa\": lookup nsa on 127.0.0.53:53: server misbehaving"), "No device called 'nsa' was found.");
        assert!(send_error("nas", "502 Bad Gateway: dial tcp").contains("could not be reached"));
        assert_eq!(send_error("nas", "a.txt 10%\r\u{1b}[Ka.txt 20%\n\u{1b}[K403 Forbidden: file access denied\n"), "403 Forbidden: file access denied");
        assert_eq!(send_error("nas", "\u{1b}[K"), "The file was not sent to 'nas'.");
    }

    #[test]
    fn a_large_file_gets_longer_than_other_commands() {
        assert_eq!(time_limit(&["file", "cp", "a", "nas:"]), CLI_TIMEOUT_FILES);
        assert_eq!(time_limit(&["file", "get", "--conflict=rename", "x"]), CLI_TIMEOUT_FILES);
        assert_eq!(time_limit(&["cert", "x"]), CLI_TIMEOUT_CERT);
        assert_eq!(time_limit(&["status"]), CLI_TIMEOUT);
    }

    #[test]
    fn only_a_refusal_raises_a_password_prompt() {
        let stopped = "failed to connect to local tailscaled; it doesn't appear to be running (sudo systemctl start tailscaled ?)";
        let denied = "Access denied: prefs write access denied\n\nUse 'sudo tailscale set --ssh=true'.";
        assert!(!should_elevate(&["up"], stopped), "no password starts the service");
        assert!(should_elevate(&["set", "--ssh=true"], denied));
        assert!(!should_elevate(&["status", "--json"], denied));
    }

    #[test]
    fn moving_files_never_runs_as_administrator() {
        for args in [&["file", "get", "--conflict=rename", "/home/a/Downloads"][..], &["file", "cp", "/home/a/x", "nas:"]] {
            assert!(never_elevates(args) && !should_elevate(args, "Access denied: file access denied"), "{args:?}");
        }
        assert!(send_error("nas", "Access denied: file access denied").contains("does not let your user"));
        assert_eq!(file_permission_error("no such directory"), None);
    }

    #[test]
    fn background_reads_are_not_logged_but_actions_are() {
        assert!(is_background_read(&["status", "--json"]) && is_background_read(&["switch", "--list", "--json"]));
        assert!(is_background_read(&["debug", "localapi", "GET", "/localapi/v0/files/"]));
        assert!(!is_background_read(&["switch", "5708"]) && !is_background_read(&["debug", "prefs"]));
    }

    #[test]
    fn elevation_reports_the_real_result() {
        let ps = elevated_powershell(r"C:\Program Files\Tailscale\tailscale.exe", "set --ssh=true");
        assert!(ps.contains("-PassThru") && ps.ends_with("exit $p.ExitCode"), "{ps}");
        assert!(ps.starts_with("$ErrorActionPreference='Stop'"), "a refused prompt must not fall through to `exit $null`, which is 0");
        assert!(elevation_failure(Some(126), "").contains("dismissed"));
        assert!(elevation_failure(Some(1), "execution error: User canceled. (-128)").contains("dismissed"));
        assert!(elevation_failure(Some(1), "The operation was canceled by the user.").contains("dismissed"));
        assert_eq!(elevation_failure(Some(1), " bad flag \n"), "bad flag");
        assert!(elevation_failure(Some(3), "").contains("exit code 3"), "never an empty message");
    }

    #[test]
    fn children_get_the_environment_their_os_needs() {
        let cmd = new_command("tailscale");
        let be_cli = cmd.as_std().get_envs().any(|(k, v)| k == "TAILSCALE_BE_CLI" && v.is_some());
        assert_eq!(be_cli, cfg!(target_os = "macos"));
    }

    #[test]
    fn target_validation_blocks_flags_and_shell_metacharacters() {
        assert!(validate_target("100.64.0.1", "t").is_ok());
        assert!(validate_target("my-laptop.tail1234.ts.net", "t").is_ok());
        assert!(validate_target("fd7a:115c:a1e0::1", "t").is_ok());
        assert!(validate_target("--exit-node=evil", "t").is_err());
        assert!(validate_target("-h", "t").is_err());
        assert!(validate_target("a; rm -rf /", "t").is_err());
        assert!(validate_target("a\" & calc", "t").is_err());
        assert!(validate_target("", "t").is_err());
    }

    #[test]
    fn elevation_args_reject_quoting_characters() {
        assert!(is_elevation_safe("--operator=alice"));
        assert!(is_elevation_safe("--advertise-routes=10.0.0.0/24,192.168.0.0/16"));
        assert!(!is_elevation_safe("it's"));
        assert!(!is_elevation_safe("a\"b"));
        assert!(!is_elevation_safe("a b"));
        assert!(!is_elevation_safe("$(id)"));
        assert!(!is_elevation_safe("a\\b"));
    }

    #[test]
    fn auth_keys_are_redacted_in_logs() {
        let line = redact_args(&["up", "--auth-key=tskey-secret", "--ssh=true"]);
        assert!(!line.contains("tskey-secret"));
        assert!(line.contains("--auth-key=********"));
    }

    #[test]
    fn read_only_commands_never_elevate() {
        assert!(is_read_only(&["status", "--json"]));
        assert!(is_read_only(&["switch", "--list", "--json"]));
        assert!(is_read_only(&["debug", "prefs"]));
        assert!(is_read_only(&["serve", "status", "--json"]));
        assert!(!is_read_only(&["switch", "5708"]));
        assert!(!is_read_only(&["switch", "remove", "5708"]));
        assert!(!is_read_only(&["set", "--ssh=true"]));
        assert!(!is_read_only(&["serve", "reset"]));
        assert!(never_elevates(&["serve", "--yes", "--bg", "--https=443", "http://127.0.0.1:3000"]));
        assert!(never_elevates(&["funnel", "--yes", "--bg", "--https=443", "http://127.0.0.1:3000"]));
        assert!(!never_elevates(&["set", "--ssh=true"]));
        assert!(!is_read_only(&["up"]));
        assert!(!is_read_only(&[]));
    }

    #[test]
    fn dns_status_and_query_never_elevate_but_nothing_else_under_dns_is_read_only() {
        assert!(is_read_only(&["dns", "status", "--json"]));
        assert!(is_read_only(&["dns", "status"]));
        assert!(is_read_only(&["dns", "query", "--json", "example.com", "AAAA"]));
        assert!(!is_read_only(&["dns"]));
        assert!(!is_read_only(&["dns", "set"]));
    }

    #[test]
    fn login_server_is_one_argument_and_absent_by_default() {
        assert_eq!(login_args("login", None), vec!["login"]);
        assert_eq!(login_args("login", Some("https://hs.example.com:8443")), vec!["login", "--login-server=https://hs.example.com:8443"]);
        assert_eq!(login_args("up", None), vec!["up"]);
    }

    #[tokio::test]
    async fn add_account_refuses_bad_servers_before_starting_anything() {
        let logger = DebugLogger::new(10);
        for bad in ["http://hs.example.com", "https://user:pw@hs.example.com", "hs.example.com", "-x", "https://hs.example.com/a b"] {
            let err = TailscaleCli::add_account(Some(bad), None, &logger).await.unwrap_err();
            assert!(!err.is_empty(), "{bad}");
        }
        assert!(logger.get_logs().is_empty(), "no command was executed or logged");
    }

    /// Stand-in for the client: records its arguments, prints a sign-in link on stderr, then waits.
    #[cfg(unix)]
    fn write_login_shim(dir: &std::path::Path, link_line: &str) -> (String, std::path::PathBuf) {
        let args_file = dir.join("args.txt");
        let script = dir.join("shim.sh");
        let body = format!(
            "for a in \"$@\"; do printf '%s\\n' \"$a\"; done > '{}'\n{}\nsleep 20\n",
            args_file.display(),
            link_line
        );
        std::fs::write(&script, body).unwrap();
        (script.display().to_string(), args_file)
    }

    #[cfg(unix)]
    fn temp_dir(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("tailscale-manager-test-{}-{}", std::process::id(), name));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn custom_server_login_passes_the_flag_and_returns_the_servers_link() {
        let dir = temp_dir("login-ok");
        let (script, args_file) = write_login_shim(&dir, "echo 'To authenticate, visit:' >&2; echo '  https://hs.example.com/register/mkey_test' >&2");
        let server = "https://hs.example.com";
        let args = [vec![script], login_args("login", Some(server))].concat();
        let (url, child) = TailscaleCli::begin_login_with("/bin/sh", "login", &args, Some(server), false, None, &DebugLogger::new(20)).await.unwrap();
        assert_eq!(url, "https://hs.example.com/register/mkey_test");
        assert!(child.is_some());
        drop(child);
        let seen = std::fs::read_to_string(&args_file).unwrap();
        assert_eq!(seen, "login\n--login-server=https://hs.example.com\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn custom_server_that_prints_no_link_never_falls_back_to_tailscales_page() {
        let dir = temp_dir("login-nolink");
        let (script, _) = write_login_shim(&dir, "echo 'connecting...' >&2; exec 2>&-");
        let args = [vec![script], login_args("login", Some("https://hs.example.com"))].concat();
        let err = TailscaleCli::begin_login_with("/bin/sh", "login", &args, Some("https://hs.example.com"), false, None, &DebugLogger::new(20))
            .await
            .unwrap_err();
        assert!(err.contains("hs.example.com") && !err.contains("login.tailscale.com"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_slow_sign_in_link_is_waited_for() {
        let dir = temp_dir("login-slow");
        let (script, _) = write_login_shim(&dir, "sleep 4; echo 'https://login.tailscale.com/a/abc123' >&2");
        let args = [vec![script], login_args("up", None)].concat();
        let (url, _child) = TailscaleCli::begin_login_with("/bin/sh", "up", &args, None, false, None, &DebugLogger::new(20)).await.unwrap();
        assert_eq!(url, "https://login.tailscale.com/a/abc123");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn no_link_is_an_error_and_a_refusal_is_repeated() {
        let dir = temp_dir("login-none");
        let run = |line: &'static str| {
            let (script, _) = write_login_shim(&dir, line);
            let args = [vec![script], login_args("up", None)].concat();
            async move { TailscaleCli::begin_login_with("/bin/sh", "up", &args, None, false, None, &DebugLogger::new(20)).await }
        };
        assert!(run("exec 2>&-").await.unwrap_err().contains("did not give a sign-in link"));
        assert_eq!(run("echo 'Access denied: no' >&2; exit 1").await.unwrap_err(), "Access denied: no");
        assert!(run("exit 0").await.is_ok(), "already signed in");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn loopback_dev_server_may_use_plain_http() {
        let dir = temp_dir("login-http");
        let (script, _) = write_login_shim(&dir, "echo 'visit http://127.0.0.1:8080/register/abc' >&2");
        let server = "http://127.0.0.1:8080";
        let args = [vec![script], login_args("login", Some(server))].concat();
        let (url, _child) = TailscaleCli::begin_login_with("/bin/sh", "login", &args, Some(server), false, None, &DebugLogger::new(20)).await.unwrap();
        assert_eq!(url, "http://127.0.0.1:8080/register/abc");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn exit_node_suggestion_is_parsed() {
        assert_eq!(parse_exit_node_suggestion("Suggested exit node: nas.tail1234.ts.net.\nTo accept ..."), Some("nas.tail1234.ts.net".into()));
        assert_eq!(parse_exit_node_suggestion("No exit node suggestion is available."), None);
        assert_eq!(parse_exit_node_suggestion(""), None);
    }

    #[test]
    fn ping_output_is_parsed() {
        let direct = parse_ping("pong from t630 (100.1.2.3) via 192.168.1.5:41641 in 3ms\n");
        assert_eq!(direct.path.as_deref(), Some("direct"));
        assert_eq!(direct.latency_ms, Some(3.0));
        let relay = parse_ping("pong from a (100.1.2.3) via DERP(den) in 41ms\npong from a (100.1.2.3) via DERP(den) in 38ms");
        assert_eq!(relay.path.as_deref(), Some("relay"));
        assert_eq!(relay.latency_ms, Some(38.0));
        assert!(parse_ping("timeout").latency_ms.is_none());
    }
}

/// Live tests against the real Tailscale CLI on this machine. Run with:
///   cargo test -- --ignored --nocapture
#[cfg(test)]
mod live_tests {
    use super::*;

    #[tokio::test]
    #[ignore = "needs a running Tailscale daemon"]
    async fn live_status_prefs_derp_and_ping_parse() {
        let logger = DebugLogger::new(50);
        let st = TailscaleCli::get_status(None, &logger).await.expect("status");
        assert!(!st.backend_state.is_empty());
        let peers = st.peer.clone().unwrap_or_default();
        println!("state={} peers={}", st.backend_state, peers.len());
        let with_traffic = peers.values().filter(|p| p.rx_bytes.unwrap_or(0) > 0).count();
        println!("peers with rx traffic parsed: {}", with_traffic);

        let prefs = TailscaleCli::get_prefs(None, &logger).await.expect("prefs");
        println!("corp_dns={:?} run_ssh={:?} operator={:?}", prefs.corp_dns, prefs.run_ssh, prefs.operator_user);

        let profiles = TailscaleCli::list_profiles(None, &logger).await.expect("profiles");
        println!("accounts on this device: {} (active: {})", profiles.len(), profiles.iter().filter(|p| p.selected).count());
        assert!(!profiles.is_empty(), "at least the current account is listed");
        assert_eq!(profiles.iter().filter(|p| p.selected).count(), 1, "exactly one active account");

        let derp = TailscaleCli::get_derp_regions(None, &logger).await.expect("derp");
        assert!(derp.len() > 5);
        println!("derp regions: {} (first: {} {})", derp.len(), derp[0].code, derp[0].name);

        if let Some(p) = peers.values().find(|p| p.online == Some(true))
            && let Some(ip) = p.tailscale_ips.as_ref().and_then(|v| v.first())
        {
            let r = TailscaleCli::ping_peer(ip, None, &logger).await.expect("ping");
            println!("ping {} -> {:?} ms via {:?} ({:?})", p.host_name, r.latency_ms, r.via, r.path);
            assert!(r.latency_ms.is_some());
        }
    }
}
