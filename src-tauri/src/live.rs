// ./src-tauri/src/live.rs
/*
 * What changes between two status reads: how fast traffic is flowing right now, and a short history of
 * what happened on the tailnet (devices coming and going, direct connections falling back to a relay, the
 * exit node changing). Pure: the monitor feeds it bundles and publishes the results. The history lives in
 * memory only and starts empty with the app: it names devices, so it is never written to disk.
 */

use crate::events::is_settled;
use crate::insights::{PathKind, StatusBundle};
use serde::Serialize;
use std::collections::{HashMap, VecDeque};

/// Two reads closer than this give a meaningless rate (an on-demand refresh right after a poll).
const MIN_GAP_MS: i64 = 1_500;
/// After a longer gap (the computer slept) the average says nothing about now.
const MAX_GAP_MS: i64 = 120_000;
/// Entries kept in the history.
pub const MAX_HISTORY: usize = 300;

/// Bytes per second.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub struct Rate {
    pub rx: f64,
    pub tx: f64,
}

/// Traffic right now: the total and every device that moved data since the previous reading.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Throughput {
    pub rx: f64,
    pub tx: f64,
    /// Keyed by the peer's `ID`; idle devices are left out.
    pub peers: HashMap<String, Rate>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EventKind {
    Connection,
    Device,
    Path,
    Exit,
    Account,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EventTone {
    Ok,
    Warn,
    Muted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HistoryEntry {
    pub id: u64,
    /// Unix milliseconds.
    pub at: i64,
    pub kind: EventKind,
    pub tone: EventTone,
    pub text: String,
    /// The device it is about, when it is about one.
    pub peer: Option<String>,
}

#[derive(Default)]
struct Counters {
    at: i64,
    tailnet: Option<String>,
    bytes: HashMap<String, (u64, u64)>,
}

#[derive(Default)]
pub struct Live {
    baseline: Option<Counters>,
    throughput: Throughput,
    history: VecDeque<HistoryEntry>,
    next_id: u64,
    /// Last known tailnet and settled state: both are briefly unknown while connecting or switching account.
    tailnet: Option<String>,
    state: Option<String>,
    /// The last working path of each device. "Idle" is not a path, so direct → idle → direct is no change.
    paths: HashMap<String, PathKind>,
}

fn tailnet_name(b: &StatusBundle) -> Option<String> {
    b.status.current_tailnet.as_ref().map(|t| t.name.clone())
}

fn counters(b: &StatusBundle) -> Counters {
    let bytes = b.status.peer.iter().flat_map(|m| m.values()).map(|p| (p.id.clone(), (p.rx_bytes.unwrap_or(0), p.tx_bytes.unwrap_or(0)))).collect();
    Counters { at: b.updated_at, tailnet: tailnet_name(b), bytes }
}

impl Live {
    /// Takes the next reading and returns the traffic rate as of now.
    pub fn throughput(&mut self, next: &StatusBundle) -> Throughput {
        let now = counters(next);
        let Some(before) = self.baseline.as_ref().filter(|b| b.tailnet == now.tailnet) else {
            self.baseline = Some(now);
            self.throughput = Throughput::default();
            return self.throughput.clone();
        };
        let gap = now.at - before.at;
        if (0..MIN_GAP_MS).contains(&gap) {
            return self.throughput.clone(); // too soon: keep both the rate and the baseline
        }
        let mut out = Throughput::default();
        if (MIN_GAP_MS..=MAX_GAP_MS).contains(&gap) {
            let secs = gap as f64 / 1000.0;
            for (id, (rx, tx)) in &now.bytes {
                // A device seen for the first time has no rate yet; counters that went down were reset.
                let Some((rx0, tx0)) = before.bytes.get(id) else { continue };
                let rate = Rate { rx: rx.saturating_sub(*rx0) as f64 / secs, tx: tx.saturating_sub(*tx0) as f64 / secs };
                if rate.rx > 0.0 || rate.tx > 0.0 {
                    out.rx += rate.rx;
                    out.tx += rate.tx;
                    out.peers.insert(id.clone(), rate);
                }
            }
        }
        self.baseline = Some(now);
        self.throughput = out.clone();
        out
    }

    /// Notes what changed since `prev`. Returns whether anything was added.
    pub fn record(&mut self, prev: Option<&StatusBundle>, next: &StatusBundle) -> bool {
        let mut found: Vec<(EventKind, EventTone, String, Option<String>)> = Vec::new();
        let Some(prev) = prev else {
            self.settle(next);
            self.remember_paths(next);
            return false;
        };
        if self.state.is_none() {
            self.settle(prev);
        }
        let (from, was_settled) = (self.tailnet.clone(), self.state.clone());
        self.settle(next);
        if let (Some(from), Some(to)) = (from, tailnet_name(next))
            && from != to
        {
            // Another account: every device differs, which is not news about any of them.
            self.paths.clear();
            self.remember_paths(next);
            self.push(next.updated_at, EventKind::Account, EventTone::Muted, format!("Switched to {to}"), None);
            return true;
        }

        let (was, now) = (prev.status.backend_state.as_str(), next.status.backend_state.as_str());
        if is_settled(now) && was_settled.as_deref() != Some(now) {
            let (tone, text) = match now {
                "Running" => (EventTone::Ok, "Connected to your tailnet"),
                "Stopped" => (EventTone::Warn, "Disconnected from your tailnet"),
                "NeedsLogin" => (EventTone::Warn, "This device was signed out"),
                _ => (EventTone::Warn, "This device is waiting for approval"),
            };
            found.push((EventKind::Connection, tone, text.into(), None));
        }

        let name = |b: &StatusBundle, id: &str| b.status.peer.iter().flat_map(|m| m.values()).find(|p| p.id == id).map(|p| p.host_name.clone());
        // While Tailscale is off every device reads as offline; that is one event, not one per device.
        if was == "Running" && now == "Running" {
            let (e0, e1) = (prev.insights.exit_node_in_use.as_deref(), next.insights.exit_node_in_use.as_deref());
            if e0 != e1 {
                match e1 {
                    Some(id) => found.push((EventKind::Exit, EventTone::Ok, format!("Internet traffic now goes through {}", name(next, id).unwrap_or_else(|| "an exit node".into())), Some(id.into()))),
                    None => found.push((EventKind::Exit, EventTone::Muted, "Exit node turned off".into(), None)),
                }
            }
            let mut peers: Vec<_> = next.status.peer.iter().flat_map(|m| m.values()).collect();
            peers.sort_by(|a, b| a.host_name.cmp(&b.host_name));
            for p in peers {
                let Some(after) = next.insights.peers.get(&p.id).map(|i| i.path) else { continue };
                let Some(before) = prev.insights.peers.get(&p.id).map(|i| i.path) else {
                    found.push((EventKind::Device, EventTone::Ok, format!("{} joined the tailnet", p.host_name), Some(p.id.clone())));
                    continue;
                };
                match (before == PathKind::Offline, after == PathKind::Offline) {
                    (false, true) => found.push((EventKind::Device, EventTone::Muted, format!("{} went offline", p.host_name), Some(p.id.clone()))),
                    (true, false) => found.push((EventKind::Device, EventTone::Ok, format!("{} came online", p.host_name), Some(p.id.clone()))),
                    _ => {}
                }
                match (self.paths.get(&p.id), after) {
                    (Some(PathKind::Direct), PathKind::Relay) => found.push((EventKind::Path, EventTone::Warn, format!("{} fell back to a relay", p.host_name), Some(p.id.clone()))),
                    (Some(PathKind::Relay), PathKind::Direct) => found.push((EventKind::Path, EventTone::Ok, format!("{} is now connected directly", p.host_name), Some(p.id.clone()))),
                    _ => {}
                }
            }
            for p in prev.status.peer.iter().flat_map(|m| m.values()) {
                if !next.insights.peers.contains_key(&p.id) {
                    found.push((EventKind::Device, EventTone::Muted, format!("{} left the tailnet", p.host_name), None));
                }
            }
        }
        self.remember_paths(next);
        let any = !found.is_empty();
        for (kind, tone, text, peer) in found {
            self.push(next.updated_at, kind, tone, text, peer);
        }
        any
    }

    /// The history, newest first.
    pub fn history(&self) -> Vec<HistoryEntry> {
        self.history.iter().rev().cloned().collect()
    }

    fn settle(&mut self, b: &StatusBundle) {
        if let Some(t) = tailnet_name(b) {
            self.tailnet = Some(t);
        }
        if is_settled(&b.status.backend_state) {
            self.state = Some(b.status.backend_state.clone());
        }
    }

    fn remember_paths(&mut self, b: &StatusBundle) {
        self.paths.retain(|id, _| b.insights.peers.contains_key(id));
        for (id, i) in &b.insights.peers {
            match i.path {
                PathKind::Direct | PathKind::Relay => {
                    self.paths.insert(id.clone(), i.path);
                }
                PathKind::Offline => {
                    self.paths.remove(id);
                }
                PathKind::Idle => {}
            }
        }
    }

    fn push(&mut self, at: i64, kind: EventKind, tone: EventTone, text: String, peer: Option<String>) {
        self.next_id += 1;
        self.history.push_back(HistoryEntry { id: self.next_id, at, kind, tone, text, peer });
        while self.history.len() > MAX_HISTORY {
            self.history.pop_front();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::insights::bundle;

    struct P<'a>(&'a str, bool, &'a str, bool, u64);

    /// `P(name, online, direct address, active, received bytes)`.
    fn at(ms: i64, state: &str, tailnet: &str, peers: &[P]) -> StatusBundle {
        let map: serde_json::Map<String, serde_json::Value> = peers
            .iter()
            .map(|P(n, online, addr, active, rx)| {
                (n.to_string(), serde_json::json!({"ID": n, "PublicKey": "k", "HostName": n, "DNSName": format!("{n}.x.ts.net."), "OS": "linux", "Online": online, "CurAddr": addr, "Relay": "nyc", "Active": active, "RxBytes": rx, "TxBytes": 0}))
            })
            .collect();
        let status = serde_json::from_value(serde_json::json!({
            "BackendState": state, "Peer": map,
            "CurrentTailnet": {"Name": tailnet, "MagicDNSSuffix": "x.ts.net", "MagicDNSEnabled": true}
        }))
        .unwrap();
        bundle(status, ms)
    }
    fn texts(l: &Live) -> Vec<String> {
        l.history().into_iter().map(|e| e.text).collect()
    }

    #[test]
    fn rate_is_the_change_over_time() {
        let mut l = Live::default();
        assert_eq!(l.throughput(&at(0, "Running", "t", &[P("nas", true, "a", true, 1_000)])), Throughput::default(), "one reading has no rate");
        let r = l.throughput(&at(4_000, "Running", "t", &[P("nas", true, "a", true, 9_000), P("new", true, "", false, 5_000_000)]));
        assert_eq!(r.rx, 2_000.0, "a device seen for the first time is not counted");
        assert_eq!(r.peers.len(), 1);
        let soon = l.throughput(&at(4_300, "Running", "t", &[P("nas", true, "a", true, 9_100)]));
        assert_eq!(soon.rx, 2_000.0, "an immediate refresh keeps the last rate");
        let next = l.throughput(&at(8_000, "Running", "t", &[P("nas", true, "a", true, 13_000)]));
        assert_eq!(next.rx, 1_000.0, "...and does not lose the bytes in between");
    }

    #[test]
    fn resets_sleep_and_account_switches_do_not_spike() {
        let mut l = Live::default();
        l.throughput(&at(0, "Running", "t", &[P("nas", true, "a", true, 9_000)]));
        assert_eq!(l.throughput(&at(4_000, "Running", "t", &[P("nas", true, "a", true, 10)])).rx, 0.0, "the service restarted");
        assert_eq!(l.throughput(&at(4_000_000, "Running", "t", &[P("nas", true, "a", true, 900_000)])).rx, 0.0, "the computer slept");
        assert_eq!(l.throughput(&at(4_004_000, "Running", "other", &[P("nas", true, "a", true, 9_900_000)])).rx, 0.0, "another tailnet");
        assert_eq!(l.throughput(&at(4_000, "Running", "other", &[P("nas", true, "a", true, 9_900_100)])).rx, 0.0, "the clock went back");
    }

    #[test]
    fn history_tells_what_happened_to_devices() {
        let mut l = Live::default();
        let a = at(0, "Running", "t", &[P("nas", true, "1.2.3.4:1", true, 0), P("phone", false, "", false, 0)]);
        assert!(!l.record(None, &a), "the first reading is not an event");
        let b = at(1, "Running", "t", &[P("nas", true, "", false, 0), P("phone", true, "", false, 0)]);
        assert!(l.record(Some(&a), &b));
        assert_eq!(texts(&l), ["phone came online"], "going idle is not news");
        let c = at(2, "Running", "t", &[P("nas", true, "", true, 0), P("phone", true, "", false, 0)]);
        l.record(Some(&b), &c);
        assert_eq!(texts(&l)[0], "nas fell back to a relay", "remembered across the idle reading");
        let d = at(3, "Running", "t", &[P("nas", true, "1.2.3.4:1", true, 0), P("tv", true, "", false, 0)]);
        l.record(Some(&c), &d);
        assert_eq!(texts(&l)[..3], ["phone left the tailnet", "tv joined the tailnet", "nas is now connected directly"]);
        assert!(!l.record(Some(&d), &d));
    }

    #[test]
    fn disconnecting_is_one_event_and_switching_is_not_many() {
        let mut l = Live::default();
        let up = at(0, "Running", "t", &[P("nas", true, "a", true, 0), P("tv", true, "a", true, 0)]);
        l.record(None, &up);
        let down = at(1, "Stopped", "t", &[P("nas", false, "", false, 0), P("tv", false, "", false, 0)]);
        l.record(Some(&up), &down);
        assert_eq!(texts(&l), ["Disconnected from your tailnet"]);
        l.record(Some(&down), &at(2, "Running", "work", &[P("ci", true, "a", true, 0)]));
        assert_eq!(texts(&l)[0], "Switched to work");
        assert_eq!(l.history().len(), 2);
    }

    #[test]
    fn the_steps_in_between_are_not_events() {
        let mut l = Live::default();
        let mut starting = at(1, "Starting", "t", &[]);
        starting.status.current_tailnet = None;
        let (up, work) = (at(0, "Running", "t", &[P("nas", true, "a", true, 0)]), at(2, "Running", "work", &[P("ci", true, "a", true, 0)]));
        l.record(None, &up);
        assert!(!l.record(Some(&up), &starting));
        assert!(!l.record(Some(&starting), &up), "a short interruption");
        l.record(Some(&up), &starting);
        assert!(l.record(Some(&starting), &work));
        assert_eq!(texts(&l), ["Switched to work"], "recognised although the tailnet was unknown for a moment");
    }

    #[test]
    fn history_is_bounded() {
        let mut l = Live::default();
        let (up, down) = (at(0, "Running", "t", &[]), at(1, "Stopped", "t", &[]));
        for _ in 0..MAX_HISTORY {
            l.record(Some(&up), &down);
            l.record(Some(&down), &up);
        }
        assert_eq!(l.history().len(), MAX_HISTORY);
        assert!(l.history()[0].id > l.history()[1].id, "newest first");
    }
}
