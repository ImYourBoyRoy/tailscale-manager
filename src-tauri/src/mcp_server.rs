// ./src-tauri/src/mcp_server.rs
/*
 * Embedded MCP (Model Context Protocol) & HTTP API Server
 * Runs a local server on 127.0.0.1:46382 allowing AI models and external agents to query status and manage Tailscale.
 *
 * Security model (the endpoint can reconfigure the machine's VPN, so it is locked down):
 *  - Bound to loopback only.
 *  - Every request must carry `Authorization: Bearer <token>`; the token is random, persisted with 0600
 *    permissions in the app config directory, and shown inside the app.
 *  - Requests with an `Origin` header are rejected (browsers always send one cross-origin), and the
 *    `Host` header must be a loopback name:port (blocks DNS rebinding). No CORS headers are emitted.
 */

use crate::admin::AgentAdmin;
use crate::admin_logic;
use crate::agent_activity::{self, ActivityLog};
use crate::agent_controls::{self, ControlStore};
use crate::agent_schema;
use crate::agent_tools;
use crate::debug_logger::{DebugLogger, LogLevel};
use crate::mcp_guide;
use crate::tailscale::{TailscaleCli, TailscaleUpOptions, validate_target};
use axum::{
    Json, Router,
    extract::{Request, State},
    http::{StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::get,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

pub const MCP_PORT: u16 = 46382;
/// Requests from one stdio client that may be running or waiting at once; more are read when one finishes.
const MAX_IN_FLIGHT: usize = 16;
const BIND_RETRY: std::time::Duration = std::time::Duration::from_secs(10);
const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");
const PROTOCOL_VERSION: &str = "2025-06-18";
/// Protocol revisions this server speaks. 2025-03-26 is left out on purpose: it requires JSON-RPC batching.
const SUPPORTED_PROTOCOLS: [&str; 3] = ["2025-11-25", PROTOCOL_VERSION, "2024-11-05"];

/// The revision to answer `initialize` with: the client's own when supported, otherwise ours.
fn negotiate_protocol(params: &Value) -> &'static str {
    let asked = params.get("protocolVersion").and_then(|v| v.as_str()).unwrap_or("");
    SUPPORTED_PROTOCOLS.into_iter().find(|v| *v == asked).unwrap_or(PROTOCOL_VERSION)
}

/// Tool names split by their `readOnlyHint`, read from the one real tool list so this summary cannot drift.
pub(crate) fn tool_names(read_only: bool) -> Vec<String> {
    tool_definitions()
        .as_array()
        .map(|a| a.iter().filter(|t| t["annotations"]["readOnlyHint"] == read_only).filter_map(|t| t["name"].as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

/// Whether the HTTP listener is up; a taken port must be visible to the user, not just in a log.
#[derive(Debug, Clone, Default, Serialize)]
pub struct ListenStatus {
    pub listening: bool,
    pub error: Option<String>,
}

#[derive(Clone)]
pub struct McpState {
    pub logger: DebugLogger,
    token: Arc<parking_lot::RwLock<String>>,
    /// Where the token is kept (none in stdio mode and tests, which need no file).
    token_file: Option<PathBuf>,
    listen: Arc<parking_lot::Mutex<ListenStatus>>,
    /// The agent-facing admin layer (absent when it cannot be set up, e.g. no app data folder).
    admin: Option<AgentAdmin>,
    /// What the person allows agents to do (read-only mode, switched-off tools).
    controls: ControlStore,
    /// A short record of what agents did.
    activity: ActivityLog,
    /// Held while a tool changes something, so two changes never overlap (see `takes_turns`).
    changes: Arc<tokio::sync::Mutex<()>>,
}

impl McpState {
    pub fn new(logger: DebugLogger, config_dir: Option<PathBuf>) -> Self {
        let token = load_or_create_token(config_dir.as_ref(), &logger);
        Self {
            logger,
            token: Arc::new(parking_lot::RwLock::new(token)),
            token_file: config_dir.map(|d| d.join("mcp-token")),
            listen: Arc::new(parking_lot::Mutex::new(ListenStatus::default())),
            admin: None,
            controls: ControlStore::new(None),
            activity: ActivityLog::new(None),
            changes: Arc::default(),
        }
    }

    /// Stores the agent controls and activity record in `dir` (the app data folder, shared with a `--mcp-stdio` process).
    pub fn with_agent_files(mut self, dir: PathBuf) -> Self {
        self.controls = ControlStore::new(Some(dir.join("agent-controls.json")));
        self.activity = ActivityLog::new(Some(dir.join("agent-activity.jsonl")));
        self
    }

    /// Makes the window's copy of the controls the truth from now on: an outside edit of the file is undone (see `ControlStore`).
    pub fn guard_controls(mut self) -> Self {
        self.controls = self.controls.guarding();
        self
    }

    pub fn controls(&self) -> &ControlStore {
        &self.controls
    }

    /// The controls to apply right now. When the store found its file altered, that is put in the activity record
    /// (whether or not this call is itself recorded: the person should hear about it).
    pub fn controls_now(&self) -> agent_controls::AgentControls {
        let c = self.controls.get();
        if self.controls.take_tamper() {
            self.activity.record(&agent_activity::Entry {
                time_ms: agent_activity::now_ms(),
                tool: "agent-controls.json".to_string(),
                write: false,
                outcome: agent_activity::Outcome::Altered,
                arg_names: Vec::new(),
                note: "The agent settings file was changed outside the app, so the app put its own settings back.".to_string(),
            });
        }
        c
    }

    pub fn activity(&self) -> &ActivityLog {
        &self.activity
    }

    /// Attaches the admin layer (what an agent may do through the Tailscale API; see `admin.rs`).
    pub fn with_admin(mut self, admin: AgentAdmin) -> Self {
        self.admin = Some(admin);
        self
    }

    pub fn listen_status(&self) -> ListenStatus {
        self.listen.lock().clone()
    }

    fn set_listen(&self, listening: bool, error: Option<String>) {
        *self.listen.lock() = ListenStatus { listening, error };
    }

    pub fn token(&self) -> String {
        self.token.read().clone()
    }

    /// Replaces the token: every agent still using the old one is refused from the next request on. The new token
    /// is saved first, so a failure leaves the old one working instead of one that is gone after a restart.
    pub fn rotate_token(&self) -> Result<(), String> {
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).map_err(|e| format!("Could not create a new token: {e}"))?;
        let next = hex(&bytes);
        if let Some(path) = &self.token_file {
            let tmp = path.with_extension("tmp");
            write_private_file(&tmp, &next).and_then(|()| std::fs::rename(&tmp, path)).map_err(|e| format!("Could not save the new token: {e}"))?;
        }
        *self.token.write() = next;
        self.logger.log(None, LogLevel::Info, "MCPServer", "The agent token was replaced; the old one no longer works", None);
        Ok(())
    }
}

#[derive(Debug, Deserialize)]
pub struct JsonRpcRequest {
    #[allow(dead_code)]
    pub jsonrpc: Option<String>,
    pub id: Option<Value>,
    pub method: String,
    pub params: Option<Value>,
}

#[derive(Debug, Serialize)]
pub struct JsonRpcResponse {
    pub jsonrpc: String,
    pub id: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<Value>,
}

pub struct McpServer;

fn build_router(state: McpState) -> Router {
    let protected = Router::new()
        .route("/mcp", get(handle_root).post(handle_jsonrpc))
        .route("/api/status", get(handle_api_status))
        .route("/api/peers", get(handle_api_peers))
        .route_layer(middleware::from_fn_with_state(state.clone(), guard));

    Router::new()
        .route("/", get(handle_root_public))
        .merge(protected)
        .with_state(state)
}

impl McpServer {
    pub fn start(state: McpState, port: u16) {
        tauri::async_runtime::spawn(async move {
            let app = build_router(state.clone());

            let addr = SocketAddr::from(([127, 0, 0, 1], port));
            state.logger.log(
                None,
                LogLevel::Info,
                "MCPServer",
                &format!("Starting embedded MCP HTTP & API server on http://{}", addr),
                None,
            );

            // A taken port is often temporary (the previous copy still closing after an update), so keep trying.
            let mut reported = false;
            let listener = loop {
                match tokio::net::TcpListener::bind(addr).await {
                    Ok(l) => break l,
                    Err(e) => {
                        state.set_listen(false, Some(format!("Port {} is unavailable ({}). Is another copy of the app running?", port, e)));
                        if !reported {
                            reported = true;
                            state.logger.log(
                                None,
                                LogLevel::Error,
                                "MCPServer",
                                &format!("Failed to bind MCP server to port {}: {}. Trying again every {} s", port, e, BIND_RETRY.as_secs()),
                                None,
                            );
                        }
                        tokio::time::sleep(BIND_RETRY).await;
                    }
                }
            };
            state.set_listen(true, None);
            if reported {
                state.logger.log(None, LogLevel::Info, "MCPServer", &format!("Port {} is free again; the MCP server is up", port), None);
            }
            if let Err(e) = axum::serve(listener, app).await {
                state.set_listen(false, Some(format!("MCP server stopped: {}", e)));
                state.logger.log(None, LogLevel::Error, "MCPServer", &format!("MCP Server runtime error: {}", e), None);
            }
        });
    }
}

// ---------------------------------------------------------------------------
// Authentication / request hygiene
// ---------------------------------------------------------------------------

fn load_or_create_token(config_dir: Option<&PathBuf>, logger: &DebugLogger) -> String {
    let path = config_dir.map(|d| d.join("mcp-token"));

    if let Some(p) = &path
        && let Ok(existing) = std::fs::read_to_string(p) {
            let existing = existing.trim().to_string();
            if existing.len() >= 32 {
                // A token file created by an older build or by hand may be too open: tighten it.
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o600));
                }
                return existing;
            }
        }

    let mut bytes = [0u8; 32];
    if getrandom::fill(&mut bytes).is_err() {
        // Extremely unlikely. std's RandomState is itself seeded from OS entropy, so derive bytes from it.
        logger.log(
            None,
            LogLevel::Warn,
            "MCPServer",
            "getrandom failed; deriving the MCP token from std RandomState instead",
            None,
        );
        use std::hash::{BuildHasher, Hasher};
        for chunk in bytes.chunks_mut(8) {
            let mut h = std::collections::hash_map::RandomState::new().build_hasher();
            h.write_usize(std::process::id() as usize);
            chunk.copy_from_slice(&h.finish().to_le_bytes()[..chunk.len()]);
        }
    }
    let token = hex(&bytes);

    if let Some(p) = &path {
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Err(e) = write_private_file(p, &token) {
            logger.log(
                None,
                LogLevel::Warn,
                "MCPServer",
                &format!("Could not persist MCP token to {}: {}", p.display(), e),
                None,
            );
        }
    }

    token
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Creates the file owner-readable only from the start (no window where it is world-readable).
pub(crate) fn write_private_file(path: &std::path::Path, contents: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(path)?.write_all(contents.as_bytes())
}

/// Constant-time byte comparison so token checks do not leak length-prefix timing.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b.iter()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn host_is_loopback(host: &str) -> bool {
    let host = host.trim().to_ascii_lowercase();
    // Strip an optional :port. DNS-rebinding defence depends on the hostname, not the port.
    let name = match host.rsplit_once(':') {
        Some((n, port)) if !n.is_empty() && port.chars().all(|c| c.is_ascii_digit()) => n,
        _ => host.as_str(),
    };
    matches!(name, "127.0.0.1" | "localhost" | "[::1]")
}

fn deny(status: StatusCode, msg: &str) -> Response {
    (status, Json(json!({ "success": false, "error": msg }))).into_response()
}

async fn guard(State(state): State<McpState>, req: Request, next: Next) -> Response {
    let headers = req.headers();

    if headers.contains_key(header::ORIGIN) {
        return deny(
            StatusCode::FORBIDDEN,
            "Cross-origin (browser) requests are not allowed",
        );
    }

    let host_ok = headers
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .map(host_is_loopback)
        .unwrap_or(false);
    if !host_ok {
        return deny(StatusCode::FORBIDDEN, "Invalid Host header");
    }

    let supplied = headers
        .get(header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or("");
    if !constant_time_eq(supplied.as_bytes(), state.token().as_bytes()) {
        state.logger.log(
            None,
            LogLevel::Warn,
            "MCPServer",
            "Rejected MCP request with missing or invalid bearer token",
            None,
        );
        return deny(
            StatusCode::UNAUTHORIZED,
            "Missing or invalid bearer token (see the AI agents page)",
        );
    }

    next.run(req).await
}

// ---------------------------------------------------------------------------
// HTTP handlers
// ---------------------------------------------------------------------------

/// Unauthenticated liveness probe; reveals nothing about the tailnet.
async fn handle_root_public() -> impl IntoResponse {
    Json(json!({
        "name": "Tailscale Manager MCP Server",
        "version": SERVER_VERSION,
        "status": "online",
        "auth": "Authorization: Bearer <token> required for /mcp and /api/*"
    }))
}

/// `GET /mcp`. An MCP client asking for a server-to-client event stream must get 405 when there is none (the
/// protocol says so; a 200 with something else makes strict clients fail). Anyone else gets a short summary.
async fn handle_root(headers: axum::http::HeaderMap) -> Response {
    let wants_stream = headers.get(header::ACCEPT).and_then(|v| v.to_str().ok()).is_some_and(|v| v.contains("text/event-stream"));
    if wants_stream {
        return (StatusCode::METHOD_NOT_ALLOWED, [(header::ALLOW, "POST")]).into_response();
    }
    Json(json!({
        "name": "Tailscale Manager MCP Server",
        "version": SERVER_VERSION,
        "status": "online",
        "endpoints": {
            "mcp_jsonrpc": "/mcp",
            "api_status": "/api/status",
            "api_peers": "/api/peers"
        },
        "read_tools": tool_names(true),
        "write_tools": tool_names(false),
    }))
    .into_response()
}

/// Runs a request to its end even when the client hangs up: a change that was started must finish and be recorded.
async fn to_the_end<T: Send + 'static>(work: impl Future<Output = T> + Send + 'static) -> Result<T, Response> {
    tokio::spawn(work).await.map_err(|_| deny(StatusCode::INTERNAL_SERVER_ERROR, "The request failed inside the app"))
}

/// A read-only tool as a plain HTTP endpoint: the same controls and the same activity record as over MCP.
async fn tool_as_api(state: McpState, tool: &'static str, field: &'static str) -> Response {
    match to_the_end(async move { run_tool(&state, tool, &json!({}), true).await }).await {
        Ok(Ok(result)) => Json(json!({ "success": true, field: result["structuredContent"] })).into_response(),
        Ok(Err(e)) => deny(if e.blocked { StatusCode::FORBIDDEN } else { StatusCode::INTERNAL_SERVER_ERROR }, &e.message),
        Err(response) => response,
    }
}

async fn handle_api_status(State(state): State<McpState>) -> Response {
    tool_as_api(state, "get_status", "status").await
}

async fn handle_api_peers(State(state): State<McpState>) -> Response {
    tool_as_api(state, "list_peers", "peers").await
}

async fn handle_jsonrpc(State(state): State<McpState>, Json(req): Json<JsonRpcRequest>) -> Response {
    match to_the_end(async move { dispatch(&state, req).await }).await {
        Ok(Some(resp)) => Json(resp).into_response(),
        // Notifications get no JSON-RPC response body.
        Ok(None) => StatusCode::ACCEPTED.into_response(),
        Err(response) => response,
    }
}

// ---------------------------------------------------------------------------
// JSON-RPC dispatch (shared by the HTTP endpoint and the in-app tool tester)
// ---------------------------------------------------------------------------

/// One tool entry. `read_only` becomes the standard MCP `readOnlyHint`, which the in-app tester also
/// uses to mark write tools, so the list lives here and nowhere else.
fn tool(name: &str, description: &str, properties: Value, required: &[&str], read_only: bool) -> Value {
    let mut schema = json!({ "type": "object", "properties": properties });
    if !required.is_empty() {
        schema["required"] = json!(required);
    }
    let mut entry = json!({
        "name": name,
        "description": description,
        "inputSchema": schema,
        "annotations": agent_schema::annotations(name, read_only)
    });
    if let Some(output) = agent_schema::output_schema(name) {
        entry["outputSchema"] = output;
    }
    entry
}

/// Every tool the server has, whatever the controls allow (the app page lists all of them to switch on and off).
pub(crate) fn tool_definitions() -> Value {
    json!([
        tool("get_status", "Get current Tailscale status, local IPs, active tailnet, and account details", json!({}), &[], true),
        tool(
            "list_peers",
            "List the other devices in the tailnet with online status, IPs, OS, and key expiry, keyed by node public key. This computer is not listed: it is `Self` in get_status. On a large tailnet narrow it with online_only or search.",
            json!({
                "online_only": { "type": "boolean", "description": "Leave out devices that are offline" },
                "search": { "type": "string", "description": "Only devices whose name, address, OS or tag contains this text" }
            }),
            &[],
            true,
        ),
        tool("run_netcheck", "Check this computer's network: UDP, IPv4, IPv6, NAT behaviour, and the latency to each relay (DERP) region in milliseconds, nearest first.", json!({}), &[], true),
        tool("get_logs", "Retrieve recent debug and query logs from the manager", json!({ "limit": { "type": "integer", "minimum": 1, "maximum": 500 } }), &[], true),
        tool("run_diagnostics", "Setup check of this computer: is the Tailscale command found, is the daemon running, is the user allowed to control it, is the client recent enough, and how to fix each problem. Read-only.", json!({}), &[], true),
        tool("get_derp_regions", "The Tailscale relay (DERP) regions: id, code and name. For the latency from this computer to each, use run_netcheck. Read-only.", json!({}), &[], true),
        tool("get_lock_status", "Whether Tailnet Lock is enabled for this tailnet and this device's lock state (tailscale lock status). Read-only.", json!({}), &[], true),
        tool("list_accounts", "List the Tailscale accounts signed in on this device (id, tailnet, login, which one is active)", json!({}), &[], true),
        tool(
            "get_prefs",
            "Read this device's Tailscale settings: accept subnet routes, DNS, advertised subnet routes and exit-node offer, exit node, LAN access, shields up, SSH, web client.",
            json!({}),
            &[],
            true,
        ),
        tool(
            "list_routes",
            "Subnet routes and exit nodes from this device's point of view: what it advertises, whether it accepts routes, and which peers route subnets or offer an exit node.",
            json!({}),
            &[],
            true,
        ),
        tool(
            "whois",
            "Which device and user owns a tailnet IP address, `ip:port` or name (tailscale whois).",
            json!({ "target": { "type": "string", "description": "A Tailscale IP such as 100.64.0.5, an ip:port, or a device name" } }),
            &["target"],
            true,
        ),
        tool(
            "ping",
            "Ping a device over Tailscale: latency and whether the path is direct or through a relay.",
            json!({ "target": { "type": "string", "description": "A Tailscale IP or device name" } }),
            &["target"],
            true,
        ),
        tool("get_serve_status", "What this device is sharing with Tailscale Serve (tailnet only) and Funnel (public internet).", json!({}), &[], true),
        tool(
            "get_serve_config",
            "Structured list of what this device shares with Tailscale Serve: for each entry its mode (https, http, tcp, tls-terminated-tcp), external_port, path, target, url and whether it is public through Funnel. Read this before serve_proxy or serve_remove.",
            json!({}),
            &[],
            true,
        ),
        tool("suggest_exit_node", "Tailscale's own recommendation for the best exit node right now (empty if none).", json!({}), &[], true),
        tool(
            "get_dns_status",
            "This device's DNS setup (tailscale dns status): whether it uses Tailscale DNS, MagicDNS and its suffix, resolvers, split-DNS routes, fallback resolvers and search domains. If the client's output format is not understood the raw text is returned in 'raw'.",
            json!({}),
            &[],
            true,
        ),
        tool(
            "get_metrics",
            "Traffic counters since the Tailscale service started: bytes per path (direct or relayed) and dropped packets. Useful when a connection is slow: a high relayed share means devices cannot reach each other directly.",
            json!({}),
            &[],
            true,
        ),
        tool(
            "list_drive_shares",
            "Folders this device shares with the tailnet (Taildrive), or why it cannot share any. Sharing a folder is done by the person in the app.",
            json!({}),
            &[],
            true,
        ),
        tool(
            "dns_query",
            "Look up a name through Tailscale's DNS resolver (tailscale dns query): response code, resolvers used and answers. Read-only.",
            json!({
                "name": { "type": "string", "description": "Name to look up, e.g. laptop.tail1234.ts.net or example.com" },
                "type": { "type": "string", "enum": ["A", "AAAA", "CNAME", "MX", "NS", "PTR", "SRV", "TXT"], "description": "Record type (default A)" }
            }),
            &["name"],
            true,
        ),
        tool(
            "connect",
            "WRITE: bring Tailscale online (tailscale up).",
            json!({ "exit_node": { "type": "string", "description": "Also route traffic through this exit node (IP or name)" } }),
            &[],
            false,
        ),
        tool("disconnect", "WRITE: disconnect Tailscale (tailscale down).", json!({}), &[], false),
        tool(
            "switch_account",
            "WRITE: switch the active Tailscale account (id from list_accounts, or login / tailnet name). Only one account is connected at a time.",
            json!({ "account": { "type": "string" } }),
            &["account"],
            false,
        ),
        tool(
            "set_exit_node",
            "WRITE: route traffic through an exit node (IP or name); pass an empty string to clear.",
            json!({ "exit_node": { "type": "string" } }),
            &["exit_node"],
            false,
        ),
        tool(
            "set_prefs",
            "WRITE: change this device's settings. Allowed: accept_routes, accept_dns, advertise_exit_node, exit_node_allow_lan_access, shields_up (booleans) and subnet_routes (the complete list of CIDR ranges to advertise; [] clears). Offered routes and exit-node status still need approval in the admin console. Other settings (SSH, hostname, updates) are changed in the app. The result reads the settings back and lists anything that did not apply.",
            json!({
                "accept_routes": { "type": "boolean" },
                "accept_dns": { "type": "boolean" },
                "advertise_exit_node": { "type": "boolean" },
                "exit_node_allow_lan_access": { "type": "boolean" },
                "shields_up": { "type": "boolean" },
                "subnet_routes": { "type": "array", "items": { "type": "string" }, "description": "e.g. [\"192.168.122.0/24\"]" }
            }),
            &[],
            false,
        ),
        tool(
            "serve_proxy",
            "WRITE: share a LOCAL service with the other devices on your tailnet (tailscale serve, tailnet only; this tool can never make anything public). Only localhost, 127.0.0.1 and [::1] targets are accepted. Defaults: mode https on external port 443 (80 for http, the target port for tcp), root path. Refuses to overwrite an existing entry or to use a port that is already shared publicly; remove or change those in the app. https mode needs HTTPS certificates enabled in the admin console.",
            json!({
                "target_port": { "type": "integer", "minimum": 1, "maximum": 65535, "description": "Port of the local service" },
                "target_host": { "type": "string", "enum": ["127.0.0.1", "localhost", "[::1]"], "description": "Default 127.0.0.1" },
                "target_scheme": { "type": "string", "enum": ["http", "https", "https+insecure"], "description": "How the local service speaks (web modes). Default http; https+insecure accepts a self-signed certificate" },
                "mode": { "type": "string", "enum": ["https", "http", "tcp", "tls-terminated-tcp"], "description": "How it is exposed on the tailnet. Default https" },
                "external_port": { "type": "integer", "minimum": 1, "maximum": 65535, "description": "Port on the tailnet side" },
                "path": { "type": "string", "description": "Mount path for https/http, e.g. /docs. Default: the root" }
            }),
            &["target_port"],
            false,
        ),
        tool(
            "serve_remove",
            "WRITE: stop sharing one entry from get_serve_config (identify it by mode, port and path). Refuses entries that are shared publicly or that belong to a running foreground serve session. There is no tool to remove everything or to manage public sharing; that is done in the app.",
            json!({
                "mode": { "type": "string", "enum": ["https", "http", "tcp", "tls-terminated-tcp"] },
                "port": { "type": "integer", "minimum": 1, "maximum": 65535, "description": "The entry's external_port" },
                "path": { "type": "string", "description": "The entry's path, for https/http entries that have one" }
            }),
            &["mode", "port"],
            false,
        ),
        tool(
            "send_file",
            "WRITE: send one file from this computer to another device on the tailnet (Taildrop). Off until the person switches it on in the app. Give the full path of a regular file inside the person's home folder; hidden files and folders, app data and files over 256 MB are refused. Say which file goes to which device before calling this.",
            json!({
                "path": { "type": "string", "description": "Full path of the file" },
                "target": { "type": "string", "description": "Device name or Tailscale IP" }
            }),
            &["path", "target"],
            false,
        ),
        tool(
            "list_admin_devices",
            "Devices of a tailnet read through the Tailscale API with the admin credential a person saved in the app: per device its tags, whether it is authorized, and its ADVERTISED versus APPROVED subnet routes and exit-node offer. Works for any signed-in account, connected or not. Needs 'read' turned on for that account (app: Accounts, Admin access).",
            json!({ "account": admin_account_property() }),
            &[],
            true,
        ),
        tool(
            "get_policy",
            "The tailnet's policy file (access controls) as text with comments kept, plus its ETag. Read through the Tailscale API; needs 'read' turned on for the account.",
            json!({ "account": admin_account_property() }),
            &[],
            true,
        ),
        tool(
            "validate_policy",
            "Ask Tailscale whether a policy file is valid and its tests pass, without changing anything. Needs 'read' turned on for the account.",
            json!({ "policy": admin_policy_property(), "account": admin_account_property() }),
            &["policy"],
            true,
        ),
        tool(
            "approve_routes",
            "WRITE: approve subnet routes or an exit-node offer that a device currently advertises. Only routes the device advertises are accepted (anything else is refused), approvals already in place are kept, nothing is ever revoked. Needs 'approve routes' turned on for the account.",
            json!({
                "device": { "type": "string", "description": "Host name, MagicDNS name, Tailscale address or node id" },
                "routes": { "type": "array", "items": { "type": "string" }, "description": "CIDR ranges the device advertises, e.g. [\"192.168.1.0/24\"]; 0.0.0.0/0 and ::/0 are the exit-node routes" },
                "account": admin_account_property()
            }),
            &["device", "routes"],
            false,
        ),
        tool(
            "propose_policy",
            "WRITE: file a policy change as PENDING. Tailscale validates it and a diff against the current policy is stored, but it is NOT applied: a person must review and approve it in the app window. There is no tool that applies a policy. Needs 'propose policy changes' turned on for the account.",
            json!({
                "policy": admin_policy_property(),
                "note": { "type": "string", "description": "Why, shown to the person who reviews it" },
                "account": admin_account_property()
            }),
            &["policy"],
            false,
        ),
    ])
}

fn admin_account_property() -> Value {
    json!({ "type": "string", "description": "Which account: its login name, tailnet name or account key (see list_accounts). Optional when only one account has this turned on." })
}

fn admin_policy_property() -> Value {
    json!({ "type": "string", "description": "The complete policy file (HuJSON or JSON text). Comments are kept when text is sent." })
}

fn text_result(text: String) -> Value {
    json!({ "content": [{ "type": "text", "text": text }] })
}

/// A result as readable JSON and as structured data.
fn json_of<T: Serialize + ?Sized>(v: &T) -> Value {
    agent_schema::json_result(serde_json::to_value(v).unwrap_or_default())
}

fn required_str<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    args.get(key)
        .and_then(|v| v.as_str())
        .ok_or_else(|| format!("Missing required string argument '{key}'"))
}

async fn call_tool(state: &McpState, name: &str, args: &Value) -> Result<Value, String> {
    match name {
        "get_status" => TailscaleCli::get_status(None, &state.logger)
            .await
            .map(|st| json_of(&st)),
        "list_peers" => TailscaleCli::get_status(None, &state.logger)
            .await
            .map(|st| json_of(&agent_tools::filter_peers(st.peer.unwrap_or_default(), args.get("online_only").and_then(|v| v.as_bool()).unwrap_or(false), optional_str(args, "search").unwrap_or("")))),
        "run_netcheck" => {
            let report = TailscaleCli::get_netcheck(None, &state.logger).await?;
            // Region names make the report readable; without them the ids still come through.
            let regions = TailscaleCli::get_derp_regions(None, &state.logger).await.unwrap_or_default();
            Ok(json_of(&agent_tools::netcheck_view(&report, &regions)))
        }
        "get_logs" => {
            let limit = args
                .get("limit")
                .and_then(|v| v.as_u64())
                .unwrap_or(100)
                .clamp(1, 500) as usize;
            let logs = state.logger.get_logs();
            let start = logs.len().saturating_sub(limit);
            Ok(json_of(&logs[start..]))
        }
        "run_diagnostics" => {
            // The keychain is only probed by the app window; leave that check out rather than report it falsely.
            // A server the agent started itself has no HTTP side to report on either.
            let d = if state.token_file.is_some() {
                crate::diagnostics::without(crate::diagnostics::run(None, &state.logger, state.listen_status(), None).await, &["keychain"])
            } else {
                crate::diagnostics::run_headless(&state.logger).await
            };
            Ok(json_of(&d))
        }
        "get_derp_regions" => TailscaleCli::get_derp_regions(None, &state.logger).await.map(|r| json_of(&r)),
        "get_lock_status" => TailscaleCli::lock_status(None, &state.logger).await.map(|t| agent_schema::raw_result(&t)),
        "get_prefs" => TailscaleCli::get_prefs(None, &state.logger)
            .await
            .map(|p| json_of(&agent_tools::prefs_view(&p))),
        "list_routes" => {
            let status = TailscaleCli::get_status(None, &state.logger).await?;
            let prefs = TailscaleCli::get_prefs(None, &state.logger).await?;
            Ok(json_of(&agent_tools::routes_view(&status, &prefs)))
        }
        "whois" => {
            let mut target = required_str(args, "target")?.to_string();
            // `tailscale whois` takes addresses only, so a device name is looked up first.
            if target.starts_with('-') {
                crate::tailscale::validate_target(&target, "whois target")?;
            }
            if !agent_tools::is_address(&target) {
                let status = TailscaleCli::get_status(None, &state.logger).await?;
                target = agent_tools::address_of(&status, &target)?;
            }
            TailscaleCli::whois(&target, None, &state.logger).await.map(|t| agent_schema::raw_result(&t))
        }
        "ping" => {
            let target = required_str(args, "target")?;
            TailscaleCli::ping_peer(target, None, &state.logger)
                .await
                .map(|p| json_of(&p))
        }
        "get_serve_status" => {
            let serve = TailscaleCli::serve_status(None, &state.logger).await.unwrap_or_else(|e| format!("unavailable: {e}"));
            let funnel = TailscaleCli::funnel_status(None, &state.logger).await.unwrap_or_else(|e| format!("unavailable: {e}"));
            Ok(json_of(&json!({ "serve": serve.trim(), "funnel": funnel.trim() })))
        }
        "get_serve_config" => crate::serve::view(None, &state.logger).await.map(|v| json_of(&crate::serve::agent_view(&v))),
        "serve_proxy" => {
            let req: crate::serve::AddRequest = serde_json::from_value(args.clone()).map_err(|e| format!("Invalid arguments: {e}"))?;
            let view = crate::serve::add(&req, crate::serve::Actor::Agent, None, &state.logger).await?;
            Ok(json_of(&json!({
                "result": view.notice,
                "tailnet_only": true,
                "config": crate::serve::agent_view(&view),
            })))
        }
        "serve_remove" => {
            let entry: crate::serve::EntryRef = serde_json::from_value(args.clone()).map_err(|e| format!("Invalid arguments: {e}"))?;
            let view = crate::serve::remove(&entry, crate::serve::Actor::Agent, None, &state.logger).await?;
            Ok(json_of(&json!({ "result": view.notice, "config": crate::serve::agent_view(&view) })))
        }
        "suggest_exit_node" => TailscaleCli::suggest_exit_node(None, &state.logger)
            .await
            .map(|n| json_of(&json!({ "suggested_exit_node": n }))),
        "get_dns_status" => TailscaleCli::dns_status(None, &state.logger)
            .await
            .map(|s| json_of(&s)),
        "get_metrics" => crate::metrics::read(None, &state.logger).await.map(|m| json_of(&m)),
        "list_drive_shares" => crate::drive::view(None, &state.logger)
            .await
            .map(|v| json_of(&json!({ "availability": v.availability, "shares": v.shares, "can_open_others": v.can_open, "address": v.address }))),
        "dns_query" => {
            let name = required_str(args, "name")?;
            let record_type = args.get("type").and_then(|v| v.as_str());
            TailscaleCli::dns_query(name, record_type, None, &state.logger)
                .await
                .map(|r| json_of(&r))
        }
        "set_prefs" => {
            let intent = agent_tools::Intent::parse(args)?;
            let current = TailscaleCli::get_prefs(None, &state.logger).await?;
            TailscaleCli::set(agent_tools::set_options(&intent, &current), None, &state.logger).await?;
            let after = TailscaleCli::get_prefs(None, &state.logger).await?;
            let warnings = agent_tools::mismatches(&intent, &after);
            let mut notes: Vec<&str> = Vec::new();
            if intent.needs_admin_approval() {
                notes.push("Offered subnet routes and exit-node status take effect only after approval in the admin console.");
            }
            Ok(json_of(&json!({
                "applied": intent.touched(),
                "warnings": warnings,
                "notes": notes,
                "prefs": agent_tools::prefs_view(&after),
            })))
        }
        "connect" => {
            let exit_node = match args.get("exit_node") {
                None | Some(Value::Null) => None,
                Some(v) => Some(v.as_str().ok_or("'exit_node' must be a string")?.trim()),
            };
            if let Some(node) = exit_node.filter(|n| !n.is_empty()) {
                validate_target(node, "exit node")?;
            }
            // The SSH server is the person's choice, exactly as in set_prefs.
            if args.get("ssh").is_some() {
                return Err("'ssh' cannot be changed through the agent interface. The person can switch Tailscale SSH on in the app (Settings).".to_string());
            }
            // Plain `tailscale up`: with any flag it refuses unless every other changed setting is repeated too.
            let said = TailscaleCli::up(TailscaleUpOptions::default(), None, &state.logger).await?;
            let Some(node) = exit_node else { return Ok(text_result(said)) };
            TailscaleCli::set_exit_node(node, None, &state.logger).await.map_err(|e| {
                format!("Tailscale is connected, but the exit node was NOT changed, so traffic does not go through the one you asked for: {e}")
            })?;
            Ok(text_result(if node.is_empty() { "Connected. No exit node is used.".to_string() } else { format!("Connected. The exit node is set to {node}.") }))
        }
        "list_accounts" => TailscaleCli::list_profiles(None, &state.logger)
            .await
            .map(|p| json_of(&p)),
        "switch_account" => {
            let account = args
                .get("account")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "Missing required string argument 'account'".to_string())?;
            TailscaleCli::switch_profile(account, None, &state.logger)
                .await
                .map(text_result)
        }
        "disconnect" => TailscaleCli::down(None, &state.logger)
            .await
            .map(text_result),
        "set_exit_node" => {
            let node = args
                .get("exit_node")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "Missing required string argument 'exit_node'".to_string())?;
            TailscaleCli::set_exit_node(node, None, &state.logger)
                .await
                .map(text_result)
        }
        "send_file" => {
            let target = required_str(args, "target")?;
            let file = agent_tools::sendable_file(required_str(args, "path")?, std::env::home_dir().as_deref())?;
            TailscaleCli::send_file(target, &file.path, None, &state.logger).await?;
            Ok(json_of(&json!({ "sent": file.name, "bytes": file.bytes, "target": target })))
        }
        "list_admin_devices" => {
            let out = admin_of(state)?.list_devices(optional_str(args, "account")).await?;
            Ok(json_of(&out))
        }
        "get_policy" => {
            let out = admin_of(state)?.get_policy(optional_str(args, "account")).await?;
            Ok(json_of(&out))
        }
        "validate_policy" => {
            let policy = admin_logic::policy_from_arg(args.get("policy").ok_or("Missing required argument 'policy'")?)?;
            let out = admin_of(state)?.validate_policy(optional_str(args, "account"), &policy).await?;
            Ok(json_of(&out))
        }
        "approve_routes" => {
            let device = required_str(args, "device")?;
            let routes: Vec<String> = args
                .get("routes")
                .and_then(|v| v.as_array())
                .ok_or("Missing required argument 'routes' (a list of CIDR strings)")?
                .iter()
                .map(|v| v.as_str().map(str::to_string).ok_or("'routes' must be a list of strings such as \"192.168.1.0/24\""))
                .collect::<Result<_, _>>()?;
            let out = admin_of(state)?.approve_routes(optional_str(args, "account"), device, &routes).await?;
            Ok(json_of(&out))
        }
        "propose_policy" => {
            let policy = admin_logic::policy_from_arg(args.get("policy").ok_or("Missing required argument 'policy'")?)?;
            let note = optional_str(args, "note").unwrap_or("");
            let out = admin_of(state)?.propose_policy(optional_str(args, "account"), &policy, note).await?;
            Ok(json_of(&out))
        }
        _ => Err(format!("Unknown tool name: {}", name)),
    }
}

fn optional_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(|v| v.as_str())
}

fn admin_of(state: &McpState) -> Result<&AgentAdmin, String> {
    state
        .admin
        .as_ref()
        .ok_or_else(|| "Admin access is not available in this mode (the app data folder could not be located).".to_string())
}

fn ok_response(id: Value, result: Value) -> JsonRpcResponse {
    JsonRpcResponse {
        jsonrpc: "2.0".to_string(),
        id,
        result: Some(result),
        error: None,
    }
}

fn err_response(id: Value, code: i64, message: String) -> JsonRpcResponse {
    JsonRpcResponse {
        jsonrpc: "2.0".to_string(),
        id,
        result: None,
        error: Some(json!({ "code": code, "message": message })),
    }
}

/// Whether a tool changes anything (`None` for a name that is not a tool).
fn tool_is_write(name: &str) -> Option<bool> {
    tool_definitions()
        .as_array()?
        .iter()
        .find(|t| t["name"] == name)
        .map(|t| t["annotations"]["readOnlyHint"] != true)
}

/// Tools that wait for each other: everything that changes a setting. Sending a file changes none and can take an
/// hour, so it must not hold up `disconnect`.
fn takes_turns(name: &str) -> bool {
    name != "send_file" && tool_is_write(name) == Some(true)
}

/// Why a tool did not run or failed; `blocked` when the person's controls refused it.
struct ToolError {
    blocked: bool,
    message: String,
}

/// Runs one tool under the person's controls and, when `record` is set, notes it in the activity record.
/// Refusals come back as tool errors so an agent reads them like any other failure.
async fn run_tool(state: &McpState, name: &str, args: &Value, record: bool) -> Result<Value, ToolError> {
    let Some(write) = tool_is_write(name) else {
        let message = format!("Unknown tool: {name}");
        // The name is whatever the caller wrote, so it is not kept.
        note_activity(state, record, "unknown", false, agent_activity::Outcome::Error, &json!({}), agent_activity::failure_note(&message));
        return Err(ToolError { blocked: false, message });
    };
    let mut allowed = agent_controls::check(&state.controls_now(), name, write);
    let mut _turn = None;
    if allowed.is_ok() && takes_turns(name) {
        _turn = Some(state.changes.lock().await);
        // The person may have changed their mind while this call waited.
        allowed = agent_controls::check(&state.controls_now(), name, write);
    }
    if let Err(message) = allowed {
        note_activity(state, record, name, write, agent_activity::Outcome::Blocked, args, &message);
        return Err(ToolError { blocked: true, message });
    }
    let outcome = call_tool(state, name, args).await;
    match &outcome {
        Ok(_) => note_activity(state, record, name, write, agent_activity::Outcome::Ok, args, ""),
        Err(e) => note_activity(state, record, name, write, agent_activity::Outcome::Error, args, agent_activity::failure_note(e)),
    }
    outcome.map_err(|message| ToolError { blocked: false, message })
}

/// The argument names a tool has, from its schema.
fn argument_names(tool: &str) -> Vec<String> {
    tool_definitions()
        .as_array()
        .and_then(|a| a.iter().find(|t| t["name"] == tool))
        .and_then(|t| t["inputSchema"]["properties"].as_object())
        .map(|p| p.keys().cloned().collect())
        .unwrap_or_default()
}

/// `note` must not repeat anything the caller sent.
fn note_activity(state: &McpState, record: bool, tool: &str, write: bool, outcome: agent_activity::Outcome, args: &Value, note: &str) {
    if !record {
        return;
    }
    state.activity.record(&agent_activity::Entry {
        time_ms: agent_activity::now_ms(),
        tool: tool.to_string(),
        write,
        outcome,
        arg_names: agent_activity::arg_names(args, &argument_names(tool)),
        note: agent_activity::short_note(note),
    });
}

/// The tool list an agent sees: everything the controls allow.
fn visible_tools(state: &McpState) -> Value {
    let controls = state.controls_now();
    let all = tool_definitions();
    let kept: Vec<Value> = all
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|t| agent_controls::visible(&controls, t["name"].as_str().unwrap_or(""), t["annotations"]["readOnlyHint"] != true))
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    Value::Array(kept)
}

/// Handles one JSON-RPC request. Returns `None` for notifications (no `id`, no reply expected).
pub async fn dispatch(state: &McpState, req: JsonRpcRequest) -> Option<JsonRpcResponse> {
    dispatch_with(state, req, true).await
}

/// Like `dispatch`; `record` says whether tool calls go into the agent activity record. The in-app tool
/// tester passes false: its calls are the person's own, not an agent's.
pub async fn dispatch_with(state: &McpState, req: JsonRpcRequest, record: bool) -> Option<JsonRpcResponse> {
    let is_notification = req.id.is_none();
    let id = req.id.clone().unwrap_or(Value::Null);

    if is_notification && req.method.starts_with("notifications/") {
        return None;
    }

    let params = req.params.clone().unwrap_or(json!({}));
    let response = match req.method.as_str() {
        "initialize" => ok_response(
            id,
            json!({
                "protocolVersion": negotiate_protocol(&params),
                "capabilities": {
                    "tools": { "listChanged": false },
                    "resources": { "subscribe": false, "listChanged": false },
                    "prompts": { "listChanged": false }
                },
                "serverInfo": { "name": "tailscale-manager", "version": SERVER_VERSION },
                "instructions": mcp_guide::instructions(state.controls_now().read_only)
            }),
        ),
        "ping" => ok_response(id, json!({})),
        "tools/list" => ok_response(id, json!({ "tools": visible_tools(state) })),
        "tools/call" => {
            let tool_name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let arguments = params.get("arguments").cloned().unwrap_or(json!({}));

            match run_tool(state, tool_name, &arguments, record).await {
                Ok(result) => ok_response(id, result),
                // Per MCP, tool failures are reported inside a successful result with isError.
                Err(e) => ok_response(id, json!({ "content": [{ "type": "text", "text": e.message }], "isError": true })),
            }
        }
        "resources/list" => ok_response(id, mcp_guide::resources_list()),
        "resources/read" => {
            let uri = params.get("uri").and_then(|v| v.as_str()).unwrap_or("");
            match mcp_guide::resource(uri) {
                None => err_response(id, -32002, format!("Resource not found: {uri}")),
                Some(r) => {
                    let text = match r.tool {
                        None => Ok(mcp_guide::guide_body().to_string()),
                        Some(tool) => run_tool(state, tool, &json!({}), record).await.map(|v| v["content"][0]["text"].as_str().unwrap_or("").to_string()),
                    };
                    match text {
                        Ok(text) => ok_response(id, json!({ "contents": [{ "uri": r.uri, "mimeType": r.mime, "text": text }] })),
                        Err(e) => err_response(id, -32603, e.message),
                    }
                }
            }
        }
        "prompts/list" => ok_response(id, mcp_guide::prompts_list()),
        "prompts/get" => {
            let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or(json!({}));
            match mcp_guide::get_prompt(name, &args) {
                Ok(v) => ok_response(id, v),
                Err(e) => err_response(id, -32602, e),
            }
        }
        other => err_response(id, -32601, format!("Unsupported JSON-RPC method: {}", other)),
    };

    Some(response)
}

/// Whether a request may take long (it runs a tool) and, if so, whether it has to wait for its turn.
/// `None`: answered at once and in order, `initialize` above all.
fn tool_turn(req: &JsonRpcRequest) -> Option<bool> {
    match req.method.as_str() {
        "tools/call" => Some(req.params.as_ref().and_then(|p| p["name"].as_str()).is_some_and(takes_turns)),
        "resources/read" => Some(false),
        _ => None,
    }
}

/// The tool requests of one stdio client. Reads run side by side; changes run one at a time, in the order they came.
struct InFlight {
    state: McpState,
    tasks: tokio::task::JoinSet<Option<JsonRpcResponse>>,
    /// The request id of each running task, to answer even if it panics (`None` for a notification).
    ids: std::collections::HashMap<tokio::task::Id, Option<Value>>,
    changing: Option<tokio::task::Id>,
    waiting: std::collections::VecDeque<JsonRpcRequest>,
}

impl InFlight {
    fn new(state: &McpState) -> Self {
        Self { state: state.clone(), tasks: Default::default(), ids: Default::default(), changing: None, waiting: Default::default() }
    }

    fn len(&self) -> usize {
        self.tasks.len() + self.waiting.len()
    }

    fn spawn(&mut self, req: JsonRpcRequest) -> tokio::task::Id {
        let (state, id) = (self.state.clone(), req.id.clone());
        let task = self.tasks.spawn(async move { dispatch(&state, req).await }).id();
        self.ids.insert(task, id);
        task
    }

    fn add(&mut self, req: JsonRpcRequest, takes_turn: bool) {
        if !takes_turn {
            self.spawn(req);
        } else if self.changing.is_some() {
            self.waiting.push_back(req);
        } else {
            self.changing = Some(self.spawn(req));
        }
    }

    /// Waits for the next request to finish and returns its reply. Cancel safe. Call only when `len()` is not zero.
    async fn finished(&mut self) -> Option<JsonRpcResponse> {
        let (task, reply) = match self.tasks.join_next_with_id().await? {
            Ok((task, reply)) => (task, Ok(reply)),
            Err(e) => (e.id(), Err(())),
        };
        let id = self.ids.remove(&task).flatten();
        if self.changing == Some(task) {
            self.changing = self.waiting.pop_front().map(|next| self.spawn(next));
        }
        reply.unwrap_or_else(|()| id.map(|id| err_response(id, -32603, "The request failed inside the app".to_string())))
    }
}

/// MCP over stdio (one JSON-RPC message per line), for clients that launch the server as a subprocess
/// (`tailscale-manager --mcp-stdio`). No token is needed: the parent process owns the pipes. Everything
/// except protocol JSON must go to stderr, never stdout.
///
/// A slow tool does not hold up the others. Only this loop writes, so replies are always whole lines. At the end of
/// the input everything already asked for is finished first.
pub async fn run_stdio<R, W>(state: &McpState, reader: R, mut writer: W) -> std::io::Result<()>
where
    R: tokio::io::AsyncBufRead + Unpin,
    W: tokio::io::AsyncWrite + Unpin,
{
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
    let mut lines = reader.lines();
    let mut work = InFlight::new(state);
    let mut open = true;
    let mut result = Ok(());
    while open || work.len() > 0 {
        let reply = tokio::select! {
            reply = work.finished(), if work.len() > 0 => reply,
            line = lines.next_line(), if open && work.len() < MAX_IN_FLIGHT => match line {
                Ok(Some(line)) if line.trim().is_empty() => None,
                Ok(Some(line)) => match serde_json::from_str::<JsonRpcRequest>(&line) {
                    Ok(req) => match tool_turn(&req) {
                        Some(takes_turn) => {
                            work.add(req, takes_turn);
                            None
                        }
                        None => dispatch(state, req).await,
                    },
                    Err(e) => Some(err_response(Value::Null, -32700, format!("Parse error: {}", e))),
                },
                Ok(None) => {
                    open = false;
                    None
                }
                Err(e) => {
                    open = false;
                    result = Err(e);
                    None
                }
            },
        };
        if let Some(resp) = reply
            && result.is_ok()
        {
            let mut out = serde_json::to_vec(&resp).unwrap_or_default();
            out.push(b'\n');
            let written = async {
                writer.write_all(&out).await?;
                writer.flush().await
            };
            if let Err(e) = written.await {
                // Nobody is listening any more: let what is running finish (and be recorded), start nothing new.
                open = false;
                work.waiting.clear();
                result = Err(e);
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_header_must_be_loopback() {
        assert!(host_is_loopback("127.0.0.1:46382"));
        assert!(host_is_loopback("localhost:46382"));
        assert!(!host_is_loopback("evil.example.com:46382"));
        assert!(!host_is_loopback("127.0.0.1.evil.com:46382"));
        assert!(host_is_loopback("127.0.0.1:9999"));
        assert!(!host_is_loopback("evil.com:127"));
        assert!(!host_is_loopback(""));
    }

    #[test]
    fn token_comparison_is_exact() {
        assert!(constant_time_eq(b"abc", b"abc"));
        assert!(!constant_time_eq(b"abc", b"abd"));
        assert!(!constant_time_eq(b"abc", b"abcd"));
        assert!(!constant_time_eq(b"", b"x"));
    }

    #[test]
    fn tool_list_is_unique_annotated_and_marks_writes() {
        let defs = tool_definitions();
        let tools = defs.as_array().unwrap();
        let mut names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
        let count = names.len();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), count, "duplicate tool names");
        for t in tools {
            let read_only = t["annotations"]["readOnlyHint"].as_bool().expect("every tool says whether it is read-only");
            let described_as_write = t["description"].as_str().unwrap().starts_with("WRITE:");
            assert_eq!(!read_only, described_as_write, "{} is inconsistent", t["name"]);
            assert_eq!(t["inputSchema"]["type"], "object");
        }
        for name in ["get_dns_status", "dns_query"] {
            let t = tools.iter().find(|t| t["name"] == name).unwrap_or_else(|| panic!("{name} is listed"));
            assert_eq!(t["annotations"]["readOnlyHint"], true, "{name} only reads");
        }
        assert!(tools.iter().all(|t| t["name"] != "bugreport" && t["name"] != "create_bug_report"), "bug reports stay out of MCP");
        let write: Vec<&str> = tools
            .iter()
            .filter(|t| t["annotations"]["readOnlyHint"] == false)
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert_eq!(write, vec!["connect", "disconnect", "switch_account", "set_exit_node", "set_prefs", "serve_proxy", "serve_remove", "send_file", "approve_routes", "propose_policy"]);
        // Funnel puts services on the public internet: no tool may offer it, take a public argument, or reset everything.
        for t in tools {
            let name = t["name"].as_str().unwrap();
            assert!(!name.contains("funnel") && !name.contains("reset"), "{name} must not exist");
            let schema = t["inputSchema"].to_string().to_lowercase();
            assert!(!schema.contains("funnel") && !schema.contains("public"), "{name} must not take a funnel/public argument");
        }
    }

    fn rpc(method: &str, params: Value) -> JsonRpcRequest {
        JsonRpcRequest { jsonrpc: Some("2.0".to_string()), id: Some(json!(1)), method: method.to_string(), params: Some(params) }
    }

    fn temp_state(tag: &str) -> (McpState, PathBuf) {
        let dir = std::env::temp_dir().join(format!("tsm-mcp-{}-{}", std::process::id(), tag));
        let _ = std::fs::remove_dir_all(&dir);
        (McpState::new(DebugLogger::new(10), None).with_agent_files(dir.clone()), dir)
    }

    #[tokio::test]
    async fn initialize_carries_instructions_and_advertises_resources_and_prompts() {
        let state = McpState::new(DebugLogger::new(10), None);
        let r = dispatch(&state, rpc("initialize", json!({}))).await.unwrap().result.unwrap();
        assert!(r["instructions"].as_str().unwrap().contains("Read before you write"));
        assert!(r["capabilities"]["resources"].is_object() && r["capabilities"]["prompts"].is_object());
        let res = dispatch(&state, rpc("resources/list", json!({}))).await.unwrap().result.unwrap();
        assert!(res["resources"].as_array().unwrap().iter().any(|x| x["uri"] == "tailscale://guide"));
        let read = dispatch(&state, rpc("resources/read", json!({"uri": "tailscale://guide"}))).await.unwrap().result.unwrap();
        assert!(read["contents"][0]["text"].as_str().unwrap().contains("## Workflows"));
        let missing = dispatch(&state, rpc("resources/read", json!({"uri": "file:///etc/passwd"}))).await.unwrap();
        assert_eq!(missing.error.unwrap()["code"], -32002);
        let p = dispatch(&state, rpc("prompts/list", json!({}))).await.unwrap().result.unwrap();
        assert_eq!(p["prompts"].as_array().unwrap().len(), 5);
        let bad = dispatch(&state, rpc("prompts/get", json!({"name": "advertise_subnet_route", "arguments": {"cidr": "nope"}}))).await.unwrap();
        assert_eq!(bad.error.unwrap()["code"], -32602);
    }

    #[tokio::test]
    async fn read_only_mode_hides_and_refuses_write_tools_and_everything_is_recorded() {
        let (state, dir) = temp_state("readonly");
        state.controls().set(agent_controls::AgentControls { read_only: true, disabled_tools: ["whois".to_string()].into(), ..Default::default() }).unwrap();
        let list = dispatch(&state, rpc("tools/list", json!({}))).await.unwrap().result.unwrap();
        let names: Vec<&str> = list["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert!(names.contains(&"get_status") && names.contains(&"ping"));
        assert!(!names.contains(&"set_prefs") && !names.contains(&"connect") && !names.contains(&"approve_routes"), "writes hidden: {names:?}");
        assert!(!names.contains(&"whois"), "switched-off tool hidden");

        let r = dispatch(&state, rpc("tools/call", json!({"name": "set_prefs", "arguments": {"shields_up": true}}))).await.unwrap().result.unwrap();
        assert_eq!(r["isError"], true);
        assert!(r["content"][0]["text"].as_str().unwrap().contains("Read-only mode"));
        let r = dispatch(&state, rpc("tools/call", json!({"name": "whois", "arguments": {"target": "100.64.0.1"}}))).await.unwrap().result.unwrap();
        assert!(r["content"][0]["text"].as_str().unwrap().contains("switched off"));
        let r = dispatch(&state, rpc("tools/call", json!({"name": "no_such_tool", "arguments": {}}))).await.unwrap().result.unwrap();
        assert_eq!(r["isError"], true);

        let log = state.activity().recent(10);
        assert_eq!(log.len(), 3);
        assert!(log.iter().any(|e| e.tool == "set_prefs" && e.write && e.outcome == agent_activity::Outcome::Blocked && e.arg_names == vec!["shields_up"]));
        assert!(log.iter().any(|e| e.tool == "whois" && e.outcome == agent_activity::Outcome::Blocked));
        let raw = std::fs::read_to_string(dir.join("agent-activity.jsonl")).unwrap();
        assert!(!raw.contains("100.64.0.1"), "argument values are never recorded");

        // Nor when a call fails with an error that repeats them, or names a tool or argument that does not exist.
        state.controls().set(agent_controls::AgentControls::default()).unwrap();
        for (tool, args) in [("set_prefs", json!({"subnet_routes": ["192.168.77.5/24"]})), ("SECRET-tool", json!({"SECRET-arg": 1})), ("whois", json!({"target": "SECRET host", "SECRET-arg": 1}))] {
            let r = dispatch(&state, rpc("tools/call", json!({"name": tool, "arguments": args}))).await.unwrap().result.unwrap();
            assert_eq!(r["isError"], true);
        }
        let raw = std::fs::read_to_string(dir.join("agent-activity.jsonl")).unwrap();
        assert!(!raw.contains("SECRET") && !raw.contains("192.168.77"), "{raw}");
        let log = state.activity().recent(3);
        assert_eq!((log[0].tool.as_str(), log[1].tool.as_str()), ("whois", "unknown"));
        assert_eq!(log[0].arg_names, vec!["(other)", "target"]);
        assert_eq!(log[2].note, "The arguments were not accepted.");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn sending_files_is_hidden_and_refused_until_the_person_allows_it() {
        let (state, dir) = temp_state("optin");
        let has = |list: &Value| list["tools"].as_array().unwrap().iter().any(|t| t["name"] == "send_file");
        let call = || rpc("tools/call", json!({"name": "send_file", "arguments": {"path": "relative.txt", "target": "nas"}}));
        assert!(!has(&dispatch(&state, rpc("tools/list", json!({}))).await.unwrap().result.unwrap()));
        let r = dispatch(&state, call()).await.unwrap().result.unwrap();
        assert!(r["content"][0]["text"].as_str().unwrap().contains("off until"), "{r}");
        state.controls().set(agent_controls::AgentControls { enabled_tools: ["send_file".to_string()].into(), ..Default::default() }).unwrap();
        assert!(has(&dispatch(&state, rpc("tools/list", json!({}))).await.unwrap().result.unwrap()));
        let r = dispatch(&state, call()).await.unwrap().result.unwrap();
        assert!(r["content"][0]["text"].as_str().unwrap().contains("full path"), "reaches the tool's own checks: {r}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn the_in_app_tester_obeys_the_controls_but_is_not_recorded_as_an_agent() {
        let (state, dir) = temp_state("tester");
        state.controls().set(agent_controls::AgentControls { read_only: true, ..Default::default() }).unwrap();
        let r = dispatch_with(&state, rpc("tools/call", json!({"name": "disconnect", "arguments": {}})), false).await.unwrap().result.unwrap();
        assert!(r["content"][0]["text"].as_str().unwrap().contains("Read-only mode"));
        assert!(state.activity().recent(10).is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn the_window_undoes_an_outside_edit_of_the_controls_and_says_so() {
        let (state, dir) = temp_state("tamper");
        let state = state.guard_controls();
        state.controls().set(agent_controls::AgentControls { read_only: true, ..Default::default() }).unwrap();
        // Something other than the app switches read-only off in the file.
        std::fs::write(dir.join("agent-controls.json"), r#"{"read_only":false,"disabled_tools":[]}"#).unwrap();
        let r = dispatch(&state, rpc("tools/call", json!({"name": "set_prefs", "arguments": {"shields_up": true}}))).await.unwrap().result.unwrap();
        assert!(r["content"][0]["text"].as_str().unwrap().contains("Read-only mode"), "still refused: {r}");
        let log = state.activity().recent(10);
        assert!(log.iter().any(|e| e.outcome == agent_activity::Outcome::Altered && e.tool == "agent-controls.json"), "{log:?}");
        assert!(log.iter().any(|e| e.tool == "set_prefs" && e.outcome == agent_activity::Outcome::Blocked));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_diagnostics_summary_ignores_the_keychain_check_it_cannot_run() {
        // run_diagnostics drops the keychain check; the worst-state helper must match what remains.
        let mk = |id: &str, state| crate::diagnostics::Check { id: id.into(), title: String::new(), state, detail: String::new(), fix: None, link: None };
        let checks = vec![mk("cli", crate::diagnostics::CheckState::Ok), mk("daemon", crate::diagnostics::CheckState::Warn)];
        assert_eq!(crate::diagnostics::worst(&checks), crate::diagnostics::CheckState::Warn);
        assert_eq!(crate::diagnostics::worst(&[]), crate::diagnostics::CheckState::Ok);
    }

    #[tokio::test]
    async fn bad_arguments_are_refused_before_any_cli_call() {
        let state = McpState::new(DebugLogger::new(10), None);
        let err = call_tool(&state, "connect", &json!({"ssh": true})).await.unwrap_err();
        assert!(err.contains("cannot be changed through the agent interface"), "{err}");
        let err = call_tool(&state, "send_file", &json!({"path": "relative.txt", "target": "nas"})).await.unwrap_err();
        assert!(err.contains("full path"), "{err}");
        let err = call_tool(&state, "set_prefs", &json!({"ssh": true})).await.unwrap_err();
        assert!(err.contains("cannot be changed through the agent interface"), "{err}");
        let err = call_tool(&state, "set_prefs", &json!({})).await.unwrap_err();
        assert!(err.contains("Nothing to change"), "{err}");
        let err = call_tool(&state, "set_prefs", &json!({"subnet_routes": ["192.168.1.5/24"]})).await.unwrap_err();
        assert!(err.contains("192.168.1.0/24"), "{err}");
        let err = call_tool(&state, "whois", &json!({})).await.unwrap_err();
        assert!(err.contains("Missing required string argument 'target'"), "{err}");
        let err = call_tool(&state, "whois", &json!({"target": "--help"})).await.unwrap_err();
        assert!(err.contains("Invalid whois target"), "{err}");
        let err = call_tool(&state, "ping", &json!({"target": "-c 1000000"})).await.unwrap_err();
        assert!(err.contains("Invalid ping target"), "{err}");
        let err = call_tool(&state, "dns_query", &json!({})).await.unwrap_err();
        assert!(err.contains("Missing required string argument 'name'"), "{err}");
        let err = call_tool(&state, "dns_query", &json!({"name": "--json"})).await.unwrap_err();
        assert!(err.contains("cannot start with"), "{err}");
        let err = call_tool(&state, "dns_query", &json!({"name": "example.com; id"})).await.unwrap_err();
        assert!(err.contains("letters, digits"), "{err}");
        let err = call_tool(&state, "dns_query", &json!({"name": "example.com", "type": "--help"})).await.unwrap_err();
        assert!(err.contains("Record type must be one of"), "{err}");
        // Sharing: loopback only, no funnel argument, nothing unknown; all refused before any CLI call.
        for bad in [
            json!({"target_port": 3000, "target_host": "192.168.1.5"}),
            json!({"target_port": 3000, "funnel": true}),
            json!({"target_port": 3000, "public": true}),
            json!({"target_port": 0}),
            json!({"target_port": 3000, "path": "/a b"}),
            json!({"target_port": 3000, "mode": "udp"}),
            json!({}),
        ] {
            let err = call_tool(&state, "serve_proxy", &bad).await.unwrap_err();
            assert!(err.contains("Invalid arguments") || err.contains("1 to 65535") || err.contains("local services") || err.contains("path"), "{bad}: {err}");
        }
        let err = call_tool(&state, "serve_remove", &json!({"mode": "https", "port": 443, "reset": true})).await.unwrap_err();
        assert!(err.contains("Invalid arguments"), "{err}");
        let err = call_tool(&state, "serve_remove", &json!({"mode": "https", "port": 70000})).await.unwrap_err();
        assert!(err.contains("1 to 65535"), "{err}");
        let err = call_tool(&state, "funnel", &json!({})).await.unwrap_err();
        assert!(err.contains("Unknown tool name"), "{err}");
        let err = call_tool(&state, "nonsense", &json!({})).await.unwrap_err();
        assert!(err.contains("Unknown tool name"), "{err}");
    }

    #[tokio::test]
    async fn admin_tools_refuse_bad_arguments_and_missing_admin_layer() {
        let state = McpState::new(DebugLogger::new(10), None);
        for (tool, args) in [
            ("list_admin_devices", json!({})),
            ("get_policy", json!({})),
            ("validate_policy", json!({"policy": "{}"})),
            ("approve_routes", json!({"device": "r", "routes": ["10.0.0.0/24"]})),
            ("propose_policy", json!({"policy": "{}"})),
        ] {
            let err = call_tool(&state, tool, &args).await.unwrap_err();
            assert!(err.contains("not available in this mode"), "{tool}: {err}");
        }
        let err = call_tool(&state, "approve_routes", &json!({"routes": []})).await.unwrap_err();
        assert!(err.contains("'device'"), "{err}");
        let err = call_tool(&state, "approve_routes", &json!({"device": "r"})).await.unwrap_err();
        assert!(err.contains("'routes'"), "{err}");
        let err = call_tool(&state, "approve_routes", &json!({"device": "r", "routes": [5]})).await.unwrap_err();
        assert!(err.contains("list of strings"), "{err}");
        let err = call_tool(&state, "propose_policy", &json!({})).await.unwrap_err();
        assert!(err.contains("'policy'"), "{err}");
        let err = call_tool(&state, "validate_policy", &json!({"policy": 5})).await.unwrap_err();
        assert!(err.contains("full policy file"), "{err}");
        // There is no tool that applies a policy or manages devices or keys.
        for name in ["apply_policy", "set_policy", "delete_device", "expire_device", "authorize_device", "create_auth_key", "set_device_tags"] {
            let err = call_tool(&state, name, &json!({})).await.unwrap_err();
            assert!(err.contains("Unknown tool name"), "{name}: {err}");
        }
        let defs = tool_definitions();
        let names: Vec<&str> = defs.as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        for banned in ["apply_policy", "set_policy", "delete_device", "expire_device", "authorize_device", "create_auth_key", "set_device_tags"] {
            assert!(!names.contains(&banned), "{banned} must not be offered");
        }
    }

    #[tokio::test]
    async fn state_has_a_strong_token() {
        let state = McpState::new(DebugLogger::new(10), None);
        assert!(state.token().len() >= 32);
    }

    #[tokio::test]
    async fn notifications_get_no_reply_and_initialize_works() {
        let state = McpState::new(DebugLogger::new(10), None);
        let note = JsonRpcRequest {
            jsonrpc: None,
            id: None,
            method: "notifications/initialized".into(),
            params: None,
        };
        assert!(dispatch(&state, note).await.is_none());
        let init = JsonRpcRequest {
            jsonrpc: None,
            id: Some(json!(7)),
            method: "initialize".into(),
            params: None,
        };
        let resp = dispatch(&state, init).await.unwrap();
        assert_eq!(resp.result.unwrap()["protocolVersion"], PROTOCOL_VERSION);
    }

    #[test]
    fn protocol_version_follows_the_client_when_supported() {
        assert_eq!(negotiate_protocol(&json!({"protocolVersion": "2024-11-05"})), "2024-11-05");
        assert_eq!(negotiate_protocol(&json!({"protocolVersion": "2025-11-25"})), "2025-11-25");
        assert_eq!(negotiate_protocol(&json!({"protocolVersion": "2025-03-26"})), PROTOCOL_VERSION, "needs batching, which is not offered");
        assert_eq!(negotiate_protocol(&json!({"protocolVersion": "1999-01-01"})), PROTOCOL_VERSION);
        assert_eq!(negotiate_protocol(&json!({})), PROTOCOL_VERSION);
    }

    #[test]
    fn a_replaced_token_is_saved_and_survives_a_restart() {
        let dir = std::env::temp_dir().join(format!("tsm-mcp-token-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let state = McpState::new(DebugLogger::new(10), Some(dir.clone()));
        let old = state.token();
        state.rotate_token().unwrap();
        assert_ne!(state.token(), old);
        assert_eq!(McpState::new(DebugLogger::new(10), Some(dir.clone())).token(), state.token());
        // When it cannot be saved the old token keeps working.
        std::fs::remove_dir_all(&dir).unwrap();
        let before = state.token();
        assert!(state.rotate_token().is_err());
        assert_eq!(state.token(), before);
    }

    /// Sends a raw HTTP/1.1 request to a real listener running the production router.
    async fn raw_request(addr: SocketAddr, head: &str, body: &str) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        let req = format!(
            "{head}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(req.as_bytes()).await.unwrap();
        let mut out = String::new();
        stream.read_to_string(&mut out).await.unwrap();
        out
    }

    #[tokio::test]
    async fn http_guard_enforces_token_origin_and_host() {
        let state = McpState::new(DebugLogger::new(10), None);
        let token = state.token();
        let rotating = state.clone();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(axum::serve(listener, build_router(state)).into_future());

        let body = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;
        let post = |extra: &str| {
            format!(
                "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Type: application/json{extra}",
                addr.port()
            )
        };

        // No token -> 401
        let r = raw_request(addr, &post(""), body).await;
        assert!(r.starts_with("HTTP/1.1 401"), "{r}");

        // Wrong token -> 401
        let r = raw_request(addr, &post("\r\nAuthorization: Bearer nope"), body).await;
        assert!(r.starts_with("HTTP/1.1 401"), "{r}");

        // Valid token but browser Origin -> 403
        let r = raw_request(
            addr,
            &post(&format!("\r\nAuthorization: Bearer {token}\r\nOrigin: https://evil.example")),
            body,
        )
        .await;
        assert!(r.starts_with("HTTP/1.1 403"), "{r}");

        // Valid token but rebinding Host -> 403
        let head = format!(
            "POST /mcp HTTP/1.1\r\nHost: evil.example:{}\r\nContent-Type: application/json\r\nAuthorization: Bearer {token}",
            addr.port()
        );
        let r = raw_request(addr, &head, body).await;
        assert!(r.starts_with("HTTP/1.1 403"), "{r}");

        // Valid token, loopback host, no origin -> 200 with tools, and no CORS headers
        let r = raw_request(addr, &post(&format!("\r\nAuthorization: Bearer {token}")), body).await;
        assert!(r.starts_with("HTTP/1.1 200"), "{r}");
        assert!(r.contains("get_status"), "{r}");
        assert!(!r.to_ascii_lowercase().contains("access-control-allow"), "{r}");

        // No event stream here: a client that asks for one is told so with 405, as the protocol requires.
        let get = |accept: &str| format!("GET /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAccept: {accept}\r\nAuthorization: Bearer {token}", addr.port());
        let r = raw_request(addr, &get("text/event-stream"), "").await;
        assert!(r.starts_with("HTTP/1.1 405") && r.to_ascii_lowercase().contains("allow: post"), "{r}");
        let r = raw_request(addr, &get("application/json"), "").await;
        assert!(r.starts_with("HTTP/1.1 200"), "{r}");

        // Replacing the token locks out the old one at once.
        rotating.rotate_token().unwrap();
        let r = raw_request(addr, &post(&format!("\r\nAuthorization: Bearer {token}")), body).await;
        assert!(r.starts_with("HTTP/1.1 401"), "{r}");
        let r = raw_request(addr, &post(&format!("\r\nAuthorization: Bearer {}", rotating.token())), body).await;
        assert!(r.starts_with("HTTP/1.1 200"), "{r}");
    }

    #[tokio::test]
    async fn stdio_round_trip_handles_requests_notifications_and_garbage() {
        let state = McpState::new(DebugLogger::new(10), None);
        let input = concat!(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#, "\n",
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#, "\n",
            "\n",
            "not json\n",
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#, "\n",
        );
        let mut out: Vec<u8> = Vec::new();
        run_stdio(&state, tokio::io::BufReader::new(input.as_bytes()), &mut out).await.unwrap();
        let lines: Vec<Value> = String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(lines.len(), 3, "notification and blank line produce no reply");
        assert_eq!(lines[0]["result"]["serverInfo"]["name"], "tailscale-manager");
        assert_eq!(lines[1]["error"]["code"], -32700);
        assert!(lines[2]["result"]["tools"].as_array().unwrap().iter().any(|t| t["name"] == "get_status"));
    }
    /// Tests that run a stand-in `tailscale` (a shell script), so nothing reaches the real one.
    #[cfg(unix)]
    mod stand_in {
        use super::*;
        use std::os::unix::fs::PermissionsExt;
        use std::time::Duration;
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt};

        const PATIENCE: Duration = Duration::from_secs(20);

        struct Cli {
            dir: PathBuf,
            state: McpState,
            _turn: tokio::sync::MutexGuard<'static, ()>,
        }

        impl Cli {
            /// `script` sees the subcommand as `$1` and its own folder as `$D`; every call is logged first.
            async fn new(tag: &str, script: &str) -> Self {
                let turn = crate::tailscale::TEST_CLI_TURN.lock().await;
                let (state, dir) = temp_state(tag);
                std::fs::create_dir_all(&dir).unwrap();
                let bin = dir.join("tailscale");
                std::fs::write(&bin, format!("#!/bin/sh\nD='{}'\necho \"$*\" >> \"$D/calls\"\n{script}\n", dir.display())).unwrap();
                std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
                *crate::tailscale::TEST_CLI.lock() = Some(bin.to_string_lossy().into_owned());
                Cli { dir, state, _turn: turn }
            }

            fn read(&self, file: &str) -> Vec<String> {
                std::fs::read_to_string(self.dir.join(file)).unwrap_or_default().lines().map(str::to_string).collect()
            }

            async fn wait_for(&self, what: &str, done: impl Fn() -> bool) {
                let until = std::time::Instant::now() + PATIENCE;
                while !done() {
                    assert!(std::time::Instant::now() < until, "waited too long: {what}");
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            }
        }

        impl Drop for Cli {
            fn drop(&mut self) {
                *crate::tailscale::TEST_CLI.lock() = None;
                let _ = std::fs::remove_dir_all(&self.dir);
            }
        }

        fn call(id: usize, tool: &str, args: Value) -> String {
            json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": tool, "arguments": args}}).to_string() + "\n"
        }

        async fn run_all(state: &McpState, input: String) -> Vec<Value> {
            let mut out: Vec<u8> = Vec::new();
            tokio::time::timeout(PATIENCE, run_stdio(state, tokio::io::BufReader::new(input.as_bytes()), &mut out)).await.expect("finishes").unwrap();
            String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).expect("a whole JSON line")).collect()
        }

        #[tokio::test]
        async fn connecting_with_an_exit_node_never_gives_up_a_flag() {
            let cli = Cli::new("connect", r#"case "$*" in up\ *) echo 'requires mentioning all non-default flags' >&2; exit 1;; *exit-node=gone) echo 'no such node' >&2; exit 1;; esac"#).await;
            let r = call_tool(&cli.state, "connect", &json!({"exit_node": "nas"})).await.unwrap();
            assert!(r["content"][0]["text"].as_str().unwrap().contains("nas"));
            assert_eq!(cli.read("calls"), ["up", "set --exit-node=nas"]);
            // The second step fails: say what did and did not happen.
            let e = call_tool(&cli.state, "connect", &json!({"exit_node": "gone"})).await.unwrap_err();
            assert!(e.contains("is connected") && e.contains("NOT changed") && e.contains("no such node"), "{e}");
            // A bad value is refused before anything is changed.
            let before = cli.read("calls").len();
            assert!(call_tool(&cli.state, "connect", &json!({"exit_node": "--reset"})).await.is_err());
            assert!(call_tool(&cli.state, "connect", &json!({"exit_node": 5})).await.is_err());
            assert_eq!(cli.read("calls").len(), before);
            call_tool(&cli.state, "connect", &json!({})).await.unwrap();
            assert_eq!(cli.read("calls").last().unwrap(), "up");
        }

        #[tokio::test]
        async fn the_plain_api_follows_the_controls_and_is_recorded() {
            let cli = Cli::new("api", r#"echo '{"BackendState":"Running","Peer":{"k":{"ID":"a","PublicKey":"k","HostName":"nas","DNSName":"nas.t.ts.net.","OS":"linux"}}}'"#).await;
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            tokio::spawn(axum::serve(listener, build_router(cli.state.clone())).into_future());
            let get = |path: &str| format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {}", cli.state.token());
            let body = |r: &str| serde_json::from_str::<Value>(r.split_once("\r\n\r\n").unwrap().1).unwrap();
            let r = raw_request(addr, &get("/api/status"), "").await;
            assert!(r.starts_with("HTTP/1.1 200"), "{r}");
            assert_eq!((&body(&r)["success"], &body(&r)["status"]["BackendState"]), (&json!(true), &json!("Running")));
            let r = raw_request(addr, &get("/api/peers"), "").await;
            assert_eq!(body(&r)["peers"]["k"]["HostName"], "nas", "{r}");

            cli.state.controls().set(agent_controls::AgentControls { disabled_tools: ["get_status".to_string(), "list_peers".to_string()].into(), ..Default::default() }).unwrap();
            for path in ["/api/status", "/api/peers"] {
                let r = raw_request(addr, &get(path), "").await;
                assert!(r.starts_with("HTTP/1.1 403") && r.contains("switched off") && !r.contains("nas"), "{r}");
            }
            let outcomes: Vec<_> = cli.state.activity().recent(10).into_iter().map(|e| (e.tool, e.outcome == agent_activity::Outcome::Blocked)).collect();
            assert_eq!(outcomes, [("list_peers".to_string(), true), ("get_status".to_string(), true), ("list_peers".to_string(), false), ("get_status".to_string(), false)]);
        }

        #[tokio::test]
        async fn a_change_finishes_and_is_recorded_when_the_client_hangs_up() {
            let cli = Cli::new("hangup", r#"touch "$D/started"; while [ ! -e "$D/go" ]; do sleep 0.02; done; touch "$D/done""#).await;
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            tokio::spawn(axum::serve(listener, build_router(cli.state.clone())).into_future());
            let body = call(1, "disconnect", json!({}));
            let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
            let head = format!("POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nAuthorization: Bearer {}\r\nContent-Length: {}\r\n\r\n", cli.state.token(), body.len());
            stream.write_all((head + &body).as_bytes()).await.unwrap();
            cli.wait_for("the tool starts", || cli.dir.join("started").exists()).await;
            drop(stream);
            tokio::time::sleep(Duration::from_millis(200)).await;
            std::fs::write(cli.dir.join("go"), "").unwrap();
            cli.wait_for("the call is recorded", || cli.state.activity().recent(1).iter().any(|e| e.tool == "disconnect" && e.outcome == agent_activity::Outcome::Ok)).await;
            assert!(cli.dir.join("done").exists());
        }

        #[tokio::test]
        async fn a_slow_tool_does_not_hold_up_the_stdio_server() {
            let cli = Cli::new("slow", r#"case "$1" in ping|down) while [ ! -e "$D/go" ]; do sleep 0.02; done;; esac; echo '{}'"#).await;
            let (mut input, theirs) = tokio::io::duplex(4096);
            let (out, output) = tokio::io::duplex(4096);
            let state = cli.state.clone();
            let server = tokio::spawn(async move { run_stdio(&state, tokio::io::BufReader::new(theirs), out).await });
            let mut replies = tokio::io::BufReader::new(output).lines();
            let slow = call(1, "ping", json!({"target": "nas"})) + &call(2, "disconnect", json!({}));
            let quick = json!({"jsonrpc": "2.0", "id": 3, "method": "ping"}).to_string() + "\n" + &call(4, "whois", json!({"target": "nas"}));
            input.write_all((slow + &quick).as_bytes()).await.unwrap();
            let mut next = async || serde_json::from_str::<Value>(&tokio::time::timeout(PATIENCE, replies.next_line()).await.expect("a reply").unwrap().unwrap()).unwrap()["id"].as_u64().unwrap();
            assert_eq!((next().await, next().await), (3, 4));
            // The input ends while two calls are still running: both are answered before the server stops.
            drop(input);
            tokio::time::sleep(Duration::from_millis(50)).await;
            assert!(!server.is_finished());
            std::fs::write(cli.dir.join("go"), "").unwrap();
            let mut last = [next().await, next().await];
            last.sort();
            assert_eq!(last, [1, 2]);
            tokio::time::timeout(PATIENCE, server).await.unwrap().unwrap().unwrap();
        }

        #[tokio::test]
        async fn changes_run_one_at_a_time_in_order() {
            let cli = Cli::new("turns", r#"echo "start $2" >> "$D/log"; sleep 0.05; echo "end $2" >> "$D/log""#).await;
            let input: String = (0..5).map(|i| call(i, "set_exit_node", json!({"exit_node": format!("n{i}")}))).collect();
            assert_eq!(run_all(&cli.state, input).await.len(), 5);
            let expected: Vec<String> = (0..5).flat_map(|i| [format!("start --exit-node=n{i}"), format!("end --exit-node=n{i}")]).collect();
            assert_eq!(cli.read("log"), expected);

            // Two HTTP clients take turns as well.
            std::fs::remove_file(cli.dir.join("log")).unwrap();
            let one = |n: &str| rpc("tools/call", json!({"name": "set_exit_node", "arguments": {"exit_node": n}}));
            tokio::join!(dispatch(&cli.state, one("a")), dispatch(&cli.state, one("b")));
            let log = cli.read("log");
            assert_eq!(log.len(), 4);
            assert!(log[0].starts_with("start") && log[1].starts_with("end") && log[2].starts_with("start"), "{log:?}");
        }

        #[tokio::test]
        async fn a_waiting_change_is_refused_when_the_person_switches_to_read_only() {
            let cli = Cli::new("changed-mind", "").await;
            let turn = cli.state.changes.clone().lock_owned().await;
            let state = cli.state.clone();
            let waiting = tokio::spawn(async move { dispatch(&state, rpc("tools/call", json!({"name": "disconnect"}))).await.unwrap().result.unwrap() });
            tokio::time::sleep(Duration::from_millis(50)).await;
            cli.state.controls().set(agent_controls::AgentControls { read_only: true, ..Default::default() }).unwrap();
            drop(turn);
            assert!(waiting.await.unwrap()["content"][0]["text"].as_str().unwrap().contains("Read-only mode"));
            assert!(cli.read("calls").is_empty());
        }

        #[tokio::test]
        async fn only_so_many_requests_run_at_once() {
            let cli = Cli::new("bound", r#"touch "$D/run.$$"; ls "$D" | grep -c '^run\.' >> "$D/counts"; sleep 0.1; rm "$D/run.$$"; echo '{}'"#).await;
            let total = MAX_IN_FLIGHT * 2 + 3;
            let input: String = (0..total).map(|i| call(i, "whois", json!({"target": "nas"}))).collect();
            let mut ids: Vec<u64> = run_all(&cli.state, input).await.iter().map(|r| r["id"].as_u64().unwrap()).collect();
            ids.sort();
            assert_eq!(ids, (0..total as u64).collect::<Vec<_>>(), "every request gets one reply");
            let most = cli.read("counts").iter().map(|n| n.parse::<usize>().unwrap()).max().unwrap();
            assert!((2..=MAX_IN_FLIGHT).contains(&most), "{most}");
        }
    }
}
