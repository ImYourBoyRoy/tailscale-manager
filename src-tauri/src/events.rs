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

/// What has to be remembered between status reads.
#[derive(Debug, Default)]
pub struct Memory {
    /// Key-expiry alerts already sent.
    seen: HashSet<String>,
    /// The last state that was not a transition: "Starting" and "NoState" come between any two others.
    settled: Option<String>,
}

pub(crate) fn is_settled(state: &str) -> bool {
    matches!(state, "Running" | "Stopped" | "NeedsLogin" | "NeedsMachineAuth")
}

pub fn diff(prev: Option<&StatusBundle>, next: &StatusBundle, prefs: &NotificationPrefs, memory: &mut Memory) -> Vec<Notice> {
    let mut out: Vec<Notice> = Vec::new();

    if prefs.key_expiry {
        for w in next.insights.warnings.iter().filter(|w| w.kind == WarningKind::KeyExpiry) {
            let Some(bucket) = w.days.and_then(key_bucket) else { continue };
            if !memory.seen.insert(format!("key:{}:{}", w.subject, bucket)) {
                continue;
            }
            let who = if w.self_node { "This device's".to_string() } else { format!("{}'s", w.subject) };
            out.push(Notice {
                title: if bucket < 0 { format!("{} key has expired", who) } else { format!("{} key is expiring", who) },
                body: capitalize(&w.message),
            });
        }
    }

    // Compared with the last settled state: a transition seen on the way (connecting, switching account) is
    // neither news by itself nor a reason to miss what it led to.
    let now = next.status.backend_state.as_str();
    if is_settled(now) {
        let was = memory.settled.replace(now.to_string());
        if prefs.connection
            && let Some(was) = was
            && was != now
        {
            if was == "Running" {
                out.push(Notice {
                    title: "Tailscale disconnected".into(),
                    body: if now == "NeedsLogin" { "This device was signed out.".into() } else { "The connection is now off.".into() },
                });
            } else if now == "Running" {
                out.push(Notice { title: "Tailscale connected".into(), body: "This device is back on your tailnet.".into() });
            }
        }
    }

    if let Some(prev) = prev {
        // Another account, or Tailscale switched off, has no such device: that is not an exit node failing.
        let tailnet = |b: &StatusBundle| b.status.current_tailnet.as_ref().map(|t| t.name.clone());
        let comparable = prev.status.backend_state == "Running" && now == "Running" && tailnet(prev) == tailnet(next);
        if prefs.exit_node
            && comparable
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
        let mut seen = Memory::default();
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
        assert!(diff(Some(&prev), &next, &none, &mut Memory::default()).is_empty());
    }

    #[test]
    fn connection_changes() {
        let mut prefs = all();
        prefs.key_expiry = false;
        prefs.devices = false;
        let up = b("Running", None, true);
        let down = b("Stopped", None, true);
        let mut m = Memory::default();
        assert!(diff(None, &up, &prefs, &mut m).is_empty(), "the first reading is not a change");
        let out = diff(Some(&up), &down, &prefs, &mut m);
        assert_eq!(out[0].title, "Tailscale disconnected");
        let back = diff(Some(&down), &up, &prefs, &mut m);
        assert_eq!(back[0].title, "Tailscale connected");
        let signed_out = diff(Some(&up), &b("NeedsLogin", None, true), &prefs, &mut m);
        assert_eq!(signed_out[0].body, "This device was signed out.");
    }

    /// Titles of the connection notices while the states follow each other.
    fn walk(states: &[&str]) -> Vec<String> {
        let prefs = NotificationPrefs { key_expiry: false, devices: false, ..all() };
        let (mut m, mut prev, mut titles) = (Memory::default(), None, Vec::new());
        for s in states {
            let next = b(s, None, true);
            titles.extend(diff(prev.as_ref(), &next, &prefs, &mut m).into_iter().map(|n| n.title));
            prev = Some(next);
        }
        titles
    }

    #[test]
    fn a_transition_neither_hides_a_change_nor_is_one() {
        assert_eq!(walk(&["Stopped", "Starting", "Running"]), ["Tailscale connected"]);
        assert_eq!(walk(&["Running", "NoState", "Stopped"]), ["Tailscale disconnected"]);
        assert!(walk(&["Running", "NoState", "Starting", "Running"]).is_empty(), "an account switch");
        assert!(walk(&["NoState", "Starting", "Running"]).is_empty(), "the app started with the computer");
    }

    #[test]
    fn leaving_the_tailnet_is_not_an_exit_node_failure() {
        let prefs = NotificationPrefs { key_expiry: false, connection: false, devices: false, ..all() };
        let prev = b("Running", Some("b"), true);
        assert!(diff(Some(&prev), &b("Stopped", Some("b"), false), &prefs, &mut Memory::default()).is_empty());
        let mut other = b("Running", None, true);
        other.status.peer = None;
        other.insights.peers.clear();
        other.status.current_tailnet = Some(crate::tailscale::TailnetInfo { name: "other".into(), magic_dns_suffix: String::new(), magic_dns_enabled: true, stable_id: None });
        assert!(diff(Some(&prev), &other, &prefs, &mut Memory::default()).is_empty());
    }

    #[test]
    fn exit_node_lost_and_device_flips() {
        let mut prefs = all();
        prefs.key_expiry = false;
        prefs.connection = false;
        let prev = b("Running", Some("b"), true);
        let next = b("Running", Some("b"), false);
        let out = diff(Some(&prev), &next, &prefs, &mut Memory::default());
        assert!(out.iter().any(|n| n.title == "relay-box went offline" && n.body.contains("exit node")));
        assert!(out.iter().any(|n| n.title == "relay-box is now offline"));
    }

    #[test]
    fn notices_are_capped() {
        let mut seen = Memory::default();
        let mut prefs = all();
        prefs.connection = true;
        let prev = b("Running", Some("b"), true);
        let next = b("Stopped", Some("b"), false);
        seen.settled = Some("Running".into());
        let out = diff(Some(&prev), &next, &prefs, &mut seen);
        assert!(out.len() <= MAX_NOTICES);
        assert!(out.last().unwrap().title.starts_with("…and "));
    }
}
