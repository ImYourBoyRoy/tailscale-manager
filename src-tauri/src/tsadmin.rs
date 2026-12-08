// ./src-tauri/src/tsadmin.rs
/*
 * Admin client for the Tailscale control-plane API: the WRITE-capable counterpart of the read-only
 * `tsapi.rs`, which it uses for the HTTP client, the OAuth token cache and the credential type.
 * It is used only for accounts where the user saved a separate admin credential and switched the
 * matching capability on (`admin.rs` checks that before any call reaches this file).
 *
 * Endpoints, methods and scopes (checked 2026-12-08 against Tailscale's "Trust credentials" page and
 * the official Go client; real-API behaviour of every call below is UNVERIFIED, see
 * docs/PLATFORM_TESTING.md):
 *   GET  /api/v2/tailnet/-/devices?fields=all     devices:core:read
 *   GET  /api/v2/device/{id}/routes               devices:routes:read
 *   POST /api/v2/device/{id}/routes  {"routes"}   devices:routes   (replaces the enabled list)
 *   GET  /api/v2/tailnet/-/acl                    policy_file:read (HuJSON text, ETag header)
 *   POST /api/v2/tailnet/-/acl/validate           policy_file:read (200, empty body = valid)
 *   POST /api/v2/tailnet/-/acl  + If-Match        policy_file
 *   POST /api/v2/device/{id}/authorized | expire | tags, DELETE /api/v2/device/{id}   devices:core
 *   POST /api/v2/tailnet/-/keys                   auth_keys
 *
 * The same security rules as `tsapi.rs` hold: the secret goes only into the Authorization header or
 * the OAuth token request body, never a URL; error text is fixed and carries no server text (the one
 * exception is the sanitised explanation of what is wrong with a submitted policy); no redirects.
 */

use std::fmt;

use reqwest::{Method, StatusCode, header};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::admin_logic::{AuthKeyRequest, PolicyValidation, clean_tags, if_match_value, parse_validation, valid_device_id};
use crate::tsapi::{ApiDevice, ApiError, Credential, TsApi, map_reqwest_error, parse_device_list, read_response};

// ---------------------------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------------------------

/// Failure kinds. `Display` is user-presentable and never contains a secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdminError {
    /// HTTP 401: the credential is not accepted (or lacks the scope).
    Rejected(&'static str),
    /// HTTP 403: accepted, but not allowed to do this.
    MissingScope(&'static str),
    NotFound,
    RateLimited(Option<u64>),
    Server(u16),
    Unexpected(u16),
    /// The OAuth token endpoint refused the client id or secret.
    OAuthRejected,
    /// HTTP 412: the policy changed on the server since its ETag was read.
    Stale,
    /// The server refused a policy and said why (sanitised).
    PolicyRejected(Vec<String>),
    /// Timeouts, network failures, unreadable answers and configuration errors.
    Transport(ApiError),
}

impl fmt::Display for AdminError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AdminError::Rejected(scope) => write!(
                f,
                "Tailscale rejected the admin credential (HTTP 401). It may be expired, revoked or mistyped, or it lacks scope {scope}."
            ),
            AdminError::MissingScope(scope) => write!(
                f,
                "Tailscale refused this (HTTP 403). The admin credential needs scope {scope} (and the tailnet's policy must let it act)."
            ),
            AdminError::NotFound => f.write_str("Tailscale could not find that device, tailnet or endpoint (HTTP 404)."),
            AdminError::RateLimited(Some(secs)) => write!(f, "The Tailscale API rate limit was reached (HTTP 429). Try again in {secs} seconds."),
            AdminError::RateLimited(None) => f.write_str("The Tailscale API rate limit was reached (HTTP 429). Try again in a minute."),
            AdminError::Server(code) => write!(f, "The Tailscale API is having problems (HTTP {code}). Try again later."),
            AdminError::Unexpected(code) => write!(f, "The Tailscale API answered with unexpected HTTP status {code}."),
            AdminError::OAuthRejected => f.write_str("Tailscale rejected the OAuth client ID or secret. Check both and the scopes of the client."),
            AdminError::Stale => f.write_str("The policy changed in Tailscale after this change was prepared (HTTP 412). Nothing was written."),
            AdminError::PolicyRejected(problems) => write!(f, "Tailscale did not accept the policy: {}", problems.join("; ")),
            AdminError::Transport(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for AdminError {}

impl From<AdminError> for String {
    fn from(e: AdminError) -> String {
        e.to_string()
    }
}

fn status_error(status: u16, retry_after: Option<&str>, scope: &'static str) -> AdminError {
    match status {
        401 => AdminError::Rejected(scope),
        403 => AdminError::MissingScope(scope),
        404 => AdminError::NotFound,
        429 => AdminError::RateLimited(retry_after.and_then(|v| v.trim().parse::<u64>().ok()).map(|s| s.min(3600))),
        500..=599 => AdminError::Server(status),
        other => AdminError::Unexpected(other),
    }
}

fn token_error(e: ApiError) -> AdminError {
    match e {
        ApiError::OAuthRejected => AdminError::OAuthRejected,
        other => AdminError::Transport(other),
    }
}

// ---------------------------------------------------------------------------------------------
// Models
// ---------------------------------------------------------------------------------------------

/// Routes of one device: what it advertises and what is approved.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DeviceRoutes {
    pub advertised_routes: Option<Vec<String>>,
    pub enabled_routes: Option<Vec<String>>,
}

impl DeviceRoutes {
    pub fn advertised(&self) -> Vec<String> {
        self.advertised_routes.clone().unwrap_or_default()
    }
    pub fn enabled(&self) -> Vec<String> {
        self.enabled_routes.clone().unwrap_or_default()
    }
}

/// The policy file as text (HuJSON, comments preserved) and its ETag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PolicyDoc {
    pub text: String,
    pub etag: String,
}

/// A freshly created auth key. The secret is shown once and never logged or stored; `Debug` hides it.
#[derive(Clone, Serialize)]
pub struct AuthKeyCreated {
    pub key: String,
    pub id: String,
    pub expires: Option<String>,
}

impl fmt::Debug for AuthKeyCreated {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AuthKeyCreated").field("id", &self.id).field("key", &"<redacted>").finish()
    }
}

/// One probe of a credential.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ScopeCheck {
    pub capability: &'static str,
    pub scope: &'static str,
    /// `Some(true)` works, `Some(false)` does not, `None` cannot be tested without changing something.
    pub ok: Option<bool>,
    pub message: String,
}

/// Result of "check": which scopes demonstrably work.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct AdminCheck {
    /// `api_key` or `oauth_client`.
    pub kind: &'static str,
    pub device_count: Option<usize>,
    /// Scopes the OAuth token endpoint reported (OAuth clients only, when it says).
    pub granted_scopes: Option<Vec<String>>,
    pub checks: Vec<ScopeCheck>,
}

/// Whether a scope list covers a needed scope (`all` covers everything, `all:read` every read scope,
/// and a write scope covers its `:read` counterpart).
pub fn scope_granted(granted: &[String], needed: &str) -> bool {
    granted.iter().any(|g| {
        g == needed || g == "all" || (needed.ends_with(":read") && (g == "all:read" || Some(g.as_str()) == needed.strip_suffix(":read")))
    })
}

// ---------------------------------------------------------------------------------------------
// Client
// ---------------------------------------------------------------------------------------------

enum Body {
    None,
    Json(Value),
    Hujson(String),
}

struct Call {
    method: Method,
    segments: Vec<String>,
    query: Vec<(&'static str, &'static str)>,
    body: Body,
    /// The scope named in a 401 / 403 message.
    scope: &'static str,
    accept_json: bool,
    if_match: Option<String>,
}

impl Call {
    fn new(method: Method, scope: &'static str, segments: &[&str]) -> Self {
        Self { method, segments: segments.iter().map(|s| s.to_string()).collect(), query: Vec::new(), body: Body::None, scope, accept_json: true, if_match: None }
    }
}

struct Reply {
    status: u16,
    etag: Option<String>,
    body: Vec<u8>,
}

/// Client for the admin endpoints. Cheap to clone; shares `TsApi`'s HTTP client and token cache.
#[derive(Clone)]
pub struct AdminApi {
    api: TsApi,
}

impl fmt::Debug for AdminApi {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AdminApi").field("api", &self.api).finish()
    }
}

fn path<'a>(device_id: &'a str, rest: &'a [&'a str]) -> Vec<&'a str> {
    let mut v = vec!["api", "v2", "device", device_id];
    v.extend_from_slice(rest);
    v
}

impl AdminApi {
    pub fn new(api: TsApi) -> Self {
        Self { api }
    }

    /// Forgets cached OAuth access tokens (after a credential is replaced or removed).
    pub async fn clear_token_cache(&self) {
        self.api.clear_token_cache().await;
    }

    /// Sends one request. A 401 on an OAuth client is retried once with a fresh token (the first
    /// attempt changed nothing). Any HTTP status comes back as a `Reply`; transport problems are errors.
    async fn send(&self, credential: &Credential, call: &Call) -> Result<Reply, AdminError> {
        let segs: Vec<&str> = call.segments.iter().map(String::as_str).collect();
        let mut url = self.api.url(&segs).map_err(AdminError::Transport)?;
        if !call.query.is_empty() {
            url.query_pairs_mut().extend_pairs(call.query.iter().copied());
        }
        let mut force_refresh = false;
        loop {
            let token = self.api.access_token(credential, force_refresh).await.map_err(token_error)?;
            let mut rb = self.api.http().request(call.method.clone(), url.clone()).bearer_auth(&token);
            if call.accept_json {
                rb = rb.header(header::ACCEPT, "application/json");
            }
            if let Some(etag) = &call.if_match {
                rb = rb.header(header::IF_MATCH, etag);
            }
            rb = match &call.body {
                Body::None => rb,
                Body::Json(v) => rb.json(v),
                Body::Hujson(t) => rb.header(header::CONTENT_TYPE, "application/hujson").body(t.clone()),
            };
            let response = rb.send().await.map_err(|e| AdminError::Transport(map_reqwest_error(&e)))?;
            let etag = response.headers().get(header::ETAG).and_then(|v| v.to_str().ok()).map(str::to_string);
            let (status, retry_after, body) = read_response(response).await.map_err(AdminError::Transport)?;
            if status == StatusCode::UNAUTHORIZED && matches!(credential, Credential::OAuthClient { .. }) && !force_refresh {
                force_refresh = true;
                continue;
            }
            if status.is_success() || matches!(status.as_u16(), 400 | 412) {
                return Ok(Reply { status: status.as_u16(), etag, body });
            }
            return Err(status_error(status.as_u16(), retry_after.as_deref(), call.scope));
        }
    }

    /// Like [`AdminApi::send`], but any non-2xx status is an error.
    async fn send_ok(&self, credential: &Credential, call: &Call) -> Result<Reply, AdminError> {
        let r = self.send(credential, call).await?;
        if (200..300).contains(&r.status) { Ok(r) } else { Err(status_error(r.status, None, call.scope)) }
    }

    fn json<T: for<'de> Deserialize<'de>>(r: &Reply) -> Result<T, AdminError> {
        serde_json::from_slice(&r.body).map_err(|_| AdminError::Transport(ApiError::BadResponse))
    }

    // ---- reads ----------------------------------------------------------------------------

    pub async fn devices(&self, credential: &Credential) -> Result<Vec<ApiDevice>, AdminError> {
        let mut call = Call::new(Method::GET, "devices:core:read", &["api", "v2", "tailnet", "-", "devices"]);
        call.query.push(("fields", "all"));
        let r = self.send_ok(credential, &call).await?;
        parse_device_list(&r.body).map_err(|_| AdminError::Transport(ApiError::BadResponse))
    }

    pub async fn device_routes(&self, credential: &Credential, device_id: &str) -> Result<DeviceRoutes, AdminError> {
        check_id(device_id)?;
        let call = Call::new(Method::GET, "devices:routes:read", &path(device_id, &["routes"]));
        Self::json(&self.send_ok(credential, &call).await?)
    }

    /// The policy as HuJSON text with its ETag. No ETag is an error: without one a change cannot be
    /// guarded against someone else's edit.
    pub async fn policy(&self, credential: &Credential) -> Result<PolicyDoc, AdminError> {
        let mut call = Call::new(Method::GET, "policy_file:read", &["api", "v2", "tailnet", "-", "acl"]);
        // No Accept header: the documented default is HuJSON, which keeps the comments.
        call.accept_json = false;
        let r = self.send_ok(credential, &call).await?;
        let etag = r.etag.filter(|e| !e.trim().is_empty()).ok_or(AdminError::Transport(ApiError::BadResponse))?;
        let text = String::from_utf8(r.body).map_err(|_| AdminError::Transport(ApiError::BadResponse))?;
        Ok(PolicyDoc { text, etag })
    }

    /// Asks Tailscale whether a policy is valid, without changing anything.
    pub async fn validate_policy(&self, credential: &Credential, text: &str) -> Result<PolicyValidation, AdminError> {
        let mut call = Call::new(Method::POST, "policy_file:read", &["api", "v2", "tailnet", "-", "acl", "validate"]);
        call.body = Body::Hujson(text.to_string());
        let r = self.send(credential, &call).await?;
        Ok(parse_validation(r.status, &r.body))
    }

    // ---- writes ---------------------------------------------------------------------------

    /// Sets the complete list of approved routes. Callers pass the union of what is approved and
    /// what is being approved (`admin_logic::plan_route_approval`).
    pub async fn set_device_routes(&self, credential: &Credential, device_id: &str, routes: &[String]) -> Result<DeviceRoutes, AdminError> {
        check_id(device_id)?;
        let mut call = Call::new(Method::POST, "devices:routes", &path(device_id, &["routes"]));
        call.body = Body::Json(json!({ "routes": routes }));
        Self::json(&self.send_ok(credential, &call).await?)
    }

    /// Writes the policy. `etag` is sent as `If-Match`; a changed policy answers 412 (`Stale`).
    /// Returns the new ETag when the server sends one.
    pub async fn set_policy(&self, credential: &Credential, text: &str, etag: &str) -> Result<Option<String>, AdminError> {
        let mut call = Call::new(Method::POST, "policy_file", &["api", "v2", "tailnet", "-", "acl"]);
        call.body = Body::Hujson(text.to_string());
        call.if_match = Some(if_match_value(etag));
        let r = self.send(credential, &call).await?;
        match r.status {
            200..=299 => Ok(r.etag),
            412 => Err(AdminError::Stale),
            _ => {
                let v = parse_validation(r.status, &r.body);
                Err(AdminError::PolicyRejected(v.problems))
            }
        }
    }

    pub async fn authorize_device(&self, credential: &Credential, device_id: &str) -> Result<(), AdminError> {
        check_id(device_id)?;
        let mut call = Call::new(Method::POST, "devices:core", &path(device_id, &["authorized"]));
        call.body = Body::Json(json!({ "authorized": true }));
        self.send_ok(credential, &call).await.map(|_| ())
    }

    /// Expires the device's node key: it disconnects and must sign in again.
    pub async fn expire_device(&self, credential: &Credential, device_id: &str) -> Result<(), AdminError> {
        check_id(device_id)?;
        let call = Call::new(Method::POST, "devices:core", &path(device_id, &["expire"]));
        self.send_ok(credential, &call).await.map(|_| ())
    }

    pub async fn delete_device(&self, credential: &Credential, device_id: &str) -> Result<(), AdminError> {
        check_id(device_id)?;
        let call = Call::new(Method::DELETE, "devices:core", &path(device_id, &[]));
        self.send_ok(credential, &call).await.map(|_| ())
    }

    pub async fn set_device_tags(&self, credential: &Credential, device_id: &str, tags: &[String]) -> Result<(), AdminError> {
        check_id(device_id)?;
        let tags = clean_tags(tags).map_err(|_| AdminError::Unexpected(400))?;
        let mut call = Call::new(Method::POST, "devices:core", &path(device_id, &["tags"]));
        call.body = Body::Json(json!({ "tags": tags }));
        self.send_ok(credential, &call).await.map(|_| ())
    }

    pub async fn create_auth_key(&self, credential: &Credential, request: &AuthKeyRequest) -> Result<AuthKeyCreated, AdminError> {
        let body = request.body().map_err(|_| AdminError::Unexpected(400))?;
        let mut call = Call::new(Method::POST, "auth_keys", &["api", "v2", "tailnet", "-", "keys"]);
        call.body = Body::Json(body);
        let r = self.send_ok(credential, &call).await?;
        #[derive(Deserialize)]
        struct Created {
            #[serde(default)]
            key: String,
            #[serde(default)]
            id: String,
            #[serde(default)]
            expires: Option<String>,
        }
        let c: Created = Self::json(&r)?;
        if c.key.is_empty() {
            return Err(AdminError::Transport(ApiError::BadResponse));
        }
        Ok(AuthKeyCreated { key: c.key, id: c.id, expires: c.expires })
    }

    // ---- check ----------------------------------------------------------------------------

    /// What an OAuth client was granted, as the token endpoint reports it (`scope`). `None` for API
    /// keys, when the endpoint does not say, or when the exchange fails.
    async fn oauth_scopes(&self, credential: &Credential) -> Option<Vec<String>> {
        let Credential::OAuthClient { client_id, client_secret } = credential else {
            return None;
        };
        let url = self.api.url(&["api", "v2", "oauth", "token"]).ok()?;
        let response = self
            .api
            .http()
            .post(url)
            .header(header::ACCEPT, "application/json")
            .form(&[("client_id", client_id.as_str()), ("client_secret", client_secret.as_str()), ("grant_type", "client_credentials")])
            .send()
            .await
            .ok()?;
        let (status, _, body) = read_response(response).await.ok()?;
        if !status.is_success() {
            return None;
        }
        let v: Value = serde_json::from_slice(&body).ok()?;
        let scope = v.get("scope")?.as_str()?;
        let list: Vec<String> = scope.split(|c: char| c.is_whitespace() || c == ',').filter(|s| !s.is_empty()).map(str::to_string).collect();
        if list.is_empty() { None } else { Some(list) }
    }

    /// Probes what the credential can do. Reads are tried for real; write scopes cannot be tried
    /// without changing something, so for OAuth clients they are compared with the scopes the token
    /// endpoint reports, and otherwise reported as untested.
    pub async fn check(&self, credential: &Credential) -> AdminCheck {
        let kind = match credential {
            Credential::ApiKey(_) => "api_key",
            Credential::OAuthClient { .. } => "oauth_client",
        };
        let mut checks: Vec<ScopeCheck> = Vec::new();
        fn push(checks: &mut Vec<ScopeCheck>, capability: &'static str, scope: &'static str, r: &Result<(), AdminError>) {
            checks.push(ScopeCheck {
                capability,
                scope,
                ok: Some(r.is_ok()),
                message: match r {
                    Ok(()) => "works".to_string(),
                    Err(e) => e.to_string(),
                },
            });
        }

        let devices = self.devices(credential).await;
        push(&mut checks, "read", "devices:core:read", &devices.as_ref().map(|_| ()).map_err(Clone::clone));
        let device_count = devices.as_ref().ok().map(Vec::len);

        let first = devices.as_ref().ok().and_then(|d| d.iter().map(|x| if x.node_id.is_empty() { x.id.clone() } else { x.node_id.clone() }).find(|id| valid_device_id(id)));
        match first {
            Some(id) => push(&mut checks, "read", "devices:routes:read", &self.device_routes(credential, &id).await.map(|_| ())),
            None => checks.push(ScopeCheck { capability: "read", scope: "devices:routes:read", ok: None, message: "Not tested: the tailnet has no devices to read routes from.".to_string() }),
        }
        push(&mut checks, "read", "policy_file:read", &self.policy(credential).await.map(|_| ()));

        let granted = self.oauth_scopes(credential).await;
        for (capability, scope) in [("approve_routes", "devices:routes"), ("propose_policy", "policy_file"), ("devices", "devices:core"), ("devices", "auth_keys")] {
            let (ok, message) = match &granted {
                Some(g) if scope_granted(g, scope) => (Some(true), "Listed in the OAuth client's scopes.".to_string()),
                Some(_) => (Some(false), "Not listed in the OAuth client's scopes.".to_string()),
                None => (None, "Cannot be tested without making a change; it is tried the first time you use it.".to_string()),
            };
            checks.push(ScopeCheck { capability, scope, ok, message });
        }
        AdminCheck { kind, device_count, granted_scopes: granted, checks }
    }
}

fn check_id(id: &str) -> Result<(), AdminError> {
    if valid_device_id(id) { Ok(()) } else { Err(AdminError::Unexpected(400)) }
}

// ---------------------------------------------------------------------------------------------
// Tests (against a local fake server; real-API behaviour is not exercised here)
// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_http::{Reply as FakeReply, reply, serve};

    const KEY: &str = "tskey-api-kSECRETSECRET1-VERYSECRETVALUE";
    const OAUTH_ID: &str = "k9ABCDEFCNTRL";
    const OAUTH_SECRET: &str = "tskey-client-k9ABCDEFCNTRL-SUPERSECRETCLIENTSECRET";

    fn key() -> Credential {
        Credential::ApiKey(KEY.into())
    }
    fn oauth() -> Credential {
        Credential::OAuthClient { client_id: OAUTH_ID.into(), client_secret: OAUTH_SECRET.into() }
    }
    fn api(base: &str) -> AdminApi {
        AdminApi::new(TsApi::with_base_url(base).unwrap())
    }

    #[test]
    fn scope_matching_follows_the_documented_hierarchy() {
        let g = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(scope_granted(&g(&["devices:routes"]), "devices:routes"));
        assert!(scope_granted(&g(&["devices:routes"]), "devices:routes:read"), "write covers read");
        assert!(!scope_granted(&g(&["devices:routes:read"]), "devices:routes"));
        assert!(scope_granted(&g(&["all"]), "policy_file"));
        assert!(scope_granted(&g(&["all:read"]), "policy_file:read"));
        assert!(!scope_granted(&g(&["all:read"]), "policy_file"));
        assert!(!scope_granted(&g(&["devices:core"]), "auth_keys"));
    }

    #[test]
    fn errors_name_the_scope_and_never_carry_server_text() {
        let e = status_error(403, None, "devices:routes");
        assert!(e.to_string().contains("devices:routes") && e.to_string().contains("403"));
        assert!(status_error(401, None, "policy_file").to_string().contains("policy_file"));
        assert_eq!(status_error(429, Some("30"), "x"), AdminError::RateLimited(Some(30)));
        assert_eq!(status_error(404, None, "x"), AdminError::NotFound);
        assert_eq!(status_error(502, None, "x"), AdminError::Server(502));
        assert_eq!(status_error(418, None, "x"), AdminError::Unexpected(418));
        assert!(AdminError::Stale.to_string().contains("Nothing was written"));
    }

    #[test]
    fn debug_output_hides_the_auth_key() {
        let k = AuthKeyCreated { key: "tskey-auth-SECRET".into(), id: "k1".into(), expires: None };
        assert!(!format!("{k:?}").contains("SECRET") && !format!("{k:#?}").contains("SECRET"));
        assert!(!format!("{:?}", api("http://127.0.0.1:1")).contains("SECRET"));
    }

    #[tokio::test]
    async fn device_list_and_routes_use_the_documented_paths_and_bearer_auth() {
        let (base, log) = serve(|req| {
            if req.target.starts_with("/api/v2/tailnet/-/devices") {
                reply(200, r#"{"devices":[{"nodeId":"nAAA","name":"r.tn.ts.net","hostname":"r","advertisedRoutes":["10.0.0.0/24"],"enabledRoutes":[]}]}"#)
            } else {
                reply(200, r#"{"advertisedRoutes":["10.0.0.0/24"],"enabledRoutes":null}"#)
            }
        })
        .await;
        let a = api(&base);
        assert_eq!(a.devices(&key()).await.unwrap().len(), 1);
        let r = a.device_routes(&key(), "nAAA").await.unwrap();
        assert_eq!(r.advertised(), vec!["10.0.0.0/24"]);
        assert!(r.enabled().is_empty());
        let log = log.lock();
        assert_eq!(log[0].method, "GET");
        assert_eq!(log[0].target, "/api/v2/tailnet/-/devices?fields=all");
        assert_eq!(log[1].target, "/api/v2/device/nAAA/routes");
        for r in log.iter() {
            assert_eq!(r.headers.get("authorization").map(String::as_str), Some(format!("Bearer {KEY}").as_str()));
            assert!(!r.target.contains("tskey"));
        }
    }

    #[tokio::test]
    async fn setting_routes_posts_the_complete_list_as_json() {
        let (base, log) = serve(|_| reply(200, r#"{"advertisedRoutes":["10.0.0.0/24"],"enabledRoutes":["10.0.0.0/24"]}"#)).await;
        let a = api(&base);
        let out = a.set_device_routes(&key(), "nAAA", &["10.0.0.0/24".to_string()]).await.unwrap();
        assert_eq!(out.enabled(), vec!["10.0.0.0/24"]);
        let log = log.lock();
        assert_eq!((log[0].method.as_str(), log[0].target.as_str()), ("POST", "/api/v2/device/nAAA/routes"));
        assert_eq!(serde_json::from_str::<Value>(&log[0].body).unwrap(), json!({"routes": ["10.0.0.0/24"]}));
        assert_eq!(log[0].headers.get("content-type").map(String::as_str), Some("application/json"));
    }

    #[tokio::test]
    async fn device_ids_that_could_alter_the_path_are_refused_before_any_request() {
        let (base, log) = serve(|_| reply(200, "{}")).await;
        let a = api(&base);
        for bad in ["../x", "a/b", "a?b", "", "a b"] {
            assert!(a.device_routes(&key(), bad).await.is_err(), "{bad}");
            assert!(a.set_device_routes(&key(), bad, &[]).await.is_err());
            assert!(a.delete_device(&key(), bad).await.is_err());
            assert!(a.expire_device(&key(), bad).await.is_err());
            assert!(a.authorize_device(&key(), bad).await.is_err());
        }
        assert!(log.lock().is_empty());
    }

    #[tokio::test]
    async fn policy_is_read_as_hujson_with_its_etag_and_refused_without_one() {
        let (base, log) = serve(|_| FakeReply { status: 200, headers: vec![("ETag", "\"abc123\"".into())], body: "{ // keep me\n \"acls\": [] }".into() }).await;
        let doc = api(&base).policy(&key()).await.unwrap();
        assert_eq!(doc.etag, "\"abc123\"");
        assert!(doc.text.contains("// keep me"), "comments survive");
        let log = log.lock().clone();
        assert_eq!(log[0].target, "/api/v2/tailnet/-/acl");
        assert_ne!(log[0].headers.get("accept").map(String::as_str), Some("application/json"), "HuJSON is the documented default, so JSON is not requested");

        let (base, _) = serve(|_| reply(200, "{}")).await;
        let e = api(&base).policy(&key()).await.unwrap_err();
        assert_eq!(e, AdminError::Transport(ApiError::BadResponse));
    }

    #[tokio::test]
    async fn validate_posts_hujson_and_reports_what_is_wrong() {
        let (base, log) = serve(|req| {
            if req.body.contains("bad") {
                reply(200, r#"{"message":"test(s) failed","data":[{"user":"a@x.org","errors":["want accept"]}]}"#)
            } else {
                reply(200, "")
            }
        })
        .await;
        let a = api(&base);
        assert!(a.validate_policy(&key(), "{ \"acls\": [] }").await.unwrap().ok);
        let v = a.validate_policy(&key(), "{ // bad\n}").await.unwrap();
        assert!(!v.ok && v.problems.iter().any(|p| p.contains("want accept")));
        let log = log.lock();
        assert_eq!((log[0].method.as_str(), log[0].target.as_str()), ("POST", "/api/v2/tailnet/-/acl/validate"));
        assert_eq!(log[0].headers.get("content-type").map(String::as_str), Some("application/hujson"));
        assert_eq!(log[1].body, "{ // bad\n}", "the text is sent as it is, comments included");
    }

    #[tokio::test]
    async fn set_policy_sends_if_match_and_maps_412_and_400() {
        let (base, log) = serve(|req| match req.headers.get("if-match").map(String::as_str) {
            Some("\"good\"") => FakeReply { status: 200, headers: vec![("ETag", "\"next\"".into())], body: "{}".into() },
            Some("\"old\"") => reply(412, r#"{"message":"precondition failed"}"#),
            _ => reply(400, r#"{"message":"line 2: unknown field tskey-api-LEAK"}"#),
        })
        .await;
        let a = api(&base);
        assert_eq!(a.set_policy(&key(), "{}", "good").await.unwrap().as_deref(), Some("\"next\""));
        assert_eq!(a.set_policy(&key(), "{}", "\"old\"").await.unwrap_err(), AdminError::Stale);
        let e = a.set_policy(&key(), "{}", "other").await.unwrap_err();
        assert!(matches!(&e, AdminError::PolicyRejected(p) if p[0].contains("unknown field")), "{e}");
        assert!(!e.to_string().contains("LEAK"));
        let log = log.lock();
        assert_eq!(log[0].method, "POST");
        assert_eq!(log[0].target, "/api/v2/tailnet/-/acl");
        assert_eq!(log[0].headers.get("if-match").map(String::as_str), Some("\"good\""), "an unquoted ETag is quoted");
        assert_eq!(log[1].headers.get("if-match").map(String::as_str), Some("\"old\""), "a quoted ETag is not quoted twice");
        assert_eq!(log[0].headers.get("content-type").map(String::as_str), Some("application/hujson"));
    }

    #[tokio::test]
    async fn device_actions_use_the_documented_methods_paths_and_bodies() {
        let (base, log) = serve(|_| reply(200, "{}")).await;
        let a = api(&base);
        a.authorize_device(&key(), "nAAA").await.unwrap();
        a.expire_device(&key(), "nAAA").await.unwrap();
        a.set_device_tags(&key(), "nAAA", &["tag:b".into(), "tag:a".into()]).await.unwrap();
        a.delete_device(&key(), "nAAA").await.unwrap();
        let log = log.lock().clone();
        let seen: Vec<(&str, &str)> = log.iter().map(|r| (r.method.as_str(), r.target.as_str())).collect();
        assert_eq!(
            seen,
            vec![
                ("POST", "/api/v2/device/nAAA/authorized"),
                ("POST", "/api/v2/device/nAAA/expire"),
                ("POST", "/api/v2/device/nAAA/tags"),
                ("DELETE", "/api/v2/device/nAAA"),
            ]
        );
        assert_eq!(serde_json::from_str::<Value>(&log[0].body).unwrap(), json!({"authorized": true}));
        assert_eq!(serde_json::from_str::<Value>(&log[2].body).unwrap(), json!({"tags": ["tag:a", "tag:b"]}));
        assert_eq!(log[3].body, "");
        let bad = a.set_device_tags(&key(), "nAAA", &["nope".into()]).await;
        assert!(bad.is_err());
        assert_eq!(log.len(), 4, "a bad tag never reaches the network");
    }

    #[tokio::test]
    async fn auth_key_request_and_one_time_secret() {
        let (base, log) = serve(|_| reply(200, r#"{"id":"k123","key":"tskey-auth-SHOWNONCE","created":"2026-12-08T00:00:00Z","expires":"2026-12-09T00:00:00Z","capabilities":{}}"#)).await;
        let created = api(&base).create_auth_key(&key(), &AuthKeyRequest::default()).await.unwrap();
        assert_eq!(created.key, "tskey-auth-SHOWNONCE");
        assert_eq!(created.id, "k123");
        let log = log.lock().clone();
        assert_eq!((log[0].method.as_str(), log[0].target.as_str()), ("POST", "/api/v2/tailnet/-/keys"));
        let body: Value = serde_json::from_str(&log[0].body).unwrap();
        assert_eq!(body["expirySeconds"], 86_400);
        assert_eq!(body["capabilities"]["devices"]["create"]["reusable"], false);
        assert!(!log[0].target.contains("tskey") && !log[0].body.contains(KEY));

        let (base, _) = serve(|_| reply(200, r#"{"id":"k1"}"#)).await;
        assert_eq!(api(&base).create_auth_key(&key(), &AuthKeyRequest::default()).await.unwrap_err(), AdminError::Transport(ApiError::BadResponse));
    }

    #[tokio::test]
    async fn status_codes_map_to_scope_specific_errors_without_echoing_the_server() {
        for (status, needle) in [(401u16, "scope devices:routes"), (403, "scope devices:routes"), (404, "404"), (500, "500"), (429, "rate limit")] {
            let (base, _) = serve(move |_| reply(status, r#"{"message":"echo tskey-api-kSECRETSECRET1-VERYSECRETVALUE"}"#)).await;
            let e = api(&base).set_device_routes(&key(), "nAAA", &[]).await.unwrap_err().to_string();
            assert!(e.contains(needle), "{status}: {e}");
            assert!(!e.contains("SECRET") && !e.contains("echo"), "{e}");
        }
    }

    #[tokio::test]
    async fn oauth_tokens_are_exchanged_once_refreshed_on_401_and_never_sent_in_urls() {
        let (base, log) = serve({
            let n = std::sync::Arc::new(parking_lot::Mutex::new(0u32));
            move |req| {
                if req.target == "/api/v2/oauth/token" {
                    let mut n = n.lock();
                    *n += 1;
                    reply(200, &format!(r#"{{"access_token":"tskey-ephemeral-T{n}","expires_in":3600,"scope":"devices:routes devices:core"}}"#))
                } else if req.headers.get("authorization").map(String::as_str) == Some("Bearer tskey-ephemeral-T2") {
                    reply(200, r#"{"advertisedRoutes":[],"enabledRoutes":[]}"#)
                } else {
                    reply(401, "{}")
                }
            }
        })
        .await;
        let a = api(&base);
        a.device_routes(&oauth(), "nAAA").await.unwrap();
        let log = log.lock();
        let tokens: Vec<_> = log.iter().filter(|r| r.target == "/api/v2/oauth/token").collect();
        assert_eq!(tokens.len(), 2, "a revoked cached token is replaced once");
        assert!(tokens[0].body.contains("grant_type=client_credentials"));
        for r in log.iter().filter(|r| r.target != "/api/v2/oauth/token") {
            assert!(!r.target.contains("tskey") && !r.target.contains(OAUTH_ID));
        }
    }

    #[tokio::test]
    async fn oauth_rejection_does_not_leak_the_secret() {
        let (base, _) = serve(|_| reply(400, r#"{"error":"invalid_client","error_description":"tskey-client-LEAK"}"#)).await;
        let e = api(&base).devices(&oauth()).await.unwrap_err();
        assert_eq!(e, AdminError::OAuthRejected);
        assert!(!e.to_string().contains("LEAK") && !e.to_string().contains("SUPERSECRET"));
    }

    #[tokio::test]
    async fn redirects_are_not_followed() {
        let (base, log) = serve(|_| FakeReply { status: 302, headers: vec![("Location", "http://127.0.0.1:1/steal".into())], body: String::new() }).await;
        let e = api(&base).set_device_routes(&key(), "nAAA", &[]).await.unwrap_err();
        assert_eq!(e, AdminError::Unexpected(302));
        assert_eq!(log.lock().len(), 1);
    }

    #[tokio::test]
    async fn check_reports_real_reads_and_oauth_scopes_and_marks_writes_untested_for_api_keys() {
        let (base, _) = serve(|req| {
            let t = req.target.as_str();
            if t == "/api/v2/oauth/token" {
                reply(200, r#"{"access_token":"tskey-ephemeral-A","expires_in":3600,"scope":"devices:core:read devices:routes policy_file:read"}"#)
            } else if t.starts_with("/api/v2/tailnet/-/devices") {
                reply(200, r#"{"devices":[{"nodeId":"nAAA","name":"r.tn.ts.net"}]}"#)
            } else if t.ends_with("/routes") {
                reply(403, "{}")
            } else if t.ends_with("/acl") {
                FakeReply { status: 200, headers: vec![("ETag", "\"e\"".into())], body: "{}".into() }
            } else {
                reply(404, "{}")
            }
        })
        .await;
        let a = api(&base);
        let c = a.check(&key()).await;
        assert_eq!(c.kind, "api_key");
        assert_eq!(c.device_count, Some(1));
        let find = |c: &AdminCheck, scope: &str| c.checks.iter().find(|x| x.scope == scope).cloned().unwrap();
        assert_eq!(find(&c, "devices:core:read").ok, Some(true));
        assert_eq!(find(&c, "devices:routes:read").ok, Some(false));
        assert!(find(&c, "devices:routes:read").message.contains("devices:routes:read"));
        assert_eq!(find(&c, "policy_file:read").ok, Some(true));
        assert_eq!(find(&c, "devices:routes").ok, None, "writes are not tried");
        assert!(c.granted_scopes.is_none());

        let c = a.check(&oauth()).await;
        assert_eq!(c.kind, "oauth_client");
        assert_eq!(find(&c, "devices:routes").ok, Some(true));
        assert_eq!(find(&c, "policy_file").ok, Some(false));
        assert_eq!(find(&c, "auth_keys").ok, Some(false));
        let json = serde_json::to_string(&c).unwrap();
        assert!(!json.contains("SECRET") && !json.contains("tskey"));
    }
}
