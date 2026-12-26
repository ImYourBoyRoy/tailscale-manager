// ./src-tauri/src/admin.rs
/*
 * The admin layer: what an app user (through IPC commands) and, within much stricter limits, an AI
 * agent (through MCP) may do to a tailnet through the Tailscale API, per signed-in account, connected
 * or not. This file only sequences decisions made in `admin_logic.rs` around the calls in
 * `tsadmin.rs` and the files in `admin_store.rs`.
 *
 * Two types, on purpose:
 *  - `AdminHub` has everything, including what only a person in the app window may do (apply a
 *    policy change, authorize / expire / delete / tag devices, create auth keys). Only `commands.rs`
 *    holds one.
 *  - `AgentAdmin` wraps it and exposes only what an agent may do: read devices and the policy,
 *    validate a policy, approve routes a device already advertises, and file a policy *proposal* that
 *    nothing applies. `mcp_server.rs` holds only this type, so an agent has no code path to the rest
 *    (a test also scans `mcp_server.rs` for the names of the UI-only operations).
 *
 * Every operation checks its capability first, before the keychain and before any network call.
 */

use std::path::PathBuf;
use std::sync::Arc;

use parking_lot::Mutex;
use serde::Serialize;

use crate::accounts::AccountStore;
use crate::admin_logic::{
    AdminDeviceView, AdminSettings, AuthKeyRequest, Cap, PolicyDiff, PolicyProposal, check_policy_text, clean_note, clean_tags, device_views, diff_policy, pick_account, plan_route_approval,
    resolve_device, same_etag, valid_device_id,
};
use crate::admin_store::{AdminFiles, default_data_dir, new_proposal_id};
use crate::credentials::{CredentialStore, KeyringStore};
use crate::debug_logger::{DebugLogger, LogLevel};
use crate::tsadmin::{AdminApi, AdminCheck, AdminError, AuthKeyCreated, PolicyDoc};
use crate::tsapi::{Credential, TsApi};

/// Called when an agent files a proposal (a desktop notification and a UI refresh).
pub type Notifier = Arc<dyn Fn(&str, &str) + Send + Sync>;

/// Where per-account flags are read from. The app window shares its in-memory store; the headless
/// MCP process re-reads `accounts.json` on every call so a toggle made in the window takes effect
/// immediately.
#[derive(Clone)]
enum AccountsSource {
    Shared(AccountStore),
    Reload(PathBuf),
}

impl AccountsSource {
    fn store(&self) -> AccountStore {
        match self {
            AccountsSource::Shared(s) => s.clone(),
            AccountsSource::Reload(p) => AccountStore::load(Some(p.clone())),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Results (what the UI and the agents receive)
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Serialize)]
pub struct DevicesResult {
    pub account: String,
    pub devices: Vec<AdminDeviceView>,
}

#[derive(Debug, Serialize)]
pub struct RouteApproval {
    pub account: String,
    pub device: String,
    pub approved_now: Vec<String>,
    pub already_approved: Vec<String>,
    pub advertised_routes: Vec<String>,
    pub enabled_routes: Vec<String>,
    pub message: String,
}

#[derive(Debug, Serialize)]
pub struct PolicyView {
    pub account: String,
    pub etag: String,
    pub policy: String,
}

#[derive(Debug, Serialize)]
pub struct ValidationView {
    pub account: String,
    pub valid: bool,
    pub problems: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct ProposalFiled {
    pub account: String,
    pub id: String,
    pub status: &'static str,
    pub added_lines: usize,
    pub removed_lines: usize,
    pub diff: PolicyDiff,
    pub replaced_earlier_proposal: bool,
    pub message: String,
}

/// A pending change as the app window shows it.
#[derive(Debug, Serialize)]
pub struct PendingView {
    pub id: String,
    pub account_key: String,
    pub proposed_at: i64,
    pub note: String,
    pub policy: String,
    pub base_etag: String,
    pub diff: PolicyDiff,
    /// `Some(true)` when the policy changed since the proposal was made, `None` when that could not be checked.
    pub stale: Option<bool>,
}

#[derive(Debug, Serialize)]
pub struct ApplyResult {
    pub backup: String,
    pub new_etag: Option<String>,
    /// The policy was applied, but something after that went wrong (shown to the person; not a failure).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

fn account_name(key: &str) -> &str {
    key.split_once('|').map(|(_, login)| login).unwrap_or(key)
}

// ---------------------------------------------------------------------------------------------
// The hub
// ---------------------------------------------------------------------------------------------

pub struct AdminHub {
    api: AdminApi,
    creds: Arc<dyn CredentialStore>,
    accounts: AccountsSource,
    files: AdminFiles,
    logger: DebugLogger,
    notifier: Mutex<Option<Notifier>>,
    /// One apply at a time: a double click must not write twice.
    apply_lock: tokio::sync::Mutex<()>,
}

impl AdminHub {
    /// The hub of the running app: shares the app's account store, keychain store and API client.
    pub fn new(api: TsApi, creds: Arc<dyn CredentialStore>, accounts: AccountStore, data_dir: PathBuf, logger: DebugLogger) -> Self {
        Self::build(api, creds, AccountsSource::Shared(accounts), data_dir, logger)
    }

    /// The hub of the headless `--mcp-stdio` process: finds the app data directory itself and
    /// re-reads the account flags on every call.
    pub fn headless(logger: DebugLogger) -> Result<Self, String> {
        let dir = default_data_dir().ok_or_else(|| "Admin access is not available here: the app data folder could not be located.".to_string())?;
        let api = TsApi::new()?;
        Ok(Self::build(api, Arc::new(KeyringStore::new()), AccountsSource::Reload(dir.join("accounts.json")), dir, logger))
    }

    fn build(api: TsApi, creds: Arc<dyn CredentialStore>, accounts: AccountsSource, data_dir: PathBuf, logger: DebugLogger) -> Self {
        Self {
            api: AdminApi::new(api),
            creds,
            accounts,
            files: AdminFiles::new(data_dir),
            logger,
            notifier: Mutex::new(None),
            apply_lock: tokio::sync::Mutex::new(()),
        }
    }

    pub fn set_notifier(&self, notifier: Notifier) {
        *self.notifier.lock() = Some(notifier);
    }

    fn notify(&self, title: &str, body: &str) {
        let n = self.notifier.lock().clone();
        if let Some(n) = n {
            n(title, body);
        }
    }

    fn log(&self, level: LogLevel, message: &str) {
        self.logger.log(None, level, "Admin", message, None);
    }

    // ---- settings and credentials -----------------------------------------------------------

    pub fn settings(&self, key: &str) -> AdminSettings {
        self.accounts.store().admin_settings(key)
    }

    /// Flags of every account that has an admin credential.
    pub fn all_settings(&self) -> Vec<(String, AdminSettings)> {
        self.accounts.store().admin_accounts()
    }

    async fn stored_credential(&self, key: &str) -> Result<Credential, String> {
        let (creds, k) = (self.creds.clone(), crate::admin_logic::admin_credential_key(key));
        match tokio::task::spawn_blocking(move || creds.get(&k)).await.map_err(|e| e.to_string())? {
            Ok(Some(c)) => Ok(c),
            Ok(None) => Err("The admin credential is missing from the keychain. Add it again in the app: Accounts, Admin access.".to_string()),
            Err(e) => Err(String::from(e)),
        }
    }

    /// Capability first, then the keychain. The exact-key variant (the app window).
    async fn authorised(&self, key: &str, cap: Cap) -> Result<Credential, String> {
        self.settings(key).require(cap)?;
        self.stored_credential(key).await
    }

    /// The agent variant: the account is chosen by an optional selector.
    async fn authorised_for(&self, selector: Option<&str>, cap: Cap) -> Result<(String, Credential), String> {
        let key = pick_account(&self.all_settings(), selector, cap)?;
        let cred = self.stored_credential(&key).await?;
        Ok((key, cred))
    }

    /// Saves the credential in the keychain after proving it is accepted, with every capability off.
    /// Returns the check so the user sees which scopes work.
    pub async fn set_credential(&self, key: &str, credential: Credential) -> Result<AdminCheck, String> {
        // A missing scope is not fatal (the credential may be meant for only some capabilities); a
        // credential Tailscale does not accept, or a failure to reach it, is.
        if let Err(e @ (AdminError::Rejected(_) | AdminError::OAuthRejected | AdminError::Transport(_) | AdminError::RateLimited(_) | AdminError::Server(_))) = self.api.devices(&credential).await {
            return Err(e.to_string());
        }
        let check = self.api.check(&credential).await;
        let (creds, k) = (self.creds.clone(), crate::admin_logic::admin_credential_key(key));
        tokio::task::spawn_blocking(move || creds.set(&k, &credential)).await.map_err(|e| e.to_string())?.map_err(String::from)?;
        self.api.clear_token_cache().await;
        self.accounts.store().set_admin_settings(key, AdminSettings { credential: true, ..Default::default() })?;
        self.log(LogLevel::Info, &format!("Admin credential saved for {} (all capabilities off)", account_name(key)));
        Ok(check)
    }

    /// Deletes the credential, resets the flags and drops a pending proposal.
    pub async fn remove_credential(&self, key: &str) -> Result<(), String> {
        let (creds, k) = (self.creds.clone(), crate::admin_logic::admin_credential_key(key));
        tokio::task::spawn_blocking(move || creds.delete(&k)).await.map_err(|e| e.to_string())?.map_err(String::from)?;
        self.api.clear_token_cache().await;
        self.accounts.store().set_admin_settings(key, AdminSettings::default())?;
        self.files.clear_pending(key, None)?;
        self.log(LogLevel::Info, &format!("Admin credential removed for {}", account_name(key)));
        Ok(())
    }

    /// For an account that was removed from this device: delete its admin secret and pending change.
    pub async fn forget_account(&self, key: &str) -> Result<(), String> {
        let (creds, k) = (self.creds.clone(), crate::admin_logic::admin_credential_key(key));
        tokio::task::spawn_blocking(move || creds.delete(&k)).await.map_err(|e| e.to_string())?.map_err(String::from)?;
        self.files.clear_pending(key, None).map(|_| ())
    }

    /// Changes which capabilities are on. Requires a saved credential.
    pub fn set_capabilities(&self, key: &str, read: bool, approve_routes: bool, propose_policy: bool, devices: bool) -> Result<AdminSettings, String> {
        let current = self.settings(key);
        if !current.credential {
            return Err("Save an admin credential for this account first.".to_string());
        }
        self.accounts.store().set_admin_settings(key, AdminSettings { credential: true, read, approve_routes, propose_policy, devices })
    }

    /// Probes the credential. Not gated by a capability: it is how a person finds out what to turn on.
    pub async fn check(&self, key: &str) -> Result<AdminCheck, String> {
        if !self.settings(key).credential {
            return Err("No admin credential is saved for this account.".to_string());
        }
        let cred = self.stored_credential(key).await?;
        Ok(self.api.check(&cred).await)
    }

    // ---- reads --------------------------------------------------------------------------------

    pub async fn list_devices(&self, key: &str) -> Result<DevicesResult, String> {
        let cred = self.authorised(key, Cap::Read).await?;
        self.devices_with(key, &cred).await
    }

    async fn devices_with(&self, key: &str, cred: &Credential) -> Result<DevicesResult, String> {
        let devices = self.api.devices(cred).await?;
        Ok(DevicesResult { account: key.to_string(), devices: device_views(&devices) })
    }

    pub async fn get_policy(&self, key: &str) -> Result<PolicyView, String> {
        let cred = self.authorised(key, Cap::Read).await?;
        self.policy_with(key, &cred).await
    }

    async fn policy_with(&self, key: &str, cred: &Credential) -> Result<PolicyView, String> {
        let PolicyDoc { text, etag } = self.api.policy(cred).await?;
        Ok(PolicyView { account: key.to_string(), etag, policy: text })
    }

    pub async fn validate_policy(&self, key: &str, text: &str) -> Result<ValidationView, String> {
        let cred = self.authorised(key, Cap::Read).await?;
        self.validate_with(key, &cred, text).await
    }

    async fn validate_with(&self, key: &str, cred: &Credential, text: &str) -> Result<ValidationView, String> {
        check_policy_text(text)?;
        let v = self.api.validate_policy(cred, text).await?;
        Ok(ValidationView { account: key.to_string(), valid: v.ok, problems: v.problems })
    }

    // ---- approving routes ---------------------------------------------------------------------

    pub async fn approve_routes(&self, key: &str, device: &str, routes: &[String]) -> Result<RouteApproval, String> {
        let cred = self.authorised(key, Cap::ApproveRoutes).await?;
        self.approve_with(key, &cred, device, routes).await
    }

    /// The only way routes get approved. The device's own advertised routes are read from the API
    /// right before, anything else is refused, and the list sent is the approved routes plus the new
    /// ones, so nothing that is approved today can be revoked by an approval.
    async fn approve_with(&self, key: &str, cred: &Credential, device: &str, routes: &[String]) -> Result<RouteApproval, String> {
        let all = self.api.devices(cred).await?;
        let dev = resolve_device(&all, device)?;
        let view = crate::admin_logic::device_view(dev);
        if !valid_device_id(&view.node_id) {
            return Err("Tailscale returned a device without a usable id.".to_string());
        }
        let now = self.api.device_routes(cred, &view.node_id).await?;
        let plan = plan_route_approval(&now.advertised(), &now.enabled(), routes)?;
        if plan.to_approve.is_empty() {
            return Ok(RouteApproval {
                account: key.to_string(),
                device: view.name,
                approved_now: Vec::new(),
                already_approved: plan.already_approved,
                advertised_routes: now.advertised(),
                enabled_routes: now.enabled(),
                message: "Everything asked for is already approved; nothing was changed.".to_string(),
            });
        }
        let after = self.api.set_device_routes(cred, &view.node_id, &plan.new_enabled).await?;
        let enabled_after = after.enabled();
        let confirmed = plan.to_approve.iter().all(|r| enabled_after.iter().any(|e| e == r || crate::admin_logic::canon_route(e).is_ok_and(|c| c == *r)));
        if !confirmed {
            return Err("Tailscale accepted the request, but the routes do not show as approved afterwards. Check the admin console.".to_string());
        }
        self.log(LogLevel::Info, &format!("Approved {} route(s) on {} ({})", plan.to_approve.len(), view.name, account_name(key)));
        Ok(RouteApproval {
            account: key.to_string(),
            device: view.name,
            approved_now: plan.to_approve,
            already_approved: plan.already_approved,
            advertised_routes: after.advertised(),
            enabled_routes: enabled_after,
            message: "Approved.".to_string(),
        })
    }

    // ---- policy proposals ---------------------------------------------------------------------

    /// By exact account key (tests; agents go through `AgentAdmin`, which picks the account).
    #[cfg(test)]
    pub async fn propose_policy(&self, key: &str, policy: &str, note: &str) -> Result<ProposalFiled, String> {
        let cred = self.authorised(key, Cap::ProposePolicy).await?;
        self.propose_with(key, &cred, policy, note).await
    }

    /// Validates the policy with Tailscale and files it as pending. It never writes the policy.
    async fn propose_with(&self, key: &str, cred: &Credential, policy: &str, note: &str) -> Result<ProposalFiled, String> {
        check_policy_text(policy)?;
        let current = self.api.policy(cred).await?;
        if current.text.trim() == policy.trim() {
            return Err("The proposed policy is identical to the current one; there is nothing to change.".to_string());
        }
        let v = self.api.validate_policy(cred, policy).await?;
        if !v.ok {
            return Err(format!("Tailscale says this policy is not valid, so it was not filed: {}", v.problems.join("; ")));
        }
        let diff = diff_policy(&current.text, policy);
        let proposal = PolicyProposal {
            id: new_proposal_id(),
            account_key: key.to_string(),
            proposed_at: chrono::Utc::now().timestamp_millis(),
            note: clean_note(note),
            policy: policy.to_string(),
            base_etag: current.etag,
            base_policy: current.text,
        };
        let id = proposal.id.clone();
        let replaced = self.files.put_pending(proposal)?.is_some();
        self.log(LogLevel::Info, &format!("Policy change proposed for {}: +{} -{} lines, waiting for approval in the app", account_name(key), diff.added, diff.removed));
        self.notify("Policy change waiting for approval", &format!("An agent proposed a policy change for {}. Review it on the Policy page.", account_name(key)));
        Ok(ProposalFiled {
            account: key.to_string(),
            id,
            status: "pending",
            added_lines: diff.added,
            removed_lines: diff.removed,
            diff,
            replaced_earlier_proposal: replaced,
            message: "Filed as pending. It has NOT been applied: a person must review and approve it in the Tailscale Manager window (Policy page).".to_string(),
        })
    }

    /// The pending change of an account, with whether the policy has moved on since.
    pub async fn pending(&self, key: &str) -> Result<Option<PendingView>, String> {
        let Some(p) = self.files.pending(key) else {
            return Ok(None);
        };
        let diff = diff_policy(&p.base_policy, &p.policy);
        let stale = if self.settings(key).allows(Cap::Read) {
            match self.stored_credential(key).await {
                Ok(cred) => self.api.policy(&cred).await.ok().map(|cur| !same_etag(&cur.etag, &p.base_etag)),
                Err(_) => None,
            }
        } else {
            None
        };
        Ok(Some(PendingView { id: p.id, account_key: p.account_key, proposed_at: p.proposed_at, note: p.note, policy: p.policy, base_etag: p.base_etag, diff, stale }))
    }

    /// Accounts that have a pending change (the keys), for the sidebar and the Policy page.
    pub fn pending_accounts(&self) -> Vec<String> {
        let mut v: Vec<String> = self.files.pending_all().into_keys().collect();
        v.sort();
        v
    }

    /// Discards a proposal. Local only: allowed even when the capability was switched off since.
    pub fn reject_pending(&self, key: &str, id: &str) -> Result<(), String> {
        if self.files.clear_pending(key, Some(id))? {
            self.log(LogLevel::Info, &format!("Pending policy change rejected for {}", account_name(key)));
            Ok(())
        } else {
            Err("That pending change no longer exists (it was replaced or already handled).".to_string())
        }
    }

    /// Applies the pending change. App window only. Order matters and is tested:
    /// capability, proposal id, re-read the policy, refuse when its ETag moved, back it up (an error
    /// stops everything), then write with `If-Match`.
    pub async fn apply_pending(&self, key: &str, id: &str) -> Result<ApplyResult, String> {
        let _one_at_a_time = self.apply_lock.lock().await;
        self.settings(key).require(Cap::ProposePolicy)?;
        let proposal = match self.files.pending(key) {
            Some(p) if p.id == id => p,
            _ => return Err("That pending change no longer exists (it was replaced or already handled).".to_string()),
        };
        let cred = self.stored_credential(key).await?;
        let current = self.api.policy(&cred).await?;
        if !same_etag(&current.etag, &proposal.base_etag) {
            return Err(AdminError::Stale.to_string() + " Reject this change and ask for a new proposal against the current policy.");
        }
        let backup = self.files.write_backup(key, &current.text, chrono::Utc::now())?;
        let new_etag = match self.api.set_policy(&cred, &proposal.policy, &current.etag).await {
            Ok(e) => e,
            Err(e) => {
                self.log(LogLevel::Warn, &format!("Applying the policy change for {} failed: {e}", account_name(key)));
                return Err(e.to_string());
            }
        };
        self.log(LogLevel::Info, &format!("Policy change applied for {} (backup of the previous policy saved)", account_name(key)));
        // The policy is live from here on: failing to tidy up must not read as "not applied".
        let warning = self.files.clear_pending(key, Some(id)).err().map(|e| {
            self.log(LogLevel::Warn, &format!("The applied policy change for {} could not be removed from the pending list: {e}", account_name(key)));
            "The policy was applied, but the change is still listed as pending. Reject it to clear the list.".to_string()
        });
        Ok(ApplyResult { backup: backup.to_string_lossy().into_owned(), new_etag, warning })
    }

    // ---- device management and auth keys (app window only) -----------------------------------

    pub async fn authorize_device(&self, key: &str, node_id: &str) -> Result<(), String> {
        let cred = self.authorised(key, Cap::Devices).await?;
        self.api.authorize_device(&cred, node_id).await?;
        self.log(LogLevel::Info, &format!("Device {node_id} authorized ({})", account_name(key)));
        Ok(())
    }

    pub async fn expire_device(&self, key: &str, node_id: &str) -> Result<(), String> {
        let cred = self.authorised(key, Cap::Devices).await?;
        self.api.expire_device(&cred, node_id).await?;
        self.log(LogLevel::Info, &format!("Device {node_id} key expired ({})", account_name(key)));
        Ok(())
    }

    pub async fn delete_device(&self, key: &str, node_id: &str) -> Result<(), String> {
        let cred = self.authorised(key, Cap::Devices).await?;
        self.api.delete_device(&cred, node_id).await?;
        self.log(LogLevel::Info, &format!("Device {node_id} deleted ({})", account_name(key)));
        Ok(())
    }

    pub async fn set_device_tags(&self, key: &str, node_id: &str, tags: &[String]) -> Result<(), String> {
        let cred = self.authorised(key, Cap::Devices).await?;
        let tags = clean_tags(tags)?;
        self.api.set_device_tags(&cred, node_id, &tags).await?;
        self.log(LogLevel::Info, &format!("Tags of device {node_id} changed ({})", account_name(key)));
        Ok(())
    }

    /// The key is returned to the caller once; this layer neither logs nor stores it.
    pub async fn create_auth_key(&self, key: &str, request: &AuthKeyRequest) -> Result<AuthKeyCreated, String> {
        let cred = self.authorised(key, Cap::Devices).await?;
        request.body()?;
        let created = self.api.create_auth_key(&cred, request).await?;
        self.log(LogLevel::Info, &format!("Auth key {} created ({}), expires {}", created.id, account_name(key), created.expires.as_deref().unwrap_or("?")));
        Ok(created)
    }
}

// ---------------------------------------------------------------------------------------------
// What an agent may do
// ---------------------------------------------------------------------------------------------

/// The agent-facing view of the hub. There is deliberately no method here that applies a policy,
/// authorizes / expires / deletes / tags a device, creates an auth key, or revokes a route.
#[derive(Clone)]
pub struct AgentAdmin {
    hub: Arc<AdminHub>,
}

impl AgentAdmin {
    pub fn new(hub: Arc<AdminHub>) -> Self {
        Self { hub }
    }

    pub async fn list_devices(&self, account: Option<&str>) -> Result<DevicesResult, String> {
        let (key, cred) = self.hub.authorised_for(account, Cap::Read).await?;
        self.hub.devices_with(&key, &cred).await
    }

    pub async fn get_policy(&self, account: Option<&str>) -> Result<PolicyView, String> {
        let (key, cred) = self.hub.authorised_for(account, Cap::Read).await?;
        self.hub.policy_with(&key, &cred).await
    }

    pub async fn validate_policy(&self, account: Option<&str>, policy: &str) -> Result<ValidationView, String> {
        let (key, cred) = self.hub.authorised_for(account, Cap::Read).await?;
        self.hub.validate_with(&key, &cred, policy).await
    }

    pub async fn approve_routes(&self, account: Option<&str>, device: &str, routes: &[String]) -> Result<RouteApproval, String> {
        let (key, cred) = self.hub.authorised_for(account, Cap::ApproveRoutes).await?;
        self.hub.approve_with(&key, &cred, device, routes).await
    }

    pub async fn propose_policy(&self, account: Option<&str>, policy: &str, note: &str) -> Result<ProposalFiled, String> {
        let (key, cred) = self.hub.authorised_for(account, Cap::ProposePolicy).await?;
        self.hub.propose_with(&key, &cred, policy, note).await
    }
}

// ---------------------------------------------------------------------------------------------
// Tests: a stateful fake Tailscale API on localhost. Nothing here touches the real API.
// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::admin_logic::admin_credential_key;
    use crate::credentials::MemoryStore;
    use crate::fake_http::{Log, Reply, Req, reply, serve};
    use serde_json::{Value, json};

    const KEY: &str = "tskey-api-kSECRETSECRET1-VERYSECRETVALUE";
    const ACCOUNT: &str = "acme.org|ann@acme.org";
    const OTHER: &str = "other.org|bob@other.org";
    const POLICY0: &str = "{\n  // keep this comment\n  \"acls\": [{\"action\":\"accept\",\"src\":[\"*\"],\"dst\":[\"*:*\"]}]\n}\n";
    const POLICY1: &str = "{\n  // keep this comment\n  \"acls\": [{\"action\":\"accept\",\"src\":[\"tag:a\"],\"dst\":[\"*:*\"]}]\n}\n";

    /// A tiny stateful Tailscale: one router device, a policy with an ETag that moves on every write.
    struct Fake {
        enabled: Vec<String>,
        policy: String,
        etag: u32,
        /// When true, validate answers "invalid".
        invalid: bool,
    }

    fn fake_server(state: Arc<Mutex<Fake>>) -> impl Fn(&Req) -> Reply + Send + Sync + 'static {
        move |req: &Req| {
            let mut s = state.lock();
            let t = req.target.as_str();
            let etag = format!("\"v{}\"", s.etag);
            match (req.method.as_str(), t) {
                ("GET", t) if t.starts_with("/api/v2/tailnet/-/devices") => reply(
                    200,
                    &json!({"devices":[{"nodeId":"nROUTER","id":"1","name":"router.acme.ts.net","hostname":"router","addresses":["100.64.0.1"],
                        "authorized":true,"connectedToControl":true,"advertisedRoutes":["10.0.0.0/24","192.168.1.0/24"],"enabledRoutes":s.enabled}]}).to_string(),
                ),
                ("GET", "/api/v2/device/nROUTER/routes") => reply(200, &json!({"advertisedRoutes":["10.0.0.0/24","192.168.1.0/24"],"enabledRoutes":s.enabled}).to_string()),
                ("POST", "/api/v2/device/nROUTER/routes") => {
                    let body: Value = serde_json::from_str(&req.body).unwrap();
                    s.enabled = body["routes"].as_array().unwrap().iter().map(|r| r.as_str().unwrap().to_string()).collect();
                    reply(200, &json!({"advertisedRoutes":["10.0.0.0/24","192.168.1.0/24"],"enabledRoutes":s.enabled}).to_string())
                }
                ("GET", "/api/v2/tailnet/-/acl") => Reply { status: 200, headers: vec![("ETag", etag)], body: s.policy.clone() },
                ("POST", "/api/v2/tailnet/-/acl/validate") => {
                    if s.invalid {
                        reply(200, r#"{"message":"line 3: unknown field \"bogus\""}"#)
                    } else {
                        reply(200, "")
                    }
                }
                ("POST", "/api/v2/tailnet/-/acl") => match req.headers.get("if-match") {
                    Some(m) if *m == etag => {
                        s.policy = req.body.clone();
                        s.etag += 1;
                        Reply { status: 200, headers: vec![("ETag", format!("\"v{}\"", s.etag))], body: req.body.clone() }
                    }
                    _ => reply(412, r#"{"message":"precondition failed"}"#),
                },
                ("POST", "/api/v2/tailnet/-/keys") => reply(200, r#"{"id":"k1","key":"tskey-auth-ONCEONLY","expires":"2026-12-09T00:00:00Z"}"#),
                ("POST", p) if p.starts_with("/api/v2/device/") => reply(200, "{}"),
                ("DELETE", p) if p.starts_with("/api/v2/device/") => reply(200, ""),
                _ => reply(404, "{}"),
            }
        }
    }

    fn fresh() -> Arc<Mutex<Fake>> {
        Arc::new(Mutex::new(Fake { enabled: vec!["10.0.0.0/24".into()], policy: POLICY0.into(), etag: 1, invalid: false }))
    }

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("tsm-hub-test-{}-{}", std::process::id(), name));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    struct Rig {
        hub: Arc<AdminHub>,
        agent: AgentAdmin,
        log: Log,
        state: Arc<Mutex<Fake>>,
        dir: PathBuf,
        accounts: AccountStore,
        creds: Arc<MemoryStore>,
    }

    async fn rig(name: &str) -> Rig {
        let state = fresh();
        let (base, log) = serve(fake_server(state.clone())).await;
        let dir = temp_dir(name);
        let accounts = AccountStore::load(None);
        let creds = Arc::new(MemoryStore::new());
        let api = TsApi::with_base_url(&base).unwrap();
        let hub = Arc::new(AdminHub::new(api, creds.clone(), accounts.clone(), dir.clone(), DebugLogger::new(50)));
        Rig { agent: AgentAdmin::new(hub.clone()), hub, log, state, dir, accounts, creds }
    }

    impl Rig {
        /// A credential in the keychain and the given flags (read, approve, propose, devices).
        fn enable(&self, key: &str, flags: (bool, bool, bool, bool)) {
            self.creds.set(&admin_credential_key(key), &Credential::ApiKey(KEY.into())).unwrap();
            self.accounts.set_admin_settings(key, AdminSettings { credential: true, read: flags.0, approve_routes: flags.1, propose_policy: flags.2, devices: flags.3 }).unwrap();
        }
        fn requests(&self) -> Vec<(String, String)> {
            self.log.lock().iter().map(|r| (r.method.clone(), r.target.clone())).collect()
        }
        fn posts(&self) -> usize {
            self.log.lock().iter().filter(|r| r.method != "GET" && !r.target.ends_with("/validate")).count()
        }
    }

    impl Drop for Rig {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    // ---- disabled capabilities refuse before any network call -------------------------------

    #[tokio::test]
    async fn every_operation_refuses_before_the_network_when_its_capability_is_off() {
        let r = rig("off").await;
        // A credential exists, read is on, everything else is off.
        r.enable(ACCOUNT, (true, false, false, false));
        let routes = vec!["192.168.1.0/24".to_string()];
        assert!(r.hub.approve_routes(ACCOUNT, "router", &routes).await.unwrap_err().contains("approve routes"));
        assert!(r.agent.approve_routes(None, "router", &routes).await.unwrap_err().contains("approve routes"));
        assert!(r.hub.propose_policy(ACCOUNT, POLICY1, "").await.unwrap_err().contains("propose policy changes"));
        assert!(r.agent.propose_policy(Some(ACCOUNT), POLICY1, "").await.unwrap_err().contains("propose policy changes"));
        assert!(r.hub.apply_pending(ACCOUNT, "x").await.unwrap_err().contains("propose policy changes"));
        assert!(r.hub.authorize_device(ACCOUNT, "nROUTER").await.unwrap_err().contains("device management"));
        assert!(r.hub.expire_device(ACCOUNT, "nROUTER").await.unwrap_err().contains("device management"));
        assert!(r.hub.delete_device(ACCOUNT, "nROUTER").await.unwrap_err().contains("device management"));
        assert!(r.hub.set_device_tags(ACCOUNT, "nROUTER", &["tag:a".into()]).await.unwrap_err().contains("device management"));
        assert!(r.hub.create_auth_key(ACCOUNT, &AuthKeyRequest::default()).await.unwrap_err().contains("device management"));
        assert!(r.requests().is_empty(), "no request left the app: {:?}", r.requests());

        // Read off: even listing is refused, and so is every write although its own flag is on.
        r.enable(ACCOUNT, (false, true, true, true));
        assert!(r.hub.list_devices(ACCOUNT).await.unwrap_err().contains("turned off"));
        assert!(r.hub.get_policy(ACCOUNT).await.unwrap_err().contains("turned off"));
        assert!(r.hub.validate_policy(ACCOUNT, "{}").await.unwrap_err().contains("turned off"));
        assert!(r.hub.approve_routes(ACCOUNT, "router", &routes).await.is_err());
        assert!(r.agent.list_devices(Some(ACCOUNT)).await.is_err());
        assert!(r.requests().is_empty());

        // No credential at all.
        assert!(r.hub.list_devices("none|nobody").await.unwrap_err().contains("No admin credential"));
        assert!(r.agent.get_policy(None).await.is_err());
        assert!(r.requests().is_empty());
    }

    #[tokio::test]
    async fn the_live_view_credential_is_a_different_keychain_entry() {
        let r = rig("separate").await;
        // Only a read-only live-view credential exists (stored under the bare account key).
        r.creds.set(ACCOUNT, &Credential::ApiKey("tskey-api-READONLY".into())).unwrap();
        r.accounts.set_admin_settings(ACCOUNT, AdminSettings { credential: true, read: true, ..Default::default() }).unwrap();
        let e = r.hub.list_devices(ACCOUNT).await.unwrap_err();
        assert!(e.contains("missing from the keychain"), "{e}");
        assert!(r.requests().is_empty(), "the read-only credential is never used for admin calls");
    }

    // ---- reading ----------------------------------------------------------------------------

    #[tokio::test]
    async fn listing_devices_shows_advertised_against_approved() {
        let r = rig("list").await;
        r.enable(ACCOUNT, (true, false, false, false));
        let out = r.agent.list_devices(None).await.unwrap();
        assert_eq!(out.account, ACCOUNT);
        assert_eq!(out.devices[0].pending_routes, vec!["192.168.1.0/24"]);
        assert_eq!(out.devices[0].enabled_routes, vec!["10.0.0.0/24"]);
        let json = serde_json::to_string(&out).unwrap();
        assert!(!json.contains("SECRET") && !json.contains("tskey"), "{json}");
        assert!(r.log.lock().iter().all(|q| q.headers.get("authorization").map(String::as_str) == Some(format!("Bearer {KEY}").as_str())));
    }

    #[tokio::test]
    async fn each_account_uses_its_own_credential() {
        let r = rig("two").await;
        r.enable(ACCOUNT, (true, false, false, false));
        r.creds.set(&admin_credential_key(OTHER), &Credential::ApiKey("tskey-api-BOBSKEY".into())).unwrap();
        r.accounts.set_admin_settings(OTHER, AdminSettings { credential: true, read: true, ..Default::default() }).unwrap();
        assert!(r.agent.list_devices(None).await.unwrap_err().contains("Several accounts"));
        r.agent.list_devices(Some("bob@other.org")).await.unwrap();
        r.agent.list_devices(Some("acme.org")).await.unwrap();
        let auth: Vec<String> = r.log.lock().iter().map(|q| q.headers["authorization"].clone()).collect();
        assert_eq!(auth, vec!["Bearer tskey-api-BOBSKEY".to_string(), format!("Bearer {KEY}")]);
    }

    // ---- approving routes -------------------------------------------------------------------

    #[tokio::test]
    async fn approving_an_advertised_route_keeps_existing_approvals_and_verifies() {
        let r = rig("approve").await;
        r.enable(ACCOUNT, (true, true, false, false));
        let out = r.agent.approve_routes(None, "router", &["192.168.1.0/24".to_string()]).await.unwrap();
        assert_eq!(out.approved_now, vec!["192.168.1.0/24"]);
        assert_eq!(out.enabled_routes, vec!["10.0.0.0/24", "192.168.1.0/24"]);
        assert_eq!(r.state.lock().enabled, vec!["10.0.0.0/24", "192.168.1.0/24"], "the server now has both");
        // The one write is the documented POST with the full list.
        let log = r.log.lock();
        let post = log.iter().find(|q| q.method == "POST").unwrap();
        assert_eq!(post.target, "/api/v2/device/nROUTER/routes");
        assert_eq!(serde_json::from_str::<Value>(&post.body).unwrap(), json!({"routes": ["10.0.0.0/24", "192.168.1.0/24"]}));
    }

    #[tokio::test]
    async fn approving_a_route_the_device_does_not_advertise_is_refused_and_nothing_is_written() {
        let r = rig("subset").await;
        r.enable(ACCOUNT, (true, true, false, false));
        for bad in [vec!["172.16.0.0/12"], vec!["192.168.1.0/24", "8.8.8.0/24"], vec!["0.0.0.0/0"], vec!["10.0.0.0/8"]] {
            let routes: Vec<String> = bad.iter().map(|s| s.to_string()).collect();
            let e = r.agent.approve_routes(None, "router", &routes).await.unwrap_err();
            assert!(e.contains("not advertised"), "{bad:?}: {e}");
        }
        assert_eq!(r.posts(), 0);
        assert_eq!(r.state.lock().enabled, vec!["10.0.0.0/24"]);
        // Unknown and ambiguous devices are refused as well.
        assert!(r.agent.approve_routes(None, "ghost", &["10.0.0.0/24".to_string()]).await.unwrap_err().contains("No device matches"));
        assert_eq!(r.posts(), 0);
    }

    #[tokio::test]
    async fn approving_what_is_already_approved_writes_nothing() {
        let r = rig("noop").await;
        r.enable(ACCOUNT, (true, true, false, false));
        let out = r.agent.approve_routes(None, "router", &["10.0.0.0/24".to_string()]).await.unwrap();
        assert!(out.approved_now.is_empty() && out.message.contains("already approved"));
        assert_eq!(r.posts(), 0);
    }

    #[tokio::test]
    async fn a_missing_scope_is_reported_with_the_scope_name() {
        let state = fresh();
        let inner = fake_server(state);
        let (base, _) = serve(move |req: &Req| if req.method == "POST" { reply(403, "{}") } else { inner(req) }).await;
        let accounts = AccountStore::load(None);
        let creds = Arc::new(MemoryStore::new());
        let hub = AdminHub::new(TsApi::with_base_url(&base).unwrap(), creds.clone(), accounts.clone(), temp_dir("scope"), DebugLogger::new(5));
        creds.set(&admin_credential_key(ACCOUNT), &Credential::ApiKey(KEY.into())).unwrap();
        accounts.set_admin_settings(ACCOUNT, AdminSettings { credential: true, read: true, approve_routes: true, ..Default::default() }).unwrap();
        let e = hub.approve_routes(ACCOUNT, "router", &["192.168.1.0/24".to_string()]).await.unwrap_err();
        assert!(e.contains("devices:routes") && e.contains("403"), "{e}");
        assert!(!e.contains("SECRET"));
    }

    // ---- proposing and applying a policy ----------------------------------------------------

    #[tokio::test]
    async fn proposing_validates_files_a_diff_and_never_writes_the_policy() {
        let r = rig("propose").await;
        r.enable(ACCOUNT, (true, false, true, false));
        let notified = Arc::new(Mutex::new(Vec::<String>::new()));
        let n2 = notified.clone();
        r.hub.set_notifier(Arc::new(move |t, b| n2.lock().push(format!("{t}|{b}"))));
        let out = r.agent.propose_policy(None, POLICY1, "tighten access").await.unwrap();
        assert_eq!(out.status, "pending");
        assert!(out.message.contains("NOT been applied"));
        assert_eq!((out.added_lines, out.removed_lines), (1, 1));
        assert!(out.diff.lines.iter().any(|l| l.text.contains("tag:a")));
        assert_eq!(r.state.lock().policy, POLICY0, "the policy on the server is untouched");
        assert_eq!(r.posts(), 0, "not a single non-validate write");
        let reqs = r.requests();
        assert!(reqs.contains(&("POST".into(), "/api/v2/tailnet/-/acl/validate".into())));
        assert!(!reqs.contains(&("POST".into(), "/api/v2/tailnet/-/acl".into())));
        let pending = r.hub.pending(ACCOUNT).await.unwrap().unwrap();
        assert_eq!(pending.id, out.id);
        assert_eq!(pending.note, "tighten access");
        assert_eq!(pending.stale, Some(false));
        assert!(pending.policy.contains("tag:a"));
        assert_eq!(notified.lock().len(), 1);
        assert_eq!(r.hub.pending_accounts(), vec![ACCOUNT.to_string()]);
    }

    #[tokio::test]
    async fn a_policy_the_server_calls_invalid_is_not_filed() {
        let r = rig("invalid").await;
        r.enable(ACCOUNT, (true, false, true, false));
        r.state.lock().invalid = true;
        let e = r.agent.propose_policy(None, POLICY1, "").await.unwrap_err();
        assert!(e.contains("unknown field") && e.contains("not filed"), "{e}");
        assert!(r.hub.pending(ACCOUNT).await.unwrap().is_none());
        // Identical to the current policy: nothing to propose.
        r.state.lock().invalid = false;
        assert!(r.agent.propose_policy(None, POLICY0, "").await.unwrap_err().contains("identical"));
        // Local checks come before the network.
        let before = r.requests().len();
        assert!(r.agent.propose_policy(None, "   ", "").await.is_err());
        assert_eq!(r.requests().len(), before);
    }

    #[tokio::test]
    async fn applying_backs_up_first_sends_if_match_and_clears_the_proposal() {
        let r = rig("apply").await;
        r.enable(ACCOUNT, (true, false, true, false));
        let filed = r.agent.propose_policy(None, POLICY1, "n").await.unwrap();
        let out = r.hub.apply_pending(ACCOUNT, &filed.id).await.unwrap();
        // The backup holds the previous policy, comments included, and is owner-only.
        assert_eq!(std::fs::read_to_string(&out.backup).unwrap(), POLICY0);
        assert!(out.backup.contains("policy-backups"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&out.backup).unwrap().permissions().mode() & 0o777, 0o600);
        }
        assert_eq!(r.state.lock().policy, POLICY1);
        let log = r.log.lock().clone();
        let write = log.iter().find(|q| q.method == "POST" && q.target == "/api/v2/tailnet/-/acl").unwrap();
        assert_eq!(write.headers.get("if-match").map(String::as_str), Some("\"v1\""));
        assert_eq!(write.body, POLICY1);
        assert_eq!(out.new_etag.as_deref(), Some("\"v2\""));
        assert_eq!(out.warning, None);
        assert!(r.hub.pending(ACCOUNT).await.unwrap().is_none());
        // Applying the same proposal again is refused: it is gone.
        assert!(r.hub.apply_pending(ACCOUNT, &filed.id).await.unwrap_err().contains("no longer exists"));
    }

    #[tokio::test]
    async fn an_applied_policy_is_reported_as_applied_even_when_the_pending_file_cannot_be_updated() {
        let r = rig("applied-untidy").await;
        r.enable(ACCOUNT, (true, false, true, false));
        let filed = r.agent.propose_policy(None, POLICY1, "").await.unwrap();
        // A folder where the temporary file goes makes the next save of the pending list fail.
        let block = r.hub.files.pending_path().with_extension("json.tmp");
        std::fs::create_dir(&block).unwrap();
        let out = r.hub.apply_pending(ACCOUNT, &filed.id).await.unwrap();
        assert_eq!(r.state.lock().policy, POLICY1);
        assert_eq!(std::fs::read_to_string(&out.backup).unwrap(), POLICY0);
        assert!(out.warning.unwrap().contains("was applied"));
        // It can still be cleared once saving works again.
        std::fs::remove_dir(&block).unwrap();
        r.hub.reject_pending(ACCOUNT, &filed.id).unwrap();
    }

    #[tokio::test]
    async fn a_stale_proposal_is_refused_without_a_backup_or_a_write() {
        let r = rig("stale").await;
        r.enable(ACCOUNT, (true, false, true, false));
        let filed = r.agent.propose_policy(None, POLICY1, "").await.unwrap();
        // Somebody edits the policy in the admin console meanwhile: the ETag moves.
        r.state.lock().etag += 1;
        let pending = r.hub.pending(ACCOUNT).await.unwrap().unwrap();
        assert_eq!(pending.stale, Some(true));
        let e = r.hub.apply_pending(ACCOUNT, &filed.id).await.unwrap_err();
        assert!(e.contains("changed in Tailscale") && e.contains("Nothing was written"), "{e}");
        assert_eq!(r.posts(), 0);
        assert!(!r.hub.files.backup_dir().exists(), "no backup is made for a change that is refused");
        assert!(r.hub.pending(ACCOUNT).await.unwrap().is_some(), "the proposal stays so a person can see and reject it");
        r.hub.reject_pending(ACCOUNT, &filed.id).unwrap();
        assert!(r.hub.pending(ACCOUNT).await.unwrap().is_none());
        assert!(r.hub.reject_pending(ACCOUNT, &filed.id).is_err());
    }

    #[tokio::test]
    async fn a_server_412_at_write_time_is_reported_as_stale_and_keeps_the_proposal() {
        // The ETag moves between the re-read and the write (a race the pre-check cannot see).
        let state = fresh();
        let inner = fake_server(state.clone());
        let reads = Arc::new(Mutex::new(0u32));
        let (base, log) = serve({
            let state = state.clone();
            move |req: &Req| {
                if req.method == "GET" && req.target == "/api/v2/tailnet/-/acl" {
                    let mut n = reads.lock();
                    *n += 1;
                    // Third read is the apply's re-read; right after it the policy changes.
                    let out = inner(req);
                    if *n == 3 {
                        state.lock().etag += 1;
                    }
                    return out;
                }
                inner(req)
            }
        })
        .await;
        let accounts = AccountStore::load(None);
        let creds = Arc::new(MemoryStore::new());
        let dir = temp_dir("race");
        let hub = AdminHub::new(TsApi::with_base_url(&base).unwrap(), creds.clone(), accounts.clone(), dir.clone(), DebugLogger::new(5));
        creds.set(&admin_credential_key(ACCOUNT), &Credential::ApiKey(KEY.into())).unwrap();
        accounts.set_admin_settings(ACCOUNT, AdminSettings { credential: true, read: true, propose_policy: true, ..Default::default() }).unwrap();
        let agent = AgentAdmin::new(Arc::new(AdminHub::new(TsApi::with_base_url(&base).unwrap(), creds.clone(), accounts.clone(), dir.clone(), DebugLogger::new(5))));
        let filed = agent.propose_policy(None, POLICY1, "").await.unwrap(); // read 1 (propose)
        let _ = hub.pending(ACCOUNT).await.unwrap(); // read 2 (staleness probe)
        let e = hub.apply_pending(ACCOUNT, &filed.id).await.unwrap_err(); // read 3, then the write with a now-old ETag
        assert!(e.contains("Nothing was written"), "{e}");
        assert_eq!(state.lock().policy, POLICY0);
        assert!(hub.pending(ACCOUNT).await.unwrap().is_some());
        assert!(log.lock().iter().any(|q| q.method == "POST" && q.target == "/api/v2/tailnet/-/acl"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn if_the_backup_cannot_be_written_nothing_is_changed() {
        let r = rig("nobackup").await;
        r.enable(ACCOUNT, (true, false, true, false));
        let filed = r.agent.propose_policy(None, POLICY1, "").await.unwrap();
        // Make the backup folder impossible to create: a file sits where the directory must go.
        std::fs::create_dir_all(&r.dir).unwrap();
        std::fs::write(r.hub.files.backup_dir(), "in the way").unwrap();
        let e = r.hub.apply_pending(ACCOUNT, &filed.id).await.unwrap_err();
        assert!(e.contains("backup"), "{e}");
        assert_eq!(r.posts(), 0, "no write without a backup");
        assert_eq!(r.state.lock().policy, POLICY0);
    }

    #[tokio::test]
    async fn the_server_rejecting_the_write_surfaces_its_explanation() {
        let state = fresh();
        let inner = fake_server(state.clone());
        let (base, _) = serve(move |req: &Req| {
            if req.method == "POST" && req.target == "/api/v2/tailnet/-/acl" {
                reply(400, r#"{"message":"test(s) failed","data":[{"user":"ann@acme.org","errors":["want accept got deny"]}]}"#)
            } else {
                inner(req)
            }
        })
        .await;
        let accounts = AccountStore::load(None);
        let creds = Arc::new(MemoryStore::new());
        let dir = temp_dir("reject");
        let hub = AdminHub::new(TsApi::with_base_url(&base).unwrap(), creds.clone(), accounts.clone(), dir.clone(), DebugLogger::new(5));
        creds.set(&admin_credential_key(ACCOUNT), &Credential::ApiKey(KEY.into())).unwrap();
        accounts.set_admin_settings(ACCOUNT, AdminSettings { credential: true, read: true, propose_policy: true, ..Default::default() }).unwrap();
        let filed = hub.propose_policy(ACCOUNT, POLICY1, "").await.unwrap();
        let e = hub.apply_pending(ACCOUNT, &filed.id).await.unwrap_err();
        assert!(e.contains("test(s) failed") && e.contains("want accept got deny"), "{e}");
        assert!(hub.pending(ACCOUNT).await.unwrap().is_some());
        let _ = std::fs::remove_dir_all(dir);
    }

    // ---- device management (app window only) ------------------------------------------------

    #[tokio::test]
    async fn device_actions_and_auth_keys_work_only_with_device_management_on() {
        let r = rig("devices").await;
        r.enable(ACCOUNT, (true, false, false, true));
        r.hub.authorize_device(ACCOUNT, "nROUTER").await.unwrap();
        r.hub.expire_device(ACCOUNT, "nROUTER").await.unwrap();
        r.hub.set_device_tags(ACCOUNT, "nROUTER", &["tag:b".into(), "tag:a".into()]).await.unwrap();
        r.hub.delete_device(ACCOUNT, "nROUTER").await.unwrap();
        let k = r.hub.create_auth_key(ACCOUNT, &AuthKeyRequest::default()).await.unwrap();
        assert_eq!(k.key, "tskey-auth-ONCEONLY");
        let seen: Vec<(String, String)> = r.requests();
        assert!(seen.contains(&("POST".into(), "/api/v2/device/nROUTER/expire".into())));
        assert!(seen.contains(&("DELETE".into(), "/api/v2/device/nROUTER".into())));
        // The created key is never written to the debug log.
        assert!(r.hub.logger.get_logs().iter().all(|l| !format!("{l:?}").contains("ONCEONLY")));
        // Bad input never reaches the network.
        let before = r.requests().len();
        assert!(r.hub.set_device_tags(ACCOUNT, "nROUTER", &["nope".into()]).await.is_err());
        assert!(r.hub.create_auth_key(ACCOUNT, &AuthKeyRequest { expiry_days: 400, ..Default::default() }).await.is_err());
        assert!(r.hub.delete_device(ACCOUNT, "../x").await.is_err());
        assert_eq!(r.requests().len(), before);
    }

    // ---- credentials ------------------------------------------------------------------------

    #[tokio::test]
    async fn saving_a_credential_checks_it_stores_it_in_the_keychain_only_and_leaves_everything_off() {
        let r = rig("setcred").await;
        let check = r.hub.set_credential(ACCOUNT, Credential::ApiKey(KEY.into())).await.unwrap();
        assert_eq!(check.device_count, Some(1));
        let s = r.hub.settings(ACCOUNT);
        assert!(s.credential && !s.read && !s.approve_routes && !s.propose_policy && !s.devices, "off by default: {s:?}");
        assert!(r.creds.get(&admin_credential_key(ACCOUNT)).unwrap().is_some());
        assert!(r.creds.get(ACCOUNT).unwrap().is_none(), "the live-view slot is untouched");
        // The flags the app stores contain no secret.
        let flags = serde_json::to_string(&s).unwrap();
        assert!(!flags.contains("tskey") && !flags.contains("SECRET"));
        // Capabilities are switched on separately, and normalised.
        let on = r.hub.set_capabilities(ACCOUNT, true, true, false, false).unwrap();
        assert!(on.read && on.approve_routes && !on.propose_policy);
        let normalised = r.hub.set_capabilities(ACCOUNT, false, true, true, true).unwrap();
        assert!(!normalised.read && !normalised.approve_routes && !normalised.devices);
        assert!(r.hub.set_capabilities("no|account", true, false, false, false).is_err());
        // Check works without any capability being on.
        assert!(r.hub.check(ACCOUNT).await.unwrap().checks.len() >= 4);
    }

    #[tokio::test]
    async fn a_rejected_credential_is_never_saved() {
        let (base, _) = serve(|_| reply(401, "{}")).await;
        let accounts = AccountStore::load(None);
        let creds = Arc::new(MemoryStore::new());
        let hub = AdminHub::new(TsApi::with_base_url(&base).unwrap(), creds.clone(), accounts.clone(), temp_dir("rejected"), DebugLogger::new(5));
        let e = hub.set_credential(ACCOUNT, Credential::ApiKey(KEY.into())).await.unwrap_err();
        assert!(e.contains("401") && !e.contains("SECRET"), "{e}");
        assert!(creds.get(&admin_credential_key(ACCOUNT)).unwrap().is_none());
        assert!(!hub.settings(ACCOUNT).credential);
    }

    #[tokio::test]
    async fn removing_a_credential_deletes_the_secret_resets_flags_and_drops_the_proposal() {
        let r = rig("remove").await;
        r.enable(ACCOUNT, (true, true, true, true));
        r.agent.propose_policy(None, POLICY1, "").await.unwrap();
        r.hub.remove_credential(ACCOUNT).await.unwrap();
        assert!(r.creds.get(&admin_credential_key(ACCOUNT)).unwrap().is_none());
        assert_eq!(r.hub.settings(ACCOUNT), AdminSettings::default());
        assert!(r.hub.pending(ACCOUNT).await.unwrap().is_none());
        assert!(r.hub.list_devices(ACCOUNT).await.is_err());
        // Forgetting an account does the same for the secret and the proposal.
        r.enable(ACCOUNT, (true, false, true, false));
        r.agent.propose_policy(None, POLICY1, "").await.unwrap();
        r.hub.forget_account(ACCOUNT).await.unwrap();
        assert!(r.creds.get(&admin_credential_key(ACCOUNT)).unwrap().is_none());
        assert!(r.hub.pending_accounts().is_empty());
    }

    // ---- secrets and the agent boundary ------------------------------------------------------

    #[tokio::test]
    async fn secrets_never_appear_in_results_logs_or_files() {
        let r = rig("secrets").await;
        r.enable(ACCOUNT, (true, true, true, true));
        let mut outputs: Vec<String> = Vec::new();
        outputs.push(serde_json::to_string(&r.agent.list_devices(None).await.unwrap()).unwrap());
        outputs.push(serde_json::to_string(&r.agent.get_policy(None).await.unwrap()).unwrap());
        outputs.push(serde_json::to_string(&r.agent.approve_routes(None, "router", &["192.168.1.0/24".to_string()]).await.unwrap()).unwrap());
        let filed = r.agent.propose_policy(None, POLICY1, "x").await.unwrap();
        outputs.push(serde_json::to_string(&filed).unwrap());
        outputs.push(serde_json::to_string(&r.hub.pending(ACCOUNT).await.unwrap()).unwrap());
        let applied = r.hub.apply_pending(ACCOUNT, &filed.id).await.unwrap();
        outputs.push(serde_json::to_string(&applied).unwrap());
        outputs.push(serde_json::to_string(&r.hub.check(ACCOUNT).await.unwrap()).unwrap());
        outputs.push(format!("{:?}", r.hub.logger.get_logs()));
        outputs.push(format!("{:?}{:?}", r.hub.api, r.agent.hub.settings(ACCOUNT)));
        for o in &outputs {
            assert!(!o.contains("SECRETSECRET") && !o.contains("VERYSECRET") && !o.contains("tskey-api"), "leaked: {o}");
        }
        // Nothing the app wrote to disk contains it either.
        let mut stack = vec![r.dir.clone()];
        let mut files = 0;
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else {
                    files += 1;
                    assert!(!std::fs::read_to_string(&p).unwrap().contains("SECRETSECRET"), "{p:?}");
                }
            }
        }
        assert!(files >= 1);
    }

    #[test]
    fn the_mcp_server_has_no_path_to_the_ui_only_operations() {
        // Production code only: mcp_server.rs's own tests name these operations to assert they are absent.
        let mcp = include_str!("mcp_server.rs").split("#[cfg(test)]").next().unwrap();
        for forbidden in [
            "apply_pending",
            "authorize_device",
            "expire_device",
            "delete_device",
            "set_device_tags",
            "create_auth_key",
            "reject_pending",
            "set_credential",
            "set_capabilities",
            "AdminHub",
            "set_device_routes",
            "write_backup",
        ] {
            assert!(!mcp.contains(forbidden), "mcp_server.rs must not reference {forbidden}");
        }
        // AgentAdmin itself exposes exactly the agent-safe methods.
        // Normalise line endings: a Windows checkout may have CRLF.
        let me = include_str!("admin.rs").replace("\r\n", "\n");
        let start = me.find("impl AgentAdmin {").unwrap();
        let end = me[start..].find("\n}\n").unwrap() + start;
        let methods: Vec<&str> = me[start..end].lines().filter_map(|l| l.trim().strip_prefix("pub async fn ")).filter_map(|l| l.split('(').next()).collect();
        assert_eq!(methods, vec!["list_devices", "get_policy", "validate_policy", "approve_routes", "propose_policy"]);
    }

    #[tokio::test]
    async fn an_agent_over_json_rpc_can_read_approve_and_propose_but_nothing_more() {
        use crate::mcp_server::{JsonRpcRequest, McpState, dispatch};
        let r = rig("jsonrpc").await;
        r.enable(ACCOUNT, (true, true, true, true));
        let state = McpState::new(DebugLogger::new(10), None).with_admin(r.agent.clone());
        let call = |name: &'static str, args: Value| {
            let state = state.clone();
            async move {
                let req = JsonRpcRequest { jsonrpc: None, id: Some(json!(1)), method: "tools/call".into(), params: Some(json!({"name": name, "arguments": args})) };
                let resp = serde_json::to_value(dispatch(&state, req).await.unwrap()).unwrap();
                let text = resp["result"]["content"][0]["text"].as_str().unwrap().to_string();
                (resp["result"]["isError"] == true, text)
            }
        };
        let (err, text) = call("list_admin_devices", json!({})).await;
        assert!(!err && text.contains("192.168.1.0/24") && text.contains("pending_routes"), "{text}");
        let (err, text) = call("get_policy", json!({})).await;
        assert!(!err && text.contains("keep this comment") && text.contains("\\\"v1\\\""), "{text}");
        let (err, text) = call("validate_policy", json!({"policy": POLICY1})).await;
        assert!(!err && text.contains("\"valid\": true"), "{text}");
        // Subset enforcement holds over the wire.
        let (err, text) = call("approve_routes", json!({"device": "router", "routes": ["172.16.0.0/12"]})).await;
        assert!(err && text.contains("not advertised"), "{text}");
        assert_eq!(r.state.lock().enabled, vec!["10.0.0.0/24"]);
        let (err, text) = call("approve_routes", json!({"device": "router", "routes": ["192.168.1.0/24"]})).await;
        assert!(!err && text.contains("Approved"), "{text}");
        // A proposal is filed but nothing writes the policy.
        let (err, text) = call("propose_policy", json!({"policy": POLICY1, "note": "why"})).await;
        assert!(!err && text.contains("pending") && text.contains("NOT been applied"), "{text}");
        assert_eq!(r.state.lock().policy, POLICY0);
        // A JSON object is accepted as a policy too.
        let (err, _) = call("propose_policy", json!({"policy": {"acls": []}})).await;
        assert!(!err);
        // No way to apply it or to manage devices.
        for name in ["apply_policy", "set_policy", "apply_pending", "delete_device", "expire_device", "authorize_device", "create_auth_key"] {
            let (err, text) = call(name, json!({})).await;
            assert!(err && text.contains("Unknown tool"), "{name}: {text}");
        }
        assert_eq!(r.state.lock().policy, POLICY0);
        assert!(!r.requests().iter().any(|(m, t)| m == "POST" && (t.ends_with("/authorized") || t.ends_with("/expire") || t.ends_with("/keys") || t.ends_with("/tags"))));
    }

    #[tokio::test]
    async fn the_headless_process_rereads_flags_so_a_window_toggle_applies_at_once() {
        let r = rig("headless").await;
        let dir = temp_dir("headless-accounts");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("accounts.json");
        let writer = AccountStore::load(Some(file.clone()));
        writer.set_admin_settings(ACCOUNT, AdminSettings { credential: true, read: true, ..Default::default() }).unwrap();
        let hub = AdminHub::build(TsApi::with_base_url("http://127.0.0.1:1").unwrap(), r.creds.clone(), AccountsSource::Reload(file.clone()), dir.clone(), DebugLogger::new(5));
        assert!(hub.settings(ACCOUNT).allows(Cap::Read));
        assert!(!hub.settings(ACCOUNT).allows(Cap::ApproveRoutes));
        writer.set_admin_settings(ACCOUNT, AdminSettings { credential: true, read: true, approve_routes: true, ..Default::default() }).unwrap();
        assert!(hub.settings(ACCOUNT).allows(Cap::ApproveRoutes), "the toggle made in the window is seen without a restart");
        writer.set_admin_settings(ACCOUNT, AdminSettings::default()).unwrap();
        assert!(!hub.settings(ACCOUNT).allows(Cap::Read), "turning it off is seen at once too");
        let _ = std::fs::remove_dir_all(dir);
    }
}
