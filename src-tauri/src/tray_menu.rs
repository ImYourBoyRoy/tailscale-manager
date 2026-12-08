// ./src-tauri/src/tray_menu.rs
/*
 * What the tray menu offers, decided as plain data: which exit nodes are listed and in what order,
 * which entry is ticked, how things are labelled and when the "suggested node" is worth asking for.
 * Pure and unit-tested. tray.rs only turns these values into native menu items and runs the actions.
 */

use crate::insights::{PathKind, StatusBundle};
use crate::tailscale::TailscalePeer;
use std::time::Duration;

/// The exit-node submenu lists at most this many nodes; the rest are reachable from the window.
pub const MAX_EXIT_NODES: usize = 10;
/// Longest device name shown in a menu entry.
const MAX_LABEL_CHARS: usize = 40;
/// Ask Tailscale for its suggested exit node at most this often.
pub const SUGGEST_INTERVAL: Duration = Duration::from_secs(300);

/// One selectable exit node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExitItem {
    /// What `tailscale set --exit-node=` receives: the first Tailscale IP, else the host name.
    pub target: String,
    pub label: String,
    pub checked: bool,
    /// Offline nodes are listed (so the list matches the Exit nodes page) but cannot be chosen.
    pub enabled: bool,
}

/// The whole "Exit node" submenu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExitMenu {
    pub title: String,
    /// "None" is ticked when no exit node is in use.
    pub none_checked: bool,
    pub items: Vec<ExitItem>,
    /// Nodes left out by the cap (shown as one disabled "…and N more" line).
    pub hidden: usize,
}

fn clip(name: &str) -> String {
    if name.chars().count() <= MAX_LABEL_CHARS {
        return name.to_string();
    }
    let mut s: String = name.chars().take(MAX_LABEL_CHARS - 1).collect();
    s.push('…');
    s
}

fn is_online(b: &StatusBundle, p: &TailscalePeer) -> bool {
    b.insights.peers.get(&p.id).map(|i| i.path != PathKind::Offline).unwrap_or(p.online == Some(true))
}

fn is_suggested(p: &TailscalePeer, suggested: Option<&str>) -> bool {
    let Some(s) = suggested.map(|s| s.trim().trim_end_matches('.')).filter(|s| !s.is_empty()) else { return false };
    p.dns_name.trim_end_matches('.').eq_ignore_ascii_case(s) || p.host_name.eq_ignore_ascii_case(s)
}

fn target_of(p: &TailscalePeer) -> String {
    p.tailscale_ips.as_ref().and_then(|ips| ips.first().cloned()).unwrap_or_else(|| p.host_name.clone())
}

/// The exit-node submenu for the current status, or None when the tailnet offers no exit node.
///
/// Order: Tailscale's suggested node first, then online nodes, then offline ones, each group by name. The node
/// in use is always kept when the cap applies. `suggested` is the name from `tailscale exit-node suggest`.
pub fn exit_menu(b: &StatusBundle, suggested: Option<&str>) -> Option<ExitMenu> {
    let peers = b.status.peer.as_ref()?;
    let mut nodes: Vec<&TailscalePeer> = peers.values().filter(|p| p.exit_node_option == Some(true) || p.exit_node == Some(true)).collect();
    if nodes.is_empty() {
        return None;
    }
    nodes.sort_by_cached_key(|p| (!is_suggested(p, suggested), !is_online(b, p), p.host_name.to_lowercase(), p.id.clone()));

    let total = nodes.len();
    if total > MAX_EXIT_NODES
        && let Some(pos) = nodes.iter().position(|p| p.exit_node == Some(true))
        && pos >= MAX_EXIT_NODES
    {
        let active = nodes.remove(pos);
        nodes.insert(MAX_EXIT_NODES - 1, active);
    }
    nodes.truncate(MAX_EXIT_NODES);

    let active_name = nodes.iter().find(|p| p.exit_node == Some(true)).map(|p| clip(&p.host_name));
    let items = nodes
        .iter()
        .map(|p| {
            let online = is_online(b, p);
            let mut label = clip(&p.host_name);
            if is_suggested(p, suggested) {
                label.push_str(" (suggested)");
            }
            if !online {
                label.push_str(" (offline)");
            }
            let checked = p.exit_node == Some(true);
            ExitItem { target: target_of(p), label, checked, enabled: online || checked }
        })
        .collect();
    Some(ExitMenu {
        title: match &active_name {
            Some(n) => format!("Exit node: {n}"),
            None => "Exit node".to_string(),
        },
        none_checked: active_name.is_none(),
        items,
        hidden: total - nodes.len(),
    })
}

/// "…and 3 more in the app".
pub fn hidden_label(hidden: usize) -> String {
    format!("…and {hidden} more in the app")
}

/// This device's own Tailscale IP, preferring IPv4 (what people paste into other tools).
pub fn own_ip(b: &StatusBundle) -> Option<String> {
    let all: Vec<&String> = b.status.tailscale_ips.iter().flatten().chain(b.status.self_node.iter().flat_map(|s| s.tailscale_ips.iter().flatten())).collect();
    all.iter().find(|ip| !ip.contains(':')).or(all.first()).map(|s| (*s).clone())
}

pub fn copy_ip_label(ip: &str) -> String {
    format!("Copy this device's IP ({ip})")
}

/// Whether to ask for a fresh suggestion now: only worth it while connected with exit nodes on offer,
/// and not more often than `SUGGEST_INTERVAL`.
pub fn suggestion_due(running: bool, exit_nodes_available: usize, since_last: Option<Duration>) -> bool {
    running && exit_nodes_available > 0 && since_last.is_none_or(|d| d >= SUGGEST_INTERVAL)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::insights::bundle;

    const NOW: i64 = 1_800_000_000_000;

    fn bundle_of(peers: &[(&str, &str, bool, bool, bool)]) -> StatusBundle {
        // (id, host, online, exit option, in use)
        let body: Vec<String> = peers
            .iter()
            .map(|(id, host, online, opt, used)| {
                format!(
                    r#""{id}": {{"ID":"{id}","PublicKey":"k{id}","HostName":"{host}","DNSName":"{host}.x.ts.net.","OS":"linux","Online":{online},"Active":{online},"Relay":"nyc","ExitNodeOption":{opt},"ExitNode":{used},"TailscaleIPs":["100.64.0.{n}","fd7a::{n}"]}}"#,
                    n = id.len() + host.len()
                )
            })
            .collect();
        let raw = format!(
            r#"{{"BackendState":"Running","TailscaleIPs":["fd7a::1","100.64.0.1"],"Self":{{"ID":"s","PublicKey":"k","HostName":"me","DNSName":"me.x.ts.net.","OS":"linux"}},"Peer":{{{}}}}}"#,
            body.join(",")
        );
        bundle(serde_json::from_str(&raw).unwrap(), NOW)
    }

    #[test]
    fn no_exit_nodes_no_menu() {
        assert_eq!(exit_menu(&bundle_of(&[("a", "plain", true, false, false)]), None), None);
        assert_eq!(exit_menu(&bundle_of(&[]), None), None);
    }

    #[test]
    fn suggested_first_then_online_then_offline_by_name() {
        let b = bundle_of(&[
            ("a", "zulu", true, true, false),
            ("b", "alpha", true, true, false),
            ("c", "mike", true, true, false),
            ("d", "bravo", false, true, false),
        ]);
        let m = exit_menu(&b, Some("mike.x.ts.net")).unwrap();
        let labels: Vec<&str> = m.items.iter().map(|i| i.label.as_str()).collect();
        assert_eq!(labels, ["mike (suggested)", "alpha", "zulu", "bravo (offline)"]);
        assert!(m.none_checked && m.title == "Exit node" && m.hidden == 0);
        assert!(!m.items[3].enabled, "an offline node cannot be chosen");
    }

    #[test]
    fn suggestion_matches_dns_name_or_host_name_case_insensitively() {
        let b = bundle_of(&[("a", "Alpha", true, true, false), ("b", "zed", true, true, false)]);
        assert_eq!(exit_menu(&b, Some("zed.x.ts.net.")).unwrap().items[0].label, "zed (suggested)");
        assert_eq!(exit_menu(&b, Some("ZED")).unwrap().items[0].label, "zed (suggested)");
        assert_eq!(exit_menu(&b, Some("nobody")).unwrap().items[0].label, "Alpha");
        assert_eq!(exit_menu(&b, Some("")).unwrap().items[0].label, "Alpha");
    }

    #[test]
    fn the_node_in_use_is_ticked_and_named_in_the_title() {
        let b = bundle_of(&[("a", "alpha", true, true, false), ("b", "bravo", true, true, true)]);
        let m = exit_menu(&b, None).unwrap();
        assert_eq!(m.title, "Exit node: bravo");
        assert!(!m.none_checked);
        assert_eq!(m.items.iter().filter(|i| i.checked).map(|i| i.label.as_str()).collect::<Vec<_>>(), ["bravo"]);
    }

    #[test]
    fn an_offline_node_in_use_stays_selectable_so_it_can_be_seen_and_replaced() {
        let b = bundle_of(&[("a", "alpha", false, true, true)]);
        let i = &exit_menu(&b, None).unwrap().items[0];
        assert!(i.checked && i.enabled && i.label == "alpha (offline)");
    }

    #[test]
    fn capped_at_ten_but_the_active_node_is_kept() {
        let peers: Vec<(String, String, bool, bool, bool)> = (0..15).map(|n| (format!("id{n:02}"), format!("node{n:02}"), true, true, n == 14)).collect();
        let refs: Vec<(&str, &str, bool, bool, bool)> = peers.iter().map(|(a, b, c, d, e)| (a.as_str(), b.as_str(), *c, *d, *e)).collect();
        let m = exit_menu(&bundle_of(&refs), None).unwrap();
        assert_eq!(m.items.len(), MAX_EXIT_NODES);
        assert_eq!(m.hidden, 5);
        assert!(m.items.iter().any(|i| i.checked && i.label == "node14"), "the node in use survives the cap");
        assert_eq!(m.items.last().unwrap().label, "node14");
        assert_eq!(hidden_label(m.hidden), "…and 5 more in the app");
    }

    #[test]
    fn target_is_the_first_ip_and_long_names_are_clipped() {
        let long = "x".repeat(60);
        let b = bundle_of(&[("a", &long, true, true, false)]);
        let i = &exit_menu(&b, None).unwrap().items[0];
        assert!(i.target.starts_with("100.64.0."));
        assert_eq!(i.label.chars().count(), MAX_LABEL_CHARS);
        assert!(i.label.ends_with('…'));
    }

    #[test]
    fn own_ip_prefers_ipv4() {
        let b = bundle_of(&[]);
        assert_eq!(own_ip(&b).as_deref(), Some("100.64.0.1"));
        assert_eq!(copy_ip_label("100.64.0.1"), "Copy this device's IP (100.64.0.1)");
        let mut none = bundle_of(&[]);
        none.status.tailscale_ips = None;
        assert_eq!(own_ip(&none), None);
    }

    #[test]
    fn suggestions_are_only_requested_when_useful_and_not_too_often() {
        assert!(suggestion_due(true, 2, None));
        assert!(!suggestion_due(false, 2, None), "disconnected");
        assert!(!suggestion_due(true, 0, None), "no exit nodes to suggest");
        assert!(!suggestion_due(true, 2, Some(Duration::from_secs(60))));
        assert!(suggestion_due(true, 2, Some(SUGGEST_INTERVAL)));
    }
}
