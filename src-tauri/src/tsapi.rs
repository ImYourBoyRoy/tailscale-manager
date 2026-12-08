// ./src-tauri/src/tsapi.rs
// (the lead removes this dead_code allowance when the module is wired into lib.rs)
//! Tailscale control-plane API client (read-only device listing).
//!
//! Used for the "live view of accounts that are not currently connected" feature: the local
//! daemon only knows the active account, so other accounts are read through the official HTTP
//! API with a user-supplied API access token or OAuth client.
//!
//! Reference (checked 2026-12-04):
//! - `GET /api/v2/tailnet/{tailnet}/devices[?fields=default|all]`; `-` means the credential's own
//!   tailnet. `fields=default` omits `enabledRoutes`, `advertisedRoutes` and `clientConnectivity`.
//! - Auth: API access token (`tskey-api-...`) as `Authorization: Bearer <token>` (or HTTP Basic with
//!   the token as username and an empty password), or an OAuth client
//!   (`POST /api/v2/oauth/token`, client credentials, form encoded, one hour access token).
//! - Needed scope: `devices:core:read` (legacy `devices` also works).
//!
//! Security rules enforced here: secrets are only ever sent in the `Authorization` header or the
//! OAuth token request body, never in URLs; `Debug` is redacted for every secret-bearing type;
//! error strings are fixed text that never contains the credential or server-supplied text;
//! redirects are not followed; plain `http` base URLs are refused except for loopback (tests).

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use reqwest::{StatusCode, Url, header, redirect};
use serde::{Deserialize, Deserializer, Serialize};
use tokio::sync::Mutex;

use crate::accounts::SnapshotPeer;

pub const DEFAULT_BASE_URL: &str = "https://api.tailscale.com";
pub const USER_AGENT: &str = "tailscale-manager";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Refresh OAuth access tokens this long before they expire.
const TOKEN_REFRESH_MARGIN: Duration = Duration::from_secs(60);
const DEFAULT_TOKEN_LIFETIME: Duration = Duration::from_secs(3600);
/// Upper bound for any response body we are willing to buffer.
const MAX_BODY_BYTES: usize = 32 * 1024 * 1024;
/// Without `connectedToControl`, a device last seen within this window counts as online.
const ONLINE_GRACE_SECS: i64 = 5 * 60;

// ---------------------------------------------------------------------------------------------
// Credentials
// ---------------------------------------------------------------------------------------------

/// A secret used to call the Tailscale API. `Debug` never prints a secret.
#[derive(Clone, PartialEq, Eq)]
pub enum Credential {
    /// User API access token (`tskey-api-...`).
    ApiKey(String),
    /// OAuth client (`client_id` + `tskey-client-...` secret).
    OAuthClient {
        client_id: String,
        client_secret: String,
    },
}

impl fmt::Debug for Credential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Credential::ApiKey(_) => f.write_str("Credential::ApiKey(<redacted>)"),
            Credential::OAuthClient { client_id, .. } => write!(
                f,
                "Credential::OAuthClient {{ client_id: {client_id:?}, client_secret: <redacted> }}"
            ),
        }
    }
}

/// Wire format of a stored credential: a single JSON string, versioned.
#[derive(Serialize, Deserialize)]
struct StoredEnvelope {
    v: u32,
    #[serde(flatten)]
    credential: StoredCredential,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type")]
enum StoredCredential {
    #[serde(rename = "api_key")]
    ApiKey { key: String },
    #[serde(rename = "oauth_client")]
    OAuthClient {
        client_id: String,
        client_secret: String,
    },
}

const STORED_VERSION: u32 = 1;

/// Trims a pasted secret and rejects anything that cannot be part of a header value. The message
/// names the field only, never the value.
fn clean_secret(label: &str, raw: &str) -> Result<String, String> {
    let value = raw.trim();
    if value.is_empty() {
        return Err(format!("{label} is empty."));
    }
    if value.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(format!("{label} must not contain spaces or line breaks."));
    }
    Ok(value.to_string())
}

impl Credential {
    /// Validated constructor for a pasted API access token.
    pub fn api_key(raw: &str) -> Result<Self, String> {
        Ok(Credential::ApiKey(clean_secret("The API key", raw)?))
    }

    /// Validated constructor for an OAuth client id and secret.
    pub fn oauth_client(client_id: &str, client_secret: &str) -> Result<Self, String> {
        Ok(Credential::OAuthClient {
            client_id: clean_secret("The OAuth client ID", client_id)?,
            client_secret: clean_secret("The OAuth client secret", client_secret)?,
        })
    }

    /// Short non-secret label for UI and logs: `"api_key"` or `"oauth_client"`.
    #[cfg(test)]
    pub fn kind(&self) -> &'static str {
        match self {
            Credential::ApiKey(_) => "api_key",
            Credential::OAuthClient { .. } => "oauth_client",
        }
    }

    /// Serializes to the single secret string kept in the OS keychain. The result contains the
    /// secret: never log it.
    pub fn to_secret_string(&self) -> String {
        let credential = match self {
            Credential::ApiKey(key) => StoredCredential::ApiKey { key: key.clone() },
            Credential::OAuthClient {
                client_id,
                client_secret,
            } => StoredCredential::OAuthClient {
                client_id: client_id.clone(),
                client_secret: client_secret.clone(),
            },
        };
        serde_json::to_string(&StoredEnvelope {
            v: STORED_VERSION,
            credential,
        })
        // Serializing plain strings cannot fail.
        .unwrap_or_default()
    }

    /// Inverse of [`Credential::to_secret_string`]. The error text is fixed (it never echoes the
    /// input).
    pub fn from_secret_string(s: &str) -> Result<Self, String> {
        const BAD: &str = "The stored credential is not in a recognised format.";
        let env: StoredEnvelope = serde_json::from_str(s).map_err(|_| BAD.to_string())?;
        if env.v != STORED_VERSION {
            return Err(BAD.to_string());
        }
        match env.credential {
            StoredCredential::ApiKey { key } => Credential::api_key(&key),
            StoredCredential::OAuthClient {
                client_id,
                client_secret,
            } => Credential::oauth_client(&client_id, &client_secret),
        }
        .map_err(|_| BAD.to_string())
    }
}

// ---------------------------------------------------------------------------------------------
// Models
// ---------------------------------------------------------------------------------------------

/// Missing and `null` both become the type's default (the API returns `null` for several fields,
/// e.g. `lastSeen` while connected and `tags` on external devices).
fn nullable<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

/// One device of a tailnet as returned by the list-devices endpoint. Every field is optional on
/// the wire; unknown fields are ignored. Key material (`machineKey`, `nodeKey`) is deliberately
/// not modelled.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ApiDevice {
    /// Legacy identifier (`nodeId` is preferred).
    #[serde(deserialize_with = "nullable")]
    pub id: String,
    #[serde(deserialize_with = "nullable")]
    pub node_id: String,
    /// MagicDNS name, e.g. `host.tailnet-name.ts.net`.
    #[serde(deserialize_with = "nullable")]
    pub name: String,
    /// Machine name shown in the admin console.
    #[serde(deserialize_with = "nullable")]
    pub hostname: String,
    #[serde(deserialize_with = "nullable")]
    pub addresses: Vec<String>,
    #[serde(deserialize_with = "nullable")]
    pub os: String,
    /// Login name of the user who registered the device.
    #[serde(deserialize_with = "nullable")]
    pub user: String,
    #[serde(deserialize_with = "nullable")]
    pub client_version: String,
    #[serde(deserialize_with = "nullable")]
    pub update_available: bool,
    /// RFC 3339 timestamps (empty or zero date when unset).
    pub created: Option<String>,
    /// Absent/`null` while the device is connected to control.
    pub last_seen: Option<String>,
    pub expires: Option<String>,
    /// `true` when the device is connected to the control server right now. Not present in every
    /// API revision; see [`ApiDevice::is_online_at`] for the fallback.
    pub connected_to_control: Option<bool>,
    #[serde(deserialize_with = "nullable")]
    pub key_expiry_disabled: bool,
    pub authorized: Option<bool>,
    #[serde(deserialize_with = "nullable")]
    pub is_external: bool,
    #[serde(deserialize_with = "nullable")]
    pub is_ephemeral: bool,
    #[serde(deserialize_with = "nullable")]
    pub blocks_incoming_connections: bool,
    #[serde(deserialize_with = "nullable")]
    pub tags: Vec<String>,
    /// Only returned with `fields=all`.
    #[serde(deserialize_with = "nullable")]
    pub advertised_routes: Vec<String>,
    /// Only returned with `fields=all`.
    #[serde(deserialize_with = "nullable")]
    pub enabled_routes: Vec<String>,
    #[serde(deserialize_with = "nullable")]
    pub ssh_enabled: bool,
    #[serde(deserialize_with = "nullable")]
    pub tailnet_lock_error: String,
}

/// The list endpoint answers `{"devices": [...]}`; some documentation describes a bare array, so
/// both are accepted.
#[derive(Deserialize)]
#[serde(untagged)]
enum DeviceList {
    Bare(Vec<ApiDevice>),
    Wrapped {
        #[serde(default, deserialize_with = "nullable")]
        devices: Vec<ApiDevice>,
    },
}

/// Parses a list-devices response body.
pub fn parse_device_list(body: &[u8]) -> Result<Vec<ApiDevice>, String> {
    match serde_json::from_slice::<DeviceList>(body) {
        Ok(DeviceList::Wrapped { devices }) | Ok(DeviceList::Bare(devices)) => Ok(devices),
        Err(_) => Err(ApiError::BadResponse.to_string()),
    }
}

fn parse_time(value: &Option<String>) -> Option<DateTime<Utc>> {
    let s = value.as_deref()?.trim();
    if s.is_empty() {
        return None;
    }
    DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|t| t.with_timezone(&Utc))
}

/// `None` for missing, empty and the Go zero date (`0001-01-01...`), which the API uses for "unset".
fn set_time_string(value: &Option<String>) -> Option<String> {
    let s = value.as_deref()?.trim();
    if s.is_empty() || s.starts_with("0001-01-01") {
        None
    } else {
        Some(s.to_string())
    }
}

fn is_exit_route(route: &str) -> bool {
    route == "0.0.0.0/0" || route == "::/0"
}

impl ApiDevice {
    /// Online = `connectedToControl`. When the API revision does not send it, a device seen in the
    /// last five minutes counts as online.
    pub fn is_online_at(&self, now: DateTime<Utc>) -> bool {
        if let Some(connected) = self.connected_to_control {
            return connected;
        }
        parse_time(&self.last_seen)
            .map(|seen| (now - seen).num_seconds() <= ONLINE_GRACE_SECS)
            .unwrap_or(false)
    }

    /// The node key has expired (never when key expiry is disabled or the date is unset).
    pub fn is_key_expired_at(&self, now: DateTime<Utc>) -> bool {
        if self.key_expiry_disabled {
            return false;
        }
        match parse_time(&self.expires) {
            Some(t) if set_time_string(&self.expires).is_some() => t <= now,
            _ => false,
        }
    }

    /// Approved exit node: both default routes are enabled (`fields=all`).
    pub fn is_exit_node(&self) -> bool {
        let v4 = self.enabled_routes.iter().any(|r| r == "0.0.0.0/0");
        let v6 = self.enabled_routes.iter().any(|r| r == "::/0");
        v4 && v6
    }

    fn short_host(&self) -> String {
        if !self.hostname.is_empty() {
            return self.hostname.clone();
        }
        self.name.split('.').next().unwrap_or_default().to_string()
    }
}

/// Maps API devices onto the snapshot peer type, sorted like the local snapshots (host name,
/// case-insensitive).
pub fn to_snapshot_peers(devices: &[ApiDevice]) -> Vec<SnapshotPeer> {
    to_snapshot_peers_at(devices, Utc::now())
}

/// [`to_snapshot_peers`] with an explicit clock (deterministic tests).
pub fn to_snapshot_peers_at(devices: &[ApiDevice], now: DateTime<Utc>) -> Vec<SnapshotPeer> {
    let mut peers: Vec<SnapshotPeer> = devices
        .iter()
        .map(|d| {
            // The local daemon reports DNS names with a trailing dot; keep the two sources uniform.
            let dns_name = if d.name.is_empty() || d.name.ends_with('.') {
                d.name.clone()
            } else {
                format!("{}.", d.name)
            };
            SnapshotPeer {
                host_name: d.short_host(),
                dns_name,
                os: d.os.clone(),
                tailscale_ips: d.addresses.clone(),
                tags: d.tags.clone(),
                primary_routes: d
                    .enabled_routes
                    .iter()
                    .filter(|r| !is_exit_route(r))
                    .cloned()
                    .collect(),
                online: d.is_online_at(now),
                exit_node_option: d.is_exit_node(),
                expired: d.is_key_expired_at(now),
                key_expiry: if d.key_expiry_disabled {
                    None
                } else {
                    set_time_string(&d.expires)
                },
                last_seen: set_time_string(&d.last_seen),
            }
        })
        .collect();
    peers.sort_by_key(|p| p.host_name.to_lowercase());
    peers
}

/// Result of a credential check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TailnetCheck {
    pub device_count: usize,
    pub online_count: usize,
    /// Most common MagicDNS suffix of the device names (e.g. `tailnet-name.ts.net`), when known.
    pub magic_dns_suffix: Option<String>,
    /// Distinct device owners (login names), sorted.
    pub users: Vec<String>,
}

fn summarize(devices: &[ApiDevice], now: DateTime<Utc>) -> TailnetCheck {
    let mut suffixes: HashMap<&str, usize> = HashMap::new();
    for d in devices {
        if let Some((_, rest)) = d.name.trim_end_matches('.').split_once('.')
            && !rest.is_empty()
        {
            *suffixes.entry(rest).or_default() += 1;
        }
    }
    let magic_dns_suffix = suffixes
        .into_iter()
        .max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(a.0)))
        .map(|(s, _)| s.to_string());
    let mut users: Vec<String> = devices
        .iter()
        .filter(|d| !d.user.is_empty())
        .map(|d| d.user.clone())
        .collect();
    users.sort();
    users.dedup();
    TailnetCheck {
        device_count: devices.len(),
        online_count: devices.iter().filter(|d| d.is_online_at(now)).count(),
        magic_dns_suffix,
        users,
    }
}

// ---------------------------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------------------------

/// Failure kinds. `Display` is the user-presentable text and never contains a secret or any
/// text taken from the server response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApiError {
    /// 401 on an API call.
    Rejected,
    /// 403 on an API call.
    MissingScope,
    NotFound,
    RateLimited(Option<u64>),
    Server(u16),
    Unexpected(u16),
    /// The OAuth token endpoint refused the client id/secret.
    OAuthRejected,
    Timeout,
    Network,
    BadResponse,
    TooLarge,
    Config(String),
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ApiError::Rejected => f.write_str(
                "Tailscale rejected the token (HTTP 401). It may be expired, revoked or mistyped, \
                 or it is missing scope devices:core:read.",
            ),
            ApiError::MissingScope => f.write_str(
                "Tailscale refused access (HTTP 403). The token is rejected or missing scope \
                 devices:core:read for this tailnet.",
            ),
            ApiError::NotFound => f.write_str(
                "Tailscale could not find that tailnet or endpoint (HTTP 404).",
            ),
            ApiError::RateLimited(Some(secs)) => write!(
                f,
                "The Tailscale API rate limit was reached (HTTP 429). Try again in {secs} seconds."
            ),
            ApiError::RateLimited(None) => f.write_str(
                "The Tailscale API rate limit was reached (HTTP 429). Try again in a minute.",
            ),
            ApiError::Server(code) => write!(
                f,
                "The Tailscale API is having problems (HTTP {code}). Try again later."
            ),
            ApiError::Unexpected(code) => {
                write!(f, "The Tailscale API answered with unexpected HTTP status {code}.")
            }
            ApiError::OAuthRejected => f.write_str(
                "Tailscale rejected the OAuth client ID or secret. Check both and that the client \
                 has scope devices:core:read.",
            ),
            ApiError::Timeout => f.write_str("Timed out waiting for the Tailscale API."),
            ApiError::Network => f.write_str(
                "Could not reach the Tailscale API. Check the network connection and any proxy.",
            ),
            ApiError::BadResponse => f.write_str(
                "The Tailscale API sent a response this app could not understand.",
            ),
            ApiError::TooLarge => f.write_str("The Tailscale API response was unexpectedly large."),
            ApiError::Config(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for ApiError {}

impl From<ApiError> for String {
    fn from(e: ApiError) -> String {
        e.to_string()
    }
}

/// Maps an HTTP status (and the `Retry-After` header, when present) to an error.
pub fn error_for_status(status: u16, retry_after: Option<&str>) -> ApiError {
    match status {
        401 => ApiError::Rejected,
        403 => ApiError::MissingScope,
        404 => ApiError::NotFound,
        429 => ApiError::RateLimited(
            retry_after
                .and_then(|v| v.trim().parse::<u64>().ok())
                .map(|s| s.min(3600)),
        ),
        500..=599 => ApiError::Server(status),
        other => ApiError::Unexpected(other),
    }
}

pub(crate) fn map_reqwest_error(e: &reqwest::Error) -> ApiError {
    if e.is_timeout() {
        ApiError::Timeout
    } else if e.is_builder() {
        ApiError::Config(
            "The credential contains characters that cannot be sent to Tailscale.".to_string(),
        )
    } else if e.is_decode() || e.is_body() {
        ApiError::BadResponse
    } else {
        ApiError::Network
    }
}

// ---------------------------------------------------------------------------------------------
// Client
// ---------------------------------------------------------------------------------------------

#[derive(Clone, PartialEq, Eq, Hash)]
struct TokenKey {
    client_id: String,
    client_secret: String,
}

struct CachedToken {
    access_token: String,
    expires_at: Instant,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    #[serde(default)]
    expires_in: Option<u64>,
}

/// Async Tailscale API client. Cheap to clone; clones share the OAuth token cache.
#[derive(Clone)]
pub struct TsApi {
    http: reqwest::Client,
    base: Url,
    tokens: Arc<Mutex<HashMap<TokenKey, CachedToken>>>,
}

impl fmt::Debug for TsApi {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TsApi")
            .field("base", &self.base.as_str())
            .finish_non_exhaustive()
    }
}

impl TsApi {
    /// Client for the public API (`https://api.tailscale.com`).
    pub fn new() -> Result<Self, String> {
        Self::with_options(DEFAULT_BASE_URL, REQUEST_TIMEOUT)
    }

    /// Client for another base URL (a fake server in tests). Plain `http` is accepted only for
    /// loopback hosts.
    #[cfg(test)]
    pub fn with_base_url(base: &str) -> Result<Self, String> {
        Self::with_options(base, REQUEST_TIMEOUT)
    }

    /// Like [`TsApi::with_base_url`] with an explicit total request timeout.
    pub fn with_options(base: &str, timeout: Duration) -> Result<Self, String> {
        let base = Url::parse(base)
            .map_err(|_| ApiError::Config("The Tailscale API address is invalid.".into()))?;
        let loopback = matches!(
            base.host_str(),
            Some("localhost") | Some("127.0.0.1") | Some("[::1]")
        );
        match base.scheme() {
            "https" => {}
            "http" if loopback => {}
            _ => {
                return Err(ApiError::Config(
                    "The Tailscale API address must use https.".into(),
                )
                .into());
            }
        }
        let http = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .timeout(timeout)
            .connect_timeout(CONNECT_TIMEOUT.min(timeout))
            // A redirect must never carry the credential somewhere else.
            .redirect(redirect::Policy::none())
            .build()
            .map_err(|_| {
                ApiError::Config("Could not initialise the HTTPS client.".to_string())
            })?;
        Ok(TsApi {
            http,
            base,
            tokens: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    /// Lists the devices of tailnet `-` (the credential's own tailnet) to prove the credential
    /// works, and summarises the result.
    pub async fn validate(&self, credential: &Credential) -> Result<TailnetCheck, String> {
        let devices = self.list_devices(credential, "-").await?;
        Ok(summarize(&devices, Utc::now()))
    }

    /// Lists all devices (`fields=all`, so routes are included) of `tailnet` (`-` = the
    /// credential's own). The tailnet is percent-encoded into the path.
    pub async fn list_devices(
        &self,
        credential: &Credential,
        tailnet: &str,
    ) -> Result<Vec<ApiDevice>, String> {
        let tailnet = match tailnet.trim() {
            "" => "-",
            t => t,
        };
        self.list_devices_inner(credential, tailnet)
            .await
            .map_err(String::from)
    }

    /// The shared HTTP client (no redirects, fixed timeouts), for the admin layer in `tsadmin.rs`.
    pub(crate) fn http(&self) -> &reqwest::Client {
        &self.http
    }

    /// Forgets cached OAuth access tokens (call when a credential is replaced or deleted).
    pub async fn clear_token_cache(&self) {
        self.tokens.lock().await.clear();
    }

    pub(crate) fn url(&self, segments: &[&str]) -> Result<Url, ApiError> {
        let mut url = self.base.clone();
        url.path_segments_mut()
            .map_err(|_| ApiError::Config("The Tailscale API address is invalid.".into()))?
            .pop_if_empty()
            .extend(segments);
        Ok(url)
    }

    async fn list_devices_inner(
        &self,
        credential: &Credential,
        tailnet: &str,
    ) -> Result<Vec<ApiDevice>, ApiError> {
        let mut url = self.url(&["api", "v2", "tailnet", tailnet, "devices"])?;
        url.query_pairs_mut().append_pair("fields", "all");

        let mut force_refresh = false;
        loop {
            let token = self.access_token(credential, force_refresh).await?;
            let response = self
                .http
                .get(url.clone())
                .bearer_auth(&token)
                .header(header::ACCEPT, "application/json")
                .send()
                .await
                .map_err(|e| map_reqwest_error(&e))?;
            let (status, retry_after, body) = read_response(response).await?;

            // An OAuth access token can be revoked before its cached expiry: refresh once.
            if status == StatusCode::UNAUTHORIZED
                && matches!(credential, Credential::OAuthClient { .. })
                && !force_refresh
            {
                force_refresh = true;
                continue;
            }
            if !status.is_success() {
                return Err(error_for_status(status.as_u16(), retry_after.as_deref()));
            }
            return parse_device_list(&body).map_err(|_| ApiError::BadResponse);
        }
    }

    /// The bearer token for a credential: the API key itself, or a (cached) OAuth access token.
    pub(crate) async fn access_token(
        &self,
        credential: &Credential,
        force_refresh: bool,
    ) -> Result<String, ApiError> {
        match credential {
            Credential::ApiKey(key) => Ok(key.clone()),
            Credential::OAuthClient {
                client_id,
                client_secret,
            } => {
                let key = TokenKey {
                    client_id: client_id.clone(),
                    client_secret: client_secret.clone(),
                };
                // Held across the request so concurrent callers share one token exchange.
                let mut cache = self.tokens.lock().await;
                if !force_refresh
                    && let Some(t) = cache.get(&key)
                    && Instant::now() < t.expires_at
                {
                    return Ok(t.access_token.clone());
                }
                cache.remove(&key);
                let (access_token, lifetime) =
                    self.fetch_oauth_token(client_id, client_secret).await?;
                let expires_at = Instant::now() + lifetime.saturating_sub(TOKEN_REFRESH_MARGIN);
                cache.insert(
                    key,
                    CachedToken {
                        access_token: access_token.clone(),
                        expires_at,
                    },
                );
                Ok(access_token)
            }
        }
    }

    async fn fetch_oauth_token(
        &self,
        client_id: &str,
        client_secret: &str,
    ) -> Result<(String, Duration), ApiError> {
        let url = self.url(&["api", "v2", "oauth", "token"])?;
        let response = self
            .http
            .post(url)
            .header(header::ACCEPT, "application/json")
            .form(&[
                ("client_id", client_id),
                ("client_secret", client_secret),
                ("grant_type", "client_credentials"),
            ])
            .send()
            .await
            .map_err(|e| map_reqwest_error(&e))?;
        let (status, retry_after, body) = read_response(response).await?;
        if !status.is_success() {
            // 400/401/403 from the token endpoint all mean the client credentials were refused.
            return Err(match status.as_u16() {
                400 | 401 | 403 => ApiError::OAuthRejected,
                other => error_for_status(other, retry_after.as_deref()),
            });
        }
        let parsed: TokenResponse =
            serde_json::from_slice(&body).map_err(|_| ApiError::BadResponse)?;
        if parsed.access_token.is_empty() {
            return Err(ApiError::BadResponse);
        }
        let lifetime = parsed
            .expires_in
            .map(Duration::from_secs)
            .unwrap_or(DEFAULT_TOKEN_LIFETIME);
        Ok((parsed.access_token, lifetime))
    }
}

/// Reads status, `Retry-After` and the (size-capped) body.
pub(crate) async fn read_response(
    mut response: reqwest::Response,
) -> Result<(StatusCode, Option<String>, Vec<u8>), ApiError> {
    let status = response.status();
    let retry_after = response
        .headers()
        .get(header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    if response
        .content_length()
        .is_some_and(|n| n > MAX_BODY_BYTES as u64)
    {
        return Err(ApiError::TooLarge);
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| map_reqwest_error(&e))? {
        if body.len() + chunk.len() > MAX_BODY_BYTES {
            return Err(ApiError::TooLarge);
        }
        body.extend_from_slice(&chunk);
    }
    Ok((status, retry_after, body))
}

// ---------------------------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use parking_lot::Mutex as SyncMutex;
    use std::collections::HashMap as Map;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    const SECRET_KEY: &str = "tskey-api-kSECRETSECRET1-VERYSECRETVALUE";
    const OAUTH_ID: &str = "k9ABCDEFCNTRL";
    const OAUTH_SECRET: &str = "tskey-client-k9ABCDEFCNTRL-SUPERSECRETCLIENTSECRET";

    /// Fictional tailnet shaped like the documented `fields=all` list response.
    const DEVICES_JSON: &str = r#"{
      "devices": [
        {
          "addresses": ["100.64.0.2", "fd7a:115c:a1e0::2"],
          "id": "1234567890123456",
          "nodeId": "nABCDEFCNTRL",
          "user": "alice@example.com",
          "name": "Pangolin.example-tailnet.ts.net",
          "hostname": "Pangolin",
          "clientVersion": "1.80.0-t1234",
          "updateAvailable": true,
          "os": "linux",
          "created": "2024-03-01T10:00:00Z",
          "connectedToControl": true,
          "lastSeen": null,
          "keyExpiryDisabled": false,
          "expires": "2099-01-01T00:00:00Z",
          "authorized": true,
          "isExternal": false,
          "machineKey": "mkey:0000",
          "nodeKey": "nodekey:0000",
          "blocksIncomingConnections": false,
          "enabledRoutes": ["192.168.10.0/24", "0.0.0.0/0", "::/0"],
          "advertisedRoutes": ["192.168.10.0/24", "0.0.0.0/0", "::/0", "10.9.0.0/16"],
          "tags": ["tag:server"],
          "clientConnectivity": {
            "endpoints": ["203.0.113.5:41641"],
            "derp": "",
            "mappingVariesByDestIP": false,
            "latency": {},
            "clientSupports": {"hairPinning": false, "ipv6": true, "pcp": false, "pmp": false, "udp": true, "upnp": false}
          },
          "somethingNewTailscaleAdded": {"x": 1}
        },
        {
          "addresses": ["100.64.0.9"],
          "id": "2234567890123456",
          "nodeId": "nZZZZZZCNTRL",
          "user": "bob@example.com",
          "name": "laptop.example-tailnet.ts.net",
          "hostname": "laptop",
          "os": "macOS",
          "created": "2023-01-01T00:00:00Z",
          "connectedToControl": false,
          "lastSeen": "2025-01-02T03:04:05Z",
          "keyExpiryDisabled": false,
          "expires": "2025-02-01T00:00:00Z",
          "authorized": true,
          "tags": null
        }
      ]
    }"#;

    fn now() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2025-06-01T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc)
    }

    // ---- model parsing -------------------------------------------------------------------

    #[test]
    fn parses_documented_device_list() {
        let devices = parse_device_list(DEVICES_JSON.as_bytes()).unwrap();
        assert_eq!(devices.len(), 2);
        let d = &devices[0];
        assert_eq!(d.node_id, "nABCDEFCNTRL");
        assert_eq!(d.id, "1234567890123456");
        assert_eq!(d.hostname, "Pangolin");
        assert_eq!(d.addresses, vec!["100.64.0.2", "fd7a:115c:a1e0::2"]);
        assert_eq!(d.connected_to_control, Some(true));
        assert_eq!(d.last_seen, None);
        assert!(d.update_available);
        assert_eq!(d.advertised_routes.len(), 4);
        assert_eq!(d.tags, vec!["tag:server"]);
        // `tags: null` and missing fields fall back to defaults.
        let l = &devices[1];
        assert!(l.tags.is_empty());
        assert!(l.enabled_routes.is_empty());
        assert_eq!(l.client_version, "");
    }

    #[test]
    fn tolerates_bare_array_empty_object_and_sparse_devices() {
        assert_eq!(parse_device_list(b"[]").unwrap().len(), 0);
        assert_eq!(parse_device_list(b"{}").unwrap().len(), 0);
        assert_eq!(parse_device_list(br#"{"devices":null}"#).unwrap().len(), 0);
        let d = parse_device_list(br#"[{"hostname":"x","unknown":1,"addresses":null}]"#).unwrap();
        assert_eq!(d[0].hostname, "x");
        assert!(d[0].addresses.is_empty());
    }

    #[test]
    fn rejects_non_json_without_echoing_it() {
        let err = parse_device_list(b"<html>secret-ish body</html>").unwrap_err();
        assert!(!err.contains("secret-ish"));
        assert!(parse_device_list(b"\"just a string\"").is_err());
    }

    // ---- snapshot mapping ----------------------------------------------------------------

    #[test]
    fn maps_devices_to_snapshot_peers() {
        let devices = parse_device_list(DEVICES_JSON.as_bytes()).unwrap();
        let peers = to_snapshot_peers_at(&devices, now());
        assert_eq!(peers.len(), 2);
        // Sorted case-insensitively by host name: "laptop" < "Pangolin".
        assert_eq!(peers[0].host_name, "laptop");
        assert_eq!(peers[1].host_name, "Pangolin");

        let p = &peers[1];
        assert_eq!(p.dns_name, "Pangolin.example-tailnet.ts.net.");
        assert_eq!(p.os, "linux");
        assert_eq!(p.tailscale_ips, vec!["100.64.0.2", "fd7a:115c:a1e0::2"]);
        assert!(p.online);
        assert!(p.exit_node_option);
        assert!(!p.expired);
        assert_eq!(p.primary_routes, vec!["192.168.10.0/24"]);
        assert_eq!(p.tags, vec!["tag:server"]);
        assert_eq!(p.key_expiry.as_deref(), Some("2099-01-01T00:00:00Z"));
        assert_eq!(p.last_seen, None);

        let l = &peers[0];
        assert!(!l.online);
        assert!(l.expired, "expires 2025-02-01 is before the fixed clock");
        assert!(!l.exit_node_option);
        assert_eq!(l.last_seen.as_deref(), Some("2025-01-02T03:04:05Z"));
    }

    #[test]
    fn online_falls_back_to_last_seen_and_expiry_respects_disabled_flag() {
        let recent = ApiDevice {
            last_seen: Some("2025-05-31T23:58:00Z".into()),
            ..Default::default()
        };
        let old = ApiDevice {
            last_seen: Some("2025-05-31T20:00:00Z".into()),
            ..Default::default()
        };
        assert!(recent.is_online_at(now()));
        assert!(!old.is_online_at(now()));
        assert!(!ApiDevice::default().is_online_at(now()));
        // The explicit flag wins over lastSeen.
        let flagged = ApiDevice {
            connected_to_control: Some(false),
            ..recent.clone()
        };
        assert!(!flagged.is_online_at(now()));

        let never = ApiDevice {
            key_expiry_disabled: true,
            expires: Some("2020-01-01T00:00:00Z".into()),
            ..Default::default()
        };
        assert!(!never.is_key_expired_at(now()));
        let zero = ApiDevice {
            expires: Some("0001-01-01T00:00:00Z".into()),
            ..Default::default()
        };
        assert!(!zero.is_key_expired_at(now()));
        let peers = to_snapshot_peers_at(&[never, zero], now());
        assert!(peers.iter().all(|p| p.key_expiry.is_none() && !p.expired));
    }

    #[test]
    fn host_name_falls_back_to_dns_label_and_exit_needs_both_routes() {
        let d = ApiDevice {
            name: "box.tn.ts.net".into(),
            enabled_routes: vec!["0.0.0.0/0".into()],
            ..Default::default()
        };
        assert!(!d.is_exit_node());
        let peers = to_snapshot_peers_at(&[d], now());
        assert_eq!(peers[0].host_name, "box");
        assert_eq!(peers[0].dns_name, "box.tn.ts.net.");
        assert!(peers[0].primary_routes.is_empty());
    }

    #[test]
    fn summary_counts_users_and_suffix() {
        let devices = parse_device_list(DEVICES_JSON.as_bytes()).unwrap();
        let c = summarize(&devices, now());
        assert_eq!(c.device_count, 2);
        assert_eq!(c.online_count, 1);
        assert_eq!(c.magic_dns_suffix.as_deref(), Some("example-tailnet.ts.net"));
        assert_eq!(c.users, vec!["alice@example.com", "bob@example.com"]);
    }

    // ---- error mapping -------------------------------------------------------------------

    #[test]
    fn maps_statuses_to_presentable_errors() {
        assert_eq!(error_for_status(401, None), ApiError::Rejected);
        assert_eq!(error_for_status(403, None), ApiError::MissingScope);
        assert_eq!(error_for_status(404, None), ApiError::NotFound);
        assert_eq!(error_for_status(429, Some("30")), ApiError::RateLimited(Some(30)));
        assert_eq!(error_for_status(429, Some("Wed, 21 Oct 2026 07:28:00 GMT")), ApiError::RateLimited(None));
        assert_eq!(error_for_status(429, Some("999999")), ApiError::RateLimited(Some(3600)));
        assert_eq!(error_for_status(503, None), ApiError::Server(503));
        assert_eq!(error_for_status(418, None), ApiError::Unexpected(418));
        assert!(error_for_status(401, None).to_string().contains("devices:core:read"));
        assert!(error_for_status(403, None).to_string().contains("devices:core:read"));
        assert!(error_for_status(429, Some("30")).to_string().contains("rate limit"));
        assert!(error_for_status(429, Some("30")).to_string().contains("30 seconds"));
    }

    // ---- credentials / redaction ---------------------------------------------------------

    #[test]
    fn debug_output_never_contains_secrets() {
        let k = Credential::ApiKey(SECRET_KEY.into());
        let o = Credential::OAuthClient {
            client_id: OAUTH_ID.into(),
            client_secret: OAUTH_SECRET.into(),
        };
        for text in [format!("{k:?}"), format!("{k:#?}"), format!("{o:?}"), format!("{o:#?}")] {
            assert!(!text.contains("SECRET"), "leaked: {text}");
            assert!(!text.contains("tskey"), "leaked: {text}");
            assert!(text.contains("redacted"));
        }
        let wrapped = format!("{:?}", Some(&k));
        assert!(!wrapped.contains("SECRET"));
        let api = TsApi::with_base_url("http://127.0.0.1:1").unwrap();
        assert!(!format!("{api:?}").contains("SECRET"));
    }

    #[test]
    fn credential_round_trips_through_a_single_string() {
        let k = Credential::api_key(&format!("  {SECRET_KEY}\n")).unwrap();
        assert_eq!(k, Credential::ApiKey(SECRET_KEY.into()));
        assert_eq!(Credential::from_secret_string(&k.to_secret_string()).unwrap(), k);

        let o = Credential::oauth_client(OAUTH_ID, OAUTH_SECRET).unwrap();
        let s = o.to_secret_string();
        assert!(!s.contains('\n'));
        assert_eq!(Credential::from_secret_string(&s).unwrap(), o);
        assert_eq!(k.kind(), "api_key");
        assert_eq!(o.kind(), "oauth_client");
    }

    #[test]
    fn credential_validation_and_corrupt_storage_errors_do_not_echo_input() {
        assert!(Credential::api_key("   ").is_err());
        let e = Credential::api_key("tskey-api-abc def").unwrap_err();
        assert!(!e.contains("abc"));
        assert!(Credential::oauth_client("", "x").is_err());
        assert!(Credential::oauth_client("id", "a\nb").is_err());
        for bad in [
            "tskey-api-plain-text-secret",
            "{}",
            r#"{"v":2,"type":"api_key","key":"tskey-api-zzz"}"#,
            r#"{"v":1,"type":"api_key","key":""}"#,
            r#"{"v":1,"type":"other"}"#,
        ] {
            let err = Credential::from_secret_string(bad).unwrap_err();
            assert!(!err.contains("zzz") && !err.contains("plain-text"), "{err}");
        }
    }

    #[test]
    fn refuses_plain_http_for_non_loopback_and_bad_urls() {
        assert!(TsApi::with_base_url("http://example.com").is_err());
        assert!(TsApi::with_base_url("not a url").is_err());
        assert!(TsApi::with_base_url("https://api.tailscale.com").is_ok());
        assert!(TsApi::with_base_url("http://127.0.0.1:8080").is_ok());
    }

    // ---- fake HTTP server ----------------------------------------------------------------

    #[derive(Clone, Debug)]
    struct Req {
        method: String,
        target: String,
        headers: Map<String, String>,
        body: String,
    }

    struct Reply {
        status: u16,
        headers: Vec<(&'static str, String)>,
        body: String,
    }

    fn reply(status: u16, body: &str) -> Reply {
        Reply {
            status,
            headers: vec![("Content-Type", "application/json".to_string())],
            body: body.to_string(),
        }
    }

    type Log = Arc<SyncMutex<Vec<Req>>>;

    async fn read_request(sock: &mut tokio::net::TcpStream) -> Option<Req> {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        let head_end = loop {
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos;
            }
            let n = sock.read(&mut chunk).await.ok()?;
            if n == 0 {
                return None;
            }
            buf.extend_from_slice(&chunk[..n]);
        };
        let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
        let mut lines = head.split("\r\n");
        let mut first = lines.next()?.split(' ');
        let method = first.next()?.to_string();
        let target = first.next()?.to_string();
        let headers: Map<String, String> = lines
            .filter_map(|l| l.split_once(':'))
            .map(|(k, v)| (k.trim().to_lowercase(), v.trim().to_string()))
            .collect();
        let len: usize = headers
            .get("content-length")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        let mut body = buf[head_end + 4..].to_vec();
        while body.len() < len {
            let n = sock.read(&mut chunk).await.ok()?;
            if n == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..n]);
        }
        Some(Req {
            method,
            target,
            headers,
            body: String::from_utf8_lossy(&body).to_string(),
        })
    }

    /// Starts a one-request-per-connection HTTP/1.1 server on 127.0.0.1:0.
    async fn serve(handler: impl Fn(&Req) -> Reply + Send + Sync + 'static) -> (String, Log) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let log: Log = Arc::new(SyncMutex::new(Vec::new()));
        let handler = Arc::new(handler);
        let log2 = log.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    return;
                };
                let handler = handler.clone();
                let log = log2.clone();
                tokio::spawn(async move {
                    let Some(req) = read_request(&mut sock).await else {
                        return;
                    };
                    log.lock().push(req.clone());
                    let r = handler(&req);
                    let mut out = format!(
                        "HTTP/1.1 {} X\r\nContent-Length: {}\r\nConnection: close\r\n",
                        r.status,
                        r.body.len()
                    );
                    for (k, v) in &r.headers {
                        out.push_str(&format!("{k}: {v}\r\n"));
                    }
                    out.push_str("\r\n");
                    out.push_str(&r.body);
                    let _ = sock.write_all(out.as_bytes()).await;
                    let _ = sock.shutdown().await;
                });
            }
        });
        (base, log)
    }

    fn api_key() -> Credential {
        Credential::ApiKey(SECRET_KEY.into())
    }

    fn oauth() -> Credential {
        Credential::OAuthClient {
            client_id: OAUTH_ID.into(),
            client_secret: OAUTH_SECRET.into(),
        }
    }

    // ---- client against the fake server --------------------------------------------------

    #[tokio::test]
    async fn lists_devices_with_bearer_auth_and_fields_all() {
        let (base, log) = serve(|_| reply(200, DEVICES_JSON)).await;
        let api = TsApi::with_base_url(&base).unwrap();
        let devices = api.list_devices(&api_key(), "-").await.unwrap();
        assert_eq!(devices.len(), 2);

        let log = log.lock();
        assert_eq!(log.len(), 1);
        assert_eq!(log[0].method, "GET");
        assert_eq!(log[0].target, "/api/v2/tailnet/-/devices?fields=all");
        assert_eq!(
            log[0].headers.get("authorization").map(String::as_str),
            Some(format!("Bearer {SECRET_KEY}").as_str())
        );
        assert_eq!(log[0].headers.get("user-agent").map(String::as_str), Some("tailscale-manager"));
        // The secret never travels in the URL.
        assert!(!log[0].target.contains("tskey"));
    }

    #[tokio::test]
    async fn percent_encodes_the_tailnet_and_defaults_empty_to_dash() {
        let (base, log) = serve(|_| reply(200, r#"{"devices":[]}"#)).await;
        let api = TsApi::with_base_url(&base).unwrap();
        api.list_devices(&api_key(), "alice@example.com").await.unwrap();
        api.list_devices(&api_key(), "a/b c").await.unwrap();
        api.list_devices(&api_key(), "  ").await.unwrap();
        let log = log.lock();
        assert_eq!(log[0].target, "/api/v2/tailnet/alice@example.com/devices?fields=all");
        assert_eq!(log[1].target, "/api/v2/tailnet/a%2Fb%20c/devices?fields=all");
        assert_eq!(log[2].target, "/api/v2/tailnet/-/devices?fields=all");
    }

    #[tokio::test]
    async fn validate_returns_counts() {
        let (base, _log) = serve(|_| reply(200, DEVICES_JSON)).await;
        let api = TsApi::with_base_url(&base).unwrap();
        let check = api.validate(&api_key()).await.unwrap();
        assert_eq!(check.device_count, 2);
        // Online status is evaluated against the real clock: only the connected device counts.
        assert_eq!(check.online_count, 1);
        assert_eq!(check.users.len(), 2);
    }

    #[tokio::test]
    async fn unauthorized_forbidden_not_found_and_server_errors() {
        for (status, needle) in [
            (401u16, "devices:core:read"),
            (403, "devices:core:read"),
            (404, "404"),
            (500, "500"),
        ] {
            let (base, _) = serve(move |_| {
                reply(status, r#"{"message":"echo tskey-api-kSECRETSECRET1-VERYSECRETVALUE"}"#)
            })
            .await;
            let api = TsApi::with_base_url(&base).unwrap();
            let err = api.list_devices(&api_key(), "-").await.unwrap_err();
            assert!(err.contains(needle), "{status}: {err}");
            // Neither our secret nor server-supplied text is surfaced.
            assert!(!err.contains("SECRET") && !err.contains("echo"), "{err}");
        }
    }

    #[tokio::test]
    async fn rate_limit_reports_retry_after() {
        let (base, _) = serve(|_| Reply {
            status: 429,
            headers: vec![("Retry-After", "42".into())],
            body: String::new(),
        })
        .await;
        let api = TsApi::with_base_url(&base).unwrap();
        let err = api.validate(&api_key()).await.unwrap_err();
        assert!(err.contains("rate limit") && err.contains("42 seconds"), "{err}");
    }

    #[tokio::test]
    async fn bad_json_is_a_clean_error() {
        let (base, _) = serve(|_| reply(200, "<html>oops</html>")).await;
        let api = TsApi::with_base_url(&base).unwrap();
        let err = api.list_devices(&api_key(), "-").await.unwrap_err();
        assert!(err.contains("could not understand"), "{err}");
        assert!(!err.contains("oops"));
    }

    #[tokio::test]
    async fn network_failure_does_not_leak_the_secret() {
        // Bind then drop to obtain a port with nothing listening.
        let port = {
            let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
            l.local_addr().unwrap().port()
        };
        let api = TsApi::with_base_url(&format!("http://127.0.0.1:{port}")).unwrap();
        let err = api.list_devices(&api_key(), "-").await.unwrap_err();
        assert!(err.contains("Could not reach"), "{err}");
        assert!(!err.contains("SECRET") && !err.contains("tskey"));
    }

    #[tokio::test]
    async fn slow_server_times_out() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            // Accept and hold the connection open without answering.
            let mut held = Vec::new();
            while let Ok((s, _)) = listener.accept().await {
                held.push(s);
            }
        });
        let api = TsApi::with_options(&base, Duration::from_millis(200)).unwrap();
        let err = api.list_devices(&api_key(), "-").await.unwrap_err();
        assert!(err.contains("Timed out"), "{err}");
    }

    #[tokio::test]
    async fn redirects_are_not_followed() {
        let (base, log) = serve(|_| Reply {
            status: 302,
            headers: vec![("Location", "http://127.0.0.1:1/steal".into())],
            body: String::new(),
        })
        .await;
        let api = TsApi::with_base_url(&base).unwrap();
        let err = api.list_devices(&api_key(), "-").await.unwrap_err();
        assert!(err.contains("302"), "{err}");
        assert_eq!(log.lock().len(), 1);
    }

    fn token_json(token: &str, expires_in: u64) -> String {
        format!(
            r#"{{"access_token":"{token}","token_type":"Bearer","expires_in":{expires_in},"scope":"devices"}}"#
        )
    }

    #[tokio::test]
    async fn oauth_flow_exchanges_once_and_caches_the_token() {
        let (base, log) = serve(|req| {
            if req.target == "/api/v2/oauth/token" {
                reply(200, &token_json("tskey-ephemeral-ONE", 3600))
            } else {
                reply(200, DEVICES_JSON)
            }
        })
        .await;
        let api = TsApi::with_base_url(&base).unwrap();
        assert_eq!(api.list_devices(&oauth(), "-").await.unwrap().len(), 2);
        assert_eq!(api.list_devices(&oauth(), "-").await.unwrap().len(), 2);

        let log = log.lock();
        let token_calls: Vec<_> = log.iter().filter(|r| r.target.ends_with("/oauth/token")).collect();
        assert_eq!(token_calls.len(), 1, "second call must reuse the cached token");
        let t = token_calls[0];
        assert_eq!(t.method, "POST");
        assert_eq!(
            t.headers.get("content-type").map(String::as_str),
            Some("application/x-www-form-urlencoded")
        );
        assert!(t.body.contains(&format!("client_id={OAUTH_ID}")));
        assert!(t.body.contains("grant_type=client_credentials"));
        assert!(t.body.contains("client_secret="));
        let dev_calls: Vec<_> = log.iter().filter(|r| r.target.contains("/devices")).collect();
        assert_eq!(dev_calls.len(), 2);
        for c in dev_calls {
            assert_eq!(
                c.headers.get("authorization").map(String::as_str),
                Some("Bearer tskey-ephemeral-ONE")
            );
        }
    }

    #[tokio::test]
    async fn oauth_token_is_refreshed_before_expiry() {
        let (base, log) = serve(|req| {
            if req.target == "/api/v2/oauth/token" {
                // Lifetime shorter than the refresh margin: never reusable.
                reply(200, &token_json("tskey-ephemeral-SHORT", 30))
            } else {
                reply(200, r#"{"devices":[]}"#)
            }
        })
        .await;
        let api = TsApi::with_base_url(&base).unwrap();
        api.list_devices(&oauth(), "-").await.unwrap();
        api.list_devices(&oauth(), "-").await.unwrap();
        let n = log.lock().iter().filter(|r| r.target.ends_with("/oauth/token")).count();
        assert_eq!(n, 2);
        api.clear_token_cache().await;
    }

    #[tokio::test]
    async fn oauth_retries_once_when_a_cached_token_was_revoked() {
        let (base, log) = serve({
            let tokens = Arc::new(SyncMutex::new(0u32));
            move |req| {
                if req.target == "/api/v2/oauth/token" {
                    let mut n = tokens.lock();
                    *n += 1;
                    reply(200, &token_json(&format!("tskey-ephemeral-T{n}"), 3600))
                } else if req.headers.get("authorization").map(String::as_str)
                    == Some("Bearer tskey-ephemeral-T2")
                {
                    reply(200, DEVICES_JSON)
                } else {
                    reply(401, "{}")
                }
            }
        })
        .await;
        let api = TsApi::with_base_url(&base).unwrap();
        // First token (T1) is rejected, the client fetches T2 and succeeds.
        assert_eq!(api.list_devices(&oauth(), "-").await.unwrap().len(), 2);
        assert_eq!(log.lock().iter().filter(|r| r.target.ends_with("/oauth/token")).count(), 2);
    }

    #[tokio::test]
    async fn oauth_rejected_client_and_persistent_401() {
        let (base, _) = serve(|req| {
            if req.target == "/api/v2/oauth/token" {
                reply(400, r#"{"error":"invalid_client","error_description":"tskey-client-LEAK"}"#)
            } else {
                reply(200, "{}")
            }
        })
        .await;
        let api = TsApi::with_base_url(&base).unwrap();
        let err = api.validate(&oauth()).await.unwrap_err();
        assert!(err.contains("OAuth client"), "{err}");
        assert!(!err.contains("LEAK") && !err.contains("SUPERSECRET"), "{err}");

        // A fresh token that is still refused must not loop forever.
        let (base, log) = serve(|req| {
            if req.target == "/api/v2/oauth/token" {
                reply(200, &token_json("tskey-ephemeral-X", 3600))
            } else {
                reply(401, "{}")
            }
        })
        .await;
        let api = TsApi::with_base_url(&base).unwrap();
        let err = api.validate(&oauth()).await.unwrap_err();
        assert!(err.contains("401"), "{err}");
        assert_eq!(log.lock().iter().filter(|r| r.target.contains("/devices")).count(), 2);
    }

    #[tokio::test]
    async fn oauth_token_response_garbage_is_a_clean_error() {
        let (base, _) = serve(|_| reply(200, r#"{"access_token":""}"#)).await;
        let api = TsApi::with_base_url(&base).unwrap();
        let err = api.validate(&oauth()).await.unwrap_err();
        assert!(err.contains("could not understand"), "{err}");
    }
}
