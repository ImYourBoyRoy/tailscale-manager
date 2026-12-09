// ./src-tauri/src/events.rs
/*
 * Decides which desktop notifications a status change deserves. Pure: given the previous and the
 * next status bundle, the user's notification preferences and a set of already-sent keys, it returns
 * the notices to show. Delivery (the notification plugin) lives in monitor.rs.
 */

use crate::insights::{PathKind, StatusBundle, WarningKind};
use crate::settings::NotificationPrefs;
use std::collections::HashSet;

/// Never flood the desktop: at most this many notices per status change.
const MAX_NOTICES: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub title: String,
    pub body: String,
}

/// Key-expiry alerts fire once per threshold: expired, today, 1 day, 3 days, 7 days.
fn key_bucket(days: i64) -> Option<i64> {
    match days {
        d if d < 0 => Some(-1),
        0 => Some(0),
        1 => Some(1),
        2..=3 => Some(3),
        4..=7 => Some(7),
        _ => None,
    }
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

pub fn diff(prev: Option<&StatusBundle>, next: &StatusBundle, prefs: &NotificationPrefs, seen: &mut HashSet<String>) -> Vec<Notice> {
    let mut out: Vec<Notice> = Vec::new();

    if prefs.key_expiry {
        for w in next.insights.warnings.iter().filter(|w| w.kind == WarningKind::KeyExpiry) {
            let Some(bucket) = w.days.and_then(key_bucket) else { continue };
            if !seen.insert(format!("key:{}:{}", w.subject, bucket)) {
                continue;
            }
            let who = if w.self_node { "This device's".to_string() } else { format!("{}'s", w.subject) };
            out.push(Notice {
                title: if bucket < 0 { format!("{} key has expired", who) } else { format!("{} key is expiring", who) },
                body: capitalize(&w.message),
            });
        }
    }

    if let Some(prev) = prev {
        let (was, now) = (prev.status.backend_state.as_str(), next.status.backend_state.as_str());
        if prefs.connection && was != now {
            // Transitional states (Starting, NoState) during an account switch are not disconnects.
            if was == "Running" && matches!(now, "Stopped" | "NeedsLogin" | "NeedsMachineAuth") {
                out.push(Notice {
                    title: "Tailscale disconnected".into(),
                    body: if now == "NeedsLogin" { "This device was signed out.".into() } else { "The connection is now off.".into() },
                });
            } else if now == "Running" && !matches!(was, "Starting" | "NoState") {
                out.push(Notice { title: "Tailscale connected".into(), body: "This device is back on your tailnet.".into() });
            }
        }

        if prefs.exit_node
            && let Some(id) = prev.insights.exit_node_in_use.as_deref()
        {
            let was_up = prev.insights.peers.get(id).is_some_and(|p| p.path != PathKind::Offline);
            let now_up = next.insights.peers.get(id).is_some_and(|p| p.path != PathKind::Offline);
            if was_up && !now_up {
                let name = next.status.peer.as_ref().and_then(|m| m.values().find(|p| p.id == id)).map(|p| p.host_name.clone()).unwrap_or_else(|| "The exit node".into());
                out.push(Notice {
                    title: format!("{} went offline", name),
                    body: "It is your active exit node, so internet traffic may be interrupted.".into(),
                });
            }
        }

        if prefs.devices
            && let Some(peers) = next.status.peer.as_ref()
        {
            for p in peers.values() {
                let (Some(before), Some(after)) = (prev.insights.peers.get(&p.id), next.insights.peers.get(&p.id)) else { continue };
                let (b, a) = (before.path != PathKind::Offline, after.path != PathKind::Offline);
                if b != a {
                    out.push(Notice { title: format!("{} is now {}", p.host_name, if a { "online" } else { "offline" }), body: String::new() });
                }
            }
        }
    }

    if out.len() > MAX_NOTICES {
        let extra = out.len() - (MAX_NOTICES - 1);
        out.truncate(MAX_NOTICES - 1);
        out.push(Notice { title: format!("…and {} more changes", extra), body: "Open Tailscale Manager for details.".into() });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::insights::{bundle, tests::{NOW, status}};

    fn b(backend: &str, exit: Option<&str>, b_online: bool) -> StatusBundle {
        bundle(status(backend, exit, b_online), NOW)
    }
    fn all() -> NotificationPrefs {
        NotificationPrefs { key_expiry: true, connection: true, exit_node: true, devices: true, app_update: true, files: true, starting: true }
    }

    #[test]
    fn key_alerts_fire_once_per_threshold() {
        let mut seen = HashSet::new();
        let first = diff(None, &b("Running", None, true), &all(), &mut seen);
        assert_eq!(first.len(), 2, "own key (3 days) and relay-box (today)");
        assert!(first.iter().any(|n| n.title.starts_with("This device's key")));
        assert!(first.iter().any(|n| n.title.starts_with("relay-box's key")));
        assert!(diff(None, &b("Running", None, true), &all(), &mut seen).is_empty(), "no repeats");
    }

    #[test]
    fn respects_preferences() {
        let none = NotificationPrefs { key_expiry: false, connection: false, exit_node: false, devices: false, app_update: false, files: false, starting: false };
        let prev = b("Running", Some("b"), true);
        let next = b("Stopped", Some("b"), false);
        assert!(diff(Some(&prev), &next, &none, &mut HashSet::new()).is_empty());
    }

    #[test]
    fn connection_changes() {
        let mut prefs = all();
        prefs.key_expiry = false;
        prefs.devices = false;
        let up = b("Running", None, true);
        let down = b("Stopped", None, true);
        let out = diff(Some(&up), &down, &prefs, &mut HashSet::new());
        assert_eq!(out[0].title, "Tailscale disconnected");
        let back = diff(Some(&down), &up, &prefs, &mut HashSet::new());
        assert_eq!(back[0].title, "Tailscale connected");
        let signed_out = diff(Some(&up), &b("NeedsLogin", None, true), &prefs, &mut HashSet::new());
        assert_eq!(signed_out[0].body, "This device was signed out.");
    }

    #[test]
    fn exit_node_lost_and_device_flips() {
        let mut prefs = all();
        prefs.key_expiry = false;
        prefs.connection = false;
        let prev = b("Running", Some("b"), true);
        let next = b("Running", Some("b"), false);
        let out = diff(Some(&prev), &next, &prefs, &mut HashSet::new());
        assert!(out.iter().any(|n| n.title == "relay-box went offline" && n.body.contains("exit node")));
        assert!(out.iter().any(|n| n.title == "relay-box is now offline"));
    }

    #[test]
    fn notices_are_capped() {
        let mut seen = HashSet::new();
        let mut prefs = all();
        prefs.connection = true;
        let prev = b("Running", Some("b"), true);
        let next = b("Stopped", Some("b"), false);
        let out = diff(Some(&prev), &next, &prefs, &mut seen);
        assert!(out.len() <= MAX_NOTICES);
        assert!(out.last().unwrap().title.starts_with("…and "));
    }
}
