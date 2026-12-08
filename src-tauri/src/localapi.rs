// ./src-tauri/src/localapi.rs
/*
 * Minimal async client for tailscaled's LocalAPI.
 *
 * Why: the app otherwise spawns the `tailscale` CLI every few seconds just to read status. The CLI itself is only a
 * thin wrapper over the daemon's LocalAPI (HTTP/1.1 over a Unix socket), so reading it directly is cheaper, and the
 * IPN bus (`watch-ipn-bus`) lets the UI wake the moment something changes instead of polling blindly.
 *
 * Scope: strictly READ-ONLY GETs (status, prefs, profiles, watch-ipn-bus). Nothing here mutates daemon state; keep
 * mutations on the CLI path so the existing validation and elevation logic stays the single place for them.
 *
 * Transport: a Unix-domain socket (Linux and other unixes). Other platforms return `Err` so the caller falls back to
 * the CLI. The HTTP client is hand-written (request line, a few headers, Content-Length / chunked / read-to-EOF
 * bodies) to avoid new dependencies; every pure step (request building, head parsing, body decoding, bus-line
 * classification, coalescing) is synchronous and unit-tested.
 *
 * Privacy: GET /prefs includes a (masked) `Config` block with key fields and the user's profile. We only ever
 * deserialize into the typed structs (which drop it) and never put response bodies into error messages, except the
 * body of a non-2xx response, which is a short plain-text error from the daemon.
 */

use crate::accounts::Profile;
use crate::taildrop::WaitingFile;
use crate::tailscale::{TailscalePrefs, TailscaleStatus};
use serde::Deserialize;
use serde::de::{DeserializeOwned, IgnoredAny};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::watch;
use tokio::time::Instant;

const UNAVAILABLE: &str = "LocalAPI transport not available on this platform";
const HOST: &str = "local-tailscaled.sock";
const API_PREFIX: &str = "/localapi/v0";

/// Longest accepted response head (status line + headers).
const MAX_HEAD_BYTES: usize = 64 * 1024;
/// Longest accepted (decoded) response body for one-shot requests.
const MAX_BODY_BYTES: usize = 32 * 1024 * 1024;
/// Longest accepted single line on the IPN bus.
const MAX_BUS_LINE_BYTES: usize = 8 * 1024 * 1024;
/// Longest chunk-size line / trailer line.
const MAX_FRAMING_LINE_BYTES: usize = 4 * 1024;

/// `NotifyWatchOpt` bits (explicit values in tailscale's ipn/backend.go; stable across versions). Bits 3
/// (InitialNetMap) and 8 (RateLimit) are rejected by current daemons and must NOT be sent.
const NOTIFY_INITIAL_STATE: u64 = 1 << 1;
const NOTIFY_INITIAL_PREFS: u64 = 1 << 2;
const NOTIFY_NO_PRIVATE_KEYS: u64 = 1 << 4; // no-op on current daemons, strips keys on old ones
const NOTIFY_PEER_CHANGES: u64 = 1 << 12;
const NOTIFY_PEER_PATCHES: u64 = 1 << 15;
/// Minimal mask: state + prefs (initial message and later changes) and peer add/remove/online patches. No engine
/// stats (they tick constantly), no initial status/health payloads.
const BUS_MASK: u64 =
    NOTIFY_INITIAL_STATE | NOTIFY_INITIAL_PREFS | NOTIFY_NO_PRIVATE_KEYS | NOTIFY_PEER_CHANGES | NOTIFY_PEER_PATCHES;

/// Timeouts for one-shot requests.
#[derive(Debug, Clone, Copy)]
struct Limits {
    connect: Duration,
    request: Duration,
}

impl Limits {
    const DEFAULT: Limits = Limits { connect: Duration::from_secs(2), request: Duration::from_secs(10) };
}

// ---------------------------------------------------------------------------------------------------------------
// Pure helpers: socket discovery, request building, response head, body decoding
// ---------------------------------------------------------------------------------------------------------------

/// Candidate socket paths in order of preference: `TS_SOCKET` (if set and non-empty), then the standard Linux paths.
fn socket_candidates(ts_socket_env: Option<&str>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let mut push = |p: PathBuf| {
        if !out.contains(&p) {
            out.push(p);
        }
    };
    if let Some(env) = ts_socket_env.map(str::trim).filter(|s| !s.is_empty()) {
        push(PathBuf::from(env));
    }
    push(PathBuf::from("/var/run/tailscale/tailscaled.sock"));
    push(PathBuf::from("/run/tailscale/tailscaled.sock"));
    out
}

fn default_socket_candidates() -> Vec<PathBuf> {
    socket_candidates(std::env::var("TS_SOCKET").ok().as_deref())
}

/// Builds a complete HTTP/1.1 request. `path` is the full request target (e.g. `/localapi/v0/status`).
fn build_request(method: &str, path: &str, body: Option<&[u8]>) -> Result<Vec<u8>, String> {
    if method.is_empty() || !method.bytes().all(|b| b.is_ascii_uppercase()) {
        return Err(format!("Invalid HTTP method: {:?}", method));
    }
    if !path.starts_with('/') || path.bytes().any(|b| b <= b' ' || b == 0x7f) {
        return Err("Invalid LocalAPI request path".to_string());
    }
    let mut head = format!(
        "{method} {path} HTTP/1.1\r\nHost: {HOST}\r\nSec-Tailscale: localapi\r\nAccept: application/json\r\nConnection: close\r\n"
    );
    if let Some(b) = body {
        head.push_str(&format!("Content-Type: application/json\r\nContent-Length: {}\r\n", b.len()));
    }
    head.push_str("\r\n");
    let mut out = head.into_bytes();
    if let Some(b) = body {
        out.extend_from_slice(b);
    }
    Ok(out)
}

/// How the response body is delimited.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Framing {
    /// No body at all (1xx, 204, 304).
    None,
    Length(u64),
    Chunked,
    /// No length information: the body runs until the server closes the connection.
    UntilEof,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ResponseHead {
    status: u16,
    reason: String,
    headers: Vec<(String, String)>,
}

impl ResponseHead {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }

    fn framing(&self) -> Result<Framing, String> {
        if (100..200).contains(&self.status) || self.status == 204 || self.status == 304 {
            return Ok(Framing::None);
        }
        if let Some(te) = self.header("Transfer-Encoding") {
            // Only "chunked" is supported, and it must be the final coding.
            let last = te.rsplit(',').next().unwrap_or("").trim();
            if last.eq_ignore_ascii_case("chunked") && te.split(',').count() == 1 {
                return Ok(Framing::Chunked);
            }
            return Err(format!("Unsupported Transfer-Encoding: {}", te.trim()));
        }
        let mut length: Option<u64> = None;
        for (k, v) in &self.headers {
            if k.eq_ignore_ascii_case("Content-Length") {
                let n = v.trim().parse::<u64>().map_err(|_| "Invalid Content-Length header".to_string())?;
                if length.is_some_and(|prev| prev != n) {
                    return Err("Conflicting Content-Length headers".to_string());
                }
                length = Some(n);
            }
        }
        Ok(match length {
            Some(n) => Framing::Length(n),
            None => Framing::UntilEof,
        })
    }
}

/// Offset just past the blank line that ends the head, if the buffer holds a complete head.
fn find_head_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4)
}

/// Parses a response head (status line and headers, without the terminating blank line).
fn parse_head(raw: &[u8]) -> Result<ResponseHead, String> {
    let malformed = || "Malformed HTTP response from LocalAPI".to_string();
    let text = std::str::from_utf8(raw).map_err(|_| malformed())?;
    let mut lines = text.split("\r\n");
    let status_line = lines.next().ok_or_else(malformed)?;
    let (version, rest) = status_line.split_once(' ').ok_or_else(malformed)?;
    if !version.starts_with("HTTP/1.") {
        return Err(malformed());
    }
    let (code, reason) = match rest.split_once(' ') {
        Some((c, r)) => (c, r.trim()),
        None => (rest, ""),
    };
    if code.len() != 3 {
        return Err(malformed());
    }
    let status = code.parse::<u16>().map_err(|_| malformed())?;
    if !(100..600).contains(&status) {
        return Err(malformed());
    }
    let mut headers = Vec::new();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let (name, value) = line.split_once(':').ok_or_else(malformed)?;
        if name.is_empty() || name.bytes().any(|b| b <= b' ' || b == 0x7f) {
            return Err(malformed());
        }
        headers.push((name.to_string(), value.trim().to_string()));
    }
    Ok(ResponseHead { status, reason: reason.to_string(), headers })
}

#[derive(Debug)]
enum ChunkState {
    /// Reading the hexadecimal chunk-size line.
    Size(Vec<u8>),
    /// Reading chunk data; the value is the number of bytes still owed.
    Data(u64),
    /// Reading the CRLF after chunk data; the flag records whether the CR was seen.
    DataEnd(bool),
    /// Reading trailer lines until the blank line; holds the current partial line.
    Trailer(Vec<u8>),
}

#[derive(Debug)]
enum Mode {
    Length(u64),
    Eof,
    Chunked(ChunkState),
    Done,
}

/// Incremental HTTP body decoder (Content-Length, chunked, or read-to-EOF). Feed it raw bytes as they arrive.
#[derive(Debug)]
struct BodyDecoder {
    mode: Mode,
    max: usize,
    produced: usize,
}

impl BodyDecoder {
    fn new(framing: Framing, max: usize) -> Self {
        let mode = match framing {
            Framing::None | Framing::Length(0) => Mode::Done,
            Framing::Length(n) => Mode::Length(n),
            Framing::Chunked => Mode::Chunked(ChunkState::Size(Vec::new())),
            Framing::UntilEof => Mode::Eof,
        };
        BodyDecoder { mode, max, produced: 0 }
    }

    fn is_done(&self) -> bool {
        matches!(self.mode, Mode::Done)
    }

    /// Called when the peer closed the connection: fine for read-to-EOF bodies, an error for truncated ones.
    fn finish_eof(&self) -> Result<(), String> {
        match &self.mode {
            Mode::Eof | Mode::Done => Ok(()),
            Mode::Length(_) | Mode::Chunked(_) => Err("LocalAPI closed the connection before the response was complete".to_string()),
        }
    }

    fn account(&mut self, n: usize) -> Result<(), String> {
        self.produced = self.produced.saturating_add(n);
        if self.produced > self.max {
            return Err("LocalAPI response is too large".to_string());
        }
        Ok(())
    }

    /// Decodes `input`, appending body bytes to `out`. Bytes after the end of the body are ignored. After an `Err`
    /// the decoder must be discarded.
    fn feed(&mut self, mut input: &[u8], out: &mut Vec<u8>) -> Result<(), String> {
        while !input.is_empty() {
            match std::mem::replace(&mut self.mode, Mode::Done) {
                Mode::Done => return Ok(()),
                Mode::Eof => {
                    self.account(input.len())?;
                    out.extend_from_slice(input);
                    input = &[];
                    self.mode = Mode::Eof;
                }
                Mode::Length(remaining) => {
                    let take = usize::try_from(remaining).unwrap_or(usize::MAX).min(input.len());
                    self.account(take)?;
                    out.extend_from_slice(&input[..take]);
                    input = &input[take..];
                    let left = remaining - take as u64;
                    self.mode = if left == 0 { Mode::Done } else { Mode::Length(left) };
                }
                Mode::Chunked(state) => {
                    self.mode = self.step_chunked(state, &mut input, out)?;
                }
            }
        }
        Ok(())
    }

    /// Advances the chunked state machine by one step (a run of data bytes or a single framing byte).
    fn step_chunked(&mut self, state: ChunkState, input: &mut &[u8], out: &mut Vec<u8>) -> Result<Mode, String> {
        let first = input[0];
        Ok(Mode::Chunked(match state {
            ChunkState::Size(mut line) => {
                *input = &input[1..];
                if first == b'\n' {
                    match parse_chunk_size(&line)? {
                        0 => ChunkState::Trailer(Vec::new()),
                        size => ChunkState::Data(size),
                    }
                } else {
                    line.push(first);
                    if line.len() > MAX_FRAMING_LINE_BYTES {
                        return Err("Chunk size line is too long".to_string());
                    }
                    ChunkState::Size(line)
                }
            }
            ChunkState::Data(remaining) => {
                let take = usize::try_from(remaining).unwrap_or(usize::MAX).min(input.len());
                self.account(take)?;
                out.extend_from_slice(&input[..take]);
                *input = &input[take..];
                let left = remaining - take as u64;
                if left == 0 { ChunkState::DataEnd(false) } else { ChunkState::Data(left) }
            }
            ChunkState::DataEnd(seen_cr) => {
                *input = &input[1..];
                match (first, seen_cr) {
                    (b'\n', _) => ChunkState::Size(Vec::new()),
                    (b'\r', false) => ChunkState::DataEnd(true),
                    _ => return Err("Malformed chunk terminator".to_string()),
                }
            }
            ChunkState::Trailer(mut line) => {
                *input = &input[1..];
                if first == b'\n' {
                    if line.is_empty() || line.as_slice() == b"\r" {
                        return Ok(Mode::Done);
                    }
                    line.clear();
                } else {
                    line.push(first);
                    if line.len() > MAX_FRAMING_LINE_BYTES {
                        return Err("Chunk trailer line is too long".to_string());
                    }
                }
                ChunkState::Trailer(line)
            }
        }))
    }
}

fn parse_chunk_size(line: &[u8]) -> Result<u64, String> {
    let bad = || "Malformed chunk size".to_string();
    let text = std::str::from_utf8(line).map_err(|_| bad())?;
    let hex = text.split(';').next().unwrap_or("").trim();
    if hex.is_empty() || hex.len() > 16 {
        return Err(bad());
    }
    u64::from_str_radix(hex, 16).map_err(|_| bad())
}

/// Splits a byte stream into newline-delimited lines (the IPN bus format). Empty lines are skipped.
#[derive(Debug, Default)]
struct LineSplitter {
    buf: Vec<u8>,
}

impl LineSplitter {
    fn feed(&mut self, data: &[u8]) -> Result<Vec<String>, String> {
        let mut lines = Vec::new();
        for &b in data {
            if b == b'\n' {
                if self.buf.last() == Some(&b'\r') {
                    self.buf.pop();
                }
                if !self.buf.is_empty() {
                    lines.push(String::from_utf8_lossy(&self.buf).into_owned());
                }
                self.buf.clear();
            } else {
                self.buf.push(b);
                if self.buf.len() > MAX_BUS_LINE_BYTES {
                    return Err("IPN bus line is too long".to_string());
                }
            }
        }
        Ok(lines)
    }
}

/// Turns a non-2xx response into a short error message: the daemon's `{"error": "..."}` JSON or its plain-text body.
fn http_error(head: &ResponseHead, body: &[u8]) -> String {
    let text = String::from_utf8_lossy(body);
    let mut msg = serde_json::from_str::<serde_json::Value>(text.trim())
        .ok()
        .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(str::to_string))
        .unwrap_or_else(|| text.trim().to_string());
    if msg.is_empty() {
        msg = head.reason.clone();
    }
    if msg.chars().count() > 512 {
        msg = msg.chars().take(512).collect::<String>() + "...";
    }
    format!("LocalAPI HTTP {}: {}", head.status, msg)
}

// ---------------------------------------------------------------------------------------------------------------
// Transport
// ---------------------------------------------------------------------------------------------------------------

#[cfg(unix)]
type Stream = tokio::net::UnixStream;
/// Placeholder so the generic client code compiles everywhere; `connect_one` never produces one off-unix.
#[cfg(not(unix))]
type Stream = tokio::io::DuplexStream;

#[cfg(unix)]
async fn connect_one(path: &Path, limit: Duration) -> Result<Stream, String> {
    match tokio::time::timeout(limit, tokio::net::UnixStream::connect(path)).await {
        Ok(Ok(s)) => Ok(s),
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::PermissionDenied => Err(format!(
            "{}: permission denied (add your user as tailscale operator: `sudo tailscale set --operator=$USER`)",
            path.display()
        )),
        Ok(Err(e)) => Err(format!("{}: {}", path.display(), e)),
        Err(_) => Err(format!("{}: connect timed out", path.display())),
    }
}

#[cfg(not(unix))]
async fn connect_one(_path: &Path, _limit: Duration) -> Result<Stream, String> {
    Err(UNAVAILABLE.to_string())
}

/// Connects to the first reachable socket in `candidates`.
async fn connect_any(candidates: &[PathBuf], limit: Duration) -> Result<Stream, String> {
    if !cfg!(unix) {
        return Err(UNAVAILABLE.to_string());
    }
    let mut errors = Vec::new();
    for path in candidates {
        match connect_one(path, limit).await {
            Ok(s) => return Ok(s),
            Err(e) => errors.push(e),
        }
    }
    if errors.is_empty() {
        errors.push("no socket path candidates".to_string());
    }
    Err(format!("Cannot reach the tailscaled LocalAPI ({})", errors.join("; ")))
}

#[derive(Debug)]
struct Response {
    head: ResponseHead,
    body: Vec<u8>,
}

/// Reads until the response head is complete. Returns the head and any body bytes that arrived with it.
async fn read_head<R: AsyncRead + Unpin>(r: &mut R) -> Result<(ResponseHead, Vec<u8>), String> {
    let mut buf: Vec<u8> = Vec::with_capacity(1024);
    let mut tmp = [0u8; 4096];
    loop {
        if let Some(end) = find_head_end(&buf) {
            let head = parse_head(&buf[..end - 4])?;
            return Ok((head, buf[end..].to_vec()));
        }
        if buf.len() > MAX_HEAD_BYTES {
            return Err("Malformed HTTP response from LocalAPI (head too large)".to_string());
        }
        let n = r.read(&mut tmp).await.map_err(|e| format!("LocalAPI read failed: {}", e))?;
        if n == 0 {
            return Err("Malformed HTTP response from LocalAPI (connection closed before a complete head)".to_string());
        }
        buf.extend_from_slice(&tmp[..n]);
    }
}

async fn read_body<R: AsyncRead + Unpin>(r: &mut R, head: &ResponseHead, leftover: &[u8]) -> Result<Vec<u8>, String> {
    let mut dec = BodyDecoder::new(head.framing()?, MAX_BODY_BYTES);
    let mut body = Vec::new();
    dec.feed(leftover, &mut body)?;
    let mut tmp = [0u8; 16 * 1024];
    while !dec.is_done() {
        let n = r.read(&mut tmp).await.map_err(|e| format!("LocalAPI read failed: {}", e))?;
        if n == 0 {
            dec.finish_eof()?;
            break;
        }
        dec.feed(&tmp[..n], &mut body)?;
    }
    Ok(body)
}

async fn send_request<W: AsyncWrite + Unpin>(w: &mut W, req: &[u8]) -> Result<(), String> {
    w.write_all(req).await.map_err(|e| format!("LocalAPI write failed: {}", e))?;
    w.flush().await.map_err(|e| format!("LocalAPI write failed: {}", e))
}

/// One request/response exchange on an already connected stream (no timeout; callers add one).
async fn round_trip<S: AsyncRead + AsyncWrite + Unpin>(stream: &mut S, req: &[u8]) -> Result<Response, String> {
    send_request(stream, req).await?;
    let (head, leftover) = read_head(stream).await?;
    let body = read_body(stream, &head, &leftover).await?;
    Ok(Response { head, body })
}

/// Performs a request against the first reachable socket and returns the body of a 2xx response.
async fn request_from(
    candidates: &[PathBuf],
    limits: Limits,
    method: &str,
    path: &str,
    body: Option<&[u8]>,
) -> Result<Vec<u8>, String> {
    let req = build_request(method, path, body)?;
    let mut stream = connect_any(candidates, limits.connect).await?;
    let resp = tokio::time::timeout(limits.request, round_trip(&mut stream, &req))
        .await
        .map_err(|_| format!("LocalAPI request timed out after {} s", limits.request.as_secs_f32()))??;
    if !resp.head.is_success() {
        return Err(http_error(&resp.head, &resp.body));
    }
    Ok(resp.body)
}

async fn get_json_from<T: DeserializeOwned>(candidates: &[PathBuf], limits: Limits, endpoint: &str) -> Result<T, String> {
    let path = format!("{API_PREFIX}/{endpoint}");
    let body = request_from(candidates, limits, "GET", &path, None).await?;
    // The serde error mentions positions and types only, never the (possibly sensitive) values.
    serde_json::from_slice::<T>(&body).map_err(|e| format!("Failed to parse LocalAPI /{} response: {}", endpoint, e))
}

// ---------------------------------------------------------------------------------------------------------------
// Profiles mapping
// ---------------------------------------------------------------------------------------------------------------

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
struct RawProfile {
    #[serde(rename = "ID")]
    id: String,
    name: String,
    network_profile: RawNetworkProfile,
    user_profile: RawUserProfile,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
struct RawNetworkProfile {
    domain_name: String,
    display_name: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
struct RawUserProfile {
    login_name: String,
}

/// Maps LocalAPI login profiles onto `accounts::Profile` the same way `tailscale switch --list --json` does:
/// nickname = Name, tailnet = tailnet display name (falling back to the domain name), account = login name.
fn map_profiles(list: Vec<RawProfile>, current_id: &str) -> Vec<Profile> {
    list.into_iter()
        .map(|p| {
            let tailnet = if p.network_profile.display_name.is_empty() {
                p.network_profile.domain_name
            } else {
                p.network_profile.display_name
            };
            Profile {
                selected: !current_id.is_empty() && p.id == current_id,
                id: p.id,
                nickname: p.name,
                tailnet,
                account: p.user_profile.login_name,
            }
        })
        .collect()
}

async fn profiles_from(candidates: &[PathBuf], limits: Limits) -> Result<Vec<Profile>, String> {
    let (list, current) = tokio::join!(
        get_json_from::<Vec<RawProfile>>(candidates, limits, "profiles/"),
        get_json_from::<RawProfile>(candidates, limits, "profiles/current"),
    );
    Ok(map_profiles(list?, &current?.id))
}

// ---------------------------------------------------------------------------------------------------------------
// Public one-shot API
// ---------------------------------------------------------------------------------------------------------------

/// `GET /localapi/v0/status`: the same JSON `tailscale status --json` prints (the CLI calls this endpoint).
pub async fn status() -> Result<TailscaleStatus, String> {
    get_json_from(&default_socket_candidates(), Limits::DEFAULT, "status").await
}

/// `GET /localapi/v0/prefs`: the daemon's `ipn.Prefs`. Extra fields (ControlURL, the masked `Config` block, ...)
/// are ignored, so no key material or profile data ends up in the returned struct.
pub async fn prefs() -> Result<TailscalePrefs, String> {
    get_json_from(&default_socket_candidates(), Limits::DEFAULT, "prefs").await
}

/// `GET /localapi/v0/profiles/` plus `/profiles/current` (for the `selected` flag), mapped like
/// `tailscale switch --list --json`.
pub async fn profiles() -> Result<Vec<Profile>, String> {
    profiles_from(&default_socket_candidates(), Limits::DEFAULT).await
}

/// `GET /localapi/v0/files/`: the Taildrop inbox listing (`null` when empty). Read-only: listing never moves a file.
pub async fn waiting_files() -> Result<Option<Vec<WaitingFile>>, String> {
    get_json_from(&default_socket_candidates(), Limits::DEFAULT, "files/").await
}

// ---------------------------------------------------------------------------------------------------------------
// IPN bus: classification
// ---------------------------------------------------------------------------------------------------------------

/// What kind of change a bus message signalled. Several can be set at once (and are merged when coalesced).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BusChange {
    /// Backend state changed (also set by the initial message of every (re)connection).
    pub state: bool,
    /// Preferences changed.
    pub prefs: bool,
    /// Peers were added, removed, changed or went on/offline (or the self node changed).
    pub peers: bool,
    /// Login flow progress (browse-to URL, login finished).
    pub login: bool,
    /// Health warnings changed.
    pub health: bool,
    /// The backend reported an error message.
    pub error: bool,
    /// The watcher fell behind or was suspended: state is unknown, refresh everything.
    pub resync: bool,
}

impl BusChange {
    pub fn is_empty(&self) -> bool {
        *self == BusChange::default()
    }

    pub fn merge(&mut self, other: BusChange) {
        self.state |= other.state;
        self.prefs |= other.prefs;
        self.peers |= other.peers;
        self.login |= other.login;
        self.health |= other.health;
        self.error |= other.error;
        self.resync |= other.resync;
    }
}

/// A bus message with every field reduced to "is it present". Unknown fields are ignored and wrongly typed fields do
/// not fail parsing (`IgnoredAny` accepts any JSON value), so new daemon versions cannot break this.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
struct BusMessage {
    state: Option<IgnoredAny>,
    prefs: Option<IgnoredAny>,
    #[serde(rename = "NetMap")]
    net_map: Option<IgnoredAny>,
    #[serde(rename = "BrowseToURL")]
    browse_to_url: Option<IgnoredAny>,
    login_finished: Option<IgnoredAny>,
    err_message: Option<IgnoredAny>,
    health: Option<IgnoredAny>,
    self_change: Option<IgnoredAny>,
    peers_changed: Option<Vec<IgnoredAny>>,
    peers_removed: Option<Vec<IgnoredAny>>,
    peer_changed_patch: Option<Vec<serde_json::Value>>,
    suspended: Option<serde_json::Value>,
}

/// Classifies one newline-delimited bus line. `Ok(empty)` means a valid message that does not matter to the UI
/// (engine stats, version-only keep-alives, DERP-only peer patches, ...).
fn classify_bus_line(line: &str) -> Result<BusChange, String> {
    let line = line.trim();
    // serde would happily read a JSON array as a struct (positionally), so insist on an object.
    if !line.starts_with('{') {
        return Err("Invalid IPN bus message: not a JSON object".to_string());
    }
    let m: BusMessage = serde_json::from_str(line).map_err(|e| format!("Invalid IPN bus message: {}", e))?;
    // A peer patch matters only when it changes presence or key expiry; endpoint/DERP/disco patches are constant noise.
    let patch_matters = m.peer_changed_patch.as_deref().is_some_and(|patches| {
        patches.iter().any(|p| {
            ["Online", "KeyExpiry"]
                .iter()
                .any(|k| p.get(*k).is_some_and(|v| !v.is_null()))
        })
    });
    Ok(BusChange {
        state: m.state.is_some(),
        prefs: m.prefs.is_some(),
        peers: m.net_map.is_some()
            || m.self_change.is_some()
            || m.peers_changed.as_deref().is_some_and(|v| !v.is_empty())
            || m.peers_removed.as_deref().is_some_and(|v| !v.is_empty())
            || patch_matters,
        login: m.browse_to_url.is_some() || m.login_finished.is_some(),
        health: m.health.is_some(),
        error: m.err_message.is_some(),
        resync: m.suspended.as_ref().and_then(serde_json::Value::as_bool).unwrap_or(false),
    })
}

/// Throttle with leading and trailing edge: the first change fires immediately; further changes inside `window` are
/// merged and delivered once when the window ends. At most one callback per `window`, no change is ever lost.
#[derive(Debug)]
struct Coalescer {
    window: Duration,
    last_fire: Option<Instant>,
    pending: Option<BusChange>,
}

impl Coalescer {
    fn new(window: Duration) -> Self {
        Coalescer { window, last_fire: None, pending: None }
    }

    /// Registers a change; returns it when it should fire right now.
    fn push(&mut self, now: Instant, change: BusChange) -> Option<BusChange> {
        let open = self.last_fire.is_none_or(|t| now.duration_since(t) >= self.window);
        if open && self.pending.is_none() {
            self.last_fire = Some(now);
            return Some(change);
        }
        self.pending.get_or_insert_with(BusChange::default).merge(change);
        None
    }

    /// When the pending trailing change is due.
    fn deadline(&self) -> Option<Instant> {
        self.pending.map(|_| self.last_fire.map_or_else(Instant::now, |t| t + self.window))
    }

    /// Takes the pending change if its deadline has passed.
    fn take_due(&mut self, now: Instant) -> Option<BusChange> {
        if self.deadline().is_some_and(|d| now >= d) {
            self.last_fire = Some(now);
            return self.pending.take();
        }
        None
    }

    /// Takes the pending change regardless of the window (used when the stream ends).
    fn flush(&mut self) -> Option<BusChange> {
        self.pending.take()
    }
}

/// Reconnect delay after `current`: doubled, capped at `max`.
fn next_backoff(current: Duration, max: Duration) -> Duration {
    current.saturating_mul(2).min(max)
}

// ---------------------------------------------------------------------------------------------------------------
// IPN bus: watcher
// ---------------------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
struct WatchConfig {
    limits: Limits,
    coalesce: Duration,
    backoff_initial: Duration,
    backoff_max: Duration,
}

impl WatchConfig {
    const DEFAULT: WatchConfig = WatchConfig {
        limits: Limits::DEFAULT,
        coalesce: Duration::from_millis(500),
        backoff_initial: Duration::from_millis(500),
        backoff_max: Duration::from_secs(30),
    };
}

/// Resolves once `stop` is true or its sender is gone.
async fn wait_stop(stop: &mut watch::Receiver<bool>) {
    loop {
        if *stop.borrow_and_update() {
            return;
        }
        if stop.changed().await.is_err() {
            return;
        }
    }
}

enum StreamEnd {
    Stopped,
    /// The connection ended; `established` says whether a 2xx stream was running (resets the backoff).
    // `reason` is only surfaced through Debug (tests and tracing); the watcher decides on `established`.
    #[allow(dead_code)]
    Ended { established: bool, reason: String },
}

/// Runs one bus connection until it ends or `stop` fires.
async fn run_bus_stream<S, F>(
    stream: &mut S,
    cfg: &WatchConfig,
    on_change: &mut F,
    stop: &mut watch::Receiver<bool>,
) -> StreamEnd
where
    S: AsyncRead + AsyncWrite + Unpin,
    F: FnMut(BusChange) + Send,
{
    let path = format!("{API_PREFIX}/watch-ipn-bus?mask={BUS_MASK}");
    let req = match build_request("GET", &path, None) {
        Ok(r) => r,
        Err(reason) => return StreamEnd::Ended { established: false, reason },
    };
    let ended = |established: bool, reason: String| StreamEnd::Ended { established, reason };

    // Head phase: bounded by the request timeout (the daemon answers immediately when it accepts the watch).
    let head_phase = async {
        send_request(stream, &req).await?;
        let (head, leftover) = read_head(stream).await?;
        if !head.is_success() {
            let body = read_body(stream, &head, &leftover).await.unwrap_or_default();
            return Err(http_error(&head, &body));
        }
        Ok((head, leftover))
    };
    let (head, leftover) = tokio::select! {
        biased;
        _ = wait_stop(stop) => return StreamEnd::Stopped,
        r = tokio::time::timeout(cfg.limits.request, head_phase) => match r {
            Ok(Ok(v)) => v,
            Ok(Err(e)) => return ended(false, e),
            Err(_) => return ended(false, "timed out waiting for the IPN bus response".to_string()),
        },
    };
    let framing = match head.framing() {
        Ok(f) => f,
        Err(e) => return ended(false, e),
    };

    // The decoded stream is unbounded in total size (it is a stream); per-line size is capped by LineSplitter.
    let mut decoder = BodyDecoder::new(framing, usize::MAX);
    let mut lines = LineSplitter::default();
    let mut coalescer = Coalescer::new(cfg.coalesce);
    let mut decoded: Vec<u8> = Vec::new();
    let mut buf = [0u8; 16 * 1024];
    let mut pending_input: Option<Vec<u8>> = Some(leftover);

    loop {
        // Process whatever bytes we have (the leftover from the head first, then fresh reads).
        if let Some(input) = pending_input.take() {
            decoded.clear();
            if let Err(e) = decoder.feed(&input, &mut decoded) {
                return ended(true, e);
            }
            let batch = match lines.feed(&decoded) {
                Ok(b) => b,
                Err(e) => return ended(true, e),
            };
            for line in batch {
                // Tolerate junk lines: skip them rather than tearing the connection down.
                let Ok(change) = classify_bus_line(&line) else { continue };
                if change.is_empty() {
                    continue;
                }
                if let Some(fire) = coalescer.push(Instant::now(), change) {
                    on_change(fire);
                }
            }
            if decoder.is_done() {
                if let Some(rest) = coalescer.flush() {
                    on_change(rest);
                }
                return ended(true, "IPN bus stream ended".to_string());
            }
        }

        let deadline = coalescer.deadline();
        let timer = async {
            match deadline {
                Some(d) => tokio::time::sleep_until(d).await,
                None => std::future::pending::<()>().await,
            }
        };
        tokio::select! {
            biased;
            _ = wait_stop(stop) => return StreamEnd::Stopped,
            _ = timer => {
                if let Some(due) = coalescer.take_due(Instant::now()) {
                    on_change(due);
                }
            }
            r = stream.read(&mut buf) => match r {
                Ok(0) => {
                    if let Some(rest) = coalescer.flush() {
                        on_change(rest);
                    }
                    return ended(true, "IPN bus connection closed".to_string());
                }
                Ok(n) => pending_input = Some(buf[..n].to_vec()),
                Err(e) => {
                    if let Some(rest) = coalescer.flush() {
                        on_change(rest);
                    }
                    return ended(true, format!("IPN bus read failed: {}", e));
                }
            },
        }
    }
}

/// Reconnect loop around [`run_bus_stream`].
async fn watch_at<F>(
    candidates: &[PathBuf],
    cfg: WatchConfig,
    mut on_change: F,
    mut stop: watch::Receiver<bool>,
) -> Result<(), String>
where
    F: FnMut(BusChange) + Send,
{
    if !cfg!(unix) {
        return Err(UNAVAILABLE.to_string());
    }
    let mut backoff = cfg.backoff_initial;
    loop {
        if *stop.borrow() {
            return Ok(());
        }
        let connected = tokio::select! {
            biased;
            _ = wait_stop(&mut stop) => return Ok(()),
            r = connect_any(candidates, cfg.limits.connect) => r,
        };
        if let Ok(mut stream) = connected {
            match run_bus_stream(&mut stream, &cfg, &mut on_change, &mut stop).await {
                StreamEnd::Stopped => return Ok(()),
                StreamEnd::Ended { established, .. } => {
                    if established {
                        backoff = cfg.backoff_initial;
                    }
                }
            }
        }
        tokio::select! {
            biased;
            _ = wait_stop(&mut stop) => return Ok(()),
            _ = tokio::time::sleep(backoff) => {}
        }
        backoff = next_backoff(backoff, cfg.backoff_max);
    }
}

/// Subscribes to tailscaled's IPN bus and calls `on_change` whenever state, prefs, peers, login progress, health
/// or errors change. The first call happens right after every (re)connection (the initial state message), so
/// callers should refresh on it. Bursts are throttled to one callback per 500 ms (first change immediate, the rest
/// merged into one trailing call); the `BusChange` argument says what changed.
///
/// Runs until `stop` becomes `true` (or its sender is dropped), reconnecting with exponential backoff (0.5 s up to
/// 30 s, reset after a successful connection) while the daemon is down. Returns `Ok(())` after a stop and `Err`
/// immediately where there is no LocalAPI transport (callers then keep polling the CLI).
///
/// `on_change` runs inline on the watcher task: keep it cheap (send on a channel, notify, set a flag).
pub async fn watch_ipn_bus<F>(on_change: F, stop: watch::Receiver<bool>) -> Result<(), String>
where
    F: FnMut(BusChange) + Send,
{
    watch_at(&default_socket_candidates(), WatchConfig::DEFAULT, on_change, stop).await
}

// ---------------------------------------------------------------------------------------------------------------
// Tests: pure
// ---------------------------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn head(raw: &str) -> ResponseHead {
        parse_head(raw.as_bytes()).expect("head")
    }

    #[test]
    fn socket_candidates_honour_env_and_dedupe() {
        let c = socket_candidates(None);
        assert_eq!(c[0], Path::new("/var/run/tailscale/tailscaled.sock"));
        assert_eq!(c[1], Path::new("/run/tailscale/tailscaled.sock"));
        let c = socket_candidates(Some("/tmp/custom.sock"));
        assert_eq!(c.len(), 3);
        assert_eq!(c[0], Path::new("/tmp/custom.sock"));
        let c = socket_candidates(Some("/run/tailscale/tailscaled.sock"));
        assert_eq!(c.len(), 2);
        assert_eq!(c[0], Path::new("/run/tailscale/tailscaled.sock"));
        assert_eq!(socket_candidates(Some("  ")).len(), 2, "blank env ignored");
    }

    #[test]
    fn request_has_required_headers() {
        let req = String::from_utf8(build_request("GET", "/localapi/v0/status", None).unwrap()).unwrap();
        assert!(req.starts_with("GET /localapi/v0/status HTTP/1.1\r\n"));
        assert!(req.contains("\r\nHost: local-tailscaled.sock\r\n"));
        assert!(req.contains("\r\nSec-Tailscale: localapi\r\n"));
        assert!(req.contains("\r\nConnection: close\r\n"));
        assert!(!req.contains("Content-Length"));
        assert!(req.ends_with("\r\n\r\n"));
    }

    #[test]
    fn request_with_body_sets_content_length() {
        let req = build_request("POST", "/localapi/v0/x", Some(b"{\"a\":1}")).unwrap();
        let text = String::from_utf8(req).unwrap();
        assert!(text.contains("Content-Length: 7\r\n"));
        assert!(text.ends_with("\r\n\r\n{\"a\":1}"));
    }

    #[test]
    fn request_rejects_injection() {
        assert!(build_request("GET", "/a b", None).is_err());
        assert!(build_request("GET", "/a\r\nHost: evil", None).is_err());
        assert!(build_request("GET", "no-slash", None).is_err());
        assert!(build_request("get", "/a", None).is_err());
        assert!(build_request("GET\r\n", "/a", None).is_err());
        assert!(build_request("", "/a", None).is_err());
    }

    #[test]
    fn head_parsing() {
        let h = head("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\ncontent-length: 5");
        assert_eq!(h.status, 200);
        assert_eq!(h.reason, "OK");
        assert_eq!(h.header("Content-Length"), Some("5"));
        assert!(h.is_success());
        assert_eq!(h.framing().unwrap(), Framing::Length(5));

        let h = head("HTTP/1.1 403 Forbidden");
        assert!(!h.is_success());
        assert_eq!(h.framing().unwrap(), Framing::UntilEof);

        let h = head("HTTP/1.1 500");
        assert_eq!(h.status, 500);
        assert_eq!(h.reason, "");

        let h = head("HTTP/1.1 200 OK\r\nTransfer-Encoding: Chunked");
        assert_eq!(h.framing().unwrap(), Framing::Chunked);

        assert_eq!(head("HTTP/1.1 204 No Content").framing().unwrap(), Framing::None);
        assert_eq!(head("HTTP/1.1 304 Not Modified\r\nContent-Length: 9").framing().unwrap(), Framing::None);
    }

    #[test]
    fn head_rejects_garbage() {
        assert!(parse_head(b"hello garbage").is_err());
        assert!(parse_head(b"HTTP/2 200 OK").is_err());
        assert!(parse_head(b"HTTP/1.1 2x0 OK").is_err());
        assert!(parse_head(b"HTTP/1.1 999 OK").is_err());
        assert!(parse_head(b"HTTP/1.1 200 OK\r\nno colon here").is_err());
        assert!(parse_head(b"HTTP/1.1 200 OK\r\n bad: header").is_err());
        assert!(parse_head(&[0xff, 0xfe, 0x00]).is_err());
        assert!(parse_head(b"").is_err());
    }

    #[test]
    fn framing_errors() {
        assert!(head("HTTP/1.1 200 OK\r\nContent-Length: abc").framing().is_err());
        assert!(head("HTTP/1.1 200 OK\r\nContent-Length: -1").framing().is_err());
        assert!(head("HTTP/1.1 200 OK\r\nContent-Length: 4\r\nContent-Length: 5").framing().is_err());
        assert_eq!(
            head("HTTP/1.1 200 OK\r\nContent-Length: 4\r\nContent-Length: 4").framing().unwrap(),
            Framing::Length(4)
        );
        assert!(head("HTTP/1.1 200 OK\r\nTransfer-Encoding: gzip, chunked").framing().is_err());
        assert!(head("HTTP/1.1 200 OK\r\nTransfer-Encoding: gzip").framing().is_err());
    }

    #[test]
    fn find_head_end_works() {
        assert_eq!(find_head_end(b"HTTP/1.1 200 OK\r\n\r\nbody"), Some(19));
        assert_eq!(find_head_end(b"HTTP/1.1 200 OK\r\n"), None);
    }

    fn decode_all(framing: Framing, pieces: &[&[u8]]) -> Result<(Vec<u8>, bool), String> {
        let mut dec = BodyDecoder::new(framing, 1024);
        let mut out = Vec::new();
        for p in pieces {
            dec.feed(p, &mut out)?;
        }
        Ok((out, dec.is_done()))
    }

    #[test]
    fn length_decoder() {
        let (out, done) = decode_all(Framing::Length(5), &[b"he", b"llo", b"EXTRA"]).unwrap();
        assert_eq!(out, b"hello");
        assert!(done);
        let (out, done) = decode_all(Framing::Length(5), &[b"he"]).unwrap();
        assert_eq!(out, b"he");
        assert!(!done);
        assert!(BodyDecoder::new(Framing::Length(5), 10).finish_eof().is_err());
        assert!(decode_all(Framing::Length(0), &[]).unwrap().1);
    }

    #[test]
    fn eof_decoder() {
        let mut dec = BodyDecoder::new(Framing::UntilEof, 100);
        let mut out = Vec::new();
        dec.feed(b"abc", &mut out).unwrap();
        dec.feed(b"def", &mut out).unwrap();
        assert!(!dec.is_done());
        assert!(dec.finish_eof().is_ok());
        assert_eq!(out, b"abcdef");
    }

    #[test]
    fn chunked_decoder_whole_and_split_anywhere() {
        let wire: &[u8] = b"5\r\nhello\r\n6;ext=1\r\n world\r\n0\r\nTrailer: x\r\n\r\n";
        let (out, done) = decode_all(Framing::Chunked, &[wire]).unwrap();
        assert_eq!(out, b"hello world");
        assert!(done);
        // Every possible two-way split, and fully byte-by-byte, must decode identically.
        for i in 0..=wire.len() {
            let (out, done) = decode_all(Framing::Chunked, &[&wire[..i], &wire[i..]]).unwrap();
            assert_eq!(out, b"hello world", "split at {i}");
            assert!(done, "split at {i}");
        }
        let bytes: Vec<&[u8]> = wire.chunks(1).collect();
        let (out, done) = decode_all(Framing::Chunked, &bytes).unwrap();
        assert_eq!(out, b"hello world");
        assert!(done);
    }

    #[test]
    fn chunked_decoder_hex_and_bare_lf_tolerance() {
        let wire = b"A\n0123456789\n0\n\n";
        let (out, done) = decode_all(Framing::Chunked, &[wire]).unwrap();
        assert_eq!(out, b"0123456789");
        assert!(done);
    }

    #[test]
    fn chunked_decoder_errors() {
        assert!(decode_all(Framing::Chunked, &[b"zz\r\nabc\r\n"]).is_err());
        assert!(decode_all(Framing::Chunked, &[b"\r\n"]).is_err());
        assert!(decode_all(Framing::Chunked, &[b"3\r\nabcXY"]).is_err(), "bad chunk terminator");
        assert!(decode_all(Framing::Chunked, &[b"FFFFFFFFFFFFFFFFF\r\n"]).is_err(), "size too long");
        let long = vec![b'1'; MAX_FRAMING_LINE_BYTES + 10];
        assert!(decode_all(Framing::Chunked, &[&long]).is_err());
        // Truncated stream: not done and EOF is an error.
        let mut dec = BodyDecoder::new(Framing::Chunked, 100);
        let mut out = Vec::new();
        dec.feed(b"5\r\nhel", &mut out).unwrap();
        assert!(!dec.is_done());
        assert!(dec.finish_eof().is_err());
    }

    #[test]
    fn decoder_enforces_max() {
        assert!(decode_all(Framing::Length(2000), &[&[b'a'; 2000]]).is_err());
        assert!(decode_all(Framing::UntilEof, &[&[b'a'; 2000]]).is_err());
        let wire = format!("7D0\r\n{}\r\n0\r\n\r\n", "a".repeat(2000));
        assert!(decode_all(Framing::Chunked, &[wire.as_bytes()]).is_err());
    }

    #[test]
    fn line_splitter_handles_partial_crlf_and_blank_lines() {
        let mut s = LineSplitter::default();
        assert!(s.feed(b"{\"a\":").unwrap().is_empty());
        assert_eq!(s.feed(b"1}\r\n\n{\"b\":2}\n{\"c").unwrap(), vec!["{\"a\":1}", "{\"b\":2}"]);
        assert_eq!(s.feed(b"\":3}\n").unwrap(), vec!["{\"c\":3}"]);
    }

    #[test]
    fn line_splitter_caps_line_length() {
        let mut s = LineSplitter::default();
        let big = vec![b'x'; MAX_BUS_LINE_BYTES + 1];
        assert!(s.feed(&big).is_err());
    }

    #[test]
    fn http_error_message_shapes() {
        let h = head("HTTP/1.1 403 Forbidden");
        assert_eq!(http_error(&h, b"access denied\n"), "LocalAPI HTTP 403: access denied");
        assert_eq!(http_error(&h, b"{\"error\":\"no way\"}"), "LocalAPI HTTP 403: no way");
        assert_eq!(http_error(&h, b"  "), "LocalAPI HTTP 403: Forbidden");
        let long = "x".repeat(2000);
        assert!(http_error(&h, long.as_bytes()).len() < 600);
    }

    #[test]
    fn profiles_mapping_matches_cli_shape() {
        let list: Vec<RawProfile> = serde_json::from_str(
            r#"[{"ID":"1a","Name":"work","NetworkProfile":{"MagicDNSName":"x.ts.net","DomainName":"example.org","DisplayName":"Example Org"},
                  "UserProfile":{"ID":7,"LoginName":"a@example.org","DisplayName":"A"},"Key":"k","ControlURL":"u"},
                 {"ID":"2b","Name":"home","NetworkProfile":{"DomainName":"home.test","DisplayName":""},
                  "UserProfile":{"LoginName":"h@home.test"}},
                 {"ID":"3c"}]"#,
        )
        .unwrap();
        let mapped = map_profiles(list, "2b");
        assert_eq!(mapped.len(), 3);
        assert_eq!(mapped[0].id, "1a");
        assert_eq!(mapped[0].nickname, "work");
        assert_eq!(mapped[0].tailnet, "Example Org");
        assert_eq!(mapped[0].account, "a@example.org");
        assert!(!mapped[0].selected);
        assert_eq!(mapped[1].tailnet, "home.test", "falls back to the domain name");
        assert!(mapped[1].selected);
        assert!(!mapped[2].selected);
        assert_eq!(mapped[2].account, "");
    }

    #[test]
    fn profiles_mapping_with_no_current_selects_nothing() {
        let list: Vec<RawProfile> = serde_json::from_str(r#"[{"ID":""},{"ID":"x"}]"#).unwrap();
        assert!(map_profiles(list, "").iter().all(|p| !p.selected));
    }

    #[test]
    fn real_shaped_prefs_parse_and_drop_secrets() {
        // Fictional values; same shape as the daemon's /prefs output (including the masked Config block).
        let json = r#"{"ControlURL":"https://controlplane.example","RouteAll":true,"ExitNodeID":"nABC","ExitNodeIP":"",
            "ExitNodeAllowLANAccess":true,"CorpDNS":true,"RunSSH":false,"RunWebClient":false,"WantRunning":true,
            "LoggedOut":false,"ShieldsUp":false,"AdvertiseTags":null,"Hostname":"box","AdvertiseRoutes":["10.0.0.0/24"],
            "OperatorUser":"me","AutoUpdate":{"Check":true,"Apply":false},"AppConnector":{"Advertise":false},
            "Config":{"PrivateNodeKey":"privkey:0000","UserProfile":{"LoginName":"a@b"},"NodeID":"n1"},"NetfilterMode":2}"#;
        let p: TailscalePrefs = serde_json::from_str(json).unwrap();
        assert_eq!(p.route_all, Some(true));
        assert_eq!(p.exit_node_id.as_deref(), Some("nABC"));
        assert_eq!(p.exit_node_allow_lan_access, Some(true));
        assert_eq!(p.hostname.as_deref(), Some("box"));
        assert_eq!(p.advertise_routes.as_deref(), Some(&["10.0.0.0/24".to_string()][..]));
        assert_eq!(p.auto_update.as_ref().and_then(|a| a.apply), Some(false));
        assert!(!format!("{:?}", p).contains("privkey"));
    }

    fn classify(line: &str) -> BusChange {
        classify_bus_line(line).expect("valid line")
    }

    #[test]
    fn bus_classification() {
        // Initial message: state + prefs.
        let c = classify(r#"{"Version":"1.2","SessionID":"s","ErrMessage":null,"LoginFinished":null,"State":6,"Prefs":{"WantRunning":true},"Engine":null}"#);
        assert!(c.state && c.prefs && !c.peers && !c.login && !c.error);
        // State only.
        let c = classify(r#"{"State":2}"#);
        assert!(c.state && !c.prefs);
        // Prefs only.
        let c = classify(r#"{"Prefs":{"CorpDNS":false}}"#);
        assert!(c.prefs && !c.state);
        // Login.
        assert!(classify(r#"{"BrowseToURL":"https://login.example/a"}"#).login);
        assert!(classify(r#"{"LoginFinished":{}}"#).login);
        // Error / health / suspended.
        assert!(classify(r#"{"ErrMessage":"boom"}"#).error);
        assert!(classify(r#"{"Health":{"Warnings":{}}}"#).health);
        assert!(classify(r#"{"Suspended":true}"#).resync);
        assert!(!classify(r#"{"Suspended":false}"#).resync);
        // Peers.
        assert!(classify(r#"{"PeersChanged":[{"ID":1}]}"#).peers);
        assert!(classify(r#"{"PeersRemoved":[5]}"#).peers);
        assert!(classify(r#"{"SelfChange":{"ID":1}}"#).peers);
        assert!(classify(r#"{"NetMap":{"Peers":[]}}"#).peers, "older daemons");
        assert!(classify(r#"{"PeerChangedPatch":[{"NodeID":1,"Online":false}]}"#).peers);
        assert!(classify(r#"{"PeerChangedPatch":[{"NodeID":1,"KeyExpiry":"2027-01-01T00:00:00Z"}]}"#).peers);
    }

    #[test]
    fn bus_noise_is_ignored() {
        assert!(classify(r#"{"Version":"1.2"}"#).is_empty());
        assert!(classify(r#"{"Engine":{"RBytes":1,"WBytes":2,"NumLive":1,"LivePeers":{}}}"#).is_empty());
        assert!(classify(r#"{"PeerChangedPatch":[{"NodeID":1,"DERPRegion":3,"Endpoints":["1.2.3.4:5"]}]}"#).is_empty());
        assert!(classify(r#"{"PeerChangedPatch":[{"NodeID":1,"Online":null}]}"#).is_empty());
        assert!(classify(r#"{"PeersChanged":[],"PeersRemoved":null}"#).is_empty());
        assert!(classify(r#"{}"#).is_empty());
        assert!(classify(r#"{"ClientVersion":{"RunningLatest":true},"FilesWaiting":null,"SomethingNew":{"x":1}}"#).is_empty());
    }

    #[test]
    fn bus_classification_is_type_tolerant() {
        // A future daemon changing a field's type must not break parsing.
        assert!(classify(r#"{"State":"Running","Prefs":[1,2],"Health":7}"#).state);
        assert!(classify_bus_line("not json").is_err());
        assert!(classify_bus_line("[1,2]").is_err());
        assert!(classify_bus_line("").is_err());
    }

    #[test]
    fn bus_change_merge() {
        let mut a = BusChange { state: true, ..Default::default() };
        a.merge(BusChange { peers: true, ..Default::default() });
        assert!(a.state && a.peers && !a.prefs);
        assert!(BusChange::default().is_empty());
        assert!(!a.is_empty());
    }

    #[test]
    fn coalescer_leading_and_trailing_edge() {
        let t0 = Instant::now();
        let w = Duration::from_millis(500);
        let mut c = Coalescer::new(w);
        let state = BusChange { state: true, ..Default::default() };
        let peers = BusChange { peers: true, ..Default::default() };
        let prefs = BusChange { prefs: true, ..Default::default() };

        // First change fires immediately.
        assert_eq!(c.push(t0, state), Some(state));
        assert!(c.deadline().is_none());
        // A burst inside the window is held and merged.
        assert_eq!(c.push(t0 + Duration::from_millis(10), peers), None);
        assert_eq!(c.push(t0 + Duration::from_millis(20), prefs), None);
        assert_eq!(c.deadline(), Some(t0 + w));
        assert_eq!(c.take_due(t0 + Duration::from_millis(100)), None, "not due yet");
        let due = c.take_due(t0 + w).expect("due");
        assert!(due.peers && due.prefs && !due.state);
        assert!(c.deadline().is_none());
        // Right after the trailing fire the window is closed again, so the next change is held...
        assert_eq!(c.push(t0 + w + Duration::from_millis(1), state), None);
        assert!(c.take_due(t0 + w * 2).is_some());
        // ...and after a quiet window it fires immediately again.
        assert_eq!(c.push(t0 + w * 4, peers), Some(peers));
        // flush ignores the window.
        assert_eq!(c.push(t0 + w * 4 + Duration::from_millis(1), state), None);
        assert_eq!(c.flush(), Some(state));
        assert_eq!(c.flush(), None);
    }

    #[test]
    fn backoff_doubles_and_caps() {
        let max = Duration::from_secs(30);
        let mut d = Duration::from_millis(500);
        let mut seen = vec![d];
        for _ in 0..10 {
            d = next_backoff(d, max);
            seen.push(d);
        }
        assert_eq!(seen[1], Duration::from_secs(1));
        assert_eq!(seen[2], Duration::from_secs(2));
        assert_eq!(*seen.last().unwrap(), max);
        assert!(seen.windows(2).all(|w| w[1] >= w[0]));
        assert_eq!(next_backoff(Duration::MAX, max), max);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Tests: async, against a fake LocalAPI server on a Unix socket in a unique temp dir
// ---------------------------------------------------------------------------------------------------------------

#[cfg(all(test, unix))]
mod fake_server_tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};
    use tokio::net::{UnixListener, UnixStream};
    use tokio::sync::mpsc;

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    /// Unique temp dir holding the socket; removed on drop.
    struct TempSock {
        dir: PathBuf,
        path: PathBuf,
    }

    impl TempSock {
        fn new(tag: &str) -> Self {
            let n = COUNTER.fetch_add(1, Ordering::SeqCst);
            let dir = std::env::temp_dir().join(format!("tsm-lapi-{}-{}-{}", std::process::id(), n, tag));
            std::fs::create_dir_all(&dir).expect("temp dir");
            let path = dir.join("s.sock");
            TempSock { dir, path }
        }
    }

    impl Drop for TempSock {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    /// What the fake daemon does with one accepted connection.
    #[derive(Clone)]
    enum Script {
        /// Send these bytes and close.
        Respond(Vec<u8>),
        /// Send these bytes, then keep the connection open until the client goes away.
        RespondAndHold(Vec<u8>),
        /// Accept, read the request, never answer.
        Hang,
    }

    type Requests = Arc<Mutex<Vec<String>>>;

    /// Serves one script per accepted connection (the last script repeats). Returns the captured request heads.
    fn serve(listener: UnixListener, scripts: Vec<Script>) -> Requests {
        let seen: Requests = Arc::new(Mutex::new(Vec::new()));
        let seen2 = seen.clone();
        tokio::spawn(async move {
            let mut i = 0usize;
            loop {
                let Ok((mut conn, _)) = listener.accept().await else { return };
                let script = scripts[i.min(scripts.len() - 1)].clone();
                i += 1;
                let seen = seen2.clone();
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 1024];
                    while find_head_end(&buf).is_none() {
                        match conn.read(&mut tmp).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => buf.extend_from_slice(&tmp[..n]),
                        }
                    }
                    seen.lock().unwrap().push(String::from_utf8_lossy(&buf).into_owned());
                    match script {
                        Script::Respond(bytes) => {
                            let _ = conn.write_all(&bytes).await;
                            let _ = conn.shutdown().await;
                        }
                        Script::RespondAndHold(bytes) => {
                            let _ = conn.write_all(&bytes).await;
                            let _ = conn.flush().await;
                            // Park until the client closes.
                            let mut sink = [0u8; 64];
                            while matches!(conn.read(&mut sink).await, Ok(n) if n > 0) {}
                        }
                        Script::Hang => {
                            let mut sink = [0u8; 64];
                            while matches!(conn.read(&mut sink).await, Ok(n) if n > 0) {}
                        }
                    }
                });
            }
        });
        seen
    }

    fn fast_limits() -> Limits {
        Limits { connect: Duration::from_millis(500), request: Duration::from_millis(300) }
    }

    fn ok_json(body: &str) -> Vec<u8> {
        format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}", body.len(), body).into_bytes()
    }

    fn chunk(s: &str) -> Vec<u8> {
        format!("{:x}\r\n{}\r\n", s.len(), s).into_bytes()
    }

    const STATUS_JSON: &str = r#"{"Version":"1.2.3","BackendState":"Running","Self":{"ID":"n1","PublicKey":"nodekey:aa","HostName":"box","DNSName":"box.t.ts.net.","OS":"linux"},"Peer":{"nodekey:bb":{"ID":"n2","PublicKey":"nodekey:bb","HostName":"other","DNSName":"other.t.ts.net.","OS":"windows","Online":true}},"SomethingNew":[1,2,3]}"#;

    #[tokio::test]
    async fn content_length_body_and_request_headers() {
        let t = TempSock::new("cl");
        let listener = UnixListener::bind(&t.path).unwrap();
        let seen = serve(listener, vec![Script::Respond(ok_json(STATUS_JSON))]);
        let st: TailscaleStatus = get_json_from(std::slice::from_ref(&t.path), fast_limits(), "status").await.unwrap();
        assert_eq!(st.backend_state, "Running");
        assert_eq!(st.self_node.as_ref().unwrap().host_name, "box");
        assert_eq!(st.peer.as_ref().unwrap().len(), 1);
        let reqs = seen.lock().unwrap();
        assert_eq!(reqs.len(), 1);
        assert!(reqs[0].starts_with("GET /localapi/v0/status HTTP/1.1\r\n"));
        assert!(reqs[0].contains("Host: local-tailscaled.sock\r\n"));
        assert!(reqs[0].contains("Sec-Tailscale: localapi\r\n"));
        assert!(reqs[0].contains("Connection: close\r\n"));
    }

    #[tokio::test]
    async fn files_listing_null_list_and_denied() {
        let t = TempSock::new("files");
        let listener = UnixListener::bind(&t.path).unwrap();
        let denied = b"HTTP/1.1 403 Forbidden\r\nContent-Length: 18\r\n\r\nfile access denied".to_vec();
        let seen = serve(
            listener,
            vec![
                Script::Respond(ok_json("null")),
                Script::Respond(ok_json(r#"[{"Name":"report.pdf","Size":2048},{"Name":"x.txt","Size":3}]"#)),
                Script::Respond(denied),
            ],
        );
        let empty: Option<Vec<WaitingFile>> = get_json_from(std::slice::from_ref(&t.path), fast_limits(), "files/").await.unwrap();
        assert!(crate::taildrop::from_listing(empty).is_empty());
        let list: Option<Vec<WaitingFile>> = get_json_from(std::slice::from_ref(&t.path), fast_limits(), "files/").await.unwrap();
        let files = crate::taildrop::from_listing(list);
        assert_eq!(files.iter().map(|f| (f.name.as_str(), f.size)).collect::<Vec<_>>(), [("report.pdf", 2048), ("x.txt", 3)]);
        assert!(get_json_from::<Option<Vec<WaitingFile>>>(std::slice::from_ref(&t.path), fast_limits(), "files/").await.is_err());
        assert!(seen.lock().unwrap().iter().all(|r| r.starts_with("GET /localapi/v0/files/ HTTP/1.1\r\n")), "only ever a GET of the listing");
    }

    #[tokio::test]
    async fn chunked_body_across_many_chunks() {
        let t = TempSock::new("chunked");
        let listener = UnixListener::bind(&t.path).unwrap();
        let (a, b) = STATUS_JSON.split_at(40);
        let mut wire = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
        wire.extend(chunk(a));
        wire.extend(chunk(b));
        wire.extend(b"0\r\n\r\n");
        serve(listener, vec![Script::Respond(wire)]);
        let st: TailscaleStatus = get_json_from(std::slice::from_ref(&t.path), fast_limits(), "status").await.unwrap();
        assert_eq!(st.backend_state, "Running");
    }

    #[tokio::test]
    async fn read_to_eof_body() {
        let t = TempSock::new("eof");
        let listener = UnixListener::bind(&t.path).unwrap();
        let mut wire = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n".to_vec();
        wire.extend(STATUS_JSON.as_bytes());
        serve(listener, vec![Script::Respond(wire)]);
        let st: TailscaleStatus = get_json_from(std::slice::from_ref(&t.path), fast_limits(), "status").await.unwrap();
        assert_eq!(st.backend_state, "Running");
    }

    #[tokio::test]
    async fn non_2xx_returns_trimmed_body() {
        let t = TempSock::new("403");
        let listener = UnixListener::bind(&t.path).unwrap();
        let body = "access denied: not the operator\n";
        let wire = format!("HTTP/1.1 403 Forbidden\r\nContent-Type: text/plain\r\nContent-Length: {}\r\n\r\n{}", body.len(), body);
        serve(listener, vec![Script::Respond(wire.into_bytes())]);
        let err = get_json_from::<TailscaleStatus>(std::slice::from_ref(&t.path), fast_limits(), "status").await.unwrap_err();
        assert!(err.contains("403"), "{err}");
        assert!(err.contains("access denied: not the operator"), "{err}");
        assert!(!err.ends_with('\n'));
    }

    #[tokio::test]
    async fn non_2xx_with_json_error_field() {
        let t = TempSock::new("500");
        let listener = UnixListener::bind(&t.path).unwrap();
        let body = r#"{"error":"profile not found"}"#;
        let wire = format!("HTTP/1.1 404 Not Found\r\nContent-Length: {}\r\n\r\n{}", body.len(), body);
        serve(listener, vec![Script::Respond(wire.into_bytes())]);
        let err = get_json_from::<TailscaleStatus>(std::slice::from_ref(&t.path), fast_limits(), "profiles/x").await.unwrap_err();
        assert_eq!(err, "LocalAPI HTTP 404: profile not found");
    }

    #[tokio::test]
    async fn request_times_out() {
        let t = TempSock::new("timeout");
        let listener = UnixListener::bind(&t.path).unwrap();
        serve(listener, vec![Script::Hang]);
        let started = std::time::Instant::now();
        let err = get_json_from::<TailscaleStatus>(std::slice::from_ref(&t.path), fast_limits(), "status").await.unwrap_err();
        assert!(err.contains("timed out"), "{err}");
        assert!(started.elapsed() < Duration::from_secs(3));
    }

    #[tokio::test]
    async fn truncated_body_is_an_error() {
        let t = TempSock::new("trunc");
        let listener = UnixListener::bind(&t.path).unwrap();
        serve(listener, vec![Script::Respond(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n{\"a\":".to_vec())]);
        let err = get_json_from::<serde_json::Value>(std::slice::from_ref(&t.path), fast_limits(), "status").await.unwrap_err();
        assert!(err.contains("before the response was complete"), "{err}");
    }

    #[tokio::test]
    async fn garbage_response_is_an_error() {
        for (i, wire) in [
            b"this is not http at all\r\n\r\n".to_vec(),
            b"no terminator and then close".to_vec(),
            Vec::new(),
            vec![0xff, 0xfe, b'\r', b'\n', b'\r', b'\n'],
        ]
        .into_iter()
        .enumerate()
        {
            let t = TempSock::new(&format!("garbage{i}"));
            let listener = UnixListener::bind(&t.path).unwrap();
            serve(listener, vec![Script::Respond(wire)]);
            let err = get_json_from::<serde_json::Value>(std::slice::from_ref(&t.path), fast_limits(), "status").await.unwrap_err();
            assert!(err.contains("Malformed HTTP response"), "case {i}: {err}");
        }
    }

    #[tokio::test]
    async fn invalid_json_body_error_does_not_echo_body() {
        let t = TempSock::new("badjson");
        let listener = UnixListener::bind(&t.path).unwrap();
        serve(listener, vec![Script::Respond(ok_json("{\"secret-looking-value\": nope}"))]);
        let err = get_json_from::<TailscaleStatus>(std::slice::from_ref(&t.path), fast_limits(), "status").await.unwrap_err();
        assert!(err.contains("Failed to parse"), "{err}");
        assert!(!err.contains("secret-looking-value"), "{err}");
    }

    #[tokio::test]
    async fn missing_socket_reports_all_candidates() {
        let t = TempSock::new("missing");
        let other = t.dir.join("other.sock");
        let err = get_json_from::<TailscaleStatus>(&[t.path.clone(), other.clone()], fast_limits(), "status").await.unwrap_err();
        assert!(err.contains("Cannot reach"), "{err}");
        assert!(err.contains("s.sock") && err.contains("other.sock"), "{err}");
    }

    #[tokio::test]
    async fn falls_through_to_second_candidate() {
        let t = TempSock::new("fallthrough");
        let missing = t.dir.join("missing.sock");
        let listener = UnixListener::bind(&t.path).unwrap();
        serve(listener, vec![Script::Respond(ok_json(STATUS_JSON))]);
        let st: TailscaleStatus = get_json_from(&[missing, t.path.clone()], fast_limits(), "status").await.unwrap();
        assert_eq!(st.backend_state, "Running");
    }

    #[tokio::test]
    async fn prefs_and_profiles_via_fake_daemon() {
        let t = TempSock::new("profiles");
        let listener = UnixListener::bind(&t.path).unwrap();
        // Connections are accepted concurrently by profiles_from, so answer by request path instead of by order.
        tokio::spawn(async move {
            loop {
                let Ok((mut conn, _)) = listener.accept().await else { return };
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 1024];
                    while find_head_end(&buf).is_none() {
                        match conn.read(&mut tmp).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => buf.extend_from_slice(&tmp[..n]),
                        }
                    }
                    let req = String::from_utf8_lossy(&buf).into_owned();
                    let body = if req.starts_with("GET /localapi/v0/profiles/current ") {
                        r#"{"ID":"p2","Name":"home","NetworkProfile":{"DomainName":"home.test","DisplayName":"Home"},"UserProfile":{"LoginName":"h@home.test"}}"#
                    } else if req.starts_with("GET /localapi/v0/profiles/ ") {
                        r#"[{"ID":"p1","Name":"work","NetworkProfile":{"DomainName":"w.test","DisplayName":"W"},"UserProfile":{"LoginName":"w@w.test"}},
                            {"ID":"p2","Name":"home","NetworkProfile":{"DomainName":"home.test","DisplayName":"Home"},"UserProfile":{"LoginName":"h@home.test"}}]"#
                    } else if req.starts_with("GET /localapi/v0/prefs ") {
                        r#"{"RouteAll":true,"CorpDNS":false,"Config":{"PrivateNodeKey":"privkey:00"}}"#
                    } else {
                        "{}"
                    };
                    let _ = conn.write_all(&ok_json(body)).await;
                    let _ = conn.shutdown().await;
                });
            }
        });
        let c = [t.path.clone()];
        let profiles = profiles_from(&c, fast_limits()).await.unwrap();
        assert_eq!(profiles.len(), 2);
        assert!(!profiles[0].selected);
        assert!(profiles[1].selected);
        assert_eq!(profiles[1].tailnet, "Home");
        let prefs: TailscalePrefs = get_json_from(&c, fast_limits(), "prefs").await.unwrap();
        assert_eq!(prefs.route_all, Some(true));
        assert_eq!(prefs.corp_dns, Some(false));
    }

    // ---- IPN bus ----

    fn bus_head() -> Vec<u8> {
        b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec()
    }

    fn fast_watch() -> WatchConfig {
        WatchConfig {
            limits: Limits { connect: Duration::from_millis(500), request: Duration::from_secs(2) },
            coalesce: Duration::from_millis(150),
            backoff_initial: Duration::from_millis(20),
            backoff_max: Duration::from_millis(100),
        }
    }

    fn spawn_watch(
        candidates: Vec<PathBuf>,
        cfg: WatchConfig,
    ) -> (mpsc::UnboundedReceiver<BusChange>, watch::Sender<bool>, tokio::task::JoinHandle<Result<(), String>>) {
        let (tx, rx) = mpsc::unbounded_channel();
        let (stop_tx, stop_rx) = watch::channel(false);
        let handle = tokio::spawn(async move {
            watch_at(
                &candidates,
                cfg,
                move |c| {
                    let _ = tx.send(c);
                },
                stop_rx,
            )
            .await
        });
        (rx, stop_tx, handle)
    }

    async fn next(rx: &mut mpsc::UnboundedReceiver<BusChange>) -> BusChange {
        tokio::time::timeout(Duration::from_secs(3), rx.recv()).await.expect("callback in time").expect("channel open")
    }

    #[tokio::test]
    async fn bus_mask_and_request_path() {
        let t = TempSock::new("busreq");
        let listener = UnixListener::bind(&t.path).unwrap();
        let mut wire = bus_head();
        wire.extend(chunk("{\"State\":6}\n"));
        let seen = serve(listener, vec![Script::RespondAndHold(wire)]);
        let (mut rx, stop, handle) = spawn_watch(vec![t.path.clone()], fast_watch());
        let first = next(&mut rx).await;
        assert!(first.state);
        stop.send(true).unwrap();
        handle.await.unwrap().unwrap();
        let reqs = seen.lock().unwrap();
        assert!(reqs[0].starts_with(&format!("GET /localapi/v0/watch-ipn-bus?mask={BUS_MASK} HTTP/1.1\r\n")), "{}", reqs[0]);
        assert_eq!(BUS_MASK, 36886);
        // Obsolete bits must never be requested: bit 3 (InitialNetMap) and bit 8 (RateLimit).
        assert_eq!(BUS_MASK & ((1 << 3) | (1 << 8)), 0);
    }

    #[tokio::test]
    async fn bus_coalesces_bursts_and_skips_noise() {
        let t = TempSock::new("burst");
        let listener = UnixListener::bind(&t.path).unwrap();
        let mut wire = bus_head();
        // Initial message, then noise, then a burst of peer changes split across chunk boundaries.
        wire.extend(chunk("{\"State\":6,\"Prefs\":{}}\n{\"Engine\":{\"RBytes\":1}}\n"));
        wire.extend(chunk("{\"PeersChanged\":[{\"ID\":1}]}\n{\"PeersCh"));
        wire.extend(chunk("anged\":[{\"ID\":2}]}\ngarbage line\n{\"PeersRemoved\":[3]}\n"));
        serve(listener, vec![Script::RespondAndHold(wire)]);
        let (mut rx, stop, handle) = spawn_watch(vec![t.path.clone()], fast_watch());
        let first = next(&mut rx).await;
        assert!(first.state && first.prefs && !first.peers, "initial message fires immediately: {first:?}");
        let second = next(&mut rx).await;
        assert!(second.peers && !second.state, "burst merged into one trailing call: {second:?}");
        // Nothing else arrives: exactly two callbacks for four relevant lines.
        assert!(tokio::time::timeout(Duration::from_millis(400), rx.recv()).await.is_err());
        stop.send(true).unwrap();
        handle.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn bus_reconnects_with_backoff_after_drop() {
        let t = TempSock::new("reconnect");
        let listener = UnixListener::bind(&t.path).unwrap();
        let mut first = bus_head();
        first.extend(chunk("{\"State\":6}\n"));
        // Connection 1 ends cleanly after one message (no terminating chunk -> read EOF); connection 2 stays up.
        let mut second = bus_head();
        second.extend(chunk("{\"State\":5}\n"));
        serve(listener, vec![Script::Respond(first), Script::RespondAndHold(second)]);
        let (mut rx, stop, handle) = spawn_watch(vec![t.path.clone()], fast_watch());
        assert!(next(&mut rx).await.state);
        let again = next(&mut rx).await;
        assert!(again.state, "initial message of the second connection triggers a refresh");
        stop.send(true).unwrap();
        handle.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn bus_waits_for_daemon_that_starts_late() {
        let t = TempSock::new("late");
        let (mut rx, stop, handle) = spawn_watch(vec![t.path.clone()], fast_watch());
        tokio::time::sleep(Duration::from_millis(150)).await;
        let listener = UnixListener::bind(&t.path).unwrap();
        let mut wire = bus_head();
        wire.extend(chunk("{\"State\":6}\n"));
        serve(listener, vec![Script::RespondAndHold(wire)]);
        assert!(next(&mut rx).await.state);
        stop.send(true).unwrap();
        handle.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn bus_http_error_is_retried_not_fatal() {
        let t = TempSock::new("buserr");
        let listener = UnixListener::bind(&t.path).unwrap();
        let denied = b"HTTP/1.1 403 Forbidden\r\nContent-Length: 6\r\n\r\ndenied".to_vec();
        let mut good = bus_head();
        good.extend(chunk("{\"State\":6}\n"));
        serve(listener, vec![Script::Respond(denied), Script::RespondAndHold(good)]);
        let (mut rx, stop, handle) = spawn_watch(vec![t.path.clone()], fast_watch());
        assert!(next(&mut rx).await.state);
        stop.send(true).unwrap();
        handle.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn bus_stops_promptly_while_connected_and_idle() {
        let t = TempSock::new("stopidle");
        let listener = UnixListener::bind(&t.path).unwrap();
        // Head only, no data: the watcher sits in read().
        serve(listener, vec![Script::RespondAndHold(bus_head())]);
        let (_rx, stop, handle) = spawn_watch(vec![t.path.clone()], fast_watch());
        tokio::time::sleep(Duration::from_millis(100)).await;
        stop.send(true).unwrap();
        let res = tokio::time::timeout(Duration::from_secs(2), handle).await.expect("stopped promptly");
        res.unwrap().unwrap();
    }

    #[tokio::test]
    async fn bus_stops_promptly_while_waiting_for_head_and_while_disconnected() {
        // Server accepts but never answers.
        let t = TempSock::new("stophang");
        let listener = UnixListener::bind(&t.path).unwrap();
        serve(listener, vec![Script::Hang]);
        let (_rx, stop, handle) = spawn_watch(vec![t.path.clone()], WatchConfig {
            limits: Limits { connect: Duration::from_secs(1), request: Duration::from_secs(30) },
            ..fast_watch()
        });
        tokio::time::sleep(Duration::from_millis(100)).await;
        stop.send(true).unwrap();
        tokio::time::timeout(Duration::from_secs(2), handle).await.expect("stopped promptly").unwrap().unwrap();

        // No daemon at all, long backoff: still stops at once.
        let t2 = TempSock::new("stopdown");
        let cfg = WatchConfig { backoff_initial: Duration::from_secs(30), backoff_max: Duration::from_secs(30), ..fast_watch() };
        let (_rx, stop, handle) = spawn_watch(vec![t2.path.clone()], cfg);
        tokio::time::sleep(Duration::from_millis(100)).await;
        stop.send(true).unwrap();
        tokio::time::timeout(Duration::from_secs(2), handle).await.expect("stopped promptly").unwrap().unwrap();
    }

    #[tokio::test]
    async fn bus_stops_when_sender_dropped_or_already_stopped() {
        let t = TempSock::new("dropped");
        let (_rx, stop, handle) = spawn_watch(vec![t.path.clone()], fast_watch());
        drop(stop);
        tokio::time::timeout(Duration::from_secs(2), handle).await.expect("stopped").unwrap().unwrap();

        let (tx, stop_rx) = watch::channel(true);
        let res = tokio::time::timeout(Duration::from_secs(1), watch_at(std::slice::from_ref(&t.path), fast_watch(), |_| {}, stop_rx))
            .await
            .expect("returns immediately");
        assert!(res.is_ok());
        drop(tx);
    }

    #[tokio::test]
    async fn unix_stream_type_is_the_transport() {
        // Guards the cfg(unix) alias used by connect_one.
        let t = TempSock::new("alias");
        let listener = UnixListener::bind(&t.path).unwrap();
        let accept = tokio::spawn(async move { listener.accept().await.is_ok() });
        let _s: UnixStream = connect_one(&t.path, Duration::from_millis(500)).await.unwrap();
        assert!(accept.await.unwrap());
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Live test (read-only GETs against the real local daemon)
// ---------------------------------------------------------------------------------------------------------------

/// Run with: `cargo test -- --ignored --nocapture localapi`. Only issues GET requests; nothing is mutated.
#[cfg(test)]
mod live_tests {
    use super::*;
    use crate::debug_logger::DebugLogger;
    use crate::tailscale::TailscaleCli;

    #[tokio::test]
    #[ignore = "needs a running tailscaled and access to its LocalAPI socket"]
    async fn live_localapi_matches_cli() {
        let logger = DebugLogger::new(50);

        // Status: compare key facts with the CLI. Peers can flap between the two reads, so allow a few attempts.
        let mut last = String::new();
        let mut ok = false;
        for _ in 0..3 {
            let api = status().await.expect("LocalAPI status");
            let cli = TailscaleCli::get_status(None, &logger).await.expect("CLI status");
            let api_peers = api.peer.as_ref().map_or(0, |p| p.len());
            let cli_peers = cli.peer.as_ref().map_or(0, |p| p.len());
            let api_host = api.self_node.as_ref().map(|s| s.host_name.clone());
            let cli_host = cli.self_node.as_ref().map(|s| s.host_name.clone());
            println!("LocalAPI: state={} peers={} self={:?}", api.backend_state, api_peers, api_host);
            println!("CLI:      state={} peers={} self={:?}", cli.backend_state, cli_peers, cli_host);
            last = format!("api=({}, {}, {:?}) cli=({}, {}, {:?})", api.backend_state, api_peers, api_host, cli.backend_state, cli_peers, cli_host);
            if api.backend_state == cli.backend_state && api_peers == cli_peers && api_host == cli_host {
                ok = true;
                break;
            }
        }
        assert!(ok, "status mismatch: {last}");

        // Prefs.
        let api_prefs = prefs().await.expect("LocalAPI prefs");
        let cli_prefs = TailscaleCli::get_prefs(None, &logger).await.expect("CLI prefs");
        println!("prefs: corp_dns={:?} run_ssh={:?} operator={:?}", api_prefs.corp_dns, api_prefs.run_ssh, api_prefs.operator_user);
        assert_eq!(api_prefs.route_all, cli_prefs.route_all);
        assert_eq!(api_prefs.exit_node_id, cli_prefs.exit_node_id);
        assert_eq!(api_prefs.exit_node_ip, cli_prefs.exit_node_ip);
        assert_eq!(api_prefs.exit_node_allow_lan_access, cli_prefs.exit_node_allow_lan_access);
        assert_eq!(api_prefs.corp_dns, cli_prefs.corp_dns);
        assert_eq!(api_prefs.run_ssh, cli_prefs.run_ssh);
        assert_eq!(api_prefs.shields_up, cli_prefs.shields_up);
        assert_eq!(api_prefs.want_running, cli_prefs.want_running);
        assert_eq!(api_prefs.hostname, cli_prefs.hostname);
        assert_eq!(api_prefs.operator_user, cli_prefs.operator_user);

        // Profiles.
        let api_profiles = profiles().await.expect("LocalAPI profiles");
        let cli_profiles = TailscaleCli::list_profiles(None, &logger).await.expect("CLI profiles");
        println!("profiles: api={} cli={} (selected: {})", api_profiles.len(), cli_profiles.len(), api_profiles.iter().filter(|p| p.selected).count());
        assert_eq!(api_profiles.len(), cli_profiles.len());
        assert_eq!(api_profiles.iter().filter(|p| p.selected).count(), 1);
        for (a, c) in api_profiles.iter().zip(cli_profiles.iter()) {
            assert_eq!((&a.id, &a.nickname, &a.tailnet, &a.account, a.selected), (&c.id, &c.nickname, &c.tailnet, &c.account, c.selected));
        }

        // Bus: the daemon must accept our mask and deliver the initial message (state + prefs) promptly.
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let (stop_tx, stop_rx) = watch::channel(false);
        let handle = tokio::spawn(async move {
            watch_ipn_bus(
                move |c| {
                    let _ = tx.send(c);
                },
                stop_rx,
            )
            .await
        });
        let first = tokio::time::timeout(Duration::from_secs(5), rx.recv()).await.expect("initial bus message").expect("open");
        println!("bus initial change: {first:?}");
        assert!(first.state && first.prefs);
        stop_tx.send(true).unwrap();
        tokio::time::timeout(Duration::from_secs(2), handle).await.expect("stopped").unwrap().unwrap();
    }
}
