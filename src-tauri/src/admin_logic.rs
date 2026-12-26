// ./src-tauri/src/admin_logic.rs
/*
 * Pure rules of the admin layer (no I/O, no Tauri types), so every one of them is unit tested:
 * which capability allows what, which routes an agent may approve, how a device is found, how a
 * policy change is diffed, what a server error may show, how backups are named and pruned, and what
 * an auth key request may ask for. `tsadmin.rs` talks to the API, `admin_store.rs` touches the disk
 * and `admin.rs` puts them together; none of them decides anything that is decided here.
 */

use crate::agent_tools::normalize_cidr;
use crate::tsapi::ApiDevice;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Largest policy file the app will send or store (the API accepts far less in practice).
pub const MAX_POLICY_BYTES: usize = 1024 * 1024;
/// Backups kept per account; older ones are deleted after each new backup.
pub const BACKUPS_KEPT: usize = 20;
/// Most routes one approval may carry.
pub const MAX_ROUTES: usize = 64;
const MAX_NOTE_CHARS: usize = 300;
const MAX_SERVER_TEXT_CHARS: usize = 600;
const MAX_TAGS: usize = 20;
const MAX_TAG_CHARS: usize = 64;
const MAX_DESCRIPTION_CHARS: usize = 50;
/// Auth keys: default and longest lifetime (the API's own maximum is 90 days).
pub const AUTH_KEY_DEFAULT_DAYS: u32 = 1;
pub const AUTH_KEY_MAX_DAYS: u32 = 90;

// ---------------------------------------------------------------------------------------------
// Capabilities
// ---------------------------------------------------------------------------------------------

/// What an admin credential may be used for. Each is switched on separately, per account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cap {
    /// Read devices, routes and the policy.
    Read,
    /// Approve subnet routes and exit nodes a device already advertises.
    ApproveRoutes,
    /// Propose a policy change (agents) and apply one after a person approved it (the app window).
    ProposePolicy,
    /// Authorize, expire, delete and tag devices; create auth keys (the app window only).
    Devices,
}

impl Cap {
    pub fn label(self) -> &'static str {
        match self {
            Cap::Read => "read devices, routes and policy",
            Cap::ApproveRoutes => "approve routes",
            Cap::ProposePolicy => "propose policy changes",
            Cap::Devices => "device management",
        }
    }

    /// OAuth scopes the capability needs (verified against Tailscale's "Trust credentials" page on
    /// 2026-12-08). Reading the policy file additionally needs `devices:core:read`, and the docs
    /// list `devices:posture_attributes(:read)` as a prerequisite of the policy scopes.
    pub fn scopes(self) -> &'static [&'static str] {
        match self {
            Cap::Read => &["devices:core:read", "devices:routes:read", "policy_file:read"],
            Cap::ApproveRoutes => &["devices:routes"],
            Cap::ProposePolicy => &["policy_file:read", "policy_file"],
            Cap::Devices => &["devices:core", "auth_keys"],
        }
    }
}

/// One row of the scope table, for the UI: the capability's settings key and the scopes it needs.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct ScopeRow {
    pub capability: &'static str,
    pub scopes: &'static [&'static str],
}

/// The scopes every capability needs, in the order the UI lists the capabilities. The web layer
/// shows this instead of keeping its own copy.
pub fn scope_table() -> Vec<ScopeRow> {
    [(Cap::Read, "read"), (Cap::ApproveRoutes, "approve_routes"), (Cap::ProposePolicy, "propose_policy"), (Cap::Devices, "devices")]
        .into_iter()
        .map(|(cap, capability)| ScopeRow { capability, scopes: cap.scopes() })
        .collect()
}

/// Per-account admin settings. Flags only: the credential itself lives in the OS keychain.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AdminSettings {
    /// A write-capable credential is stored in the keychain for this account.
    pub credential: bool,
    pub read: bool,
    pub approve_routes: bool,
    pub propose_policy: bool,
    pub devices: bool,
}

impl AdminSettings {
    /// Without a credential nothing is on; without "read" no write capability is on (a change is
    /// always made on top of data that was read).
    pub fn normalized(mut self) -> Self {
        if !self.credential {
            self.read = false;
        }
        if !self.read {
            self.approve_routes = false;
            self.propose_policy = false;
            self.devices = false;
        }
        self
    }

    pub fn allows(&self, cap: Cap) -> bool {
        let s = self.normalized();
        match cap {
            Cap::Read => s.read,
            Cap::ApproveRoutes => s.approve_routes,
            Cap::ProposePolicy => s.propose_policy,
            Cap::Devices => s.devices,
        }
    }

    /// `Ok` when the capability is on; otherwise the refusal text. Called before anything else
    /// (before the keychain and the network) by every admin operation.
    pub fn require(&self, cap: Cap) -> Result<(), String> {
        if !self.credential {
            return Err("No admin credential is saved for this account. Add one in the app: Accounts, Admin access.".to_string());
        }
        if self.allows(cap) {
            Ok(())
        } else {
            Err(format!(
                "Admin access to {} is turned off for this account. A person can turn it on in the app: Accounts, Admin access.",
                cap.label()
            ))
        }
    }
}

/// Keychain user name of an account's admin credential: distinct from the read-only live-view
/// credential, which uses the bare account key.
pub fn admin_credential_key(account_key: &str) -> String {
    format!("admin-access|{account_key}")
}

fn key_parts(key: &str) -> (&str, &str) {
    key.split_once('|').unwrap_or((key, ""))
}

/// Picks the account an agent call is about. `candidates` are the accounts that have an admin
/// credential. With a selector it must name exactly one (account key, tailnet or login name) and that
/// account must allow `cap`; without one, exactly one account must allow `cap`.
pub fn pick_account(candidates: &[(String, AdminSettings)], selector: Option<&str>, cap: Cap) -> Result<String, String> {
    let describe = |items: &[&(String, AdminSettings)]| items.iter().map(|(k, _)| key_parts(k).1.to_string()).collect::<Vec<_>>().join(", ");
    if let Some(sel) = selector.map(str::trim).filter(|s| !s.is_empty()) {
        let wanted = sel.to_lowercase();
        let hits: Vec<&(String, AdminSettings)> = candidates
            .iter()
            .filter(|(k, _)| {
                let (tailnet, login) = key_parts(k);
                k.to_lowercase() == wanted || tailnet.to_lowercase() == wanted || login.to_lowercase() == wanted
            })
            .collect();
        return match hits.as_slice() {
            [] => Err(format!(
                "No account matches '{sel}' among the accounts with an admin credential ({}).",
                if candidates.is_empty() { "none".to_string() } else { describe(&candidates.iter().collect::<Vec<_>>()) }
            )),
            [one] => one.1.require(cap).map(|_| one.0.clone()),
            many => Err(format!("'{sel}' matches several accounts ({}). Use the full account key.", describe(many))),
        };
    }
    let capable: Vec<&(String, AdminSettings)> = candidates.iter().filter(|(_, s)| s.allows(cap)).collect();
    match capable.as_slice() {
        [one] => Ok(one.0.clone()),
        [] => Err(format!("No account has admin access to {} turned on. A person can turn it on in the app: Accounts, Admin access.", cap.label())),
        many => Err(format!("Several accounts allow this ({}). Pass 'account' to choose one.", describe(many))),
    }
}

// ---------------------------------------------------------------------------------------------
// Server text and identifiers
// ---------------------------------------------------------------------------------------------

/// Text taken from a server answer, made safe to show: control characters dropped, anything that
/// looks like a Tailscale key replaced, and the length capped. Only used for policy validation
/// messages, where the server explains what is wrong with the text the user submitted.
pub fn sanitize_server_text(raw: &str) -> String {
    let mut out = String::new();
    for word in raw.split_inclusive(char::is_whitespace) {
        let trimmed = word.trim_end();
        let tail = &word[trimmed.len()..];
        if trimmed.contains("tskey-") {
            out.push_str("[redacted]");
        } else {
            out.push_str(trimmed);
        }
        out.push_str(tail);
    }
    let cleaned: String = out.chars().filter(|c| !c.is_control() || *c == '\n').collect();
    let cleaned = cleaned.trim();
    if cleaned.chars().count() > MAX_SERVER_TEXT_CHARS {
        let cut: String = cleaned.chars().take(MAX_SERVER_TEXT_CHARS).collect();
        format!("{cut}…")
    } else {
        cleaned.to_string()
    }
}

/// A device identifier that is safe to put in a URL path segment (Tailscale ids are digits, or
/// `n` followed by letters and digits, optionally with `CNTRL`).
pub fn valid_device_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

pub fn valid_tag(tag: &str) -> bool {
    let Some(name) = tag.strip_prefix("tag:") else {
        return false;
    };
    tag.len() <= MAX_TAG_CHARS
        && name.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// Validates and de-duplicates a tag list (sorted).
pub fn clean_tags(tags: &[String]) -> Result<Vec<String>, String> {
    if tags.len() > MAX_TAGS {
        return Err(format!("At most {MAX_TAGS} tags are allowed."));
    }
    let mut out: Vec<String> = Vec::new();
    for t in tags {
        let t = t.trim();
        if !valid_tag(t) {
            return Err(format!("'{t}' is not a valid tag. Tags look like tag:server (letters, digits and hyphens, starting with a letter)."));
        }
        if !out.iter().any(|x| x == t) {
            out.push(t.to_string());
        }
    }
    out.sort();
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// Devices
// ---------------------------------------------------------------------------------------------

fn is_exit_route(r: &str) -> bool {
    r == "0.0.0.0/0" || r == "::/0"
}

/// Exit-node routes are accepted as they are; any other range must be a well-formed network.
pub fn canon_route(input: &str) -> Result<String, String> {
    let t = input.trim();
    if is_exit_route(t) {
        return Ok(t.to_string());
    }
    normalize_cidr(t)
}

/// Canonical text when parseable, the trimmed text otherwise (what the API reports is compared with
/// what was asked for, and neither side is trusted to be canonical).
fn route_key(r: &str) -> String {
    canon_route(r).unwrap_or_else(|_| r.trim().to_string())
}

/// What the UI and the agents see of a device. No key material is modelled anywhere in the chain.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct AdminDeviceView {
    pub node_id: String,
    pub name: String,
    pub hostname: String,
    pub addresses: Vec<String>,
    pub os: String,
    pub user: String,
    pub tags: Vec<String>,
    pub authorized: bool,
    pub online: bool,
    pub key_expiry_disabled: bool,
    pub key_expires: Option<String>,
    pub advertised_routes: Vec<String>,
    pub enabled_routes: Vec<String>,
    /// Advertised but not yet approved.
    pub pending_routes: Vec<String>,
    /// `none`, `pending` (offered, not approved) or `approved`.
    pub exit_node: &'static str,
}

fn device_id(d: &ApiDevice) -> &str {
    if d.node_id.is_empty() { &d.id } else { &d.node_id }
}

pub fn device_view(d: &ApiDevice) -> AdminDeviceView {
    let advertised: Vec<String> = d.advertised_routes.iter().map(|r| route_key(r)).collect();
    let enabled: Vec<String> = d.enabled_routes.iter().map(|r| route_key(r)).collect();
    let pending: Vec<String> = advertised.iter().filter(|r| !enabled.contains(r)).cloned().collect();
    let offered = advertised.iter().any(|r| is_exit_route(r));
    let exit_pending = pending.iter().any(|r| is_exit_route(r));
    AdminDeviceView {
        node_id: device_id(d).to_string(),
        name: d.name.trim_end_matches('.').to_string(),
        hostname: d.hostname.clone(),
        addresses: d.addresses.clone(),
        os: d.os.clone(),
        user: d.user.clone(),
        tags: d.tags.clone(),
        authorized: d.authorized.unwrap_or(true),
        online: d.connected_to_control.unwrap_or(false),
        key_expiry_disabled: d.key_expiry_disabled,
        key_expires: d.expires.clone().filter(|e| !e.is_empty() && !e.starts_with("0001-01-01")),
        advertised_routes: advertised,
        enabled_routes: enabled,
        pending_routes: pending,
        exit_node: if !offered {
            "none"
        } else if exit_pending {
            "pending"
        } else {
            "approved"
        },
    }
}

pub fn device_views(devices: &[ApiDevice]) -> Vec<AdminDeviceView> {
    let mut v: Vec<AdminDeviceView> = devices.iter().map(device_view).collect();
    v.sort_by_key(|d| d.hostname.to_lowercase());
    v
}

/// Finds exactly one device by node id, legacy id, host name, MagicDNS name (full or first label) or
/// address. More than one match is an error that lists them.
pub fn resolve_device<'a>(devices: &'a [ApiDevice], query: &str) -> Result<&'a ApiDevice, String> {
    let q = query.trim();
    if q.is_empty() || q.chars().count() > 253 || q.chars().any(char::is_control) {
        return Err("Name the device by its host name, MagicDNS name, Tailscale address or node id.".to_string());
    }
    let lq = q.trim_end_matches('.').to_lowercase();
    let exact_id: Vec<&ApiDevice> = devices.iter().filter(|d| d.node_id == q || d.id == q).collect();
    if let [one] = exact_id.as_slice() {
        return Ok(one);
    }
    let hits: Vec<&ApiDevice> = devices
        .iter()
        .filter(|d| {
            let name = d.name.trim_end_matches('.').to_lowercase();
            d.hostname.to_lowercase() == lq
                || name == lq
                || name.split('.').next() == Some(lq.as_str())
                || d.addresses.iter().any(|a| a == q)
        })
        .collect();
    match hits.as_slice() {
        [] => Err(format!("No device matches '{q}'.")),
        [one] => Ok(one),
        many => Err(format!(
            "'{q}' matches {} devices ({}). Use the node id or a Tailscale address.",
            many.len(),
            many.iter().map(|d| d.hostname.as_str()).collect::<Vec<_>>().join(", ")
        )),
    }
}

/// The decision for one route approval.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoutePlan {
    /// Routes that are advertised and not yet approved: these are approved now.
    pub to_approve: Vec<String>,
    /// Requested routes that were approved already.
    pub already_approved: Vec<String>,
    /// The complete list to send: everything approved now plus the new routes. Never shorter than
    /// what is approved today, so an approval cannot revoke anything.
    pub new_enabled: Vec<String>,
}

/// Plans an approval. Only routes the device currently advertises can be approved; anything else
/// refuses the whole request (nothing is sent). Routes already approved stay approved.
pub fn plan_route_approval(advertised: &[String], enabled: &[String], requested: &[String]) -> Result<RoutePlan, String> {
    if requested.is_empty() {
        return Err("Pass at least one route to approve.".to_string());
    }
    if requested.len() > MAX_ROUTES {
        return Err(format!("At most {MAX_ROUTES} routes can be approved at once."));
    }
    let advertised: Vec<String> = advertised.iter().map(|r| route_key(r)).collect();
    let mut wanted: Vec<String> = Vec::new();
    for r in requested {
        let c = canon_route(r)?;
        if !wanted.contains(&c) {
            wanted.push(c);
        }
    }
    let not_advertised: Vec<&String> = wanted.iter().filter(|r| !advertised.contains(r)).collect();
    if !not_advertised.is_empty() {
        return Err(format!(
            "Refused: {} is not advertised by this device, and only advertised routes can be approved. It advertises: {}.",
            not_advertised.iter().map(|r| r.as_str()).collect::<Vec<_>>().join(", "),
            if advertised.is_empty() { "nothing".to_string() } else { advertised.join(", ") }
        ));
    }
    let mut new_enabled: Vec<String> = enabled.iter().map(|r| route_key(r)).collect();
    let mut to_approve = Vec::new();
    let mut already = Vec::new();
    for r in wanted {
        if new_enabled.contains(&r) {
            already.push(r);
        } else {
            new_enabled.push(r.clone());
            to_approve.push(r);
        }
    }
    Ok(RoutePlan { to_approve, already_approved: already, new_enabled })
}

// ---------------------------------------------------------------------------------------------
// Policy
// ---------------------------------------------------------------------------------------------

/// Normalises an ETag to its quoted form, the way the official client sends `If-Match`.
pub fn if_match_value(etag: &str) -> String {
    format!("\"{}\"", etag.trim().trim_matches('"'))
}

pub fn same_etag(a: &str, b: &str) -> bool {
    a.trim().trim_matches('"') == b.trim().trim_matches('"')
}

/// Checks a submitted policy before anything is sent. The server does the real validation.
pub fn check_policy_text(text: &str) -> Result<(), String> {
    if text.trim().is_empty() {
        return Err("The policy is empty.".to_string());
    }
    if text.len() > MAX_POLICY_BYTES {
        return Err(format!("The policy is larger than {} KiB.", MAX_POLICY_BYTES / 1024));
    }
    if text.contains('\0') {
        return Err("The policy contains a NUL character.".to_string());
    }
    Ok(())
}

/// Reads the `policy` argument of an agent call: text (HuJSON or JSON) or a JSON object.
pub fn policy_from_arg(arg: &Value) -> Result<String, String> {
    match arg {
        Value::String(s) => Ok(s.clone()),
        Value::Object(_) => serde_json::to_string_pretty(arg).map_err(|e| e.to_string()),
        _ => Err("'policy' must be the full policy file as text, or as a JSON object.".to_string()),
    }
}

pub fn clean_note(note: &str) -> String {
    note.chars().filter(|c| !c.is_control() || *c == '\n').take(MAX_NOTE_CHARS).collect::<String>().trim().to_string()
}

/// What the server said about a policy.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct PolicyValidation {
    pub ok: bool,
    /// Plain-language problems (already sanitised), empty when `ok`.
    pub problems: Vec<String>,
}

/// Reads an `acl/validate` answer: HTTP 200 with an empty body (or an object without `message`)
/// means valid; a `message` (and optional `data[].errors`) lists what is wrong.
pub fn parse_validation(status: u16, body: &[u8]) -> PolicyValidation {
    let text = String::from_utf8_lossy(body);
    let trimmed = text.trim();
    let parsed: Option<Value> = if trimmed.is_empty() { None } else { serde_json::from_str(trimmed).ok() };
    let mut problems = Vec::new();
    if let Some(v) = &parsed {
        if let Some(m) = v.get("message").and_then(Value::as_str).filter(|m| !m.trim().is_empty()) {
            problems.push(sanitize_server_text(m));
        }
        if let Some(items) = v.get("data").and_then(Value::as_array) {
            for item in items {
                let user = item.get("user").and_then(Value::as_str).unwrap_or("");
                for e in item.get("errors").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
                    problems.push(sanitize_server_text(&if user.is_empty() { e.to_string() } else { format!("{user}: {e}") }));
                }
            }
        }
    }
    if problems.is_empty() && !(200..300).contains(&status) {
        problems.push(format!("Tailscale answered HTTP {status} without saying why."));
    }
    if problems.is_empty() && parsed.is_none() && !trimmed.is_empty() {
        problems.push("Tailscale sent an answer this app could not understand.".to_string());
    }
    PolicyValidation { ok: problems.is_empty(), problems }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DiffOp {
    Add,
    Del,
    Ctx,
    /// A run of unchanged lines that is not shown; `text` says how many.
    Gap,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DiffLine {
    pub op: DiffOp,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PolicyDiff {
    pub lines: Vec<DiffLine>,
    pub added: usize,
    pub removed: usize,
}

const DIFF_CONTEXT: usize = 3;
/// Above this many table cells the middle of the diff is shown as one replaced block.
const DIFF_MAX_CELLS: usize = 4_000_000;

/// Line diff of two policy texts, with three lines of context around each change.
pub fn diff_policy(old: &str, new: &str) -> PolicyDiff {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    let prefix = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let suffix = a[prefix..].iter().rev().zip(b[prefix..].iter().rev()).take_while(|(x, y)| x == y).count();
    let (ma, mb) = (&a[prefix..a.len() - suffix], &b[prefix..b.len() - suffix]);

    let mut ops: Vec<(DiffOp, &str)> = a[..prefix].iter().map(|l| (DiffOp::Ctx, *l)).collect();
    if ma.len().saturating_mul(mb.len()) > DIFF_MAX_CELLS {
        ops.extend(ma.iter().map(|l| (DiffOp::Del, *l)));
        ops.extend(mb.iter().map(|l| (DiffOp::Add, *l)));
    } else {
        // Longest common subsequence of the differing middle.
        let w = mb.len() + 1;
        let mut t = vec![0u32; (ma.len() + 1) * w];
        for i in (0..ma.len()).rev() {
            for j in (0..mb.len()).rev() {
                t[i * w + j] = if ma[i] == mb[j] { t[(i + 1) * w + j + 1] + 1 } else { t[(i + 1) * w + j].max(t[i * w + j + 1]) };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < ma.len() && j < mb.len() {
            if ma[i] == mb[j] {
                ops.push((DiffOp::Ctx, ma[i]));
                i += 1;
                j += 1;
            } else if t[(i + 1) * w + j] >= t[i * w + j + 1] {
                ops.push((DiffOp::Del, ma[i]));
                i += 1;
            } else {
                ops.push((DiffOp::Add, mb[j]));
                j += 1;
            }
        }
        ops.extend(ma[i..].iter().map(|l| (DiffOp::Del, *l)));
        ops.extend(mb[j..].iter().map(|l| (DiffOp::Add, *l)));
    }
    ops.extend(a[a.len() - suffix..].iter().map(|l| (DiffOp::Ctx, *l)));

    let added = ops.iter().filter(|(o, _)| *o == DiffOp::Add).count();
    let removed = ops.iter().filter(|(o, _)| *o == DiffOp::Del).count();

    // Keep only context near a change.
    let changed: Vec<usize> = ops.iter().enumerate().filter(|(_, (o, _))| *o != DiffOp::Ctx).map(|(i, _)| i).collect();
    let near = |i: usize| changed.iter().any(|&c| c.abs_diff(i) <= DIFF_CONTEXT);
    let mut lines: Vec<DiffLine> = Vec::new();
    let mut hidden = 0usize;
    let flush = |lines: &mut Vec<DiffLine>, hidden: &mut usize| {
        if *hidden > 0 {
            lines.push(DiffLine { op: DiffOp::Gap, text: format!("{} unchanged line{}", hidden, if *hidden == 1 { "" } else { "s" }) });
            *hidden = 0;
        }
    };
    for (i, (op, text)) in ops.iter().enumerate() {
        if *op == DiffOp::Ctx && !near(i) {
            hidden += 1;
            continue;
        }
        flush(&mut lines, &mut hidden);
        lines.push(DiffLine { op: *op, text: (*text).to_string() });
    }
    flush(&mut lines, &mut hidden);
    PolicyDiff { lines, added, removed }
}

/// A policy change an agent proposed and nobody has applied. Contains the policy text of the
/// tailnet (no secrets); stored in an owner-only file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyProposal {
    pub id: String,
    pub account_key: String,
    /// Unix milliseconds.
    pub proposed_at: i64,
    pub note: String,
    /// The full proposed policy (HuJSON or JSON).
    pub policy: String,
    /// The ETag of the policy this was diffed against; applying is refused when it changed.
    pub base_etag: String,
    /// The policy as it was when proposed (what the diff is against).
    pub base_policy: String,
}

// ---------------------------------------------------------------------------------------------
// Backups
// ---------------------------------------------------------------------------------------------

/// A file-name-safe form of an account key.
pub fn account_slug(account_key: &str) -> String {
    let s: String = account_key
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '@' { c.to_ascii_lowercase() } else { '_' })
        .collect();
    s.chars().take(80).collect()
}

/// Tells apart accounts whose slugs are the same (`a+b` and `a_b`, or very long names). FNV-1a: stable across
/// versions, and nothing here needs to resist an attacker.
fn account_tag(account_key: &str) -> String {
    let hash = account_key.to_lowercase().bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    format!("{hash:016x}")
}

/// `<slug>-<account tag>-<UTC timestamp>.hujson`. Policy files are HuJSON (JSON with comments), so the extension
/// says so; any JSON-with-comments aware editor opens them.
pub fn backup_file_name(account_key: &str, at: chrono::DateTime<chrono::Utc>) -> String {
    format!("{}-{}-{}.hujson", account_slug(account_key), account_tag(account_key), at.format("%Y%m%dT%H%M%S%3fZ"))
}

/// Splits a backup's file name into its account part and its timestamp (`20261208T101112345Z`, exactly).
fn split_backup_name(name: &str) -> Option<(&str, &str)> {
    let (account, stamp) = name.strip_suffix(".hujson")?.rsplit_once('-')?;
    let exact = stamp.len() == 19 && stamp.bytes().enumerate().all(|(i, b)| match i {
        8 => b == b'T',
        18 => b == b'Z',
        _ => b.is_ascii_digit(),
    });
    exact.then_some((account, stamp))
}

/// Which backup files of one account to delete so that at most `keep` remain, oldest first. `written` is the backup
/// just made: it always stays, even when the clock was set back. Names from before the account tag existed count too.
pub fn backups_to_prune(account_key: &str, names: &[String], keep: usize, written: &str) -> Vec<String> {
    let old_style = account_slug(account_key);
    let new_style = format!("{old_style}-{}", account_tag(account_key));
    let mut others: Vec<(&str, &String)> = names
        .iter()
        .filter(|n| *n != written)
        .filter_map(|n| split_backup_name(n).map(|(account, stamp)| (account, stamp, n)))
        .filter(|(account, _, _)| *account == old_style || *account == new_style)
        .map(|(_, stamp, n)| (stamp, n))
        .collect();
    others.sort();
    let excess = others.len().saturating_sub(keep.saturating_sub(1));
    others.into_iter().take(excess).map(|(_, n)| n.clone()).collect()
}

// ---------------------------------------------------------------------------------------------
// Auth keys
// ---------------------------------------------------------------------------------------------

/// What the UI may ask for when creating an auth key.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct AuthKeyRequest {
    pub expiry_days: u32,
    pub reusable: bool,
    pub ephemeral: bool,
    pub preauthorized: bool,
    pub tags: Vec<String>,
    pub description: String,
}

impl Default for AuthKeyRequest {
    fn default() -> Self {
        Self { expiry_days: AUTH_KEY_DEFAULT_DAYS, reusable: false, ephemeral: false, preauthorized: false, tags: Vec::new(), description: String::new() }
    }
}

impl AuthKeyRequest {
    /// The request body of `POST /tailnet/-/keys`, after validation.
    pub fn body(&self) -> Result<Value, String> {
        if self.expiry_days == 0 || self.expiry_days > AUTH_KEY_MAX_DAYS {
            return Err(format!("The key must last between 1 and {AUTH_KEY_MAX_DAYS} days."));
        }
        let tags = clean_tags(&self.tags)?;
        let description: String = self.description.chars().filter(|c| !c.is_control()).take(MAX_DESCRIPTION_CHARS).collect();
        let mut body = json!({
            "capabilities": { "devices": { "create": {
                "reusable": self.reusable,
                "ephemeral": self.ephemeral,
                "preauthorized": self.preauthorized,
                "tags": tags,
            } } },
            "expirySeconds": u64::from(self.expiry_days) * 86_400,
        });
        let description = description.trim();
        if !description.is_empty() {
            body["description"] = json!(description);
        }
        Ok(body)
    }
}

// ---------------------------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tsapi::parse_device_list;

    fn on(read: bool, approve: bool, propose: bool, devices: bool) -> AdminSettings {
        AdminSettings { credential: true, read, approve_routes: approve, propose_policy: propose, devices }
    }

    #[test]
    fn everything_is_off_by_default_and_refuses_with_a_reason() {
        let s = AdminSettings::default();
        for cap in [Cap::Read, Cap::ApproveRoutes, Cap::ProposePolicy, Cap::Devices] {
            assert!(!s.allows(cap));
            assert!(s.require(cap).unwrap_err().contains("No admin credential"));
        }
        let s = AdminSettings { credential: true, ..Default::default() };
        let e = s.require(Cap::ApproveRoutes).unwrap_err();
        assert!(e.contains("approve routes") && e.contains("turned off"), "{e}");
    }

    #[test]
    fn write_capabilities_need_read_and_a_credential() {
        // Flags saved without "read" do not count.
        let s = on(false, true, true, true);
        for cap in [Cap::Read, Cap::ApproveRoutes, Cap::ProposePolicy, Cap::Devices] {
            assert!(!s.allows(cap), "{cap:?}");
        }
        assert_eq!(s.normalized(), AdminSettings { credential: true, ..Default::default() });
        // No credential: nothing is allowed whatever the flags say.
        let orphan = AdminSettings { credential: false, read: true, approve_routes: true, propose_policy: true, devices: true };
        assert!(!orphan.allows(Cap::Read));
        let s = on(true, true, false, false);
        assert!(s.allows(Cap::Read) && s.allows(Cap::ApproveRoutes));
        assert!(!s.allows(Cap::ProposePolicy) && !s.allows(Cap::Devices));
    }

    #[test]
    fn scope_table_matches_the_documented_scopes() {
        assert_eq!(Cap::Read.scopes(), &["devices:core:read", "devices:routes:read", "policy_file:read"]);
        assert_eq!(Cap::ApproveRoutes.scopes(), &["devices:routes"]);
        assert!(Cap::ProposePolicy.scopes().contains(&"policy_file"));
        assert_eq!(Cap::Devices.scopes(), &["devices:core", "auth_keys"]);
    }

    #[test]
    fn the_ui_scope_table_lists_every_capability_once() {
        let t = scope_table();
        assert_eq!(t.iter().map(|r| r.capability).collect::<Vec<_>>(), vec!["read", "approve_routes", "propose_policy", "devices"]);
        assert!(t.iter().all(|r| !r.scopes.is_empty()));
    }

    #[test]
    fn admin_credential_key_never_collides_with_the_live_view_key() {
        let k = "example.com|me@example.com";
        assert_ne!(admin_credential_key(k), k);
        assert!(admin_credential_key(k).ends_with(k));
    }

    #[test]
    fn account_selection_rules() {
        let a = ("a.org|ann@a.org".to_string(), on(true, true, false, false));
        let b = ("b.org|bob@b.org".to_string(), on(true, false, false, false));
        let c = vec![a.clone(), b.clone()];
        // By login, tailnet or key; the capability is checked on the chosen account.
        assert_eq!(pick_account(&c, Some("ann@a.org"), Cap::ApproveRoutes).unwrap(), "a.org|ann@a.org");
        assert_eq!(pick_account(&c, Some("B.ORG"), Cap::Read).unwrap(), "b.org|bob@b.org");
        assert!(pick_account(&c, Some("bob@b.org"), Cap::ApproveRoutes).unwrap_err().contains("turned off"));
        assert!(pick_account(&c, Some("nobody"), Cap::Read).unwrap_err().contains("No account matches"));
        // Without a selector only a unique capable account is used.
        assert_eq!(pick_account(&c, None, Cap::ApproveRoutes).unwrap(), "a.org|ann@a.org");
        assert!(pick_account(&c, None, Cap::Read).unwrap_err().contains("Several accounts"));
        assert!(pick_account(&c, None, Cap::Devices).unwrap_err().contains("No account has admin access"));
        assert!(pick_account(&[], None, Cap::Read).is_err());
        let twin = vec![("x.org|same@x.org".to_string(), on(true, false, false, false)), ("y.org|same@x.org".to_string(), on(true, false, false, false))];
        assert!(pick_account(&twin, Some("same@x.org"), Cap::Read).unwrap_err().contains("several accounts"));
    }

    #[test]
    fn server_text_is_cleaned_and_keys_are_redacted() {
        let s = sanitize_server_text("bad rule\u{7} at line 3: tskey-api-SECRET123 leaked\nsecond line");
        assert!(!s.contains("SECRET") && !s.contains('\u{7}'));
        assert!(s.contains("[redacted]") && s.contains("second line"));
        let long = sanitize_server_text(&"x".repeat(5000));
        assert!(long.chars().count() <= MAX_SERVER_TEXT_CHARS + 1);
    }

    #[test]
    fn tags_and_ids_are_validated() {
        assert!(valid_tag("tag:server") && valid_tag("tag:a-1"));
        for bad in ["server", "tag:", "tag:1x", "tag:a b", "tag:a/b", "tag:x;rm"] {
            assert!(!valid_tag(bad), "{bad}");
        }
        assert_eq!(clean_tags(&["tag:b".into(), " tag:a ".into(), "tag:b".into()]).unwrap(), vec!["tag:a", "tag:b"]);
        assert!(clean_tags(&["nope".into()]).is_err());
        assert!(clean_tags(&vec!["tag:x".to_string(); 21]).is_err());
        assert!(valid_device_id("nABC123CNTRL") && valid_device_id("1234567890"));
        for bad in ["", "a/b", "../x", "a b", "a?b", "a#b"] {
            assert!(!valid_device_id(bad), "{bad}");
        }
    }

    const DEVICES: &str = r#"{"devices":[
      {"nodeId":"nAAA","id":"111","name":"router.tn.ts.net","hostname":"router","addresses":["100.64.0.1"],"os":"linux","user":"a@x.org",
       "authorized":true,"connectedToControl":true,"tags":["tag:r"],
       "advertisedRoutes":["10.0.0.0/24","192.168.1.0/24","0.0.0.0/0","::/0"],"enabledRoutes":["10.0.0.0/24"]},
      {"nodeId":"nBBB","id":"222","name":"laptop.tn.ts.net","hostname":"Laptop","addresses":["100.64.0.2"],"os":"macOS",
       "authorized":false,"advertisedRoutes":[],"enabledRoutes":[]},
      {"nodeId":"nCCC","id":"333","name":"laptop.other.ts.net","hostname":"laptop","addresses":["100.64.0.3"]}
    ]}"#;

    fn devices() -> Vec<ApiDevice> {
        parse_device_list(DEVICES.as_bytes()).unwrap()
    }

    #[test]
    fn device_view_separates_pending_from_approved_and_reports_exit_state() {
        let v = device_view(&devices()[0]);
        assert_eq!(v.node_id, "nAAA");
        assert_eq!(v.pending_routes, vec!["192.168.1.0/24", "0.0.0.0/0", "::/0"]);
        assert_eq!(v.enabled_routes, vec!["10.0.0.0/24"]);
        assert_eq!(v.exit_node, "pending");
        assert!(v.online && v.authorized);
        let w = device_view(&devices()[1]);
        assert_eq!(w.exit_node, "none");
        assert!(!w.authorized && !w.online);
        let mut d = devices()[0].clone();
        d.enabled_routes = d.advertised_routes.clone();
        assert_eq!(device_view(&d).exit_node, "approved");
        assert!(device_view(&d).pending_routes.is_empty());
        // Sorted by host name, case-insensitive.
        let all = device_views(&devices());
        assert_eq!(all[0].hostname, "Laptop");
        // Key material is not part of the view type (see `ApiDevice`, which does not model it).
        let json = serde_json::to_string(&all).unwrap();
        assert!(!json.to_lowercase().contains("nodekey") && !json.to_lowercase().contains("machinekey"));
    }

    #[test]
    fn devices_resolve_by_every_identifier_and_refuse_ambiguity() {
        let d = devices();
        assert_eq!(resolve_device(&d, "nAAA").unwrap().hostname, "router");
        assert_eq!(resolve_device(&d, "111").unwrap().hostname, "router");
        assert_eq!(resolve_device(&d, "ROUTER").unwrap().node_id, "nAAA");
        assert_eq!(resolve_device(&d, "router.tn.ts.net").unwrap().node_id, "nAAA");
        assert_eq!(resolve_device(&d, "router.tn.ts.net.").unwrap().node_id, "nAAA");
        assert_eq!(resolve_device(&d, "100.64.0.2").unwrap().node_id, "nBBB");
        let e = resolve_device(&d, "laptop").unwrap_err();
        assert!(e.contains("matches 2 devices"), "{e}");
        assert_eq!(resolve_device(&d, "laptop.tn.ts.net").unwrap().node_id, "nBBB");
        assert!(resolve_device(&d, "ghost").unwrap_err().contains("No device matches"));
        assert!(resolve_device(&d, "  ").is_err());
        assert!(resolve_device(&d, "a\nb").is_err());
    }

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn approval_only_covers_advertised_routes_and_never_removes_any() {
        let adv = s(&["10.0.0.0/24", "192.168.1.0/24", "0.0.0.0/0", "::/0"]);
        let en = s(&["10.0.0.0/24"]);
        let p = plan_route_approval(&adv, &en, &s(&["192.168.1.0/24"])).unwrap();
        assert_eq!(p.to_approve, vec!["192.168.1.0/24"]);
        assert_eq!(p.new_enabled, vec!["10.0.0.0/24", "192.168.1.0/24"]);
        // Already approved: nothing to do, nothing removed.
        let p = plan_route_approval(&adv, &en, &s(&["10.0.0.0/24"])).unwrap();
        assert!(p.to_approve.is_empty());
        assert_eq!(p.already_approved, vec!["10.0.0.0/24"]);
        assert_eq!(p.new_enabled, vec!["10.0.0.0/24"]);
        // Exit node routes are routes too, when advertised.
        let p = plan_route_approval(&adv, &en, &s(&["0.0.0.0/0", "::/0"])).unwrap();
        assert_eq!(p.new_enabled, vec!["10.0.0.0/24", "0.0.0.0/0", "::/0"]);
        // Duplicates collapse.
        let p = plan_route_approval(&adv, &[], &s(&["10.0.0.0/24", "10.0.0.0/24"])).unwrap();
        assert_eq!(p.to_approve.len(), 1);
    }

    #[test]
    fn approval_refuses_anything_not_advertised_and_sends_nothing() {
        let adv = s(&["10.0.0.0/24"]);
        let e = plan_route_approval(&adv, &[], &s(&["10.0.0.0/24", "172.16.0.0/12"])).unwrap_err();
        assert!(e.contains("172.16.0.0/12") && e.contains("not advertised"), "{e}");
        assert!(plan_route_approval(&adv, &[], &s(&["0.0.0.0/0"])).unwrap_err().contains("not advertised"));
        assert!(plan_route_approval(&adv, &[], &s(&["10.0.0.5/24"])).unwrap_err().contains("host bits"));
        assert!(plan_route_approval(&adv, &[], &s(&["nonsense"])).is_err());
        assert!(plan_route_approval(&adv, &[], &[]).is_err());
        assert!(plan_route_approval(&[], &[], &s(&["10.0.0.0/24"])).unwrap_err().contains("advertises: nothing"));
        let many: Vec<String> = (0..65).map(|i| format!("10.{i}.0.0/16")).collect();
        assert!(plan_route_approval(&many, &[], &many).unwrap_err().contains("At most"));
    }

    #[test]
    fn etags_compare_and_quote_like_the_official_client() {
        assert_eq!(if_match_value("abc"), "\"abc\"");
        assert_eq!(if_match_value("\"abc\""), "\"abc\"");
        assert_eq!(if_match_value(" ts-default "), "\"ts-default\"");
        assert!(same_etag("\"abc\"", "abc"));
        assert!(!same_etag("\"abc\"", "abd"));
    }

    #[test]
    fn policy_text_and_argument_checks() {
        assert!(check_policy_text("{}").is_ok());
        assert!(check_policy_text("  \n").is_err());
        assert!(check_policy_text(&"x".repeat(MAX_POLICY_BYTES + 1)).is_err());
        assert!(check_policy_text("a\0b").is_err());
        assert_eq!(policy_from_arg(&json!("{ // c\n}")).unwrap(), "{ // c\n}");
        assert!(policy_from_arg(&json!({"acls": []})).unwrap().contains("acls"));
        assert!(policy_from_arg(&json!(5)).is_err());
        assert_eq!(clean_note("  hi\u{7}\n"), "hi");
        assert_eq!(clean_note(&"n".repeat(1000)).chars().count(), MAX_NOTE_CHARS);
    }

    #[test]
    fn validation_answers_are_read_like_the_official_client_does() {
        assert!(parse_validation(200, b"").ok);
        assert!(parse_validation(200, b"{}").ok);
        let v = parse_validation(200, br#"{"message":"test(s) failed","data":[{"user":"a@x.org","errors":["a@x.org: want accept, got deny"]}]}"#);
        assert!(!v.ok);
        assert_eq!(v.problems.len(), 2);
        assert!(v.problems[0].contains("test(s) failed") && v.problems[1].contains("want accept"));
        let v = parse_validation(400, br#"{"message":"line 3: unknown field tskey-api-XYZ"}"#);
        assert!(!v.ok && !v.problems[0].contains("XYZ"));
        assert!(!parse_validation(500, b"").ok);
        assert!(!parse_validation(200, b"<html>nope</html>").ok);
    }

    #[test]
    fn diff_shows_changes_with_context_and_collapses_the_rest() {
        let old = (1..=20).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n");
        let new = old.replace("line 10", "line TEN").replace("line 11\n", "");
        let d = diff_policy(&old, &new);
        assert_eq!((d.added, d.removed), (1, 2));
        assert!(d.lines.iter().any(|l| l.op == DiffOp::Del && l.text == "line 10"));
        assert!(d.lines.iter().any(|l| l.op == DiffOp::Add && l.text == "line TEN"));
        assert!(d.lines.iter().any(|l| l.op == DiffOp::Gap), "far-away lines are collapsed");
        assert!(!d.lines.iter().any(|l| l.text == "line 1"));
        // Identical texts: no changes at all.
        let same = diff_policy("a\nb", "a\nb");
        assert_eq!((same.added, same.removed), (0, 0));
        assert!(same.lines.iter().all(|l| l.op == DiffOp::Gap));
        // Pure additions and deletions.
        let d = diff_policy("a", "a\nb\nc");
        assert_eq!((d.added, d.removed), (2, 0));
        let d = diff_policy("a\nb", "");
        assert_eq!((d.added, d.removed), (0, 2));
    }

    #[test]
    fn huge_diffs_fall_back_to_a_replaced_block() {
        let a: String = (0..2500).map(|i| format!("a{i}\n")).collect();
        let b: String = (0..2500).map(|i| format!("b{i}\n")).collect();
        let d = diff_policy(&a, &b);
        assert_eq!((d.added, d.removed), (2500, 2500));
    }

    #[test]
    fn backup_names_are_safe_sortable_and_pruned_per_account() {
        let at = chrono::DateTime::parse_from_rfc3339("2026-12-08T10:11:12.345Z").unwrap().with_timezone(&chrono::Utc);
        let n = backup_file_name("Acme.org|Bob@Acme.org", at);
        assert!(n.starts_with("acme.org_bob@acme.org-") && n.ends_with("-20261208T101112345Z.hujson"), "{n}");
        assert_eq!(split_backup_name(&n).unwrap().1, "20261208T101112345Z");
        assert!(!n.contains('/') && !n.contains('\\') && !n.contains('|'));
        assert_eq!(account_slug("../../etc|x"), ".._.._etc_x");
        let mut names: Vec<String> = (1..=5).map(|i| format!("acme.org_bob@acme.org-2026120{i}T000000000Z.hujson")).collect();
        names.push("other-20261201T000000000Z.hujson".into());
        names.push("acme.org_bob@acme.org-notes.txt".into());
        // Files named before the account tag existed are pruned along with the new one.
        names.push(n.clone());
        let prune = backups_to_prune("acme.org|bob@acme.org", &names, 3, &n);
        assert_eq!(prune, names[..3].to_vec());
        assert!(backups_to_prune("acme.org|bob@acme.org", &names, 10, &n).is_empty());
    }

    #[test]
    fn pruning_backups_spares_similar_accounts_and_the_new_file() {
        let at = |day: u32| chrono::DateTime::parse_from_rfc3339(&format!("2026-12-{day:02}T00:00:00Z")).unwrap().with_timezone(&chrono::Utc);
        // One name is the start of the other; the last two share a slug.
        for (mine, other) in [("a|ann@acme.co", "a|ann@acme.co-op.com"), ("a|ann+x@acme.co", "a|ann_x@acme.co")] {
            let mut names: Vec<String> = (1..=5).map(|d| backup_file_name(other, at(d))).collect();
            let written = backup_file_name(mine, at(9));
            names.push(written.clone());
            assert!(backups_to_prune(mine, &names, 3, &written).is_empty(), "{mine} / {other}");
        }
        // The clock was set back: the new file has the oldest time and still stays.
        let mut names: Vec<String> = (2..=5).map(|d| backup_file_name("a|b", at(d))).collect();
        let written = backup_file_name("a|b", at(1));
        names.push(written.clone());
        assert_eq!(backups_to_prune("a|b", &names, 3, &written), names[..2].to_vec());
        for bad in ["x-20261201T00000000Z.hujson", "x-20261201 000000000Z.hujson", "x-smith.hujson", "x.hujson"] {
            assert!(split_backup_name(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn auth_key_requests_are_bounded_and_default_to_one_day_single_use() {
        let d = AuthKeyRequest::default();
        let b = d.body().unwrap();
        assert_eq!(b["expirySeconds"], 86_400);
        assert_eq!(b["capabilities"]["devices"]["create"]["reusable"], false);
        assert_eq!(b["capabilities"]["devices"]["create"]["ephemeral"], false);
        assert_eq!(b["capabilities"]["devices"]["create"]["preauthorized"], false);
        assert_eq!(b["capabilities"]["devices"]["create"]["tags"], json!([]));
        assert!(b.get("description").is_none());
        let r = AuthKeyRequest { expiry_days: 90, reusable: true, ephemeral: true, preauthorized: true, tags: vec!["tag:ci".into()], description: " build box ".into() };
        let b = r.body().unwrap();
        assert_eq!(b["expirySeconds"], 90 * 86_400);
        assert_eq!(b["capabilities"]["devices"]["create"]["tags"], json!(["tag:ci"]));
        assert_eq!(b["description"], "build box");
        assert!(AuthKeyRequest { expiry_days: 0, ..Default::default() }.body().is_err());
        assert!(AuthKeyRequest { expiry_days: 91, ..Default::default() }.body().is_err());
        assert!(AuthKeyRequest { tags: vec!["bad".into()], ..Default::default() }.body().is_err());
        let b = AuthKeyRequest { description: "x".repeat(200), ..Default::default() }.body().unwrap();
        assert_eq!(b["description"].as_str().unwrap().chars().count(), MAX_DESCRIPTION_CHARS);
    }

    #[test]
    fn auth_key_request_deserialises_with_safe_defaults() {
        let r: AuthKeyRequest = serde_json::from_str("{}").unwrap();
        assert_eq!((r.expiry_days, r.reusable, r.ephemeral, r.preauthorized), (1, false, false, false));
        let r: AuthKeyRequest = serde_json::from_str(r#"{"expiry_days":7,"reusable":true}"#).unwrap();
        assert_eq!((r.expiry_days, r.reusable), (7, true));
    }
}
