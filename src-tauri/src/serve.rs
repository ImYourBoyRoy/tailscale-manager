// ./src-tauri/src/serve.rs
/*
 * Tailscale Serve and Funnel: reading what this device shares, and the validated operations that
 * change it. The decisions live in pure functions (parsing `tailscale serve status --json`,
 * validating every input, building argument lists, checking for conflicts, translating CLI errors);
 * the async functions at the bottom only run the CLI around them. The web layer and the MCP tools
 * never build a command: they pass a small typed request and Rust decides.
 *
 * Safety rules enforced here:
 *  - Only loopback targets (localhost, 127.0.0.1, [::1]) can be shared. Nothing else is accepted.
 *  - Funnel (public internet) is reachable from the app only, after the caller echoes the exact
 *    public URL. The MCP server calls `Actor::Agent` operations, which cannot enable Funnel, cannot
 *    touch a port that is public, and cannot overwrite an existing entry.
 *  - Every mutation re-reads the live configuration first, and the result is read back afterwards.
 */

use crate::debug_logger::DebugLogger;
use crate::diagnostics::parse_version;
use crate::tailscale::TailscaleCli;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tauri::AppHandle;

/// Serve's current CLI (`--bg`, `--set-path`, `status --json`) arrived in 1.52; this is the version
/// the app already recommends (see the setup check), so one number covers both.
pub const MIN_CLI: (u32, u32, u32) = (1, 60, 0);
/// The only ports Tailscale accepts for Funnel.
pub const FUNNEL_PORTS: [u16; 3] = [443, 8443, 10000];
const MAX_PATH: usize = 128;

// ---------------------------------------------------------------------------
// Model
// ---------------------------------------------------------------------------

/// How an entry is exposed on the tailnet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    #[serde(rename = "https")]
    Https,
    #[serde(rename = "http")]
    Http,
    #[serde(rename = "tcp")]
    Tcp,
    #[serde(rename = "tls-terminated-tcp")]
    TlsTerminatedTcp,
}

impl Mode {
    fn flag(self) -> &'static str {
        match self {
            Mode::Https => "--https",
            Mode::Http => "--http",
            Mode::Tcp => "--tcp",
            Mode::TlsTerminatedTcp => "--tls-terminated-tcp",
        }
    }
    fn id(self) -> &'static str {
        match self {
            Mode::Https => "https",
            Mode::Http => "http",
            Mode::Tcp => "tcp",
            Mode::TlsTerminatedTcp => "tls-terminated-tcp",
        }
    }
    fn is_web(self) -> bool {
        matches!(self, Mode::Https | Mode::Http)
    }
    fn word(self) -> &'static str {
        match self {
            Mode::Https => "HTTPS",
            Mode::Http => "HTTP",
            Mode::Tcp => "TCP",
            Mode::TlsTerminatedTcp => "TLS-terminated TCP",
        }
    }
}

/// What answers behind an entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Handler {
    /// A local service (reverse proxy).
    Proxy,
    /// A file or directory served by Tailscale.
    File,
    /// A fixed text response.
    Text,
    Redirect,
    /// A raw TCP forward.
    Tcp,
}

/// One thing this device shares.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ServeEntry {
    /// Stable key for lists; not a command argument.
    pub id: String,
    pub mode: Mode,
    /// The port on the tailnet side.
    pub port: u16,
    /// Mount path for web entries; `None` for the root and for TCP.
    pub path: Option<String>,
    pub host: String,
    pub handler: Handler,
    /// What it points at: a proxy URL, a path, the text, or `host:port` for TCP.
    pub target: String,
    /// Where tailnet users reach it.
    pub url: String,
    /// Exposed to the public internet with Funnel (applies to the whole host:port).
    pub public: bool,
    /// Belongs to a running foreground `tailscale serve` session; ends when that process ends.
    pub foreground: bool,
    pub removable: bool,
    /// `Some(reason)` when the app cannot switch Funnel for this entry.
    pub funnel_blocked: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Parsed {
    pub entries: Vec<ServeEntry>,
    /// Names of Tailscale Services (`serve --service`); listed but not edited by the app.
    pub services: Vec<String>,
}

/// What the UI and the agent tool show.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ServeView {
    pub entries: Vec<ServeEntry>,
    pub services: Vec<String>,
    pub public_count: usize,
    pub cli_version: String,
    pub funnel_ports: [u16; 3],
    /// What the last operation did (shown as a toast), if anything worth saying.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notice: Option<String>,
}

/// Who asks. Agents get a strictly narrower set of operations than the user in the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Actor {
    User,
    Agent,
}

// ---------------------------------------------------------------------------
// Parsing `tailscale serve status --json`
// ---------------------------------------------------------------------------

fn split_hostport(hp: &str) -> Option<(String, u16)> {
    let (host, port) = hp.rsplit_once(':')?;
    Some((host.trim_matches(['[', ']']).to_string(), port.parse().ok()?))
}

fn non_empty<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())
}

fn build_url(mode: Mode, host: &str, port: u16, path: Option<&str>) -> String {
    match mode {
        Mode::Https | Mode::Http => {
            let (scheme, default) = if mode == Mode::Https { ("https", 443) } else { ("http", 80) };
            let port_part = if port == default { String::new() } else { format!(":{port}") };
            format!("{scheme}://{host}{port_part}{}", path.unwrap_or(""))
        }
        Mode::Tcp | Mode::TlsTerminatedTcp => format!("{host}:{port}"),
    }
}

#[derive(Clone, Copy)]
struct Flags {
    public: bool,
    foreground: bool,
}

fn entry(mode: Mode, host: &str, port: u16, path: Option<String>, handler: Handler, target: String, flags: Flags) -> ServeEntry {
    let Flags { public, foreground } = flags;
    let mut e = ServeEntry {
        id: format!("{}:{}:{}{}", mode.id(), port, path.as_deref().unwrap_or(""), if foreground { "#fg" } else { "" }),
        url: build_url(mode, host, port, path.as_deref()),
        mode,
        port,
        host: host.to_string(),
        path,
        handler,
        target,
        public,
        foreground,
        removable: !foreground,
        funnel_blocked: None,
    };
    e.funnel_blocked = funnel_blocked(&e);
    e
}

/// Why the app cannot switch Funnel for this entry (None: it can).
fn funnel_blocked(e: &ServeEntry) -> Option<String> {
    if e.foreground {
        return Some("It belongs to a running `tailscale serve` session; stop that session first.".into());
    }
    if e.mode != Mode::Https || e.handler != Handler::Proxy {
        return Some("The app only switches Funnel for HTTPS shares of a local service.".into());
    }
    if parse_proxy_url(&e.target).is_none() {
        return Some("Its target is not a local service on this device.".into());
    }
    if !e.public && !FUNNEL_PORTS.contains(&e.port) {
        return Some("Funnel only works on ports 443, 8443 and 10000.".into());
    }
    None
}

fn collect(cfg: &Value, foreground: bool, fallback_host: &str, out: &mut Vec<ServeEntry>) {
    let empty = serde_json::Map::new();
    let tcp = cfg.get("TCP").and_then(Value::as_object).unwrap_or(&empty);
    let web = cfg.get("Web").and_then(Value::as_object).unwrap_or(&empty);
    let funnel = cfg.get("AllowFunnel").and_then(Value::as_object).unwrap_or(&empty);

    // The device's DNS name appears in every Web / AllowFunnel key; TCP forwards need it for their address.
    let known_host = web
        .keys()
        .chain(funnel.keys())
        .find_map(|hp| split_hostport(hp).map(|(h, _)| h))
        .unwrap_or_else(|| fallback_host.to_string());
    let is_public = |host: &str, port: u16| funnel.get(&format!("{host}:{port}")).and_then(Value::as_bool).unwrap_or(false);

    for (hp, server) in web {
        let Some((host, port)) = split_hostport(hp) else { continue };
        let plain_http = tcp.get(&port.to_string()).is_some_and(|h| h.get("HTTP").and_then(Value::as_bool) == Some(true) && h.get("HTTPS").and_then(Value::as_bool) != Some(true));
        let mode = if plain_http { Mode::Http } else { Mode::Https };
        let Some(handlers) = server.get("Handlers").and_then(Value::as_object) else { continue };
        for (mount, h) in handlers {
            let (handler, target) = if let Some(p) = non_empty(h, "Proxy") {
                (Handler::Proxy, p.to_string())
            } else if let Some(p) = non_empty(h, "Path") {
                (Handler::File, p.to_string())
            } else if let Some(t) = non_empty(h, "Text") {
                (Handler::Text, t.to_string())
            } else if let Some(r) = non_empty(h, "Redirect") {
                (Handler::Redirect, r.to_string())
            } else {
                continue;
            };
            let path = if mount == "/" || mount.is_empty() { None } else { Some(mount.clone()) };
            out.push(entry(mode, &host, port, path, handler, target, Flags { public: is_public(&host, port), foreground }));
        }
    }

    for (port_text, h) in tcp {
        let (Ok(port), Some(forward)) = (port_text.parse::<u16>(), non_empty(h, "TCPForward")) else { continue };
        let sni = non_empty(h, "TerminateTLS");
        let mode = if sni.is_some() { Mode::TlsTerminatedTcp } else { Mode::Tcp };
        let host = sni.map(str::to_string).unwrap_or_else(|| known_host.clone());
        let public = is_public(&host, port);
        out.push(entry(mode, &host, port, None, Handler::Tcp, forward.to_string(), Flags { public, foreground }));
    }
}

/// Parses the JSON printed by `tailscale serve status --json`. `fallback_host` (the device's MagicDNS
/// name) is used for TCP forwards when the configuration itself never names the device.
pub fn parse_config(json: &str, fallback_host: &str) -> Result<Parsed, String> {
    let text = json.trim();
    if text.is_empty() || (!text.starts_with('{') && text.to_lowercase().contains("no serve config")) {
        return Ok(Parsed::default());
    }
    let cfg: Value = serde_json::from_str(text).map_err(|e| format!("Could not read the Serve configuration: {e}"))?;
    if !cfg.is_object() {
        return Err("Could not read the Serve configuration: unexpected format".into());
    }
    let mut entries = Vec::new();
    collect(&cfg, false, fallback_host, &mut entries);
    if let Some(sessions) = cfg.get("Foreground").and_then(Value::as_object) {
        for session in sessions.values() {
            collect(session, true, fallback_host, &mut entries);
        }
    }
    entries.sort_by(|a, b| (a.port, &a.path, a.foreground, a.mode.id()).cmp(&(b.port, &b.path, b.foreground, b.mode.id())));
    let mut services: Vec<String> = cfg.get("Services").and_then(Value::as_object).map(|m| m.keys().cloned().collect()).unwrap_or_default();
    services.sort();
    Ok(Parsed { entries, services })
}

pub fn make_view(parsed: &Parsed, cli_version: &str, notice: Option<String>) -> ServeView {
    // Funnel is per host:port, so every entry on a public port is public (parse_config already marks them).
    ServeView {
        public_count: parsed.entries.iter().filter(|e| e.public).count(),
        entries: parsed.entries.clone(),
        services: parsed.services.clone(),
        cli_version: cli_version.to_string(),
        funnel_ports: FUNNEL_PORTS,
        notice,
    }
}

/// The agent-facing rendering of `get_serve_config`.
pub fn agent_view(view: &ServeView) -> Value {
    let entries: Vec<Value> = view
        .entries
        .iter()
        .map(|e| {
            json!({
                "mode": e.mode,
                "external_port": e.port,
                "path": e.path,
                "kind": e.handler,
                "target": e.target,
                "url": e.url,
                "public": e.public,
                "foreground_session": e.foreground,
            })
        })
        .collect();
    json!({
        "entries": entries,
        "public_entries": view.public_count,
        "services": view.services,
        "cli_version": view.cli_version,
        "notes": [
            "public: true means Funnel exposes the entry to the whole internet. Agents cannot change that; the user manages Funnel in the app.",
            "To remove an entry pass its mode, external_port and path to serve_remove."
        ],
    })
}

// ---------------------------------------------------------------------------
// Validation
// ---------------------------------------------------------------------------

/// Parses the CLI's first `version` line and refuses a client that is too old for the commands used here.
pub fn check_cli_version(version_output: &str) -> Result<String, String> {
    let first = version_output.lines().next().unwrap_or("").trim().to_string();
    match parse_version(&first) {
        Some(v) if v < MIN_CLI => Err(format!(
            "Sharing needs Tailscale {}.{}.{} or newer; this device has {first}. Update Tailscale (Updates page), then try again.",
            MIN_CLI.0, MIN_CLI.1, MIN_CLI.2
        )),
        _ => Ok(first),
    }
}

/// Accepts exactly the three loopback spellings and returns the canonical one.
pub fn loopback_host(input: &str) -> Result<&'static str, String> {
    match input.trim().to_ascii_lowercase().as_str() {
        "localhost" => Ok("localhost"),
        "127.0.0.1" => Ok("127.0.0.1"),
        "::1" | "[::1]" => Ok("[::1]"),
        _ => Err("Only local services can be shared: use localhost, 127.0.0.1 or [::1].".into()),
    }
}

fn port_number(value: i64, what: &str) -> Result<u16, String> {
    u16::try_from(value).ok().filter(|p| *p != 0).ok_or_else(|| format!("{what} must be a number from 1 to 65535"))
}

/// A mount path such as `/docs`. `None` means the root.
pub fn validate_path(input: &str) -> Result<Option<String>, String> {
    let p = input.trim();
    if p.is_empty() || p == "/" {
        return Ok(None);
    }
    let bad = || "The path must start with '/' and use only letters, digits, '-', '.', '_', '~' and '/' (no '..')".to_string();
    if !p.starts_with('/') || p.len() > MAX_PATH || p.contains("//") || p.split('/').any(|s| s == "." || s == "..") {
        return Err(bad());
    }
    if !p.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | '~' | '/')) {
        return Err(bad());
    }
    Ok(Some(p.to_string()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum BackendScheme {
    #[serde(rename = "http")]
    Http,
    #[serde(rename = "https")]
    Https,
    /// HTTPS with a self-signed certificate (common for local admin pages).
    #[serde(rename = "https+insecure")]
    HttpsInsecure,
}

impl BackendScheme {
    fn prefix(self) -> &'static str {
        match self {
            BackendScheme::Http => "http",
            BackendScheme::Https => "https",
            BackendScheme::HttpsInsecure => "https+insecure",
        }
    }
}

/// Reads a proxy URL from the configuration. Returns `None` unless it points at this device.
fn parse_proxy_url(url: &str) -> Option<(BackendScheme, &'static str, u16, Option<String>)> {
    let (scheme, rest) = [("https+insecure://", BackendScheme::HttpsInsecure), ("https://", BackendScheme::Https), ("http://", BackendScheme::Http)]
        .into_iter()
        .find_map(|(p, s)| url.strip_prefix(p).map(|r| (s, r)))?;
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    let (host, port) = authority.rsplit_once(':')?;
    let host = loopback_host(host).ok()?;
    let port = port.parse::<u16>().ok().filter(|p| *p != 0)?;
    Some((scheme, host, port, validate_path(path).ok()?))
}

/// A request to share a local service on the tailnet (Funnel is a separate, app-only operation).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AddRequest {
    #[serde(default = "default_mode")]
    pub mode: Mode,
    pub target_port: i64,
    /// `localhost`, `127.0.0.1` or `[::1]`; defaults to `127.0.0.1`.
    #[serde(default)]
    pub target_host: Option<String>,
    /// How the local service speaks (web modes only); defaults to plain `http`.
    #[serde(default)]
    pub target_scheme: Option<BackendScheme>,
    /// Port on the tailnet side; defaults to 443 (https), 80 (http) or the target port (tcp).
    #[serde(default)]
    pub external_port: Option<i64>,
    /// Mount path for web modes, e.g. `/docs`; defaults to the root.
    #[serde(default)]
    pub path: Option<String>,
}

fn default_mode() -> Mode {
    Mode::Https
}

#[derive(Debug, Clone, PartialEq)]
pub struct ValidAdd {
    pub mode: Mode,
    pub external_port: u16,
    pub path: Option<String>,
    /// The argument handed to the CLI, e.g. `http://127.0.0.1:3000` or `tcp://127.0.0.1:5432`.
    pub target: String,
}

impl AddRequest {
    pub fn validate(&self) -> Result<ValidAdd, String> {
        let target_port = port_number(self.target_port, "The local port")?;
        let host = loopback_host(self.target_host.as_deref().unwrap_or("127.0.0.1"))?;
        let external_port = match self.external_port {
            Some(p) => port_number(p, "The shared port")?,
            None => match self.mode {
                Mode::Https => 443,
                Mode::Http => 80,
                Mode::Tcp | Mode::TlsTerminatedTcp => target_port,
            },
        };
        let (path, target) = if self.mode.is_web() {
            let path = match self.path.as_deref() {
                Some(p) => validate_path(p)?,
                None => None,
            };
            let scheme = self.target_scheme.unwrap_or(BackendScheme::Http);
            (path, format!("{}://{host}:{target_port}", scheme.prefix()))
        } else {
            if self.path.as_deref().is_some_and(|p| !p.trim().is_empty() && p.trim() != "/") {
                return Err("A path only applies to HTTP and HTTPS shares".into());
            }
            if self.target_scheme.is_some() {
                return Err("A target scheme only applies to HTTP and HTTPS shares".into());
            }
            (None, format!("tcp://{host}:{target_port}"))
        };
        Ok(ValidAdd { mode: self.mode, external_port, path, target })
    }
}

/// Identifies an existing entry: what the UI echoes back from the list and what an agent passes.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EntryRef {
    pub mode: Mode,
    pub port: i64,
    #[serde(default)]
    pub path: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ValidRef {
    pub mode: Mode,
    pub port: u16,
    pub path: Option<String>,
}

impl EntryRef {
    pub fn validate(&self) -> Result<ValidRef, String> {
        let port = port_number(self.port, "The port")?;
        let path = match (self.mode.is_web(), self.path.as_deref()) {
            (true, Some(p)) => validate_path(p)?,
            (false, Some(p)) if !p.trim().is_empty() && p.trim() != "/" => return Err("A path only applies to HTTP and HTTPS shares".into()),
            _ => None,
        };
        Ok(ValidRef { mode: self.mode, port, path })
    }
}

// ---------------------------------------------------------------------------
// Argument lists (no shell; every value above is validated before it gets here)
// ---------------------------------------------------------------------------

fn serve_flags(mode: Mode, port: u16, path: Option<&str>) -> Vec<String> {
    let mut args = vec!["--yes".to_string(), "--bg".to_string(), format!("{}={port}", mode.flag())];
    if let (true, Some(p)) = (mode.is_web(), path) {
        args.push(format!("--set-path={p}"));
    }
    args
}

pub fn add_args(v: &ValidAdd) -> Vec<String> {
    let mut args = vec!["serve".to_string()];
    args.extend(serve_flags(v.mode, v.external_port, v.path.as_deref()));
    args.push(v.target.clone());
    args
}

/// `serve <flags> off` removes one entry (the docs show no `--bg` here).
pub fn remove_args(r: &ValidRef) -> Vec<String> {
    let mut args = vec!["serve".to_string(), "--yes".to_string(), format!("{}={}", r.mode.flag(), r.port)];
    if let (true, Some(p)) = (r.mode.is_web(), r.path.as_deref()) {
        args.push(format!("--set-path={p}"));
    }
    args.push("off".to_string());
    args
}

pub fn reset_args() -> Vec<String> {
    vec!["serve".to_string(), "reset".to_string()]
}

// ---------------------------------------------------------------------------
// Planning: checks against the live configuration
// ---------------------------------------------------------------------------

fn same_path(a: &Option<String>, b: &Option<String>) -> bool {
    a.as_deref().unwrap_or("/") == b.as_deref().unwrap_or("/")
}

/// Whether two mount points cannot exist side by side: Tailscale treats `/docs` and `/docs/` as the same place and
/// deletes the one when the other is added. Only for planning an add; a removal must name the exact entry.
fn same_mount(a: &Option<String>, b: &Option<String>) -> bool {
    let trim = |p: &Option<String>| p.as_deref().unwrap_or("/").trim_end_matches('/').to_string();
    trim(a) == trim(b)
}

fn find<'a>(parsed: &'a Parsed, r: &ValidRef, foreground: bool) -> Option<&'a ServeEntry> {
    parsed.entries.iter().find(|e| e.foreground == foreground && e.mode == r.mode && e.port == r.port && same_path(&e.path, &r.path))
}

/// Checks an add against what is shared now. `Ok(Some(note))` means it replaces an entry.
pub fn plan_add(parsed: &Parsed, v: &ValidAdd, actor: Actor) -> Result<Option<String>, String> {
    let on_port: Vec<&ServeEntry> = parsed.entries.iter().filter(|e| e.port == v.external_port).collect();
    if on_port.iter().any(|e| e.public) {
        return Err(format!(
            "Port {} is shared publicly with Funnel. Anything added there would be public too, so change it in the app: stop public sharing for that port first or pick another port.",
            v.external_port
        ));
    }
    if let Some(other) = on_port.iter().find(|e| e.mode != v.mode) {
        return Err(format!(
            "Port {} already carries a {} share. Pick another shared port or remove that one first.",
            v.external_port,
            other.mode.word()
        ));
    }
    // Every entry on the port has the same mode by now.
    let taken = |foreground: bool| on_port.iter().find(|e| e.foreground == foreground && same_mount(&e.path, &v.path));
    if taken(true).is_some() {
        return Err(format!("Port {} is in use by a running `tailscale serve` session. Stop that session first.", v.external_port));
    }
    if let Some(existing) = taken(false) {
        if actor == Actor::Agent {
            return Err(format!("{} is already shared. Remove it first (serve_remove) if you want to point it somewhere else.", existing.url));
        }
        return Ok(Some(format!("Replaced the existing share at {}.", existing.url)));
    }
    Ok(None)
}

/// Checks a removal and returns the entry that will go.
pub fn plan_remove<'a>(parsed: &'a Parsed, r: &ValidRef, actor: Actor) -> Result<&'a ServeEntry, String> {
    let Some(e) = find(parsed, r, false) else {
        return Err(if find(parsed, r, true).is_some() {
            "That entry belongs to a running `tailscale serve` session; stop the session to remove it.".to_string()
        } else {
            "That share no longer exists. The list has been refreshed.".to_string()
        });
    };
    if actor == Actor::Agent && e.public {
        return Err("That share is public (Funnel). Agents cannot change public entries; use the app.".into());
    }
    Ok(e)
}

/// Builds the command that switches Funnel for one entry. Enabling needs `confirm_url` to equal the
/// exact public address, which the app shows the user before asking. Disabling re-applies the same
/// entry as a tailnet-only share.
pub fn plan_funnel(parsed: &Parsed, r: &ValidRef, enable: bool, confirm_url: Option<&str>) -> Result<Vec<String>, String> {
    let e = find(parsed, r, false).ok_or("That share no longer exists. The list has been refreshed.")?;
    if let Some(reason) = &e.funnel_blocked {
        return Err(reason.clone());
    }
    let (scheme, host, port, backend_path) = parse_proxy_url(&e.target).ok_or("Its target is not a local service on this device.")?;
    let target = format!("{}://{host}:{port}{}", scheme.prefix(), backend_path.unwrap_or_default());
    let mut args = vec![if enable { "funnel" } else { "serve" }.to_string()];
    args.extend(serve_flags(Mode::Https, e.port, e.path.as_deref()));
    args.push(target);
    if enable {
        if e.public {
            return Err(format!("{} is already public.", e.url));
        }
        if confirm_url != Some(e.url.as_str()) {
            return Err(format!("Confirmation does not match the public address {}. Nothing was changed.", e.url));
        }
    } else if !e.public {
        return Err(format!("{} is not public.", e.url));
    }
    Ok(args)
}

// ---------------------------------------------------------------------------
// CLI error translation
// ---------------------------------------------------------------------------

/// The first tailscale.com URL in a message (the CLI prints the admin-console page that fixes it).
fn help_url(raw: &str) -> Option<String> {
    raw.split_whitespace()
        .map(|w| w.trim_matches(|c: char| matches!(c, '.' | ',' | ')' | '(' | '"' | '\'' | ';')))
        .find(|w| w.strip_prefix("https://").is_some_and(|rest| rest.starts_with("login.tailscale.com/") || rest.starts_with("tailscale.com/")))
        .map(str::to_string)
}

/// Turns the CLI's raw failure into a message a person can act on. Unknown messages pass through
/// (trimmed), so nothing is hidden.
pub fn friendly_error(raw: &str) -> String {
    let m = raw.to_lowercase();
    let with_link = |text: &str| match help_url(raw) {
        Some(url) => format!("{text} {url}"),
        None => text.to_string(),
    };
    if m.contains("https must be enabled") || m.contains("tailscale.com/s/https") || (m.contains("https") && m.contains("cert") && m.contains("not enabled")) {
        with_link("HTTPS certificates are not enabled for your tailnet. In the admin console, open DNS, make sure MagicDNS is on, and enable HTTPS Certificates; then try again.")
    } else if m.contains("no-funnel") || m.contains("node attribute") || m.contains("nodeattr") || (m.contains("funnel") && (m.contains("not enabled") || m.contains("not available") || m.contains("not permitted") || m.contains("not allowed"))) {
        with_link("Funnel is not permitted for this device. A tailnet admin has to allow it: add the \"funnel\" node attribute for this device in the access controls (nodeAttrs).")
    } else if m.contains("serve is not enabled") {
        with_link("Tailscale Serve is not enabled on your tailnet. An admin has to enable it in the admin console.")
    } else if m.contains("only supports ports") || m.contains("ports must be") || (m.contains("funnel") && m.contains("port") && m.contains("10000")) {
        "Funnel only works on ports 443, 8443 and 10000.".to_string()
    } else if m.contains("access denied") || m.contains("permission denied") || m.contains("serve config denied") || m.contains("sudo") || (m.contains("operator") && m.contains("denied")) {
        "This user may not change Tailscale Serve. On Linux, grant operator permission (Accounts page, or `sudo tailscale set --operator=$USER`) and try again.".to_string()
    } else if m.contains("already serving") || m.contains("already in use") || m.contains("address in use") {
        "That port is already in use by another share. Pick another shared port or remove the existing entry first.".to_string()
    } else if m.contains("does not exist") || m.contains("no handler") || m.contains("nothing to remove") {
        "That share no longer exists. The list has been refreshed.".to_string()
    } else if m.contains("timed out") {
        "Tailscale did not finish in time. It may be waiting for you to enable Serve, HTTPS certificates or Funnel in the admin console; check there and try again.".to_string()
    } else if m.contains("failed to spawn") || m.contains("is tailscale installed") {
        "The Tailscale command-line tool could not be started. Is Tailscale installed?".to_string()
    } else if m.contains("needslogin") || m.contains("not logged in") || m.contains("logged out") || m.contains("stopped") || m.contains("not running") {
        "Tailscale is not connected. Connect (or sign in) first.".to_string()
    } else if m.contains("magicdns") {
        "MagicDNS must be enabled for your tailnet to share services. Turn it on in the admin console (DNS).".to_string()
    } else {
        let one_line = raw.split_whitespace().collect::<Vec<_>>().join(" ");
        let mut out: String = one_line.chars().take(300).collect();
        if one_line.chars().count() > 300 {
            out.push('…');
        }
        if out.is_empty() { "Tailscale reported an error without a message.".to_string() } else { out }
    }
}

// ---------------------------------------------------------------------------
// I/O: thin wrappers that run the CLI around the pure functions above
// ---------------------------------------------------------------------------

/// Serialises read-check-write cycles so two writers (the app and an agent) cannot interleave.
static WRITE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn cli(args: &[String], app: Option<&AppHandle>, logger: &DebugLogger) -> Result<String, String> {
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    TailscaleCli::run_cmd(&refs, app, logger).await.map_err(|e| friendly_error(&e))
}

async fn load_parsed(app: Option<&AppHandle>, logger: &DebugLogger) -> Result<(Parsed, String), String> {
    let version = check_cli_version(&cli(&["version".to_string()], app, logger).await?)?;
    let raw = cli(&["serve".to_string(), "status".to_string(), "--json".to_string()], app, logger).await?;
    let mut parsed = parse_config(&raw, "")?;
    if parsed.entries.iter().any(|e| e.host.is_empty()) {
        let host = TailscaleCli::get_status(app, logger)
            .await
            .ok()
            .and_then(|s| s.self_node)
            .map(|n| n.dns_name.trim_end_matches('.').to_string())
            .unwrap_or_default();
        parsed = parse_config(&raw, &host)?;
    }
    Ok((parsed, version))
}

/// What is shared now.
pub async fn view(app: Option<&AppHandle>, logger: &DebugLogger) -> Result<ServeView, String> {
    let (parsed, version) = load_parsed(app, logger).await?;
    Ok(make_view(&parsed, &version, None))
}

pub async fn add(req: &AddRequest, actor: Actor, app: Option<&AppHandle>, logger: &DebugLogger) -> Result<ServeView, String> {
    let valid = req.validate()?;
    let _guard = WRITE_LOCK.lock().await;
    let (before, _) = load_parsed(app, logger).await?;
    let replaced = plan_add(&before, &valid, actor)?;
    cli(&add_args(&valid), app, logger).await?;
    let (after, version) = load_parsed(app, logger).await?;
    let target = ValidRef { mode: valid.mode, port: valid.external_port, path: valid.path.clone() };
    let created = find(&after, &target, false).ok_or("Tailscale accepted the command but the share did not appear. Check the Debug console.")?;
    if created.public {
        // Cannot happen through `serve` on a port that was not public; say so loudly if it ever does.
        return Err(format!("{} turned out to be public. Review it in the Sharing page.", created.url));
    }
    let notice = replaced.unwrap_or_else(|| format!("Sharing {} on your tailnet.", created.url));
    Ok(make_view(&after, &version, Some(notice)))
}

pub async fn remove(r: &EntryRef, actor: Actor, app: Option<&AppHandle>, logger: &DebugLogger) -> Result<ServeView, String> {
    let valid = r.validate()?;
    let _guard = WRITE_LOCK.lock().await;
    let (before, _) = load_parsed(app, logger).await?;
    let url = plan_remove(&before, &valid, actor)?.url.clone();
    cli(&remove_args(&valid), app, logger).await?;
    let (after, version) = load_parsed(app, logger).await?;
    if find(&after, &valid, false).is_some() {
        return Err("Tailscale accepted the command but the share is still there. Check the Debug console.".into());
    }
    Ok(make_view(&after, &version, Some(format!("Stopped sharing {url}."))))
}

/// Removes every Serve and Funnel entry. App only (never reachable over MCP).
pub async fn reset(app: Option<&AppHandle>, logger: &DebugLogger) -> Result<ServeView, String> {
    let _guard = WRITE_LOCK.lock().await;
    cli(&reset_args(), app, logger).await?;
    let (after, version) = load_parsed(app, logger).await?;
    Ok(make_view(&after, &version, Some("Stopped sharing everything.".to_string())))
}

/// Switches Funnel for one entry. App only (never reachable over MCP).
pub async fn set_funnel(r: &EntryRef, enable: bool, confirm_url: Option<&str>, app: Option<&AppHandle>, logger: &DebugLogger) -> Result<ServeView, String> {
    let valid = r.validate()?;
    let _guard = WRITE_LOCK.lock().await;
    let (before, _) = load_parsed(app, logger).await?;
    let args = plan_funnel(&before, &valid, enable, confirm_url)?;
    cli(&args, app, logger).await?;
    let (after, version) = load_parsed(app, logger).await?;
    let now = find(&after, &valid, false).ok_or("The share disappeared while changing Funnel. Check the Sharing page.")?;
    if now.public != enable {
        return Err(if enable {
            format!("Funnel did not turn on for {}. Check the Debug console.", now.url)
        } else {
            format!("{} is STILL PUBLIC. Remove the entry to end public sharing, or run `tailscale funnel reset`.", now.url)
        });
    }
    let notice = if enable { format!("{} is now public on the internet.", now.url) } else { format!("{} is now tailnet-only.", now.url) };
    Ok(make_view(&after, &version, Some(notice)))
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    const HOST: &str = "laptop.tail1234.ts.net";

    /// Tailnet-only HTTPS proxy on 443 (what `tailscale serve --bg 3000` stores).
    const SIMPLE: &str = r#"{
      "TCP": {"443": {"HTTPS": true}},
      "Web": {"laptop.tail1234.ts.net:443": {"Handlers": {"/": {"Proxy": "http://127.0.0.1:3000"}}}}
    }"#;

    /// Path mounts, an extra HTTPS port, plain HTTP, a file, text and a redirect, raw TCP and
    /// TLS-terminated TCP, with Funnel on 8443 only.
    const FULL: &str = r#"{
      "TCP": {
        "443": {"HTTPS": true},
        "8443": {"HTTPS": true},
        "80": {"HTTP": true},
        "5432": {"TCPForward": "127.0.0.1:5432"},
        "5433": {"TCPForward": "127.0.0.1:15433", "TerminateTLS": "laptop.tail1234.ts.net"}
      },
      "Web": {
        "laptop.tail1234.ts.net:443": {"Handlers": {
          "/": {"Proxy": "http://127.0.0.1:3000"},
          "/api": {"Proxy": "http://localhost:4000/v1"},
          "/files": {"Path": "/srv/share"},
          "/hello": {"Text": "hi there"},
          "/old": {"Redirect": "https://example.com/new"}
        }},
        "laptop.tail1234.ts.net:8443": {"Handlers": {"/": {"Proxy": "https+insecure://127.0.0.1:9443"}}},
        "laptop.tail1234.ts.net:80": {"Handlers": {"/": {"Proxy": "http://127.0.0.1:8080"}}}
      },
      "AllowFunnel": {"laptop.tail1234.ts.net:8443": true, "laptop.tail1234.ts.net:443": false}
    }"#;

    const FOREGROUND: &str = r#"{
      "Foreground": {
        "session-abc": {
          "TCP": {"9000": {"HTTPS": true}},
          "Web": {"laptop.tail1234.ts.net:9000": {"Handlers": {"/": {"Proxy": "http://127.0.0.1:9001"}}}}
        }
      },
      "Services": {"svc:web": {"TCP": {"443": {"HTTPS": true}}}}
    }"#;

    fn parsed(json: &str) -> Parsed {
        parse_config(json, HOST).unwrap()
    }

    fn entry_at<'a>(p: &'a Parsed, id: &str) -> &'a ServeEntry {
        p.entries.iter().find(|e| e.id == id).unwrap_or_else(|| panic!("no entry {id}: {:?}", p.entries.iter().map(|e| &e.id).collect::<Vec<_>>()))
    }

    fn add_req(json: Value) -> AddRequest {
        serde_json::from_value(json).unwrap()
    }

    #[test]
    fn empty_configurations_parse_to_nothing() {
        for raw in ["", "  ", "{}", "No serve config", "No serve config\n"] {
            assert_eq!(parse_config(raw, HOST).unwrap(), Parsed::default(), "{raw:?}");
        }
        assert!(parse_config("not json at all", HOST).is_err());
        assert!(parse_config("[1,2]", HOST).is_err());
    }

    #[test]
    fn tailnet_only_https_proxy() {
        let p = parsed(SIMPLE);
        assert_eq!(p.entries.len(), 1);
        let e = &p.entries[0];
        assert_eq!((e.mode, e.port, e.handler), (Mode::Https, 443, Handler::Proxy));
        assert_eq!(e.path, None);
        assert_eq!(e.url, "https://laptop.tail1234.ts.net");
        assert_eq!(e.target, "http://127.0.0.1:3000");
        assert!(!e.public && !e.foreground && e.removable);
        assert_eq!(e.funnel_blocked, None, "443 may be made public");
    }

    #[test]
    fn full_configuration_covers_every_handler_and_mode() {
        let p = parsed(FULL);
        assert_eq!(p.entries.len(), 9);
        assert_eq!(entry_at(&p, "https:443:/api").url, "https://laptop.tail1234.ts.net/api");
        assert_eq!(entry_at(&p, "https:443:/api").target, "http://localhost:4000/v1");
        assert_eq!(entry_at(&p, "https:443:/files").handler, Handler::File);
        assert_eq!(entry_at(&p, "https:443:/hello").handler, Handler::Text);
        assert_eq!(entry_at(&p, "https:443:/old").handler, Handler::Redirect);
        let http = entry_at(&p, "http:80:");
        assert_eq!((http.mode, http.url.as_str()), (Mode::Http, "http://laptop.tail1234.ts.net"));
        let tcp = entry_at(&p, "tcp:5432:");
        assert_eq!((tcp.mode, tcp.handler, tcp.url.as_str(), tcp.target.as_str()), (Mode::Tcp, Handler::Tcp, "laptop.tail1234.ts.net:5432", "127.0.0.1:5432"));
        let tls = entry_at(&p, "tls-terminated-tcp:5433:");
        assert_eq!((tls.mode, tls.target.as_str()), (Mode::TlsTerminatedTcp, "127.0.0.1:15433"));
        // Sorted by port, then path.
        let ports: Vec<u16> = p.entries.iter().map(|e| e.port).collect();
        assert!(ports.windows(2).all(|w| w[0] <= w[1]), "{ports:?}");
    }

    #[test]
    fn funnel_marks_the_whole_port_public() {
        let p = parsed(FULL);
        let funnelled = entry_at(&p, "https:8443:");
        assert!(funnelled.public);
        assert_eq!(funnelled.url, "https://laptop.tail1234.ts.net:8443");
        assert_eq!(funnelled.funnel_blocked, None, "a public entry can always be made private again");
        assert!(!entry_at(&p, "https:443:").public, "AllowFunnel false means private");
        assert!(!entry_at(&p, "http:80:").public);
        assert_eq!(make_view(&p, "1.106.4", None).public_count, 1);
    }

    #[test]
    fn funnel_is_blocked_where_the_app_cannot_do_it_safely() {
        let p = parsed(FULL);
        for id in ["https:443:/files", "https:443:/hello", "http:80:", "tcp:5432:"] {
            assert!(entry_at(&p, id).funnel_blocked.is_some(), "{id}");
        }
        let odd_port = parsed(r#"{"TCP":{"9000":{"HTTPS":true}},"Web":{"h.ts.net:9000":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:1"}}}}}"#);
        assert!(odd_port.entries[0].funnel_blocked.as_deref().unwrap().contains("443, 8443 and 10000"));
        let remote = parsed(r#"{"TCP":{"443":{"HTTPS":true}},"Web":{"h.ts.net:443":{"Handlers":{"/":{"Proxy":"http://192.168.1.9:80"}}}}}"#);
        assert!(remote.entries[0].funnel_blocked.as_deref().unwrap().contains("not a local service"));
    }

    #[test]
    fn foreground_sessions_and_services_are_listed_but_not_editable() {
        let p = parsed(FOREGROUND);
        assert_eq!(p.entries.len(), 1);
        let e = &p.entries[0];
        assert!(e.foreground && !e.removable);
        assert!(e.id.ends_with("#fg"));
        assert_eq!(e.port, 9000);
        assert_eq!(p.services, vec!["svc:web".to_string()]);
        assert!(e.funnel_blocked.as_deref().unwrap().contains("running"));
    }

    #[test]
    fn tcp_forward_without_any_web_entry_uses_the_fallback_host() {
        let p = parse_config(r#"{"TCP":{"2222":{"TCPForward":"127.0.0.1:22"}}}"#, HOST).unwrap();
        assert_eq!(p.entries[0].url, "laptop.tail1234.ts.net:2222");
        let p = parse_config(r#"{"TCP":{"2222":{"TCPForward":"127.0.0.1:22"}}}"#, "").unwrap();
        assert!(p.entries[0].host.is_empty(), "the loader notices this and asks for the device name");
    }

    #[test]
    fn unknown_fields_and_garbage_entries_are_ignored() {
        let p = parsed(r#"{"TCP":{"abc":{"TCPForward":"x:1"},"443":{"HTTPS":true,"ProxyProtocol":2}},"Web":{"nonsense":{"Handlers":{}},"h.ts.net:443":{"Handlers":{"/":{"AcceptAppCaps":["x"]},"/ok":{"Proxy":"http://127.0.0.1:1"}}}},"Extra":1}"#);
        assert_eq!(p.entries.len(), 1);
        assert_eq!(p.entries[0].id, "https:443:/ok");
    }

    #[test]
    fn cli_version_gate() {
        assert_eq!(check_cli_version("1.106.4\n  tailscale commit: abc\n").unwrap(), "1.106.4");
        assert_eq!(check_cli_version("1.60.0").unwrap(), "1.60.0");
        let err = check_cli_version("1.52.1\n").unwrap_err();
        assert!(err.contains("1.60.0 or newer") && err.contains("1.52.1"), "{err}");
        assert!(check_cli_version("1.4.2").is_err());
        assert!(check_cli_version("dev build").is_ok(), "an unreadable version does not block");
    }

    #[test]
    fn only_loopback_targets_are_accepted() {
        assert_eq!(loopback_host("LocalHost").unwrap(), "localhost");
        assert_eq!(loopback_host("127.0.0.1").unwrap(), "127.0.0.1");
        assert_eq!(loopback_host("::1").unwrap(), "[::1]");
        assert_eq!(loopback_host("[::1]").unwrap(), "[::1]");
        for bad in ["0.0.0.0", "192.168.1.10", "10.0.0.1", "example.com", "127.0.0.1.evil.com", "127.0.0.2", "localhost:3000", "-h", "", "localhost;id", "100.64.0.1", "::"] {
            assert!(loopback_host(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn paths_are_strict() {
        assert_eq!(validate_path("").unwrap(), None);
        assert_eq!(validate_path("/").unwrap(), None);
        assert_eq!(validate_path(" /docs ").unwrap(), Some("/docs".into()));
        assert_eq!(validate_path("/a/b-c_d.e~f").unwrap(), Some("/a/b-c_d.e~f".into()));
        for bad in ["docs", "/a b", "/a//b", "/../etc", "/a/./b", "/a?x=1", "/a#x", "/é", "-x", "/a;b", "/a\"b", &format!("/{}", "a".repeat(200))] {
            assert!(validate_path(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn add_request_defaults_and_arguments() {
        let v = add_req(json!({"target_port": 3000})).validate().unwrap();
        assert_eq!(add_args(&v), ["serve", "--yes", "--bg", "--https=443", "http://127.0.0.1:3000"]);

        let v = add_req(json!({"mode": "https", "target_port": 8080, "target_host": "localhost", "external_port": 8443, "path": "/app", "target_scheme": "https+insecure"})).validate().unwrap();
        assert_eq!(add_args(&v), ["serve", "--yes", "--bg", "--https=8443", "--set-path=/app", "https+insecure://localhost:8080"]);

        let v = add_req(json!({"mode": "http", "target_port": 3000, "target_host": "::1"})).validate().unwrap();
        assert_eq!(add_args(&v), ["serve", "--yes", "--bg", "--http=80", "http://[::1]:3000"]);

        let v = add_req(json!({"mode": "tcp", "target_port": 5432})).validate().unwrap();
        assert_eq!(add_args(&v), ["serve", "--yes", "--bg", "--tcp=5432", "tcp://127.0.0.1:5432"]);

        let v = add_req(json!({"mode": "tls-terminated-tcp", "target_port": 5432, "external_port": 6000})).validate().unwrap();
        assert_eq!(add_args(&v), ["serve", "--yes", "--bg", "--tls-terminated-tcp=6000", "tcp://127.0.0.1:5432"]);
    }

    #[test]
    fn add_request_refuses_bad_input() {
        let bad = |j: Value| add_req(j).validate().unwrap_err();
        assert!(bad(json!({"target_port": 0})).contains("1 to 65535"));
        assert!(bad(json!({"target_port": 65536})).contains("1 to 65535"));
        assert!(bad(json!({"target_port": -1})).contains("1 to 65535"));
        assert!(bad(json!({"target_port": 80, "external_port": 70000})).contains("shared port"));
        assert!(bad(json!({"target_port": 80, "target_host": "192.168.1.5"})).contains("local services"));
        assert!(bad(json!({"target_port": 80, "target_host": "--help"})).contains("local services"));
        assert!(bad(json!({"target_port": 80, "target_host": "localhost --foo"})).contains("local services"));
        assert!(bad(json!({"target_port": 80, "path": "/a b"})).contains("path"));
        assert!(bad(json!({"target_port": 80, "mode": "tcp", "path": "/x"})).contains("only applies"));
        assert!(bad(json!({"target_port": 80, "mode": "tcp", "target_scheme": "http"})).contains("only applies"));
        // Unknown fields (for example anything about funnel) are rejected at parse time, not ignored.
        assert!(serde_json::from_value::<AddRequest>(json!({"target_port": 80, "funnel": true})).is_err());
        assert!(serde_json::from_value::<AddRequest>(json!({"target_port": 80, "mode": "udp"})).is_err());
        assert!(serde_json::from_value::<AddRequest>(json!({"target_port": 80, "target_scheme": "file"})).is_err());
        assert!(serde_json::from_value::<AddRequest>(json!({})).is_err());
    }

    #[test]
    fn removal_arguments() {
        let r = |j: Value| serde_json::from_value::<EntryRef>(j).unwrap().validate().unwrap();
        assert_eq!(remove_args(&r(json!({"mode": "https", "port": 443}))), ["serve", "--yes", "--https=443", "off"]);
        assert_eq!(remove_args(&r(json!({"mode": "https", "port": 8443, "path": "/api"}))), ["serve", "--yes", "--https=8443", "--set-path=/api", "off"]);
        assert_eq!(remove_args(&r(json!({"mode": "http", "port": 80, "path": "/"}))), ["serve", "--yes", "--http=80", "off"]);
        assert_eq!(remove_args(&r(json!({"mode": "tcp", "port": 5432}))), ["serve", "--yes", "--tcp=5432", "off"]);
        assert_eq!(remove_args(&r(json!({"mode": "tls-terminated-tcp", "port": 5433}))), ["serve", "--yes", "--tls-terminated-tcp=5433", "off"]);
        assert_eq!(reset_args(), ["serve", "reset"]);
        let bad = serde_json::from_value::<EntryRef>(json!({"mode": "tcp", "port": 80, "path": "/x"})).unwrap().validate();
        assert!(bad.is_err());
        assert!(serde_json::from_value::<EntryRef>(json!({"mode": "https", "port": 0})).unwrap().validate().is_err());
        assert!(serde_json::from_value::<EntryRef>(json!({"mode": "https", "port": 443, "path": "/../x"})).unwrap().validate().is_err());
        assert!(serde_json::from_value::<EntryRef>(json!({"mode": "https", "port": 443, "args": ["--x"]})).is_err());
    }

    #[test]
    fn no_validated_argument_can_look_like_an_option_or_carry_shell_syntax() {
        // Every value is built from validated parts: the only argument that may start with '-' is a flag we wrote.
        let v = add_req(json!({"target_port": 3000, "path": "/x-y"})).validate().unwrap();
        for a in add_args(&v).iter().skip(1) {
            assert!(!a.chars().any(|c| c.is_whitespace() || matches!(c, ';' | '&' | '|' | '$' | '`' | '"' | '\'' | '\\')), "{a}");
        }
    }

    #[test]
    fn add_planning_detects_conflicts_and_replacements() {
        let p = parsed(FULL);
        let plan = |j: Value, actor| plan_add(&p, &add_req(j).validate().unwrap(), actor);

        // A new path on a private HTTPS port is fine.
        assert_eq!(plan(json!({"target_port": 1, "path": "/new"}), Actor::User).unwrap(), None);
        // Replacing an entry: the user is told, an agent is refused.
        let note = plan(json!({"target_port": 1, "path": "/api"}), Actor::User).unwrap().unwrap();
        assert!(note.contains("/api"), "{note}");
        let err = plan(json!({"target_port": 1, "path": "/api"}), Actor::Agent).unwrap_err();
        assert!(err.contains("already shared"), "{err}");
        // `/api/` would silently delete `/api` (and the other way round), so it counts as the same entry.
        let err = plan(json!({"target_port": 1, "path": "/api/"}), Actor::Agent).unwrap_err();
        assert!(err.contains("already shared"), "{err}");
        assert!(plan(json!({"target_port": 1, "path": "/api/"}), Actor::User).unwrap().unwrap().contains("/api"));
        assert_eq!(plan(json!({"target_port": 1, "path": "/api/v2"}), Actor::Agent).unwrap(), None);
        let slashed = parsed(r#"{"TCP": {"443": {"HTTPS": true}}, "Web": {"laptop.tail1234.ts.net:443": {"Handlers": {"/docs/": {"Proxy": "http://127.0.0.1:3000"}}}}}"#);
        assert!(plan_add(&slashed, &add_req(json!({"target_port": 1, "path": "/docs"})).validate().unwrap(), Actor::Agent).is_err());
        // A public port is off limits for everybody: anything added there would be public.
        let err = plan(json!({"target_port": 1, "external_port": 8443, "path": "/x"}), Actor::User).unwrap_err();
        assert!(err.contains("Funnel"), "{err}");
        // Mixing kinds on one port.
        let err = plan(json!({"mode": "tcp", "target_port": 1, "external_port": 443}), Actor::User).unwrap_err();
        assert!(err.contains("already carries a HTTPS"), "{err}");
        let err = plan(json!({"mode": "http", "target_port": 1, "external_port": 5432}), Actor::User).unwrap_err();
        assert!(err.contains("already carries a TCP"), "{err}");
        // A foreground session owns its port.
        let fg = parsed(FOREGROUND);
        let err = plan_add(&fg, &add_req(json!({"target_port": 1, "external_port": 9000})).validate().unwrap(), Actor::User).unwrap_err();
        assert!(err.contains("running `tailscale serve` session"), "{err}");
    }

    #[test]
    fn removal_planning() {
        let p = parsed(FULL);
        let r = |j: Value| serde_json::from_value::<EntryRef>(j).unwrap().validate().unwrap();
        assert_eq!(plan_remove(&p, &r(json!({"mode": "https", "port": 443, "path": "/api"})), Actor::Agent).unwrap().url, "https://laptop.tail1234.ts.net/api");
        assert!(plan_remove(&p, &r(json!({"mode": "https", "port": 443, "path": "/nope"})), Actor::User).unwrap_err().contains("no longer exists"));
        // Public entries: the user may remove them (that only reduces exposure); agents may not.
        assert!(plan_remove(&p, &r(json!({"mode": "https", "port": 8443})), Actor::User).is_ok());
        assert!(plan_remove(&p, &r(json!({"mode": "https", "port": 8443})), Actor::Agent).unwrap_err().contains("public"));
        let fg = parsed(FOREGROUND);
        assert!(plan_remove(&fg, &r(json!({"mode": "https", "port": 9000})), Actor::User).unwrap_err().contains("session"));
    }

    #[test]
    fn funnel_planning_requires_the_exact_public_url() {
        let p = parsed(FULL);
        let r = |j: Value| serde_json::from_value::<EntryRef>(j).unwrap().validate().unwrap();
        let root = r(json!({"mode": "https", "port": 443}));
        let url = "https://laptop.tail1234.ts.net";

        let args = plan_funnel(&p, &root, true, Some(url)).unwrap();
        assert_eq!(args, ["funnel", "--yes", "--bg", "--https=443", "http://127.0.0.1:3000"]);
        // A path mount keeps its path and the backend path of its target.
        let api = r(json!({"mode": "https", "port": 443, "path": "/api"}));
        let args = plan_funnel(&p, &api, true, Some("https://laptop.tail1234.ts.net/api")).unwrap();
        assert_eq!(args, ["funnel", "--yes", "--bg", "--https=443", "--set-path=/api", "http://localhost:4000/v1"]);

        for wrong in [None, Some(""), Some("https://laptop.tail1234.ts.net/"), Some("https://evil.example.com"), Some("laptop.tail1234.ts.net")] {
            let err = plan_funnel(&p, &root, true, wrong).unwrap_err();
            assert!(err.contains("Confirmation does not match"), "{wrong:?}: {err}");
        }
        // Not possible for files, plain HTTP, TCP, or a port Funnel does not support.
        assert!(plan_funnel(&p, &r(json!({"mode": "https", "port": 443, "path": "/files"})), true, Some("https://laptop.tail1234.ts.net/files")).is_err());
        assert!(plan_funnel(&p, &r(json!({"mode": "tcp", "port": 5432})), true, Some("x")).is_err());
        assert!(plan_funnel(&p, &r(json!({"mode": "https", "port": 7777})), true, Some("x")).unwrap_err().contains("no longer exists"));
        // Already public / not public.
        let public = r(json!({"mode": "https", "port": 8443}));
        assert!(plan_funnel(&p, &public, true, Some("https://laptop.tail1234.ts.net:8443")).unwrap_err().contains("already public"));
        assert!(plan_funnel(&p, &root, false, None).unwrap_err().contains("not public"));
        // Switching off re-applies the share as tailnet-only and needs no confirmation.
        let args = plan_funnel(&p, &public, false, None).unwrap();
        assert_eq!(args, ["serve", "--yes", "--bg", "--https=8443", "https+insecure://127.0.0.1:9443"]);
    }

    #[test]
    fn cli_errors_become_plain_advice() {
        let https = friendly_error("Funnel not available; HTTPS must be enabled. See https://tailscale.com/s/https.");
        assert!(https.starts_with("HTTPS certificates are not enabled") && https.ends_with("https://tailscale.com/s/https"), "{https}");
        let attr = friendly_error("Funnel not available; \"funnel\" node attribute not set. See https://tailscale.com/s/no-funnel.");
        assert!(attr.contains("\"funnel\" node attribute") && attr.contains("nodeAttrs") && attr.ends_with("https://tailscale.com/s/no-funnel"), "{attr}");
        let serve = friendly_error("\nServe is not enabled on your tailnet.\nTo enable, visit:\n\n         https://login.tailscale.com/f/serve?node=n123\n");
        assert!(serve.contains("Serve is not enabled") && serve.ends_with("https://login.tailscale.com/f/serve?node=n123"), "{serve}");
        let funnel = friendly_error("Funnel is not enabled on your tailnet. To enable, visit: https://login.tailscale.com/f/funnel?node=n1");
        assert!(funnel.contains("node attribute"), "{funnel}");
        assert!(friendly_error("Access denied: serve config denied\nUse 'sudo tailscale serve' or 'tailscale set --operator=$USER'").contains("operator permission"));
        assert!(friendly_error("error: cannot serve web; already serving TCP on port 443").contains("already in use"));
        assert!(friendly_error("failed to remove web serve: handler for \"/api\" does not exist").contains("no longer exists"));
        assert!(friendly_error("`tailscale serve` timed out after 30s").contains("did not finish"));
        assert!(friendly_error("Failed to spawn '/usr/bin/tailscale': No such file. Is Tailscale installed?").contains("could not be started"));
        assert!(friendly_error("Tailscale is stopped.").contains("not connected"));
        assert!(friendly_error("ports must be 443, 8443 or 10000").contains("443, 8443 and 10000"));
        // Unknown text passes through, trimmed to one line; an empty message still says something.
        assert_eq!(friendly_error("  something\n  odd  "), "something odd");
        assert!(friendly_error("").contains("without a message"));
        assert!(friendly_error(&"x ".repeat(400)).chars().count() <= 301);
    }

    #[test]
    fn only_tailscale_links_are_passed_on() {
        assert_eq!(help_url("visit https://login.tailscale.com/f/serve?node=1."), Some("https://login.tailscale.com/f/serve?node=1".into()));
        assert_eq!(help_url("see https://evil.example.com/x and https://tailscale.com/s/https)"), Some("https://tailscale.com/s/https".into()));
        assert_eq!(help_url("https://login.tailscale.com.evil.example/x"), None);
        assert_eq!(help_url("no link"), None);
    }

    #[test]
    fn agent_view_hides_ui_fields_and_marks_public() {
        let v = agent_view(&make_view(&parsed(FULL), "1.106.4", None));
        let entries = v["entries"].as_array().unwrap();
        assert_eq!(entries.len(), 9);
        let public: Vec<&Value> = entries.iter().filter(|e| e["public"] == true).collect();
        assert_eq!(public.len(), 1);
        assert_eq!(public[0]["external_port"], 8443);
        assert!(entries[0].get("funnel_blocked").is_none());
        assert_eq!(v["public_entries"], 1);
    }
}

/// Runs the whole read-plan-write-verify flow against a stateful stand-in for the `tailscale`
/// binary (a small Python script that keeps a ServeConfig in a file and records every call). It
/// checks our orchestration and the exact argument lists; it cannot prove the real CLI agrees,
/// which is why the real command syntax is documented as verified only where it was run.
#[cfg(all(test, unix))]
mod shim_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    const SHIM: &str = r#"#!/usr/bin/env python3
import json, os, sys
d = os.path.dirname(os.path.abspath(__file__))
args = sys.argv[1:]
with open(os.path.join(d, "calls.log"), "a") as f:
    f.write(json.dumps(args) + "\n")
state_path = os.path.join(d, "state.json")
host = "laptop.tail1234.ts.net"
def load():
    try:
        return json.load(open(state_path))
    except Exception:
        return {}
def save(s):
    json.dump(s, open(state_path, "w"))
def fail(msg):
    sys.stderr.write(msg + "\n"); sys.exit(1)
if args[:1] == ["version"]:
    vf = os.path.join(d, "version.txt")
    print(open(vf).read().strip() if os.path.exists(vf) else "1.106.4"); print("  tailscale commit: shim"); sys.exit(0)
if args[:1] == ["status"]:
    print(json.dumps({"BackendState": "Running", "Self": {"ID": "n1", "PublicKey": "k", "HostName": "laptop", "DNSName": host + ".", "OS": "linux"}})); sys.exit(0)
if args[:2] == ["serve", "status"]:
    s = load(); print(json.dumps(s) if s else "{}"); sys.exit(0)
if args[:2] == ["serve", "reset"]:
    save({}); sys.exit(0)
if os.path.exists(os.path.join(d, "fail.txt")):
    fail(open(os.path.join(d, "fail.txt")).read())
cmd, rest = args[0], args[1:]
opts = {}; pos = []
for a in rest:
    if a.startswith("--"):
        k, _, v = a[2:].partition("="); opts[k] = v
    else:
        pos.append(a)
mode = next(k for k in ("https", "http", "tcp", "tls-terminated-tcp") if k in opts)
port = opts[mode]; path = opts.get("set-path", "/")
s = load(); s.setdefault("TCP", {}); s.setdefault("Web", {}); s.setdefault("AllowFunnel", {})
hp = host + ":" + port
if pos and pos[-1] == "off":
    if mode in ("https", "http"):
        h = s["Web"].get(hp, {}).get("Handlers", {})
        if path not in h: fail('failed to remove web serve: handler for "%s" does not exist' % path)
        del h[path]
        if not h:
            s["Web"].pop(hp, None); s["TCP"].pop(port, None); s["AllowFunnel"].pop(hp, None)
    else:
        s["TCP"].pop(port, None)
else:
    target = pos[-1]
    if cmd == "funnel" and int(port) not in (443, 8443, 10000): fail("ports must be 443, 8443 or 10000")
    if mode in ("https", "http"):
        s["TCP"][port] = {"HTTPS": True} if mode == "https" else {"HTTP": True}
        s["Web"].setdefault(hp, {"Handlers": {}})["Handlers"][path] = {"Proxy": target}
        if cmd == "funnel": s["AllowFunnel"][hp] = True
        elif not os.path.exists(os.path.join(d, "keep_funnel")): s["AllowFunnel"].pop(hp, None)
    else:
        e = {"TCPForward": target.replace("tcp://", "")}
        if mode == "tls-terminated-tcp": e["TerminateTLS"] = host
        s["TCP"][port] = e
save(s)
"#;

    struct Dir(std::path::PathBuf);
    impl Dir {
        fn calls(&self) -> Vec<Vec<String>> {
            std::fs::read_to_string(self.0.join("calls.log"))
                .unwrap_or_default()
                .lines()
                .map(|l| serde_json::from_str(l).unwrap())
                .collect()
        }
        fn writes(&self) -> Vec<Vec<String>> {
            self.calls().into_iter().filter(|c| c[0] == "serve" && c.get(1).map(String::as_str) != Some("status") || c[0] == "funnel").collect()
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn install_shim() -> Dir {
        let dir = std::env::temp_dir().join(format!("tsm-serve-shim-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let bin = dir.join("tailscale");
        std::fs::write(&bin, SHIM).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        *crate::tailscale::TEST_CLI.lock() = Some(bin.to_string_lossy().into_owned());
        Dir(dir)
    }

    fn eref(j: Value) -> EntryRef {
        serde_json::from_value(j).unwrap()
    }

    #[tokio::test]
    async fn add_remove_funnel_and_reset_flow_against_a_stand_in_cli() {
        let _turn = crate::tailscale::TEST_CLI_TURN.lock().await;
        let dir = install_shim();
        let logger = DebugLogger::new(50);
        let req = |j: Value| serde_json::from_value::<AddRequest>(j).unwrap();

        // Empty to begin with.
        let v = view(None, &logger).await.unwrap();
        assert!(v.entries.is_empty());
        assert_eq!(v.cli_version, "1.106.4");

        // Add a proxy.
        let v = add(&req(json!({"target_port": 3000})), Actor::User, None, &logger).await.unwrap();
        assert_eq!(v.entries.len(), 1);
        assert_eq!(v.entries[0].url, "https://laptop.tail1234.ts.net");
        assert_eq!(v.notice.as_deref(), Some("Sharing https://laptop.tail1234.ts.net on your tailnet."));
        assert_eq!(dir.writes().last().unwrap(), &["serve", "--yes", "--bg", "--https=443", "http://127.0.0.1:3000"]);

        // A second path, a TCP forward and one on an odd port.
        add(&req(json!({"target_port": 4000, "path": "/api"})), Actor::User, None, &logger).await.unwrap();
        let v = add(&req(json!({"mode": "tcp", "target_port": 5432})), Actor::User, None, &logger).await.unwrap();
        assert_eq!(v.entries.len(), 3);
        assert_eq!(v.entries.iter().find(|e| e.mode == Mode::Tcp).unwrap().url, "laptop.tail1234.ts.net:5432");

        // Conflicts never reach the CLI.
        let before = dir.writes().len();
        let err = add(&req(json!({"mode": "tcp", "target_port": 1, "external_port": 443})), Actor::User, None, &logger).await.unwrap_err();
        assert!(err.contains("already carries"), "{err}");
        let err = add(&req(json!({"target_port": 1, "path": "/api"})), Actor::Agent, None, &logger).await.unwrap_err();
        assert!(err.contains("already shared"), "{err}");
        let err = add(&req(json!({"target_port": 1, "target_host": "10.0.0.5"})), Actor::User, None, &logger).await.unwrap_err();
        assert!(err.contains("local services"), "{err}");
        assert_eq!(dir.writes().len(), before, "refused requests must not run the CLI");

        // Funnel needs the exact URL; without it nothing runs.
        let root = eref(json!({"mode": "https", "port": 443}));
        let err = set_funnel(&root, true, Some("https://wrong.example.com"), None, &logger).await.unwrap_err();
        assert!(err.contains("Confirmation does not match"), "{err}");
        assert_eq!(dir.writes().len(), before);

        // An agent cannot touch a public port; the user can enable it with the right URL.
        let v = set_funnel(&root, true, Some("https://laptop.tail1234.ts.net"), None, &logger).await.unwrap();
        assert!(v.entries.iter().filter(|e| e.port == 443).all(|e| e.public), "Funnel applies to the whole port");
        assert_eq!(v.public_count, 2);
        assert_eq!(dir.writes().last().unwrap(), &["funnel", "--yes", "--bg", "--https=443", "http://127.0.0.1:3000"]);
        let err = add(&req(json!({"target_port": 1, "path": "/more"})), Actor::Agent, None, &logger).await.unwrap_err();
        assert!(err.contains("Funnel"), "{err}");
        let err = remove(&eref(json!({"mode": "https", "port": 443, "path": "/api"})), Actor::Agent, None, &logger).await.unwrap_err();
        assert!(err.contains("public"), "{err}");

        // Back to tailnet-only.
        let v = set_funnel(&root, false, None, None, &logger).await.unwrap();
        assert_eq!(v.public_count, 0);
        assert_eq!(dir.writes().last().unwrap(), &["serve", "--yes", "--bg", "--https=443", "http://127.0.0.1:3000"]);

        // If the CLI left Funnel on after "make private", we say so loudly instead of reporting success.
        let v = set_funnel(&root, true, Some("https://laptop.tail1234.ts.net"), None, &logger).await.unwrap();
        assert_eq!(v.public_count, 2);
        std::fs::write(dir.0.join("keep_funnel"), "1").unwrap();
        let err = set_funnel(&root, false, None, None, &logger).await.unwrap_err();
        assert!(err.contains("STILL PUBLIC"), "{err}");
        std::fs::remove_file(dir.0.join("keep_funnel")).unwrap();

        // Remove one entry, then reset everything.
        let v = remove(&eref(json!({"mode": "tcp", "port": 5432})), Actor::User, None, &logger).await.unwrap();
        assert!(v.entries.iter().all(|e| e.mode != Mode::Tcp));
        assert_eq!(dir.writes().last().unwrap(), &["serve", "--yes", "--tcp=5432", "off"]);
        let err = remove(&eref(json!({"mode": "tcp", "port": 5432})), Actor::User, None, &logger).await.unwrap_err();
        assert!(err.contains("no longer exists"), "{err}");
        let v = reset(None, &logger).await.unwrap();
        assert!(v.entries.is_empty());
        assert_eq!(dir.writes().last().unwrap(), &["serve", "reset"]);
        assert_eq!(std::fs::read_to_string(dir.0.join("state.json")).unwrap().trim(), "{}");

        // CLI failures are translated.
        std::fs::write(dir.0.join("fail.txt"), "Funnel not available; \"funnel\" node attribute not set. See https://tailscale.com/s/no-funnel.").unwrap();
        let err = add(&req(json!({"target_port": 3000})), Actor::User, None, &logger).await.unwrap_err();
        assert!(err.contains("node attribute"), "{err}");
        std::fs::write(dir.0.join("fail.txt"), "Access denied: serve config denied").unwrap();
        let err = add(&req(json!({"target_port": 3000})), Actor::User, None, &logger).await.unwrap_err();
        assert!(err.contains("operator permission"), "{err}");

        // A too-old client is refused before anything runs.
        std::fs::remove_file(dir.0.join("fail.txt")).unwrap();
        std::fs::write(dir.0.join("version.txt"), "1.52.1").unwrap();
        let before = dir.writes().len();
        let err = add(&req(json!({"target_port": 3000})), Actor::User, None, &logger).await.unwrap_err();
        assert!(err.contains("1.60.0 or newer"), "{err}");
        assert_eq!(dir.writes().len(), before);

        *crate::tailscale::TEST_CLI.lock() = None;
    }
}

/// Real-CLI check, tailnet-only and loopback-only (plain HTTP on a high port, so no certificates are
/// needed). Refuses to run unless nothing is shared yet, and always removes what it added.
///   cargo test live_serve -- --ignored --nocapture
#[cfg(test)]
mod live_tests {
    use super::*;

    #[tokio::test]
    #[ignore = "changes real Tailscale Serve state; needs a running daemon and an empty serve config"]
    async fn live_serve_add_list_remove() {
        let logger = DebugLogger::new(50);
        let before = view(None, &logger).await.expect("read serve config");
        assert!(before.entries.is_empty(), "refusing to touch a device that already shares something");
        println!("cli {}", before.cli_version);

        let req: AddRequest = serde_json::from_value(json!({"mode": "http", "target_port": 18765, "external_port": 18080})).unwrap();
        let added = add(&req, Actor::User, None, &logger).await;
        // Always clean up, whatever happened above.
        let removed = remove(&EntryRef { mode: Mode::Http, port: 18080, path: None }, Actor::User, None, &logger).await;
        let after = view(None, &logger).await.expect("read serve config");
        println!("added: {added:?}\nremoved: {removed:?}");
        let added = added.expect("add");
        assert_eq!(added.entries.len(), 1);
        assert_eq!(added.entries[0].target, "http://127.0.0.1:18765");
        assert!(!added.entries[0].public);
        removed.expect("remove");
        assert!(after.entries.is_empty(), "serve config must be empty again");
    }
}
