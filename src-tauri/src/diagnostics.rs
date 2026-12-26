// ./src-tauri/src/diagnostics.rs
/*
 * Setup check: is the Tailscale CLI installed and recent enough, is the daemon reachable, may this
 * user control it, is the device signed in, is the MCP port free? Produces plain, actionable results
 * instead of raw CLI errors. Classification and assembly are pure and unit-tested; only `run` shells out.
 */

use crate::control_server::admin_console;
use crate::debug_logger::DebugLogger;
use crate::mcp_server::ListenStatus;
use crate::tailscale::{TailscaleCli, new_command};
use serde::Serialize;
use std::time::Duration;
use tauri::AppHandle;

/// Features such as `tailscale switch --json` and `exit-node suggest` need a reasonably recent client.
pub const MIN_RECOMMENDED: (u32, u32, u32) = (1, 60, 0);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CheckState {
    Ok,
    Info,
    Warn,
    Fail,
}

#[derive(Debug, Clone, Serialize)]
pub struct Check {
    pub id: String,
    pub title: String,
    pub state: CheckState,
    pub detail: String,
    /// What the user can do about it.
    pub fix: Option<String>,
    /// Where to read more or download (https only).
    pub link: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Diagnostics {
    pub checks: Vec<Check>,
    /// The worst state among the checks.
    pub overall: CheckState,
    pub cli_path: String,
    pub cli_version: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusErrorKind {
    DaemonNotRunning,
    PermissionDenied,
    CliMissing,
    Other,
}

/// Maps a raw `tailscale status` failure onto something we can explain.
pub fn classify_status_error(msg: &str) -> StatusErrorKind {
    let m = msg.to_lowercase();
    if m.contains("failed to spawn") || m.contains("is tailscale installed") || m.contains("no such file") || m.contains("not found") {
        StatusErrorKind::CliMissing
    } else if m.contains("access denied") || m.contains("permission denied") || m.contains("operator") && m.contains("denied") {
        StatusErrorKind::PermissionDenied
    } else if m.contains("failed to connect to local tailscale") || m.contains("is tailscale running") || m.contains("tailscaled is not running") || m.contains("connection refused") || m.contains("the tailscale service") || m.contains("stopped") && m.contains("service") {
        StatusErrorKind::DaemonNotRunning
    } else {
        StatusErrorKind::Other
    }
}

/// Parses the first line of `tailscale version` (e.g. "1.104.7").
pub fn parse_version(first_line: &str) -> Option<(u32, u32, u32)> {
    let token = first_line.split_whitespace().next()?;
    let core = token.split(['-', '+']).next()?;
    let mut it = core.split('.').map(|p| p.parse::<u32>().ok());
    Some((it.next()??, it.next()??, it.next().flatten().unwrap_or(0)))
}

fn os() -> &'static str {
    std::env::consts::OS
}

fn download_link() -> Option<String> {
    Some("https://tailscale.com/download".to_string())
}

fn chk(id: &str, title: &str, state: CheckState, detail: impl Into<String>) -> Check {
    Check { id: id.into(), title: title.into(), state, detail: detail.into(), fix: None, link: None }
}

/// Inputs gathered by `run`, separated so the assembly can be tested without a Tailscale install.
pub struct Probe {
    pub cli_path: String,
    pub version: Result<String, String>,
    /// `Ok(backend_state)` or the raw error text of `tailscale status`.
    pub status: Result<String, String>,
    pub operator: Option<String>,
    /// The control server of the connected account (`ControlURL`), when it could be read.
    pub control_url: Option<String>,
    pub current_user: String,
    pub mcp: ListenStatus,
    /// `Some(reason)` when the OS credential store cannot be used.
    pub keychain_error: Option<String>,
}

pub fn assemble(p: &Probe) -> Diagnostics {
    let mut checks = Vec::new();
    let control = crate::control_server::describe(p.control_url.as_deref());

    // 1. CLI
    let cli_version = p.version.as_ref().ok().cloned();
    match &p.version {
        Ok(v) => checks.push(chk("cli", "Tailscale command-line tool", CheckState::Ok, format!("Found at {} (version {}).", p.cli_path, v))),
        Err(e) => {
            let mut c = chk("cli", "Tailscale command-line tool", CheckState::Fail, format!("Could not run {}: {}", p.cli_path, e));
            c.fix = Some(match os() {
                "macos" => "Install Tailscale from tailscale.com/download. The app must be installed in /Applications so its command-line tool can be found.".to_string(),
                "windows" => "Install Tailscale for Windows; it adds tailscale.exe under C:\\Program Files\\Tailscale.".to_string(),
                _ => "Install Tailscale (curl -fsSL https://tailscale.com/install.sh | sh, or your package manager) and make sure `tailscale` is on your PATH.".to_string(),
            });
            c.link = download_link();
            checks.push(c);
        }
    }

    // 2. Version
    if let Ok(v) = &p.version {
        match parse_version(v) {
            Some(t) if t < MIN_RECOMMENDED => {
                let mut c = chk("version", "Tailscale version", CheckState::Warn, format!("Version {} is older than {}.{}.{}; some features (accounts, exit-node suggestions) may not work.", v, MIN_RECOMMENDED.0, MIN_RECOMMENDED.1, MIN_RECOMMENDED.2));
                c.fix = Some("Update Tailscale (see the Updates page).".to_string());
                checks.push(c);
            }
            Some(_) => checks.push(chk("version", "Tailscale version", CheckState::Ok, "Recent enough for every feature.")),
            None => checks.push(chk("version", "Tailscale version", CheckState::Info, "Could not read the version number.")),
        }
    }

    // 3. Daemon + sign-in
    match &p.status {
        Ok(state) => {
            checks.push(chk("daemon", "Tailscale service", CheckState::Ok, "The background service is running and reachable."));
            let login = match state.as_str() {
                "Running" => chk("login", "Connection", CheckState::Ok, "Signed in and connected."),
                "Stopped" => {
                    let mut c = chk("login", "Connection", CheckState::Info, "Tailscale is signed in but switched off.");
                    c.fix = Some("Use Connect in the top bar.".into());
                    c
                }
                "NeedsLogin" | "NoState" => {
                    let mut c = chk("login", "Connection", CheckState::Warn, "This device is signed out.");
                    c.fix = Some("Open Accounts and sign in.".into());
                    c
                }
                "NeedsMachineAuth" => {
                    let mut c = chk("login", "Connection", CheckState::Warn, "Waiting for an administrator to approve this device.");
                    if control.custom {
                        // login.tailscale.com would be the wrong place: the device registered with another server.
                        c.fix = Some(format!("Approve it with the tools of your control server ({}).", control.host));
                    } else {
                        c.fix = Some("Approve it in the admin console (Machines).".into());
                        c.link = admin_console(&control).map(|a| a.machines);
                    }
                    c
                }
                "Starting" => chk("login", "Connection", CheckState::Info, "Tailscale is starting up."),
                other => chk("login", "Connection", CheckState::Info, format!("State: {}.", other)),
            };
            checks.push(login);
        }
        Err(raw) => {
            let mut c = match classify_status_error(raw) {
                StatusErrorKind::CliMissing => chk("daemon", "Tailscale service", CheckState::Fail, "The command-line tool could not be started."),
                StatusErrorKind::PermissionDenied => {
                    let mut c = chk("daemon", "Tailscale service", CheckState::Fail, "Your user is not allowed to control Tailscale.");
                    c.fix = Some(match os() {
                        "linux" => "Open Accounts and choose Grant under Permissions (one-time administrator approval), or run: sudo tailscale set --operator=$USER".to_string(),
                        _ => "Run this app as the same user that runs Tailscale, or sign in to Tailscale first.".to_string(),
                    });
                    c
                }
                StatusErrorKind::DaemonNotRunning => {
                    let mut c = chk("daemon", "Tailscale service", CheckState::Fail, "The Tailscale background service is not running.");
                    c.fix = Some(match os() {
                        "linux" => "Start it with: sudo systemctl enable --now tailscaled".to_string(),
                        "macos" => "Open the Tailscale app from Applications (or the menu bar) so it can start its service.".to_string(),
                        _ => "Start the Tailscale app or the Tailscale service in Windows Services.".to_string(),
                    });
                    c
                }
                StatusErrorKind::Other => chk("daemon", "Tailscale service", CheckState::Fail, "Tailscale did not answer as expected."),
            };
            c.detail = format!("{} ({})", c.detail, raw.trim().lines().next().unwrap_or(""));
            checks.push(c);
        }
    }

    // 3b. Control server (only worth a line when it is not Tailscale's own service)
    if control.custom && p.status.is_ok() {
        let mut c = chk(
            "control",
            "Control server",
            CheckState::Info,
            format!("This account is managed by {} (a control server other than Tailscale's, such as Headscale).", control.url),
        );
        c.fix = Some("Tailscale's admin console and the live view of other accounts do not apply to it; manage devices, routes and keys with your server's own tools.".into());
        checks.push(c);
    }

    // 4. Operator (Linux only; elsewhere there is no equivalent)
    if os() == "linux" && p.status.is_ok() {
        let ok = p.operator.as_deref() == Some(p.current_user.as_str());
        if ok {
            checks.push(chk("operator", "Control without root", CheckState::Ok, format!("{} is the Tailscale operator.", p.current_user)));
        } else {
            let mut c = chk("operator", "Control without root", CheckState::Info, "Changes will ask for administrator approval each time.");
            c.fix = Some("Open Accounts and choose Grant under Permissions to approve once.".into());
            checks.push(c);
        }
    }

    // 5. MCP server
    if p.mcp.listening {
        checks.push(chk("mcp", "AI agent server", CheckState::Ok, "Listening on 127.0.0.1 (token required)."));
    } else {
        let mut c = chk("mcp", "AI agent server", CheckState::Warn, p.mcp.error.clone().unwrap_or_else(|| "Not started yet.".into()));
        c.fix = Some("Close other copies of the app, or whatever else uses the port, and restart.".into());
        checks.push(c);
    }

    // 6. Credential storage (only needed for the optional live view of other accounts)
    match &p.keychain_error {
        None => checks.push(chk("keychain", "Credential storage", CheckState::Ok, "The system keychain is available for saving API credentials.")),
        Some(why) => {
            let mut c = chk("keychain", "Credential storage", CheckState::Info, format!("The system keychain is not available ({}). Only the live view of other accounts needs it.", why));
            c.fix = Some(match os() {
                "linux" => "Start a Secret Service provider such as GNOME Keyring or KeePassXC.".to_string(),
                _ => "Unlock or repair your system keychain.".to_string(),
            });
            checks.push(c);
        }
    }

    let overall = worst(&checks);

    Diagnostics { checks, overall, cli_path: p.cli_path.clone(), cli_version }
}

/// The worst state among the checks (Ok when there are none).
pub fn worst(checks: &[Check]) -> CheckState {
    checks
        .iter()
        .map(|c| c.state)
        .max_by_key(|s| match s {
            CheckState::Ok => 0,
            CheckState::Info => 1,
            CheckState::Warn => 2,
            CheckState::Fail => 3,
        })
        .unwrap_or(CheckState::Ok)
}

/// The setup check from a process that has no window (`doctor`, an agent's own `--mcp-stdio` server). It leaves out
/// the two checks only the window can answer, instead of reporting them as problems.
pub async fn run_headless(logger: &DebugLogger) -> Diagnostics {
    without(run(None, logger, ListenStatus::default(), None).await, &["mcp", "keychain"])
}

/// The same result without some checks; the overall state follows what remains.
pub fn without(mut d: Diagnostics, ids: &[&str]) -> Diagnostics {
    d.checks.retain(|c| !ids.contains(&c.id.as_str()));
    d.overall = worst(&d.checks);
    d
}

/// A program that hangs must not hang the setup check with it.
const VERSION_TIMEOUT: Duration = Duration::from_secs(15);

async fn output_within(cmd: &mut tokio::process::Command, limit: Duration) -> std::io::Result<std::process::Output> {
    tokio::time::timeout(limit, cmd.kill_on_drop(true).output())
        .await
        .unwrap_or_else(|_| Err(std::io::Error::new(std::io::ErrorKind::TimedOut, format!("no answer within {} seconds", limit.as_secs()))))
}

pub async fn run(app: Option<&AppHandle>, logger: &DebugLogger, mcp: ListenStatus, keychain_error: Option<String>) -> Diagnostics {
    let cli_path = TailscaleCli::get_binary_path();
    let version = match output_within(new_command(&cli_path).arg("version"), VERSION_TIMEOUT).await {
        Ok(out) if out.status.success() => Ok(String::from_utf8_lossy(&out.stdout).lines().next().unwrap_or("").trim().to_string()),
        Ok(out) => Err(String::from_utf8_lossy(&out.stderr).trim().to_string()),
        Err(e) => Err(e.to_string()),
    };
    let status = if version.is_ok() {
        TailscaleCli::get_status(app, logger).await.map(|s| s.backend_state)
    } else {
        Err("Failed to spawn the tailscale CLI".to_string())
    };
    let prefs = if status.is_ok() { TailscaleCli::get_prefs(app, logger).await.ok() } else { None };
    let operator = prefs.as_ref().and_then(|p| p.operator_user.clone());
    let control_url = prefs.and_then(|p| p.control_url);
    let current_user = std::env::var("USER").or_else(|_| std::env::var("USERNAME")).unwrap_or_default();
    assemble(&Probe { cli_path, version, status, operator, control_url, current_user, mcp, keychain_error })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe(version: Result<&str, &str>, status: Result<&str, &str>) -> Probe {
        Probe {
            cli_path: "/usr/bin/tailscale".into(),
            version: version.map(String::from).map_err(String::from),
            status: status.map(String::from).map_err(String::from),
            operator: Some("alex".into()),
            control_url: Some("https://controlplane.tailscale.com".into()),
            current_user: "alex".into(),
            mcp: ListenStatus { listening: true, error: None },
            keychain_error: None,
        }
    }
    fn state_of(d: &Diagnostics, id: &str) -> CheckState {
        d.checks.iter().find(|c| c.id == id).unwrap_or_else(|| panic!("check {id} missing")).state
    }

    #[test]
    fn classifies_real_world_errors() {
        use StatusErrorKind::*;
        assert_eq!(classify_status_error("failed to connect to local Tailscale service; is Tailscale running?"), DaemonNotRunning);
        assert_eq!(classify_status_error("Access denied: status access denied"), PermissionDenied);
        assert_eq!(classify_status_error("Failed to spawn '/usr/bin/tailscale': No such file or directory. Is Tailscale installed?"), CliMissing);
        assert_eq!(classify_status_error("something odd"), Other);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_hanging_client_does_not_hang_the_check() {
        let e = output_within(new_command("sleep").arg("20"), Duration::from_millis(100)).await.unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::TimedOut);
        assert!(output_within(new_command("sh").args(["-c", "echo 1.2.3"]), Duration::from_secs(10)).await.unwrap().status.success());
    }

    #[test]
    fn parses_versions() {
        assert_eq!(parse_version("1.104.7"), Some((1, 104, 7)));
        assert_eq!(parse_version("1.96.2-t0000000-g0000000"), Some((1, 96, 2)));
        assert_eq!(parse_version("1.60"), Some((1, 60, 0)));
        assert_eq!(parse_version("garbage"), None);
    }

    #[test]
    fn a_process_without_a_window_does_not_report_the_agent_server_as_a_problem() {
        let mut p = probe(Ok("1.104.7"), Ok("Running"));
        p.mcp = ListenStatus::default();
        let d = assemble(&p);
        assert_eq!(d.overall, CheckState::Warn);
        let d = without(d, &["mcp", "keychain"]);
        assert!(d.checks.iter().all(|c| c.id != "mcp" && c.id != "keychain"));
        assert_ne!(d.overall, CheckState::Warn);
    }

    #[test]
    fn healthy_system_is_all_ok() {
        let d = assemble(&probe(Ok("1.104.7"), Ok("Running")));
        assert_eq!(d.overall, CheckState::Ok);
        assert_eq!(state_of(&d, "login"), CheckState::Ok);
    }

    #[test]
    fn missing_cli_fails_with_a_fix_and_link() {
        let d = assemble(&probe(Err("No such file or directory"), Err("x")));
        assert_eq!(d.overall, CheckState::Fail);
        let c = d.checks.iter().find(|c| c.id == "cli").unwrap();
        assert!(c.fix.is_some() && c.link.as_deref() == Some("https://tailscale.com/download"));
    }

    #[test]
    fn old_cli_warns_and_signed_out_is_actionable() {
        let d = assemble(&probe(Ok("1.40.1"), Ok("NeedsLogin")));
        assert_eq!(state_of(&d, "version"), CheckState::Warn);
        assert_eq!(state_of(&d, "login"), CheckState::Warn);
        assert_eq!(d.overall, CheckState::Warn);
    }

    #[test]
    fn daemon_down_and_permission_denied() {
        let down = assemble(&probe(Ok("1.104.7"), Err("failed to connect to local Tailscale service")));
        assert_eq!(state_of(&down, "daemon"), CheckState::Fail);
        assert!(down.checks.iter().find(|c| c.id == "daemon").unwrap().fix.is_some());
        let denied = assemble(&probe(Ok("1.104.7"), Err("Access denied: status access denied")));
        assert!(denied.checks.iter().find(|c| c.id == "daemon").unwrap().detail.contains("not allowed"));
    }

    #[test]
    fn custom_control_server_is_named_and_never_links_to_the_tailscale_console() {
        let mut p = probe(Ok("1.104.7"), Ok("NeedsMachineAuth"));
        p.control_url = Some("https://hs.example.com".into());
        let d = assemble(&p);
        let control = d.checks.iter().find(|c| c.id == "control").expect("custom server gets a check");
        assert_eq!(control.state, CheckState::Info);
        assert!(control.detail.contains("https://hs.example.com") && control.fix.as_deref().unwrap().contains("admin console"));
        let login = d.checks.iter().find(|c| c.id == "login").unwrap();
        assert!(login.link.is_none() && login.fix.as_deref().unwrap().contains("hs.example.com"));
        // Tailscale's own service: no extra check, and the admin link stays.
        let d = assemble(&probe(Ok("1.104.7"), Ok("NeedsMachineAuth")));
        assert!(d.checks.iter().all(|c| c.id != "control"));
        assert_eq!(d.checks.iter().find(|c| c.id == "login").unwrap().link.as_deref(), Some("https://login.tailscale.com/admin/machines"));
    }

    #[test]
    fn mcp_port_problem_is_reported() {
        let mut p = probe(Ok("1.104.7"), Ok("Running"));
        p.mcp = ListenStatus { listening: false, error: Some("Port 46382 is unavailable".into()) };
        let d = assemble(&p);
        assert_eq!(state_of(&d, "mcp"), CheckState::Warn);
        assert_eq!(d.overall, CheckState::Warn);
    }
}
