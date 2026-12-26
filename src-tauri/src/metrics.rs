//! Traffic counters of the Tailscale client (`tailscale metrics print`, Prometheus text): how much went directly,
//! how much through a relay, and what was dropped. Parsing is pure; the counters start again when the Tailscale
//! service restarts.

use crate::debug_logger::DebugLogger;
use crate::tailscale::TailscaleCli;
use serde::Serialize;
use std::collections::BTreeMap;
use tauri::AppHandle;

/// Traffic over one kind of path.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct PathTraffic {
    /// Tailscale's name: `direct_ipv4`, `derp`, `peer_relay_ipv6`, ...
    pub path: String,
    pub label: String,
    pub relayed: bool,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
    /// Share of all bytes, 0 to 100, one decimal. Only 100 when nothing used another path.
    pub percent: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Dropped {
    /// `in` or `out`.
    pub direction: &'static str,
    pub reason: String,
    pub packets: u64,
    /// Normal background noise, not a fault.
    pub harmless: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Metrics {
    pub rx_bytes: u64,
    pub tx_bytes: u64,
    /// Percentage of all bytes that went directly; `None` before any traffic.
    pub direct_percent: Option<f64>,
    /// Paths that carried traffic, busiest first.
    pub paths: Vec<PathTraffic>,
    /// Non-zero reasons only, largest first.
    pub dropped: Vec<Dropped>,
    pub health_warnings: u64,
    pub advertised_routes: u64,
    pub approved_routes: u64,
}

struct Sample<'a> {
    name: &'a str,
    labels: BTreeMap<String, String>,
    value: u64,
}

/// `{a="x",b="y"}` without the braces. Quoted values may contain commas and escaped quotes.
fn labels(text: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut rest = text;
    while let Some((key, after)) = rest.split_once("=\"") {
        let (mut value, mut end, mut escaped) = (String::new(), after.len(), false);
        for (i, c) in after.char_indices() {
            match c {
                _ if escaped => {
                    value.push(if c == 'n' { '\n' } else { c });
                    escaped = false;
                }
                '\\' => escaped = true,
                '"' => {
                    end = i + 1;
                    break;
                }
                _ => value.push(c),
            }
        }
        out.insert(key.trim_matches([',', ' ']).to_string(), value);
        rest = &after[end..];
    }
    out
}

fn sample(line: &str) -> Option<Sample<'_>> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let (name, labels, value) = match (line.find('{'), line.rfind('}')) {
        (Some(open), Some(close)) if open < close => (&line[..open], labels(&line[open + 1..close]), &line[close + 1..]),
        _ => {
            let (name, value) = line.split_once(char::is_whitespace)?;
            (name, BTreeMap::new(), value)
        }
    };
    // A timestamp may follow the value; large counters may be printed as 4.4e+09.
    let value: f64 = value.split_whitespace().next()?.parse().ok()?;
    (value.is_finite() && value >= 0.0).then_some(Sample { name, labels, value: value as u64 })
}

fn path_label(path: &str) -> String {
    match path {
        "direct_ipv4" => "Direct (IPv4)".to_string(),
        "direct_ipv6" => "Direct (IPv6)".to_string(),
        "derp" => "Tailscale relay (DERP)".to_string(),
        "peer_relay_ipv4" => "Your own peer relay (IPv4)".to_string(),
        "peer_relay_ipv6" => "Your own peer relay (IPv6)".to_string(),
        other => other.replace('_', " "),
    }
}

/// One decimal, never rounded up to 100 while something else had a share, nor down to 0 when there was some.
fn percent(part: u64, total: u64) -> f64 {
    if total == 0 || part == 0 {
        return 0.0;
    }
    if part == total {
        return 100.0;
    }
    ((part as f64 / total as f64 * 1000.0).round() / 10.0).clamp(0.1, 99.9)
}

pub fn parse(text: &str) -> Metrics {
    let mut m = Metrics::default();
    let mut paths: BTreeMap<String, PathTraffic> = BTreeMap::new();
    for s in text.lines().filter_map(sample) {
        let label = |key: &str| s.labels.get(key).cloned().unwrap_or_else(|| "unknown".to_string());
        match s.name {
            "tailscaled_inbound_bytes_total" => paths.entry(label("path")).or_default().rx_bytes += s.value,
            "tailscaled_outbound_bytes_total" => paths.entry(label("path")).or_default().tx_bytes += s.value,
            "tailscaled_inbound_dropped_packets_total" | "tailscaled_outbound_dropped_packets_total" if s.value > 0 => {
                let reason = label("reason");
                m.dropped.push(Dropped {
                    direction: if s.name.contains("inbound") { "in" } else { "out" },
                    harmless: matches!(reason.as_str(), "multicast" | "link_local_unicast" | "unknown_protocol"),
                    reason: reason.replace('_', " "),
                    packets: s.value,
                });
            }
            "tailscaled_health_messages" => m.health_warnings += s.value,
            "tailscaled_advertised_routes" => m.advertised_routes = s.value,
            "tailscaled_approved_routes" => m.approved_routes = s.value,
            _ => {}
        }
    }
    m.rx_bytes = paths.values().map(|p| p.rx_bytes).sum();
    m.tx_bytes = paths.values().map(|p| p.tx_bytes).sum();
    let total = m.rx_bytes + m.tx_bytes;
    let direct: u64 = paths.iter().filter(|(k, _)| k.starts_with("direct")).map(|(_, p)| p.rx_bytes + p.tx_bytes).sum();
    m.direct_percent = (total > 0).then(|| percent(direct, total));
    m.paths = paths
        .into_iter()
        .filter(|(_, p)| p.rx_bytes + p.tx_bytes > 0)
        .map(|(path, p)| PathTraffic { label: path_label(&path), relayed: !path.starts_with("direct"), percent: percent(p.rx_bytes + p.tx_bytes, total), path, ..p })
        .collect();
    m.paths.sort_by_key(|p| std::cmp::Reverse(p.rx_bytes + p.tx_bytes));
    m.dropped.sort_by_key(|d| std::cmp::Reverse(d.packets));
    m
}

pub async fn read(app: Option<&AppHandle>, logger: &DebugLogger) -> Result<Metrics, String> {
    match TailscaleCli::run_cmd(&["metrics", "print"], app, logger).await {
        Ok(text) => Ok(parse(&text)),
        Err(e) if e.contains("unknown subcommand") || e.contains("flag provided but not defined") => {
            Err("This version of Tailscale does not offer traffic counters. They need 1.78 or newer.".to_string())
        }
        Err(e) => Err(e),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) const SAMPLE: &str = r#"# TYPE tailscaled_health_messages gauge
# HELP tailscaled_health_messages Number of health messages broken down by type.
tailscaled_health_messages{type="warning"} 2
tailscaled_advertised_routes 3
tailscaled_approved_routes 1
tailscaled_inbound_bytes_total{path="derp"} 1000
tailscaled_inbound_bytes_total{path="direct_ipv4"} 4.4767e+06
tailscaled_inbound_bytes_total{path="direct_ipv6"} 0
tailscaled_outbound_bytes_total{path="derp"} 500
tailscaled_outbound_bytes_total{path="direct_ipv4"} 2000000
tailscaled_outbound_dropped_packets_total{reason="error"} 105
tailscaled_outbound_dropped_packets_total{reason="multicast"} 87524
tailscaled_inbound_dropped_packets_total{reason="acl"} 0
"#;

    #[test]
    fn counters_are_added_up_per_path() {
        let m = parse(SAMPLE);
        assert_eq!((m.rx_bytes, m.tx_bytes), (4_477_700, 2_000_500));
        assert_eq!(m.paths.iter().map(|p| p.path.as_str()).collect::<Vec<_>>(), ["direct_ipv4", "derp"], "unused paths are left out");
        assert!(m.paths[1].relayed && !m.paths[0].relayed);
        assert_eq!((m.health_warnings, m.advertised_routes, m.approved_routes), (2, 3, 1));
    }

    #[test]
    fn a_little_relayed_traffic_is_never_rounded_away() {
        let m = parse(SAMPLE);
        assert_eq!(m.direct_percent, Some(99.9));
        assert_eq!(m.paths[1].percent, 0.1);
        assert_eq!((percent(5, 5), percent(0, 5), percent(1, 2)), (100.0, 0.0, 50.0));
    }

    #[test]
    fn dropped_packets_say_which_are_normal() {
        let m = parse(SAMPLE);
        assert_eq!(m.dropped.len(), 2, "zero counters are left out");
        assert!(m.dropped[0].harmless && m.dropped[0].reason == "multicast");
        assert!(!m.dropped[1].harmless && m.dropped[1].direction == "out");
    }

    #[test]
    fn odd_input_is_skipped_not_fatal() {
        assert_eq!(parse(""), Metrics::default());
        assert_eq!(parse("nonsense\n{}\nx{a=\"b} 1\ntailscaled_approved_routes NaN\ntailscaled_approved_routes -1"), Metrics::default());
        let l = labels(r#"path="a,\"b\"",x="1""#);
        assert_eq!((l["path"].as_str(), l["x"].as_str()), ("a,\"b\"", "1"));
    }
}
