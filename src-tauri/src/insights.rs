// ./src-tauri/src/insights.rs
/*
 * Derived, UI-ready facts computed from a raw `tailscale status`: per-peer connection path and
 * key-expiry state, tailnet-wide counts, and human-readable warnings. Keeping this in Rust means the
 * web layer only renders; it never re-derives business rules. Pure functions, fully unit-tested.
 */

use crate::tailscale::{TailscalePeer, TailscaleStatus};
use serde::Serialize;
use std::collections::HashMap;

const DAY_MS: i64 = 86_400_000;
/// Keys expiring within this many days produce a warning.
pub const KEY_WARN_DAYS: i64 = 14;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PathKind {
    Direct,
    Relay,
    Idle,
    Offline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum KeyState {
    Ok,
    /// Expires in 8..=KEY_WARN_DAYS days.
    Notice,
    /// Expires in 1..=7 days.
    Soon,
    Today,
    Expired,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Info,
    Warn,
    Danger,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WarningKind {
    Health,
    KeyExpiry,
    NeedsLogin,
    MachineAuth,
}

#[derive(Debug, Clone, Serialize)]
pub struct Warning {
    pub kind: WarningKind,
    pub severity: Severity,
    /// What the warning is about (device name for key expiry, empty otherwise).
    pub subject: String,
    pub message: String,
    pub self_node: bool,
    pub days: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PeerInsight {
    pub path: PathKind,
    pub key_days: Option<i64>,
    pub key_state: KeyState,
    /// Advertises subnet routes that the tailnet routes through it (non-empty `PrimaryRoutes`).
    pub subnet_router: bool,
    /// Carries ACL tags (owned by tags rather than by a user).
    pub tagged: bool,
    /// `ssh <host>` for a peer that runs Tailscale SSH; the UI only copies it.
    pub ssh_command: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Insights {
    pub total: usize,
    pub online: usize,
    pub offline: usize,
    pub direct: usize,
    pub relayed: usize,
    pub exit_nodes_available: usize,
    /// ID of the peer currently used as exit node.
    pub exit_node_in_use: Option<String>,
    pub self_key_days: Option<i64>,
    pub warnings: Vec<Warning>,
    /// Keyed by the peer's `ID` as it appears in the status.
    pub peers: HashMap<String, PeerInsight>,
}

/// A status bundle as sent to the web layer and kept by the monitor.
#[derive(Debug, Clone, Serialize)]
pub struct StatusBundle {
    pub status: TailscaleStatus,
    pub insights: Insights,
    /// Unix milliseconds when the status was read.
    pub updated_at: i64,
    /// Traffic right now. Needs the reading before this one, so the monitor fills it in; zero elsewhere.
    pub live: crate::live::Throughput,
}

/// How traffic currently reaches a peer.
pub fn peer_path(p: &TailscalePeer) -> PathKind {
    if p.online != Some(true) {
        return PathKind::Offline;
    }
    if p.cur_addr.as_deref().is_some_and(|a| !a.is_empty()) {
        return PathKind::Direct;
    }
    let has_relay = p.relay.as_deref().is_some_and(|r| !r.is_empty()) || p.peer_relay.as_deref().is_some_and(|r| !r.is_empty());
    if p.active == Some(true) && has_relay {
        return PathKind::Relay;
    }
    PathKind::Idle
}

/// A peer that routes a subnet for the tailnet.
pub fn is_subnet_router(p: &TailscalePeer) -> bool {
    p.primary_routes.as_ref().is_some_and(|r| !r.is_empty())
}

/// A peer owned by ACL tags.
pub fn is_tagged(p: &TailscalePeer) -> bool {
    p.tags.as_ref().is_some_and(|t| !t.is_empty())
}

/// Hosts that are safe to paste into a shell: a MagicDNS name or an IP, never anything with spaces, quotes or
/// metacharacters, and never something that looks like an option.
fn is_shell_safe_host(h: &str) -> bool {
    !h.is_empty() && h.len() <= 253 && !h.starts_with('-') && h.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':'))
}

/// `ssh <host>` for a peer that advertises Tailscale SSH host keys, else None. The full MagicDNS name works
/// from any search domain; the first Tailscale IP is the fallback. No user name is added: Tailscale SSH maps the
/// local user, and the access rules decide the rest.
pub fn ssh_command(p: &TailscalePeer) -> Option<String> {
    if p.ssh_host_keys.as_ref().is_none_or(|k| k.iter().all(|x| x.trim().is_empty())) {
        return None;
    }
    let dns = p.dns_name.trim_end_matches('.');
    let host = if is_shell_safe_host(dns) { Some(dns) } else { p.tailscale_ips.as_ref().and_then(|ips| ips.iter().map(String::as_str).find(|ip| is_shell_safe_host(ip))) }?;
    Some(format!("ssh {host}"))
}

/// Whole days until the key expires (negative when past). None when unset ("0001-01-01") or unparsable.
pub fn key_days(expiry: Option<&str>, now_ms: i64) -> Option<i64> {
    let raw = expiry?;
    if raw.starts_with("0001-") {
        return None;
    }
    let at = chrono::DateTime::parse_from_rfc3339(raw).ok()?;
    Some((at.timestamp_millis() - now_ms).div_euclid(DAY_MS))
}

pub fn key_state(days: Option<i64>, expired_flag: bool) -> KeyState {
    if expired_flag {
        return KeyState::Expired;
    }
    match days {
        None => KeyState::Unknown,
        Some(d) if d < 0 => KeyState::Expired,
        Some(0) => KeyState::Today,
        Some(d) if d <= 7 => KeyState::Soon,
        Some(d) if d <= KEY_WARN_DAYS => KeyState::Notice,
        Some(_) => KeyState::Ok,
    }
}

fn key_message(days: i64) -> String {
    match days {
        d if d < 0 => "key has expired. Re-authenticate it to reconnect.".to_string(),
        0 => "key expires today. Re-authenticate it to stay connected.".to_string(),
        1 => "key expires in 1 day. Re-authenticate it to stay connected.".to_string(),
        d => format!("key expires in {} days. Re-authenticate it to stay connected.", d),
    }
}

pub fn compute(status: &TailscaleStatus, now_ms: i64) -> Insights {
    let mut peers: HashMap<String, PeerInsight> = HashMap::new();
    let mut warnings: Vec<Warning> = Vec::new();
    let (mut online, mut direct, mut relayed, mut exit_nodes) = (0, 0, 0, 0);
    let mut exit_in_use: Option<String> = None;
    let list: Vec<&TailscalePeer> = status.peer.as_ref().map(|m| m.values().collect()).unwrap_or_default();

    for p in &list {
        let path = peer_path(p);
        let days = key_days(p.key_expiry.as_deref(), now_ms);
        let state = key_state(days, p.expired == Some(true));
        if p.online == Some(true) {
            online += 1;
        }
        match path {
            PathKind::Direct => direct += 1,
            PathKind::Relay => relayed += 1,
            _ => {}
        }
        if p.exit_node_option == Some(true) {
            exit_nodes += 1;
        }
        if p.exit_node == Some(true) {
            exit_in_use = Some(p.id.clone());
        }
        // Peers already flagged expired are reported by Tailscale itself; only warn about upcoming expiry.
        if p.expired != Some(true)
            && let Some(d) = days
            && d <= KEY_WARN_DAYS
        {
            warnings.push(Warning {
                kind: WarningKind::KeyExpiry,
                severity: if d <= 1 { Severity::Danger } else { Severity::Warn },
                subject: p.host_name.clone(),
                message: key_message(d),
                self_node: false,
                days: Some(d),
            });
        }
        peers.insert(
            p.id.clone(),
            PeerInsight { path, key_days: days, key_state: state, subnet_router: is_subnet_router(p), tagged: is_tagged(p), ssh_command: ssh_command(p) },
        );
    }

    let self_days = status.self_node.as_ref().and_then(|s| key_days(s.key_expiry.as_deref(), now_ms));
    if let (Some(me), Some(d)) = (status.self_node.as_ref(), self_days)
        && d <= KEY_WARN_DAYS
    {
        warnings.push(Warning {
            kind: WarningKind::KeyExpiry,
            severity: if d <= 1 { Severity::Danger } else { Severity::Warn },
            subject: me.host_name.clone(),
            message: key_message(d),
            self_node: true,
            days: Some(d),
        });
    }

    match status.backend_state.as_str() {
        "NeedsLogin" => warnings.push(Warning {
            kind: WarningKind::NeedsLogin,
            severity: Severity::Warn,
            subject: String::new(),
            message: "This device is signed out. Sign in to connect it to your tailnet.".to_string(),
            self_node: true,
            days: None,
        }),
        "NeedsMachineAuth" => warnings.push(Warning {
            kind: WarningKind::MachineAuth,
            severity: Severity::Warn,
            subject: String::new(),
            message: "This device is waiting for an administrator to approve it.".to_string(),
            self_node: true,
            days: None,
        }),
        _ => {}
    }
    for h in status.health.as_deref().unwrap_or_default() {
        warnings.push(Warning {
            kind: WarningKind::Health,
            severity: Severity::Warn,
            subject: String::new(),
            message: h.clone(),
            self_node: true,
            days: None,
        });
    }
    // Most urgent first; stable within a severity.
    warnings.sort_by_key(|w| match w.severity {
        Severity::Danger => 0,
        Severity::Warn => 1,
        Severity::Info => 2,
    });

    Insights {
        total: list.len(),
        online,
        offline: list.len() - online,
        direct,
        relayed,
        exit_nodes_available: exit_nodes,
        exit_node_in_use: exit_in_use,
        self_key_days: self_days,
        warnings,
        peers,
    }
}

pub fn bundle(status: TailscaleStatus, now_ms: i64) -> StatusBundle {
    let insights = compute(&status, now_ms);
    StatusBundle { status, insights, updated_at: now_ms, live: Default::default() }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub const NOW: i64 = 1_800_000_000_000;

    fn iso_in_days(d: f64) -> String {
        let ms = NOW + (d * DAY_MS as f64) as i64;
        chrono::DateTime::from_timestamp_millis(ms).unwrap().to_rfc3339()
    }

    /// Shared fixture: also used by the notification-diff tests.
    pub fn status(backend: &str, exit_id: Option<&str>, b_online: bool) -> TailscaleStatus {
        let exit = |id: &str| if exit_id == Some(id) { r#""ExitNode": true,"# } else { "" };
        let raw = format!(
            r#"{{
              "BackendState": "{backend}",
              "Health": ["Tailscale can't reach the configured DNS servers"],
              "Self": {{ "ID": "s", "PublicKey": "k", "HostName": "me", "DNSName": "me.x.ts.net.", "OS": "linux", "KeyExpiry": "{self_exp}" }},
              "Peer": {{
                "a": {{ "ID": "a", "PublicKey": "ka", "HostName": "direct-box", "DNSName": "a.x.", "OS": "linux", "Online": true, "CurAddr": "192.0.2.1:41641", "Relay": "nyc", "ExitNodeOption": true, {ea} "KeyExpiry": "{far}" }},
                "b": {{ "ID": "b", "PublicKey": "kb", "HostName": "relay-box", "DNSName": "b.x.", "OS": "macOS", "Online": {b_online}, "Active": true, "Relay": "fra", "ExitNodeOption": true, {eb} "KeyExpiry": "{soon}" }},
                "c": {{ "ID": "c", "PublicKey": "kc", "HostName": "idle-box", "DNSName": "c.x.", "OS": "iOS", "Online": true, "Relay": "nyc", "KeyExpiry": "{far}" }},
                "d": {{ "ID": "d", "PublicKey": "kd", "HostName": "gone-box", "DNSName": "d.x.", "OS": "windows", "Online": false, "Expired": true, "KeyExpiry": "{past}" }}
              }}
            }}"#,
            self_exp = iso_in_days(3.4),
            far = iso_in_days(200.0),
            soon = iso_in_days(0.2),
            past = iso_in_days(-9.0),
            ea = exit("a"),
            eb = exit("b"),
        );
        serde_json::from_str(&raw).expect("fixture parses")
    }

    #[test]
    fn classifies_paths() {
        let i = compute(&status("Running", None, true), NOW);
        assert_eq!(i.peers["a"].path, PathKind::Direct);
        assert_eq!(i.peers["b"].path, PathKind::Relay);
        assert_eq!(i.peers["c"].path, PathKind::Idle);
        assert_eq!(i.peers["d"].path, PathKind::Offline);
        assert_eq!((i.total, i.online, i.offline, i.direct, i.relayed), (4, 3, 1, 1, 1));
        assert_eq!(i.exit_nodes_available, 2);
    }

    fn peer_json(extra: &str) -> TailscalePeer {
        serde_json::from_str(&format!(r#"{{"ID":"p","PublicKey":"k","HostName":"box","DNSName":"box.x.ts.net.","OS":"linux","TailscaleIPs":["100.64.0.9","fd7a::9"]{extra}}}"#)).unwrap()
    }

    #[test]
    fn subnet_router_and_tagged_facts() {
        assert!(!is_subnet_router(&peer_json("")));
        assert!(!is_subnet_router(&peer_json(r#","PrimaryRoutes":[]"#)));
        assert!(is_subnet_router(&peer_json(r#","PrimaryRoutes":["192.168.1.0/24"]"#)));
        assert!(!is_tagged(&peer_json("")));
        assert!(is_tagged(&peer_json(r#","Tags":["tag:server"]"#)));
        let i = compute(&status("Running", None, true), NOW);
        assert!(i.peers.values().all(|p| !p.subnet_router && !p.tagged && p.ssh_command.is_none()));
    }

    #[test]
    fn ssh_command_needs_host_keys_and_a_safe_host() {
        assert_eq!(ssh_command(&peer_json("")), None, "no host keys: the peer does not run Tailscale SSH");
        assert_eq!(ssh_command(&peer_json(r#","sshHostKeys":[]"#)), None);
        assert_eq!(ssh_command(&peer_json(r#","sshHostKeys":["ssh-ed25519 AAAA"]"#)).as_deref(), Some("ssh box.x.ts.net"));
        assert_eq!(ssh_command(&peer_json(r#","SSH_HostKeys":["ssh-ed25519 AAAA"]"#)).as_deref(), Some("ssh box.x.ts.net"), "alternative key spelling");
        let mut odd = peer_json(r#","sshHostKeys":["ssh-ed25519 AAAA"]"#);
        odd.dns_name = "bad name; rm -rf.".into();
        assert_eq!(ssh_command(&odd).as_deref(), Some("ssh 100.64.0.9"), "falls back to the IP when the name is not shell-safe");
        odd.tailscale_ips = Some(vec!["$(x)".into()]);
        assert_eq!(ssh_command(&odd), None, "never emits a command it cannot make safe");
        odd.dns_name = "-oProxyCommand=x".into();
        assert_eq!(ssh_command(&odd), None, "an option-looking host is refused");
    }

    #[test]
    fn host_keys_are_not_sent_to_the_web_layer() {
        let p = peer_json(r#","sshHostKeys":["ssh-ed25519 AAAA"]"#);
        assert!(p.ssh_host_keys.is_some());
        let v = serde_json::to_value(&p).unwrap();
        assert!(v.get("sshHostKeys").is_none() && v.get("SSH_HostKeys").is_none());
    }

    #[test]
    fn key_days_floor_and_unset() {
        assert_eq!(key_days(Some(&iso_in_days(3.4)), NOW), Some(3));
        assert_eq!(key_days(Some(&iso_in_days(0.2)), NOW), Some(0));
        assert_eq!(key_days(Some(&iso_in_days(-0.2)), NOW), Some(-1));
        assert_eq!(key_days(Some("0001-01-01T00:00:00Z"), NOW), None);
        assert_eq!(key_days(Some("garbage"), NOW), None);
        assert_eq!(key_days(None, NOW), None);
    }

    #[test]
    fn key_states() {
        assert_eq!(key_state(Some(200), false), KeyState::Ok);
        assert_eq!(key_state(Some(10), false), KeyState::Notice);
        assert_eq!(key_state(Some(7), false), KeyState::Soon);
        assert_eq!(key_state(Some(0), false), KeyState::Today);
        assert_eq!(key_state(Some(-1), false), KeyState::Expired);
        assert_eq!(key_state(Some(100), true), KeyState::Expired);
        assert_eq!(key_state(None, false), KeyState::Unknown);
    }

    #[test]
    fn warnings_cover_health_and_upcoming_keys_but_not_already_expired_peers() {
        let i = compute(&status("Running", None, true), NOW);
        let kinds: Vec<_> = i.warnings.iter().map(|w| (w.kind, w.subject.as_str())).collect();
        assert!(kinds.contains(&(WarningKind::Health, "")));
        assert!(kinds.contains(&(WarningKind::KeyExpiry, "me")), "own key in 3 days");
        assert!(kinds.contains(&(WarningKind::KeyExpiry, "relay-box")), "peer key today");
        assert!(!kinds.contains(&(WarningKind::KeyExpiry, "gone-box")), "expired peers are Tailscale's to report");
        assert_eq!(i.warnings[0].severity, Severity::Danger, "most urgent first");
        assert_eq!(i.self_key_days, Some(3));
    }

    #[test]
    fn exit_node_and_login_states() {
        assert_eq!(compute(&status("Running", Some("b"), true), NOW).exit_node_in_use.as_deref(), Some("b"));
        let signed_out = compute(&status("NeedsLogin", None, true), NOW);
        assert!(signed_out.warnings.iter().any(|w| w.kind == WarningKind::NeedsLogin));
    }
}
