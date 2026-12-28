// ./src-tauri/src/agent_tools.rs
/*
 * Logic behind the MCP preference, route, device-list and file tools (no Tailscale calls; only the file check
 * looks at the disk), so every rule is
 * unit tested: which settings an agent may change, how requested subnet routes are validated and
 * merged with an existing exit-node offer, what to read back afterwards, and how preferences and
 * routes are presented. `mcp_server.rs` only does the CLI calls around these functions.
 */

use crate::tailscale::{DerpRegion, NetcheckResult, TailscalePeer, TailscalePrefs, TailscaleSetOptions, TailscaleStatus};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::Path;

/// The two routes that together mean "this device offers itself as an exit node".
const EXIT_ROUTES: [&str; 2] = ["0.0.0.0/0", "::/0"];

/// Settings an agent may change. Deliberately short: anything that opens this device to other
/// people (SSH, the web client), renames it, or changes update behaviour stays in the app.
pub const SETTABLE: &[&str] = &[
    "accept_routes",
    "accept_dns",
    "advertise_exit_node",
    "exit_node_allow_lan_access",
    "shields_up",
    "subnet_routes",
];

const MAX_SUBNET_ROUTES: usize = 64;

/// A validated request to change preferences.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Intent {
    pub accept_routes: Option<bool>,
    pub accept_dns: Option<bool>,
    pub advertise_exit_node: Option<bool>,
    pub exit_node_allow_lan_access: Option<bool>,
    pub shields_up: Option<bool>,
    /// The complete list of subnet routes to advertise (sorted, de-duplicated). `Some(vec![])` clears them.
    pub subnet_routes: Option<Vec<String>>,
}

impl Intent {
    pub fn parse(args: &Value) -> Result<Intent, String> {
        let obj = args.as_object().ok_or("Arguments must be a JSON object")?;
        if obj.is_empty() {
            return Err(format!("Nothing to change. Pass at least one of: {}", SETTABLE.join(", ")));
        }
        if let Some(key) = obj.keys().find(|k| !SETTABLE.contains(&k.as_str())) {
            return Err(format!(
                "'{key}' cannot be changed through the agent interface (change it in the app). Allowed: {}",
                SETTABLE.join(", ")
            ));
        }
        let flag = |key: &str| -> Result<Option<bool>, String> {
            match obj.get(key) {
                None => Ok(None),
                Some(Value::Bool(b)) => Ok(Some(*b)),
                Some(_) => Err(format!("'{key}' must be true or false")),
            }
        };
        let subnet_routes = match obj.get("subnet_routes") {
            None => None,
            Some(Value::Array(items)) => {
                if items.len() > MAX_SUBNET_ROUTES {
                    return Err(format!("'subnet_routes' takes at most {MAX_SUBNET_ROUTES} ranges"));
                }
                let mut out: Vec<String> = Vec::new();
                for item in items {
                    let text = item
                        .as_str()
                        .ok_or("'subnet_routes' must be a list of strings such as \"192.168.1.0/24\"")?;
                    let cidr = normalize_cidr(text)?;
                    if !out.contains(&cidr) {
                        out.push(cidr);
                    }
                }
                out.sort();
                Some(out)
            }
            Some(_) => return Err("'subnet_routes' must be a list of CIDR strings (use [] to clear them)".to_string()),
        };
        Ok(Intent {
            accept_routes: flag("accept_routes")?,
            accept_dns: flag("accept_dns")?,
            advertise_exit_node: flag("advertise_exit_node")?,
            exit_node_allow_lan_access: flag("exit_node_allow_lan_access")?,
            shields_up: flag("shields_up")?,
            subnet_routes,
        })
    }

    /// The setting names this request touches, for the result.
    pub fn touched(&self) -> Vec<&'static str> {
        let mut v = Vec::new();
        if self.accept_routes.is_some() {
            v.push("accept_routes");
        }
        if self.accept_dns.is_some() {
            v.push("accept_dns");
        }
        if self.advertise_exit_node.is_some() {
            v.push("advertise_exit_node");
        }
        if self.exit_node_allow_lan_access.is_some() {
            v.push("exit_node_allow_lan_access");
        }
        if self.shields_up.is_some() {
            v.push("shields_up");
        }
        if self.subnet_routes.is_some() {
            v.push("subnet_routes");
        }
        v
    }

    /// True when the request offers something to the tailnet that needs admin approval to take effect.
    pub fn needs_admin_approval(&self) -> bool {
        self.advertise_exit_node == Some(true) || self.subnet_routes.as_ref().is_some_and(|r| !r.is_empty())
    }
}

/// Validates an IPv4 or IPv6 range and returns its canonical text. Rejects what Tailscale would
/// reject anyway, but with a message an agent can act on (including the correct network address).
pub fn normalize_cidr(input: &str) -> Result<String, String> {
    let text = input.trim();
    let (addr, len) = text
        .split_once('/')
        .ok_or_else(|| format!("'{text}' is not a CIDR range such as 192.168.1.0/24"))?;
    let ip: IpAddr = addr.parse().map_err(|_| format!("'{text}' has an invalid address"))?;
    let len: u32 = len.parse().map_err(|_| format!("'{text}' has an invalid prefix length"))?;
    let (bits, max) = match ip {
        IpAddr::V4(v) => (u128::from(u32::from(v)), 32u32),
        IpAddr::V6(v) => (u128::from(v), 128u32),
    };
    if len > max {
        return Err(format!("'{text}': the prefix length is at most {max}"));
    }
    if len == 0 {
        return Err("0.0.0.0/0 and ::/0 are exit-node routes: use advertise_exit_node instead".to_string());
    }
    let host_mask = (1u128 << (max - len)) - 1;
    if bits & host_mask != 0 {
        let network = bits & !host_mask;
        let canonical = match ip {
            IpAddr::V4(_) => IpAddr::V4(Ipv4Addr::from(network as u32)),
            IpAddr::V6(_) => IpAddr::V6(Ipv6Addr::from(network)),
        };
        return Err(format!("'{text}' has host bits set: the network address is {canonical}/{len}"));
    }
    Ok(format!("{ip}/{len}"))
}

/// Splits advertised routes into (subnet routes, whether the exit-node pair is present).
pub fn split_routes(routes: &[String]) -> (Vec<String>, bool) {
    let exit = EXIT_ROUTES.iter().all(|e| routes.iter().any(|r| r == e));
    let mut subnets: Vec<String> = routes.iter().filter(|r| !EXIT_ROUTES.contains(&r.as_str())).cloned().collect();
    subnets.sort();
    (subnets, exit)
}

/// Turns a request into `tailscale set` options. `--advertise-routes` replaces the whole list, so an
/// existing exit-node offer is carried along unless the request changes it.
pub fn set_options(intent: &Intent, current: &TailscalePrefs) -> TailscaleSetOptions {
    let (_, exit_now) = split_routes(current.advertise_routes.as_deref().unwrap_or(&[]));
    let mut opts = TailscaleSetOptions {
        accept_routes: intent.accept_routes,
        accept_dns: intent.accept_dns,
        exit_node_allow_lan_access: intent.exit_node_allow_lan_access,
        shields_up: intent.shields_up,
        ..Default::default()
    };
    match (&intent.subnet_routes, intent.advertise_exit_node) {
        (Some(subnets), exit_request) => {
            let exit_after = exit_request.unwrap_or(exit_now);
            let mut all = subnets.clone();
            if exit_after {
                all.extend(EXIT_ROUTES.iter().map(|r| r.to_string()));
            }
            opts.advertise_routes = Some(all.join(","));
            if exit_after != exit_now {
                opts.advertise_exit_node = Some(exit_after);
            }
        }
        (None, exit_request) => opts.advertise_exit_node = exit_request,
    }
    opts
}

/// Differences between what was asked for and what Tailscale reports afterwards. Empty when it stuck.
pub fn mismatches(intent: &Intent, after: &TailscalePrefs) -> Vec<String> {
    let mut out = Vec::new();
    let mut check = |name: &str, wanted: Option<bool>, actual: bool| {
        if let Some(w) = wanted
            && w != actual
        {
            out.push(format!("{name} was set to {w} but Tailscale reports {actual}"));
        }
    };
    check("accept_routes", intent.accept_routes, after.route_all.unwrap_or(false));
    check("accept_dns", intent.accept_dns, after.corp_dns.unwrap_or(false));
    check("exit_node_allow_lan_access", intent.exit_node_allow_lan_access, after.exit_node_allow_lan_access.unwrap_or(false));
    check("shields_up", intent.shields_up, after.shields_up.unwrap_or(false));
    let (subnets, exit) = split_routes(after.advertise_routes.as_deref().unwrap_or(&[]));
    check("advertise_exit_node", intent.advertise_exit_node, exit);
    if let Some(wanted) = &intent.subnet_routes
        && *wanted != subnets
    {
        out.push(format!(
            "subnet_routes were set to [{}] but Tailscale reports [{}]",
            wanted.join(", "),
            subnets.join(", ")
        ));
    }
    out
}

/// The peers an agent asked for: all of them, or those that are online and whose name, address, OS or tag matches.
pub fn filter_peers(peers: HashMap<String, TailscalePeer>, online_only: bool, search: &str) -> HashMap<String, TailscalePeer> {
    let needle = search.trim().to_lowercase();
    let hit = |s: &str| s.to_lowercase().contains(&needle);
    peers
        .into_iter()
        .filter(|(_, p)| !online_only || p.online == Some(true))
        .filter(|(_, p)| {
            needle.is_empty()
                || hit(&p.host_name)
                || hit(&p.dns_name)
                || hit(&p.os)
                || p.tailscale_ips.iter().flatten().any(|ip| hit(ip))
                || p.tags.iter().flatten().any(|t| hit(t))
        })
        .collect()
}

/// Whether text is already something `tailscale whois` accepts: an IP address, with or without a port.
pub fn is_address(target: &str) -> bool {
    target.parse::<std::net::IpAddr>().is_ok() || target.parse::<std::net::SocketAddr>().is_ok()
}

/// The Tailscale address of the device a name refers to: its full or short MagicDNS name first (unique in a
/// tailnet), then its host name when only one device has it.
pub fn address_of(status: &TailscaleStatus, name: &str) -> Result<String, String> {
    let wanted = name.trim().trim_end_matches('.').to_lowercase();
    let devices: Vec<&TailscalePeer> = status.self_node.iter().chain(status.peer.iter().flat_map(|p| p.values())).collect();
    let dns = |p: &TailscalePeer| p.dns_name.trim_end_matches('.').to_lowercase();
    let mut hits: Vec<&&TailscalePeer> = devices.iter().filter(|p| dns(p) == wanted || dns(p).split('.').next() == Some(wanted.as_str())).collect();
    if hits.is_empty() {
        hits = devices.iter().filter(|p| p.host_name.to_lowercase() == wanted).collect();
    }
    match hits.as_slice() {
        [one] => one.tailscale_ips.iter().flatten().next().cloned().ok_or_else(|| format!("'{name}' has no Tailscale address")),
        [] => Err(format!("No device called '{name}' was found; list_peers shows the devices.")),
        _ => Err(format!("More than one device is called '{name}'; use its address or MagicDNS name.")),
    }
}

/// The network report as an agent reads it: relay latency in milliseconds with region names, nearest first,
/// in place of the client's maps of region ids to nanoseconds.
pub fn netcheck_view(report: &NetcheckResult, regions: &[DerpRegion]) -> Value {
    let mut relays: Vec<(f64, Value)> = report
        .region_latency
        .iter()
        .flatten()
        .filter_map(|(id, ns)| {
            let ns = ns.as_f64().filter(|n| *n > 0.0)?;
            let id: i64 = id.parse().ok()?;
            let region = regions.iter().find(|r| r.id == id);
            let ms = (ns / 100_000.0).round() / 10.0;
            Some((ms, json!({ "id": id, "code": region.map(|r| r.code.as_str()), "name": region.map(|r| r.name.as_str()), "latency_ms": ms })))
        })
        .collect();
    relays.sort_by(|a, b| a.0.total_cmp(&b.0));
    let nearest = report.preferred_derp.and_then(|id| regions.iter().find(|r| r.id == i64::from(id))).map(|r| r.name.clone());
    json!({
        "udp": report.udp,
        "ipv4": report.ipv4,
        "ipv6": report.ipv6,
        "nat_varies_by_destination": report.mapping_varies_by_dest_ip,
        "hairpinning": report.hairpinning,
        "nearest_relay": nearest,
        "relays": relays.into_iter().map(|(_, v)| v).collect::<Vec<_>>()
    })
}

/// The largest file an agent may send.
const MAX_SEND_BYTES: u64 = 256 * 1024 * 1024;

/// A file that passed `sendable_file`.
#[derive(Debug)]
pub struct SendableFile {
    pub path: String,
    pub name: String,
    pub bytes: u64,
}

/// Whether an agent may send this file: a regular file in the person's home folder, reached through no hidden or
/// app-data folder (that is where keys, tokens and browser profiles live). Links are followed first, so a link
/// cannot lead out. A guard against mistakes, like the other agent rules, not a sandbox.
pub fn sendable_file(path: &str, home: Option<&Path>) -> Result<SendableFile, String> {
    let asked = Path::new(path);
    if !asked.is_absolute() {
        return Err("Give the full path of the file.".to_string());
    }
    let home = home.and_then(|h| h.canonicalize().ok()).ok_or("The home folder could not be found, so no file can be sent.")?;
    let real = asked.canonicalize().map_err(|_| "That file does not exist or cannot be read.".to_string())?;
    let inside = real.strip_prefix(&home).map_err(|_| "Only files inside the person's home folder can be sent.".to_string())?;
    let private = inside.components().any(|c| {
        let part = c.as_os_str().to_string_lossy();
        part.starts_with('.') || part.eq_ignore_ascii_case("AppData") || (cfg!(target_os = "macos") && part.eq_ignore_ascii_case("Library"))
    });
    if private {
        return Err("Hidden files and app data cannot be sent by an agent. The person can send it in the app.".to_string());
    }
    let meta = std::fs::metadata(&real).map_err(|_| "That file cannot be read.".to_string())?;
    if !meta.is_file() {
        return Err("Only a single regular file can be sent, not a folder.".to_string());
    }
    if meta.len() > MAX_SEND_BYTES {
        return Err("Files over 256 MB cannot be sent by an agent. The person can send it in the app.".to_string());
    }
    let text = real.to_str().ok_or("The file's path has characters that cannot be passed on.")?;
    Ok(SendableFile {
        // Windows spells a resolved path `\\?\C:\...`, which not every program accepts.
        path: text.strip_prefix(r"\\?\").unwrap_or(text).to_string(),
        name: real.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        bytes: meta.len(),
    })
}

/// This device's preferences in plain terms (no key material is ever in `TailscalePrefs`).
pub fn prefs_view(prefs: &TailscalePrefs) -> Value {
    let (subnets, exit) = split_routes(prefs.advertise_routes.as_deref().unwrap_or(&[]));
    json!({
        "wants_to_be_connected": prefs.want_running.unwrap_or(false),
        "logged_out": prefs.logged_out.unwrap_or(false),
        "accept_routes": prefs.route_all.unwrap_or(false),
        "accept_dns": prefs.corp_dns.unwrap_or(false),
        "subnet_routes": subnets,
        "advertise_exit_node": exit,
        "exit_node": prefs.exit_node_ip.clone().filter(|s| !s.is_empty()).or_else(|| prefs.exit_node_id.clone().filter(|s| !s.is_empty())),
        "exit_node_allow_lan_access": prefs.exit_node_allow_lan_access.unwrap_or(false),
        "shields_up": prefs.shields_up.unwrap_or(false),
        "ssh": prefs.run_ssh.unwrap_or(false),
        "web_client": prefs.run_web_client.unwrap_or(false),
        "hostname": prefs.hostname.clone().filter(|s| !s.is_empty()),
        "operator": prefs.operator_user.clone().filter(|s| !s.is_empty()),
        "settable_through_agents": SETTABLE,
    })
}

/// Subnet routes and exit nodes as seen from this device: what it offers, and which peers route.
pub fn routes_view(status: &TailscaleStatus, prefs: &TailscalePrefs) -> Value {
    let (subnets, exit) = split_routes(prefs.advertise_routes.as_deref().unwrap_or(&[]));
    let granted = status
        .self_node
        .as_ref()
        .and_then(|s| s.primary_routes.clone())
        .unwrap_or_default();
    let mut routers: Vec<Value> = status
        .peer
        .iter()
        .flat_map(|m| m.values())
        .filter(|p| p.primary_routes.as_ref().is_some_and(|r| !r.is_empty()) || p.exit_node_option.unwrap_or(false))
        .map(|p| {
            json!({
                "name": p.host_name,
                "ip": p.tailscale_ips.as_ref().and_then(|v| v.first()).cloned(),
                "online": p.online.unwrap_or(false),
                "subnet_routes": p.primary_routes.clone().unwrap_or_default(),
                "offers_exit_node": p.exit_node_option.unwrap_or(false),
                "is_my_exit_node": p.exit_node.unwrap_or(false),
            })
        })
        .collect();
    routers.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    json!({
        "accepting_routes_from_others": prefs.route_all.unwrap_or(false),
        "this_device": {
            "advertised_subnet_routes": subnets,
            "advertises_exit_node": exit,
            "granted_by_control_server": granted,
            "note": "Advertised routes and exit-node offers only take effect once approved in the admin console. 'granted_by_control_server' is what the control server reports for this device."
        },
        "routers": routers,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peers_can_be_narrowed_down() {
        let peers = crate::insights::tests::status("Running", None, true).peer.unwrap();
        assert_eq!(filter_peers(peers.clone(), false, "").len(), 4);
        assert_eq!(filter_peers(peers.clone(), true, "").len(), 3);
        assert_eq!(filter_peers(peers.clone(), false, "RELAY").len(), 1);
        assert_eq!(filter_peers(peers.clone(), true, "windows").len(), 0, "both conditions apply");
    }

    #[test]
    fn only_ordinary_files_in_the_home_folder_can_be_sent() {
        use std::path::PathBuf;
        let root = std::env::temp_dir().join(format!("tsm-send-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let home = root.join("home");
        std::fs::create_dir_all(home.join("docs")).unwrap();
        std::fs::create_dir_all(home.join(".ssh")).unwrap();
        std::fs::create_dir_all(home.join("AppData")).unwrap();
        for f in ["home/docs/a b.txt", "home/.ssh/id", "home/.env", "home/AppData/x", "outside.txt"] {
            std::fs::write(root.join(f), "hey").unwrap();
        }
        let send = |p: PathBuf| sendable_file(p.to_str().unwrap(), Some(&home));
        let ok = send(home.join("docs").join("a b.txt")).unwrap();
        assert_eq!((ok.name.as_str(), ok.bytes), ("a b.txt", 3));
        assert!(!ok.path.starts_with(r"\\?\"), "{}", ok.path);
        for (bad, why) in [(home.join(".ssh/id"), "Hidden"), (home.join(".env"), "Hidden"), (home.join("AppData/x"), "Hidden"), (root.join("outside.txt"), "home folder"), (home.join("docs/../../outside.txt"), "home folder"), (home.join("docs"), "regular file"), (home.join("nope"), "does not exist")] {
            let e = send(bad.clone()).unwrap_err();
            assert!(e.contains(why), "{}: {e}", bad.display());
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(home.join(".ssh/id"), home.join("docs/link")).unwrap();
            assert!(send(home.join("docs/link")).unwrap_err().contains("Hidden"), "a link does not get around the rule");
        }
        assert!(sendable_file("docs/a.txt", Some(&home)).unwrap_err().contains("full path"));
        assert!(sendable_file(root.to_str().unwrap(), None).unwrap_err().contains("home folder"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    fn prefs(v: Value) -> TailscalePrefs {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn cidr_validation_is_strict_and_helpful() {
        assert_eq!(normalize_cidr(" 192.168.122.0/24 ").unwrap(), "192.168.122.0/24");
        assert_eq!(normalize_cidr("fd7a:115c::/48").unwrap(), "fd7a:115c::/48");
        assert!(normalize_cidr("192.168.1.5/24").unwrap_err().contains("192.168.1.0/24"));
        assert!(normalize_cidr("10.0.0.0/33").unwrap_err().contains("at most 32"));
        assert!(normalize_cidr("10.0.0.0").unwrap_err().contains("CIDR"));
        assert!(normalize_cidr("nonsense/24").unwrap_err().contains("invalid address"));
        assert!(normalize_cidr("10.0.0.0/x").unwrap_err().contains("prefix"));
        assert!(normalize_cidr("0.0.0.0/0").unwrap_err().contains("advertise_exit_node"));
        assert!(normalize_cidr("--help/24").is_err());
        assert!(normalize_cidr("10.0.0.1/32").is_ok());
        assert!(normalize_cidr("fe80::1/128").is_ok());
    }

    #[test]
    fn intent_accepts_only_the_allowlist() {
        let i = Intent::parse(&json!({"accept_routes": true, "subnet_routes": ["10.1.0.0/16", "10.0.0.0/24", "10.1.0.0/16"]})).unwrap();
        assert_eq!(i.accept_routes, Some(true));
        assert_eq!(i.subnet_routes.as_deref(), Some(&["10.0.0.0/24".to_string(), "10.1.0.0/16".to_string()][..]));
        assert_eq!(i.touched(), vec!["accept_routes", "subnet_routes"]);

        for blocked in ["ssh", "webclient", "hostname", "auto_update", "operator", "exit_node", "auth_key"] {
            let err = Intent::parse(&json!({ (blocked): true })).unwrap_err();
            assert!(err.contains("cannot be changed through the agent interface"), "{blocked}: {err}");
        }
        assert!(Intent::parse(&json!({})).unwrap_err().contains("Nothing to change"));
        assert!(Intent::parse(&json!([1])).is_err());
        assert!(Intent::parse(&json!({"accept_routes": "yes"})).unwrap_err().contains("true or false"));
        assert!(Intent::parse(&json!({"subnet_routes": "10.0.0.0/24"})).unwrap_err().contains("list"));
        assert!(Intent::parse(&json!({"subnet_routes": [5]})).is_err());
        assert!(Intent::parse(&json!({"subnet_routes": ["0.0.0.0/0"]})).is_err());
        let too_many: Vec<String> = (0..65).map(|i| format!("10.{i}.0.0/16")).collect();
        assert!(Intent::parse(&json!({ "subnet_routes": too_many })).unwrap_err().contains("at most 64"));
    }

    #[test]
    fn approval_is_flagged_only_when_something_is_offered() {
        assert!(Intent::parse(&json!({"subnet_routes": ["10.0.0.0/24"]})).unwrap().needs_admin_approval());
        assert!(Intent::parse(&json!({"advertise_exit_node": true})).unwrap().needs_admin_approval());
        assert!(!Intent::parse(&json!({"subnet_routes": []})).unwrap().needs_admin_approval());
        assert!(!Intent::parse(&json!({"advertise_exit_node": false})).unwrap().needs_admin_approval());
        assert!(!Intent::parse(&json!({"accept_routes": true})).unwrap().needs_admin_approval());
    }

    #[test]
    fn subnet_changes_keep_an_existing_exit_node_offer() {
        let current = prefs(json!({"AdvertiseRoutes": ["10.0.0.0/24", "0.0.0.0/0", "::/0"]}));
        let i = Intent::parse(&json!({"subnet_routes": ["192.168.122.0/24"]})).unwrap();
        let o = set_options(&i, &current);
        assert_eq!(o.advertise_routes.as_deref(), Some("192.168.122.0/24,0.0.0.0/0,::/0"));
        assert_eq!(o.advertise_exit_node, None);
    }

    #[test]
    fn exit_offer_can_be_changed_together_with_subnets_or_alone() {
        let current = prefs(json!({"AdvertiseRoutes": ["10.0.0.0/24", "0.0.0.0/0", "::/0"]}));
        let off = set_options(&Intent::parse(&json!({"subnet_routes": ["10.0.0.0/24"], "advertise_exit_node": false})).unwrap(), &current);
        assert_eq!(off.advertise_routes.as_deref(), Some("10.0.0.0/24"));
        assert_eq!(off.advertise_exit_node, Some(false));

        let none_yet = prefs(json!({}));
        let on = set_options(&Intent::parse(&json!({"subnet_routes": [], "advertise_exit_node": true})).unwrap(), &none_yet);
        assert_eq!(on.advertise_routes.as_deref(), Some("0.0.0.0/0,::/0"));
        assert_eq!(on.advertise_exit_node, Some(true));

        let alone = set_options(&Intent::parse(&json!({"advertise_exit_node": true})).unwrap(), &none_yet);
        assert_eq!(alone.advertise_routes, None);
        assert_eq!(alone.advertise_exit_node, Some(true));
    }

    #[test]
    fn an_empty_list_clears_subnets_but_keeps_the_exit_offer() {
        let current = prefs(json!({"AdvertiseRoutes": ["10.0.0.0/24", "0.0.0.0/0", "::/0"]}));
        let o = set_options(&Intent::parse(&json!({"subnet_routes": []})).unwrap(), &current);
        assert_eq!(o.advertise_routes.as_deref(), Some("0.0.0.0/0,::/0"));
        let none = prefs(json!({"AdvertiseRoutes": ["10.0.0.0/24"]}));
        let o = set_options(&Intent::parse(&json!({"subnet_routes": []})).unwrap(), &none);
        assert_eq!(o.advertise_routes.as_deref(), Some(""));
    }

    #[test]
    fn plain_flags_pass_straight_through() {
        let o = set_options(&Intent::parse(&json!({"accept_routes": true, "shields_up": false, "accept_dns": true, "exit_node_allow_lan_access": true})).unwrap(), &prefs(json!({})));
        assert_eq!((o.accept_routes, o.shields_up, o.accept_dns, o.exit_node_allow_lan_access), (Some(true), Some(false), Some(true), Some(true)));
        assert_eq!(o.advertise_routes, None);
        assert_eq!(o.ssh, None);
        assert_eq!(o.hostname, None);
    }

    #[test]
    fn read_back_reports_what_did_not_stick() {
        let i = Intent::parse(&json!({"accept_routes": true, "subnet_routes": ["10.0.0.0/24"], "advertise_exit_node": false})).unwrap();
        let good = prefs(json!({"RouteAll": true, "AdvertiseRoutes": ["10.0.0.0/24"]}));
        assert!(mismatches(&i, &good).is_empty());
        let bad = prefs(json!({"RouteAll": false, "AdvertiseRoutes": ["10.0.0.0/24", "0.0.0.0/0", "::/0"]}));
        let m = mismatches(&i, &bad);
        assert_eq!(m.len(), 2, "{m:?}");
        assert!(m[0].contains("accept_routes"));
        assert!(m[1].contains("advertise_exit_node"));
        let wrong_subnets = prefs(json!({"RouteAll": true, "AdvertiseRoutes": ["172.16.0.0/12"]}));
        assert!(mismatches(&i, &wrong_subnets)[0].contains("subnet_routes"));
    }

    #[test]
    fn prefs_view_is_plain_and_splits_routes() {
        let v = prefs_view(&prefs(json!({
            "RouteAll": true, "CorpDNS": false, "WantRunning": true, "ShieldsUp": false, "RunSSH": true,
            "AdvertiseRoutes": ["192.168.122.0/24", "::/0", "0.0.0.0/0"], "ExitNodeIP": "100.1.2.3", "Hostname": "laptop"
        })));
        assert_eq!(v["accept_routes"], true);
        assert_eq!(v["subnet_routes"], json!(["192.168.122.0/24"]));
        assert_eq!(v["advertise_exit_node"], true);
        assert_eq!(v["exit_node"], "100.1.2.3");
        assert_eq!(v["ssh"], true);
        assert_eq!(v["hostname"], "laptop");
        assert_eq!(v["operator"], Value::Null);
        assert_eq!(v["settable_through_agents"], json!(SETTABLE));
    }

    #[test]
    fn routes_view_lists_routers_sorted_and_this_devices_offer() {
        let status: TailscaleStatus = serde_json::from_value(json!({
            "BackendState": "Running",
            "Self": {"ID": "s", "PublicKey": "k", "HostName": "laptop", "DNSName": "laptop.t.ts.net.", "OS": "linux", "PrimaryRoutes": ["10.9.0.0/24"]},
            "Peer": {
                "a": {"ID": "a", "PublicKey": "ka", "HostName": "zeta", "DNSName": "zeta.t.ts.net.", "OS": "linux", "TailscaleIPs": ["100.64.0.2"], "Online": true, "PrimaryRoutes": ["192.168.122.0/24"]},
                "b": {"ID": "b", "PublicKey": "kb", "HostName": "alpha", "DNSName": "alpha.t.ts.net.", "OS": "linux", "TailscaleIPs": ["100.64.0.3"], "Online": false, "ExitNodeOption": true, "ExitNode": true},
                "c": {"ID": "c", "PublicKey": "kc", "HostName": "plain", "DNSName": "plain.t.ts.net.", "OS": "linux", "Online": true}
            }
        })).unwrap();
        let p = prefs(json!({"RouteAll": true, "AdvertiseRoutes": ["10.9.0.0/24"]}));
        let v = routes_view(&status, &p);
        assert_eq!(v["accepting_routes_from_others"], true);
        assert_eq!(v["this_device"]["advertised_subnet_routes"], json!(["10.9.0.0/24"]));
        assert_eq!(v["this_device"]["granted_by_control_server"], json!(["10.9.0.0/24"]));
        let routers = v["routers"].as_array().unwrap();
        assert_eq!(routers.len(), 2);
        assert_eq!(routers[0]["name"], "alpha");
        assert_eq!(routers[0]["is_my_exit_node"], true);
        assert_eq!(routers[1]["name"], "zeta");
        assert_eq!(routers[1]["subnet_routes"], json!(["192.168.122.0/24"]));
    }

    #[test]
    fn a_device_name_is_turned_into_its_address() {
        let device = |host: &str, dns: &str, ip: &str| TailscalePeer { host_name: host.into(), dns_name: dns.into(), tailscale_ips: Some(vec![ip.into()]), ..Default::default() };
        let status = TailscaleStatus {
            self_node: Some(device("laptop", "laptop.tail.ts.net.", "100.64.0.1")),
            peer: Some([("a".to_string(), device("NAS", "nas.tail.ts.net.", "100.64.0.2")), ("b".to_string(), device("pi", "pi.tail.ts.net.", "100.64.0.3")), ("c".to_string(), device("pi", "pi-1.tail.ts.net.", "100.64.0.4"))].into()),
            ..Default::default()
        };
        for name in ["nas", "NAS", "nas.tail.ts.net", "nas.tail.ts.net."] {
            assert_eq!(address_of(&status, name).unwrap(), "100.64.0.2", "{name}");
        }
        assert_eq!(address_of(&status, "laptop").unwrap(), "100.64.0.1", "this computer counts too");
        assert_eq!(address_of(&status, "pi").unwrap(), "100.64.0.3", "the MagicDNS name wins over a shared host name");
        assert_eq!(address_of(&status, "pi-1").unwrap(), "100.64.0.4");
        assert!(address_of(&status, "ghost").unwrap_err().contains("No device"));
        assert!(is_address("100.64.0.2") && is_address("100.64.0.2:443") && is_address("fd7a::1") && !is_address("nas"));
    }

    #[test]
    fn relay_latency_reads_in_milliseconds_nearest_first() {
        let report = NetcheckResult { udp: Some(true), preferred_derp: Some(2), region_latency: Some([("1".to_string(), json!(72_788_191)), ("2".to_string(), json!(30_579_373)), ("9".to_string(), json!(0))].into()), ..Default::default() };
        let regions = [DerpRegion { id: 1, code: "nyc".into(), name: "New York City".into() }, DerpRegion { id: 2, code: "sfo".into(), name: "San Francisco".into() }];
        let v = netcheck_view(&report, &regions);
        assert_eq!(v["nearest_relay"], "San Francisco");
        assert_eq!(v["relays"].as_array().unwrap().len(), 2, "a region that did not answer is left out");
        assert_eq!((v["relays"][0]["code"].as_str(), v["relays"][0]["latency_ms"].as_f64()), (Some("sfo"), Some(30.6)));
        assert_eq!(v["relays"][1]["latency_ms"].as_f64(), Some(72.8));
    }
}
