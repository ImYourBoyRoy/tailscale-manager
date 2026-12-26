//! The app's own command line: a few read-only commands for terminals and scripts, next to the window and the
//! MCP server. They answer what the official `tailscale` command does not put in one place (paths, key expiry,
//! warnings, the setup check). Nothing here changes Tailscale. Parsing and wording are pure and unit-tested.

use crate::debug_logger::DebugLogger;
use crate::diagnostics::{self, CheckState, Diagnostics};
use crate::metrics::Metrics;
use crate::insights::{self, PathKind, StatusBundle};
use crate::tailscale::{PingResult, TailscaleCli};
use serde::Serialize;
use serde_json::{Value, json};
use std::io::Write;

pub const HELP: &str = "\
Tailscale Manager: see and manage your Tailscale network.

Usage: tailscale-manager [command] [options]

Without a command the app window opens.

Commands:
  status            This device, its tailnet and any warnings
  devices           Every device: address, connection path, key expiry
  ping <device>     Latency, and whether the path is direct or relayed
  accounts          Accounts signed in on this device
  traffic           How much went directly or through a relay
  doctor            Check the Tailscale setup and say how to fix problems
  mcp               Run the MCP server on stdin/stdout (same as --mcp-stdio)
  help              Show this text

Options:
  --json            Machine-readable output (every command except mcp and help)
  --online          Only devices that are online (devices)
  --minimized       Start in the tray, if 'Start in the tray' is on
  -h, --help        Show this text
  -V, --version     Show the version

Exit codes: 0 fine, 1 failed or something needs attention, 2 wrong usage.
";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Open the window.
    App,
    McpStdio,
    Help,
    Version,
    Status { json: bool },
    Devices { json: bool, online: bool },
    Ping { target: String, json: bool },
    Accounts { json: bool },
    Traffic { json: bool },
    Doctor { json: bool },
}

/// Reads the arguments (without the program name).
pub fn parse(args: &[String]) -> Result<Command, String> {
    // macOS may add a process number when Finder starts an app.
    let args: Vec<&str> = args.iter().map(String::as_str).filter(|a| !a.starts_with("-psn_")).collect();
    let has = |names: &[&str]| args.iter().any(|a| names.contains(a));
    if has(&["-h", "--help"]) {
        return Ok(Command::Help);
    }
    if has(&["-V", "--version"]) {
        return Ok(Command::Version);
    }
    if has(&["--mcp-stdio"]) {
        return Ok(Command::McpStdio);
    }
    let (json, online) = (has(&["--json"]), has(&["--online"]));
    if let Some(bad) = args.iter().find(|a| a.starts_with('-') && !["--json", "--online", "--minimized"].contains(a)) {
        return Err(format!("Unknown option '{bad}'."));
    }
    let words: Vec<&str> = args.iter().copied().filter(|a| !a.starts_with('-')).collect();
    let Some((&name, rest)) = words.split_first() else {
        return if json || online { Err("--json and --online need a command.".to_string()) } else { Ok(Command::App) };
    };
    let command = match (name, rest) {
        ("ping", [target]) => Command::Ping { target: target.to_string(), json },
        ("ping", _) => return Err("Name one device: tailscale-manager ping <device>".to_string()),
        (_, [extra, ..]) => return Err(format!("Unexpected argument '{extra}'.")),
        ("status", _) => Command::Status { json },
        ("devices", _) => Command::Devices { json, online },
        ("accounts", _) => Command::Accounts { json },
        ("traffic", _) => Command::Traffic { json },
        ("doctor", _) => Command::Doctor { json },
        ("mcp", _) => Command::McpStdio,
        ("help", _) => Command::Help,
        _ => return Err(format!("Unknown command '{name}'.")),
    };
    if online && !matches!(command, Command::Devices { .. }) {
        return Err("--online only works with 'devices'.".to_string());
    }
    if json && matches!(command, Command::McpStdio | Command::Help) {
        return Err(format!("--json does not work with '{name}'."));
    }
    Ok(command)
}

/// Text that came from another device, made safe to print: a device name must not steer the terminal.
fn clean(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).collect()
}

/// Left-aligned columns, two spaces apart, without trailing spaces.
fn table(rows: &[Vec<String>]) -> String {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    let widths: Vec<usize> = (0..columns).map(|c| rows.iter().filter_map(|r| r.get(c)).map(|s| s.chars().count()).max().unwrap_or(0)).collect();
    let mut out = String::new();
    for row in rows {
        let line: String = row.iter().zip(&widths).map(|(cell, w)| format!("{cell:<w$}  ")).collect();
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}

fn row(cells: &[&str]) -> Vec<String> {
    cells.iter().map(|s| s.to_string()).collect()
}

fn path_word(p: PathKind) -> &'static str {
    match p {
        PathKind::Direct => "direct",
        PathKind::Relay => "relayed",
        PathKind::Idle => "idle",
        PathKind::Offline => "offline",
    }
}

#[derive(Debug, Serialize)]
struct Device {
    name: String,
    dns_name: String,
    address: Option<String>,
    os: String,
    online: bool,
    path: PathKind,
    exit_node: bool,
    subnet_router: bool,
    tags: Vec<String>,
    key_expires_in_days: Option<i64>,
    last_seen: Option<String>,
}

/// The other devices, online first, then by name.
fn devices(b: &StatusBundle, only_online: bool) -> Vec<Device> {
    let mut list: Vec<Device> = b
        .status
        .peer
        .iter()
        .flat_map(|m| m.values())
        .filter(|p| !only_online || p.online == Some(true))
        .map(|p| {
            let facts = b.insights.peers.get(&p.id);
            Device {
                name: p.host_name.clone(),
                dns_name: p.dns_name.trim_end_matches('.').to_string(),
                address: p.tailscale_ips.as_ref().and_then(|v| v.first()).cloned(),
                os: p.os.clone(),
                online: p.online == Some(true),
                path: insights::peer_path(p),
                exit_node: p.exit_node_option == Some(true),
                subnet_router: insights::is_subnet_router(p),
                tags: p.tags.clone().unwrap_or_default(),
                key_expires_in_days: facts.and_then(|f| f.key_days),
                last_seen: p.last_seen.clone().filter(|_| p.online != Some(true)),
            }
        })
        .collect();
    list.sort_by_key(|d| (!d.online, d.name.to_lowercase()));
    list
}

fn devices_text(list: &[Device]) -> String {
    if list.is_empty() {
        return "No devices.\n".to_string();
    }
    let mut rows = vec![row(&["DEVICE", "ADDRESS", "OS", "CONNECTION", "KEY EXPIRES", "ROLE"])];
    for d in list {
        let expires = match d.key_expires_in_days {
            Some(n) if n < 0 => "expired".to_string(),
            Some(0) => "today".to_string(),
            Some(n) => format!("{n} d"),
            None => "-".to_string(),
        };
        let role = [(d.exit_node, "exit node"), (d.subnet_router, "subnet router")].iter().filter(|(on, _)| *on).map(|(_, t)| *t).collect::<Vec<_>>().join(", ");
        rows.push(vec![clean(&d.name), clean(d.address.as_deref().unwrap_or("-")), clean(&d.os), path_word(d.path).to_string(), expires, role]);
    }
    table(&rows)
}

fn status_json(b: &StatusBundle) -> Value {
    let me = b.status.self_node.as_ref();
    let i = &b.insights;
    let exit = b.status.peer.iter().flat_map(|m| m.values()).find(|p| p.exit_node == Some(true));
    json!({
        "connected": b.status.backend_state == "Running",
        "state": b.status.backend_state,
        "device": me.map(|m| m.host_name.clone()),
        "addresses": b.status.tailscale_ips.clone().unwrap_or_default(),
        "tailnet": b.status.current_tailnet.as_ref().map(|t| t.name.clone()),
        "client_version": b.status.version,
        "exit_node": exit.map(|p| p.host_name.clone()),
        "key_expires_in_days": i.self_key_days,
        "devices": { "total": i.total, "online": i.online, "direct": i.direct, "relayed": i.relayed },
        "warnings": i.warnings.iter().map(|w| json!({ "severity": w.severity, "subject": w.subject, "message": w.message })).collect::<Vec<_>>(),
    })
}

fn status_text(b: &StatusBundle) -> String {
    let v = status_json(b);
    let text = |key: &str| v[key].as_str().map(clean).unwrap_or_else(|| "-".to_string());
    let state = match v["state"].as_str().unwrap_or("") {
        "Running" => "Connected".to_string(),
        "Stopped" => "Switched off".to_string(),
        "NeedsLogin" => "Signed out".to_string(),
        "NeedsMachineAuth" => "Waiting for approval".to_string(),
        other => clean(other),
    };
    let addresses = b.status.tailscale_ips.clone().unwrap_or_default().join(", ");
    let i = &b.insights;
    let mut out = table(&[
        row(&["State", &state]),
        row(&["Device", &text("device")]),
        row(&["Tailnet", &text("tailnet")]),
        row(&["Addresses", if addresses.is_empty() { "-" } else { &addresses }]),
        row(&["Exit node", &v["exit_node"].as_str().map(clean).unwrap_or_else(|| "none".to_string())]),
        row(&["Other devices", &format!("{} of {} online ({} direct, {} relayed)", i.online, i.total, i.direct, i.relayed)]),
        row(&["Client", &text("client_version")]),
    ]);
    if !i.warnings.is_empty() {
        out.push_str("\nWarnings\n");
        for w in &i.warnings {
            let subject = if w.subject.is_empty() { String::new() } else { format!("{}: ", clean(&w.subject)) };
            out.push_str(&format!("  {subject}{}\n", clean(&w.message)));
        }
    }
    out
}

fn ping_text(target: &str, p: &PingResult) -> String {
    match (p.latency_ms, p.path.as_deref()) {
        (Some(ms), path) => format!("{target}: {ms} ms, {}{}\n", if path == Some("relay") { "relayed" } else { "direct" }, p.via.as_deref().map(|v| format!(" via {}", clean(v))).unwrap_or_default()),
        _ => format!("{target}: no reply\n"),
    }
}

fn bytes(n: u64) -> String {
    let (mut v, mut unit) = (n as f64, 0);
    while v >= 1024.0 && unit < 4 {
        v /= 1024.0;
        unit += 1;
    }
    if unit == 0 { format!("{n} B") } else { format!("{v:.1} {}", ["B", "KB", "MB", "GB", "TB"][unit]) }
}

fn traffic_text(m: &Metrics) -> String {
    if m.paths.is_empty() {
        return "No traffic since the Tailscale service started.\n".to_string();
    }
    let mut rows = vec![row(&["PATH", "RECEIVED", "SENT", "SHARE"])];
    rows.extend(m.paths.iter().map(|p| vec![clean(&p.label), bytes(p.rx_bytes), bytes(p.tx_bytes), format!("{} %", p.percent)]));
    let mut out = table(&rows);
    for d in m.dropped.iter().filter(|d| !d.harmless) {
        out.push_str(&format!("\n{} packets dropped ({}, {})", d.packets, if d.direction == "in" { "incoming" } else { "outgoing" }, clean(&d.reason)));
    }
    out.push_str(if out.ends_with('\n') { "" } else { "\n" });
    out + "\nCounted since the Tailscale service started.\n"
}

/// Tailscale words an unknown name as a failed DNS lookup; say what it means.
fn ping_error(target: &str, e: String) -> String {
    if e.contains("error looking up IP") || e.contains("no such host") { format!("No device called '{target}' was found. 'tailscale-manager devices' lists them.") } else { e }
}

fn doctor_text(d: &Diagnostics) -> String {
    let mut out = String::new();
    for c in &d.checks {
        let mark = match c.state {
            CheckState::Ok => "ok  ",
            CheckState::Info => "note",
            CheckState::Warn => "warn",
            CheckState::Fail => "FAIL",
        };
        out.push_str(&format!("[{mark}] {}: {}\n", c.title, clean(&c.detail)));
        if let Some(fix) = &c.fix {
            out.push_str(&format!("       {}\n", clean(fix)));
        }
        if let Some(link) = &c.link {
            out.push_str(&format!("       {link}\n"));
        }
    }
    out
}

/// A command's output and exit code.
type Done = Result<(String, i32), String>;

fn json_text<T: Serialize>(v: &T) -> String {
    serde_json::to_string_pretty(v).unwrap_or_default() + "\n"
}

async fn read_bundle(logger: &DebugLogger) -> Result<StatusBundle, String> {
    let status = TailscaleCli::get_status(None, logger).await?;
    Ok(insights::bundle(status, chrono::Utc::now().timestamp_millis()))
}

async fn execute(command: Command) -> Done {
    let logger = DebugLogger::new(50);
    match command {
        Command::Help => Ok((HELP.to_string(), 0)),
        Command::Version => Ok((format!("tailscale-manager {}\n", env!("CARGO_PKG_VERSION")), 0)),
        Command::Status { json } => {
            let b = read_bundle(&logger).await?;
            let code = i32::from(b.status.backend_state != "Running");
            Ok((if json { json_text(&status_json(&b)) } else { status_text(&b) }, code))
        }
        Command::Devices { json, online } => {
            let list = devices(&read_bundle(&logger).await?, online);
            Ok((if json { json_text(&list) } else { devices_text(&list) }, 0))
        }
        Command::Ping { target, json } => {
            let p = TailscaleCli::ping_peer(&target, None, &logger).await.map_err(|e| ping_error(&target, e))?;
            let code = i32::from(p.latency_ms.is_none());
            Ok((if json { json_text(&p) } else { ping_text(&target, &p) }, code))
        }
        Command::Accounts { json } => {
            let list = TailscaleCli::list_profiles(None, &logger).await?;
            if json {
                return Ok((json_text(&list), 0));
            }
            let mut rows = vec![row(&["", "ACCOUNT", "TAILNET", "ID"])];
            rows.extend(list.iter().map(|p| vec![if p.selected { "*" } else { "" }.to_string(), clean(&p.account), clean(&p.tailnet), clean(&p.id)]));
            Ok((if list.is_empty() { "No accounts are signed in.\n".to_string() } else { table(&rows) }, 0))
        }
        Command::Traffic { json } => {
            let m = crate::metrics::read(None, &logger).await?;
            Ok((if json { json_text(&m) } else { traffic_text(&m) }, 0))
        }
        Command::Doctor { json } => {
            let d = diagnostics::run_headless(&logger).await;
            let code = i32::from(matches!(d.overall, CheckState::Warn | CheckState::Fail));
            Ok((if json { json_text(&d) } else { doctor_text(&d) }, code))
        }
        Command::App | Command::McpStdio => unreachable!("handled by run"),
    }
}

/// A Windows release build has no console of its own: borrow the one it was started from, unless the output
/// already goes to a pipe or file.
#[cfg(windows)]
fn attach_console() {
    use std::os::windows::io::AsRawHandle;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn AttachConsole(process: u32) -> i32;
    }
    const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
    if std::io::stdout().as_raw_handle().is_null() {
        // SAFETY: takes a plain number and touches no memory of ours; failing (no parent console) is harmless.
        unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
    }
}

#[cfg(not(windows))]
fn attach_console() {}

/// Handles the command line. `None` means: open the window.
pub fn run(args: &[String]) -> Option<i32> {
    let command = match parse(args) {
        Ok(Command::App) => return None,
        Ok(Command::McpStdio) => {
            return Some(match crate::run_mcp_stdio() {
                Ok(()) => 0,
                Err(e) => {
                    let _ = writeln!(std::io::stderr(), "MCP stdio server stopped: {e}");
                    1
                }
            });
        }
        Ok(c) => c,
        Err(why) => {
            attach_console();
            let _ = writeln!(std::io::stderr(), "{why}\nRun 'tailscale-manager --help' for the commands.");
            return Some(2);
        }
    };
    attach_console();
    let result = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
        Ok(rt) => rt.block_on(execute(command)),
        Err(e) => Err(e.to_string()),
    };
    Some(match result {
        // Written by hand, not with println!: a closed pipe (`| head`) must not be a crash.
        Ok((text, code)) => {
            let _ = std::io::stdout().write_all(text.as_bytes());
            code
        }
        Err(e) => {
            let _ = writeln!(std::io::stderr(), "{}", e.trim());
            1
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::insights::tests::{NOW, status};

    fn p(line: &str) -> Result<Command, String> {
        parse(&line.split_whitespace().map(str::to_string).collect::<Vec<_>>())
    }

    #[test]
    fn starting_the_app_the_usual_ways_still_opens_the_window() {
        assert_eq!(p(""), Ok(Command::App));
        assert_eq!(p("--minimized"), Ok(Command::App));
        assert_eq!(p("-psn_0_12345"), Ok(Command::App));
        assert_eq!(p("--mcp-stdio"), Ok(Command::McpStdio));
        assert_eq!(p("mcp"), Ok(Command::McpStdio));
    }

    #[test]
    fn commands_and_options_are_understood_in_any_order() {
        assert_eq!(p("status --json"), Ok(Command::Status { json: true }));
        assert_eq!(p("--json status"), Ok(Command::Status { json: true }));
        assert_eq!(p("devices --online"), Ok(Command::Devices { json: false, online: true }));
        assert_eq!(p("ping nas"), Ok(Command::Ping { target: "nas".into(), json: false }));
        assert_eq!(p("status --help"), Ok(Command::Help));
        assert_eq!(p("-V"), Ok(Command::Version));
    }

    #[test]
    fn mistakes_are_refused_instead_of_opening_a_window() {
        for bad in ["statsu", "status --jsn", "ping", "ping a b", "status extra", "--json", "status --online", "mcp --json"] {
            assert!(p(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn help_names_every_command() {
        for c in ["status", "devices", "ping", "accounts", "traffic", "doctor", "mcp", "help"] {
            assert!(HELP.contains(&format!("\n  {c}")), "{c}");
            assert!(p(&format!("{c}{}", if c == "ping" { " x" } else { "" })).is_ok(), "{c}");
        }
    }

    #[test]
    fn devices_are_listed_online_first_and_can_be_filtered() {
        let b = insights::bundle(status("Running", None, true), NOW);
        let all = devices(&b, false);
        assert_eq!(all.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["direct-box", "idle-box", "relay-box", "gone-box"]);
        assert_eq!(devices(&b, true).len(), 3);
        let text = devices_text(&all);
        assert!(text.starts_with("DEVICE"), "{text}");
        assert!(text.contains("relayed") && text.contains("today") && text.contains("expired") && text.contains("exit node"), "{text}");
        assert!(text.lines().all(|l| l == l.trim_end()));
        assert_eq!(devices_text(&[]), "No devices.\n");
    }

    #[test]
    fn status_says_what_matters_and_the_json_has_stable_names() {
        let b = insights::bundle(status("Running", Some("a"), true), NOW);
        let v = status_json(&b);
        assert_eq!((v["connected"].as_bool(), v["exit_node"].as_str(), v["devices"]["online"].as_u64()), (Some(true), Some("direct-box"), Some(3)));
        let text = status_text(&b);
        assert!(text.contains("Connected") && text.contains("3 of 4 online (1 direct, 1 relayed)") && text.contains("Warnings"), "{text}");
        assert!(status_text(&insights::bundle(status("NeedsLogin", None, true), NOW)).contains("Signed out"));
    }

    #[test]
    fn a_device_name_cannot_steer_the_terminal() {
        assert_eq!(clean("evil\u{1b}[2Jbox\r\n"), "evil[2Jbox");
    }

    #[test]
    fn traffic_reads_as_a_table_and_only_real_drops_are_named() {
        let t = traffic_text(&crate::metrics::parse(crate::metrics::tests::SAMPLE));
        assert!(t.contains("Direct (IPv4)") && t.contains("99.9 %") && t.contains("105 packets dropped (outgoing, error)"), "{t}");
        assert!(!t.contains("multicast"), "{t}");
        assert!(traffic_text(&Metrics::default()).starts_with("No traffic"));
        assert_eq!((bytes(12), bytes(4_476_700)), ("12 B".to_string(), "4.3 MB".to_string()));
    }

    #[test]
    fn an_unknown_device_is_named_plainly() {
        assert!(ping_error("nsa", "error looking up IP of \"nsa\": lookup nsa: server misbehaving".into()).starts_with("No device called 'nsa'"));
        assert_eq!(ping_error("nas", "x".into()), "x");
    }

    #[test]
    fn ping_is_one_plain_line() {
        let r = crate::tailscale::parse_ping("pong from nas (100.64.0.2) via DERP(nyc) in 12ms");
        assert_eq!(ping_text("nas", &r), "nas: 12 ms, relayed via DERP(nyc)\n");
        assert_eq!(ping_text("nas", &crate::tailscale::parse_ping("timed out")), "nas: no reply\n");
    }
}
