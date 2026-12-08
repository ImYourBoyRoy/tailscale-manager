// ./src-tauri/src/dns.rs
/*
 * DNS status and query tools (`tailscale dns status`, `tailscale dns query`).
 *
 * The client labels both commands as preliminary and says the output may change, so everything
 * here is defensive:
 *  - the status is read as JSON first (`--json`, the more stable form) and as the human text second,
 *    and when neither can be understood the raw text is returned instead of an error;
 *  - parsing is pure (no I/O) and unit-tested against fixtures written from real output;
 *  - the name and record type of a query are validated strictly before they become CLI arguments.
 *
 * Both commands only read, so they never need elevation (see `is_read_only` in tailscale.rs).
 */

use crate::debug_logger::DebugLogger;
use crate::tailscale::TailscaleCli;
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;
use tauri::AppHandle;

/// Record types `tailscale dns query` documents; anything else is refused.
pub const RECORD_TYPES: [&str; 8] = ["A", "AAAA", "CNAME", "MX", "NS", "PTR", "SRV", "TXT"];

const MAX_NAME_LEN: usize = 253;
/// Keeps one huge response from flooding the UI or an agent's context.
const MAX_RAW_CHARS: usize = 20_000;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct SplitRoute {
    pub domain: String,
    pub resolvers: Vec<String>,
}

/// What the DNS card shows. Fields the output did not contain stay `None` or empty.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct DnsStatus {
    /// "json", "text" or "raw" (nothing could be understood; only `raw` is meaningful).
    pub source: String,
    /// This device uses Tailscale DNS (`--accept-dns`).
    pub tailscale_dns: Option<bool>,
    pub magic_dns: Option<bool>,
    pub magic_dns_suffix: Option<String>,
    pub self_dns_name: Option<String>,
    pub resolvers: Vec<String>,
    pub split_routes: Vec<SplitRoute>,
    pub fallback_resolvers: Vec<String>,
    pub search_domains: Vec<String>,
    /// The command's own output, kept for "show raw output".
    pub raw: String,
}

impl DnsStatus {
    fn understood(&self) -> bool {
        self.tailscale_dns.is_some()
            || self.magic_dns.is_some()
            || !self.resolvers.is_empty()
            || !self.split_routes.is_empty()
            || !self.fallback_resolvers.is_empty()
            || !self.search_domains.is_empty()
    }
}

fn cap(raw: &str) -> String {
    let t = raw.trim();
    if t.chars().count() <= MAX_RAW_CHARS {
        return t.to_string();
    }
    let head: String = t.chars().take(MAX_RAW_CHARS).collect();
    format!("{head}\n… (output shortened)")
}

fn raw_status(raw: &str) -> DnsStatus {
    DnsStatus { source: "raw".into(), raw: cap(raw), ..Default::default() }
}

fn addr_list(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|r| r.get("Addr").and_then(Value::as_str).or_else(|| r.as_str()))
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

fn string_list(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_str).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect())
        .unwrap_or_default()
}

/// Parses `tailscale dns status --json`. Returns `None` when the text is not a JSON object or holds nothing recognisable.
pub fn parse_status_json(raw: &str) -> Option<DnsStatus> {
    let v: Value = serde_json::from_str(raw.trim()).ok()?;
    let obj = v.as_object()?;
    let tailnet = obj.get("CurrentTailnet").filter(|t| t.is_object());
    let non_empty = |k: &str| tailnet.and_then(|t| t.get(k)).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);

    let mut routes: BTreeMap<String, Vec<String>> = BTreeMap::new();
    if let Some(map) = obj.get("SplitDNSRoutes").and_then(Value::as_object) {
        for (domain, resolvers) in map {
            routes.insert(domain.clone(), addr_list(Some(resolvers)));
        }
    }

    let status = DnsStatus {
        source: "json".into(),
        tailscale_dns: obj.get("TailscaleDNS").and_then(Value::as_bool),
        magic_dns: tailnet.and_then(|t| t.get("MagicDNSEnabled")).and_then(Value::as_bool),
        magic_dns_suffix: non_empty("MagicDNSSuffix"),
        self_dns_name: non_empty("SelfDNSName").map(|n| n.trim_end_matches('.').to_string()),
        resolvers: addr_list(obj.get("Resolvers")),
        split_routes: routes.into_iter().map(|(domain, resolvers)| SplitRoute { domain, resolvers }).collect(),
        fallback_resolvers: addr_list(obj.get("FallbackResolvers")),
        search_domains: string_list(obj.get("SearchDomains")),
        raw: cap(raw),
    };
    status.understood().then_some(status)
}

fn yes_no(word: &str) -> Option<bool> {
    let w = word.trim().trim_end_matches(['.', ',']).to_ascii_lowercase();
    match w.as_str() {
        "enabled" | "on" | "yes" | "true" => Some(true),
        "disabled" | "off" | "no" | "false" => Some(false),
        _ => None,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    None,
    Resolvers,
    Split,
    Fallback,
    Search,
}

fn section_of(line: &str) -> Option<Section> {
    let l = line.trim_end();
    if !l.ends_with(':') || l.starts_with(char::is_whitespace) {
        return None;
    }
    let l = l.to_ascii_lowercase();
    Some(if l.starts_with("resolvers") {
        Section::Resolvers
    } else if l.starts_with("split dns routes") {
        Section::Split
    } else if l.starts_with("fallback resolvers") {
        Section::Fallback
    } else if l.starts_with("search domains") {
        Section::Search
    } else {
        // Some other heading ("Nameservers IP Addresses:", "Certificate Domains:", ...): leave the sections we track.
        Section::None
    })
}

/// Parses the human-readable `tailscale dns status` text. Only the lines it recognises are used.
pub fn parse_status_text(raw: &str) -> Option<DnsStatus> {
    let mut st = DnsStatus { source: "text".into(), raw: cap(raw), ..Default::default() };
    let mut section = Section::None;
    let mut routes: BTreeMap<String, Vec<String>> = BTreeMap::new();

    for line in raw.lines() {
        let t = line.trim();
        if t.starts_with("===") {
            section = Section::None;
            continue;
        }
        if let Some(s) = section_of(line) {
            section = s;
            continue;
        }
        if let Some(v) = t.strip_prefix("Tailscale DNS:") {
            st.tailscale_dns = yes_no(v);
            continue;
        }
        if let Some(v) = t.strip_prefix("MagicDNS:") {
            let first = v.split_whitespace().next().unwrap_or("");
            st.magic_dns = yes_no(first);
            if let Some((_, tail)) = v.split_once("suffix =") {
                let suffix = tail.trim().trim_end_matches(')').trim();
                if !suffix.is_empty() {
                    st.magic_dns_suffix = Some(suffix.to_string());
                }
            }
            continue;
        }
        if let Some(rest) = t.strip_prefix("Other devices in your tailnet can reach this device at ") {
            let name = rest.trim().trim_end_matches('.');
            if !name.is_empty() {
                st.self_dns_name = Some(name.to_string());
            }
            continue;
        }
        if t.is_empty() {
            continue;
        }
        let Some(item) = t.strip_prefix("- ").map(str::trim).filter(|i| !i.is_empty()) else {
            continue;
        };
        match section {
            Section::Resolvers => st.resolvers.push(item.to_string()),
            Section::Fallback => st.fallback_resolvers.push(item.to_string()),
            Section::Search => st.search_domains.push(item.trim_end_matches('.').to_string()),
            Section::Split => {
                // "ts.net.                        -> 199.247.155.53"
                if let Some((domain, resolver)) = item.split_once("->") {
                    routes.entry(domain.trim().to_string()).or_default().push(resolver.trim().to_string());
                }
            }
            Section::None => {}
        }
    }
    st.split_routes = routes.into_iter().map(|(domain, resolvers)| SplitRoute { domain, resolvers }).collect();
    st.understood().then_some(st)
}

/// Reads the DNS status through `run`, which executes `tailscale <args>` and returns its output.
/// JSON first, text second, raw text last; an error only when the command itself cannot run.
pub async fn read_status<F, Fut>(run: F) -> Result<DnsStatus, String>
where
    F: Fn(Vec<String>) -> Fut,
    Fut: std::future::Future<Output = Result<String, String>>,
{
    let json_attempt = run(vec!["dns".into(), "status".into(), "--json".into()]).await;
    if let Ok(out) = &json_attempt
        && let Some(st) = parse_status_json(out)
    {
        return Ok(st);
    }
    match run(vec!["dns".into(), "status".into()]).await {
        Ok(out) => Ok(parse_status_text(&out).unwrap_or_else(|| raw_status(&out))),
        Err(text_err) => match json_attempt {
            // JSON printed something we could not use and the text form failed: show what the first one said.
            Ok(out) if !out.trim().is_empty() => Ok(raw_status(&out)),
            _ => Err(explain_unsupported(&text_err)),
        },
    }
}

/// `tailscale dns` needs 1.74 (status) and 1.76 (query); say so instead of showing a usage dump.
fn explain_unsupported(err: &str) -> String {
    let l = err.to_ascii_lowercase();
    if l.contains("unknown command") || l.contains("unknown subcommand") || l.contains("not a tailscale command") || l.contains("no such command") {
        "This Tailscale version has no `tailscale dns` command. Update Tailscale (DNS status needs 1.74, DNS queries 1.76).".to_string()
    } else {
        err.trim().to_string()
    }
}

// ---------------------------------------------------------------------------
// Queries
// ---------------------------------------------------------------------------

/// Validates a name for `tailscale dns query`: letters, digits, '.', '-' and '_' (service names such as
/// `_sip._tcp.example.com`), at most 253 characters, no leading '-' so it can never read as a flag.
pub fn validate_query_name(name: &str) -> Result<String, String> {
    let n = name.trim();
    if n.is_empty() {
        return Err("Enter a name to look up, for example example.com".to_string());
    }
    if n.len() > MAX_NAME_LEN {
        return Err(format!("The name is too long (at most {MAX_NAME_LEN} characters)"));
    }
    if n.starts_with('-') || n.starts_with('.') {
        return Err("A name cannot start with '-' or '.'".to_string());
    }
    if !n.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')) {
        return Err("Use only letters, digits, '.', '-' and '_' in the name".to_string());
    }
    if n.contains("..") {
        return Err("The name has an empty label ('..')".to_string());
    }
    Ok(n.to_string())
}

/// Validates the optional record type and returns it in canonical upper case.
pub fn validate_record_type(t: &str) -> Result<String, String> {
    let up = t.trim().to_ascii_uppercase();
    if RECORD_TYPES.contains(&up.as_str()) {
        Ok(up)
    } else {
        Err(format!("Record type must be one of {}", RECORD_TYPES.join(", ")))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct DnsAnswer {
    pub name: String,
    pub ttl: Option<u64>,
    /// "A", "AAAA", ... (the client's "TypeA" prefix removed).
    pub record_type: String,
    pub body: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct DnsQueryResult {
    /// "json", "text" or "raw".
    pub source: String,
    pub name: String,
    pub query_type: String,
    /// The response code without the client's "RCode" prefix (Success, NameError, ServerFailure, ...).
    pub response_code: String,
    /// The query was answered without error (response code Success).
    pub ok: bool,
    pub resolvers: Vec<String>,
    pub answers: Vec<DnsAnswer>,
    pub raw: String,
}

fn strip_prefix_ci<'a>(s: &'a str, prefix: &str) -> &'a str {
    if s.len() >= prefix.len() && s.is_char_boundary(prefix.len()) && s[..prefix.len()].eq_ignore_ascii_case(prefix) { &s[prefix.len()..] } else { s }
}

fn result_from(name: String, query_type: String, code: &str, resolvers: Vec<String>, answers: Vec<DnsAnswer>, source: &str, raw: &str) -> DnsQueryResult {
    let response_code = strip_prefix_ci(code.trim(), "RCode").to_string();
    DnsQueryResult { source: source.into(), name, query_type, ok: response_code == "Success", response_code, resolvers, answers, raw: cap(raw) }
}

/// Parses `tailscale dns query --json`.
pub fn parse_query_json(raw: &str) -> Option<DnsQueryResult> {
    let v: Value = serde_json::from_str(raw.trim()).ok()?;
    let obj = v.as_object()?;
    let code = obj.get("ResponseCode").and_then(Value::as_str)?;
    let answers = obj
        .get("Answers")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .map(|a| DnsAnswer {
                    name: a.get("Name").and_then(Value::as_str).unwrap_or("").to_string(),
                    ttl: a.get("TTL").and_then(Value::as_u64),
                    record_type: strip_prefix_ci(a.get("Type").and_then(Value::as_str).unwrap_or(""), "Type").to_string(),
                    body: a.get("Body").and_then(Value::as_str).unwrap_or("").to_string(),
                })
                .collect()
        })
        .unwrap_or_default();
    Some(result_from(
        obj.get("Name").and_then(Value::as_str).unwrap_or("").to_string(),
        obj.get("QueryType").and_then(Value::as_str).unwrap_or("").to_string(),
        code,
        addr_list(obj.get("Resolvers")),
        answers,
        "json",
        raw,
    ))
}

/// Parses the text form of `tailscale dns query`.
pub fn parse_query_text(raw: &str) -> Option<DnsQueryResult> {
    let mut name = String::new();
    let mut qtype = String::new();
    let mut code = None;
    let mut resolvers = Vec::new();
    let mut answers = Vec::new();
    let mut in_table = false;

    for line in raw.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("DNS query for \"")
            && let Some((n, tail)) = rest.split_once('"')
        {
            name = n.to_string();
            qtype = tail.trim().trim_start_matches('(').split(')').next().unwrap_or("").to_string();
        } else if let Some(c) = t.strip_prefix("Response code:") {
            code = Some(c.trim().to_string());
        } else if t.starts_with("----") {
            in_table = true;
        } else if in_table && !t.is_empty() {
            let cols: Vec<&str> = t.split_whitespace().collect();
            if cols.len() >= 4 {
                answers.push(DnsAnswer {
                    name: cols[0].to_string(),
                    ttl: cols[1].parse().ok(),
                    record_type: strip_prefix_ci(cols[3], "Type").to_string(),
                    body: cols[4..].join(" "),
                });
            }
        } else if let Some(r) = t.strip_prefix("- ") {
            resolvers.push(r.trim().to_string());
        }
    }
    let code = code?;
    Some(result_from(name, qtype, &code, resolvers, answers, "text", raw))
}

fn raw_query(name: &str, qtype: &str, raw: &str) -> DnsQueryResult {
    DnsQueryResult { source: "raw".into(), name: name.into(), query_type: qtype.into(), raw: cap(raw), ..Default::default() }
}

/// Runs one query through `run` (see `read_status`). The CLI is asked for JSON; a client that does
/// not know `--json` for this command is retried once in text form.
pub async fn run_query<F, Fut>(name: &str, record_type: Option<&str>, run: F) -> Result<DnsQueryResult, String>
where
    F: Fn(Vec<String>) -> Fut,
    Fut: std::future::Future<Output = Result<String, String>>,
{
    let name = validate_query_name(name)?;
    let qtype = match record_type.map(str::trim).filter(|t| !t.is_empty()) {
        Some(t) => Some(validate_record_type(t)?),
        None => None,
    };
    let shown_type = qtype.clone().unwrap_or_else(|| "A".to_string());
    let build = |json: bool| {
        let mut args: Vec<String> = vec!["dns".into(), "query".into()];
        if json {
            args.push("--json".into());
        }
        args.push(name.clone());
        if let Some(t) = &qtype {
            args.push(t.clone());
        }
        args
    };

    match run(build(true)).await {
        Ok(out) => Ok(parse_query_json(&out).or_else(|| parse_query_text(&out)).unwrap_or_else(|| raw_query(&name, &shown_type, &out))),
        Err(e) if e.contains("flag provided but not defined") => {
            let out = run(build(false)).await.map_err(|e| explain_unsupported(&e))?;
            Ok(parse_query_text(&out).unwrap_or_else(|| raw_query(&name, &shown_type, &out)))
        }
        Err(e) => Err(explain_unsupported(&e)),
    }
}

// ---------------------------------------------------------------------------
// CLI wiring (thin)
// ---------------------------------------------------------------------------

impl TailscaleCli {
    pub async fn dns_status(app: Option<&AppHandle>, logger: &DebugLogger) -> Result<DnsStatus, String> {
        read_status(|args: Vec<String>| async move {
            let refs: Vec<&str> = args.iter().map(String::as_str).collect();
            Self::run_cmd(&refs, app, logger).await
        })
        .await
    }

    pub async fn dns_query(name: &str, record_type: Option<&str>, app: Option<&AppHandle>, logger: &DebugLogger) -> Result<DnsQueryResult, String> {
        run_query(name, record_type, |args: Vec<String>| async move {
            let refs: Vec<&str> = args.iter().map(String::as_str).collect();
            Self::run_cmd(&refs, app, logger).await
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    // Real output of `tailscale dns status` (1.106.4) with a fictional tailnet.
    const TEXT_MAGIC_ON: &str = "\n=== 'Use Tailscale DNS' status ===\n\nTailscale DNS: enabled.\n\nTailscale is configured to handle DNS queries on this device.\nRun 'tailscale set --accept-dns=false' to revert to your system default DNS resolver.\n\n=== MagicDNS configuration ===\n\nThis is the DNS configuration provided by the coordination server to this device.\n\nMagicDNS: enabled tailnet-wide (suffix = tail-example.ts.net)\n\nOther devices in your tailnet can reach this device at laptop.tail-example.ts.net.\n\nResolvers (in preference order):\n  (no resolvers configured, system default will be used: see 'System DNS configuration' below)\n\nSplit DNS Routes:\n  - ts.net.                        -> 192.0.2.53\n  - ts.net.                        -> 2001:db8::53\n\nSearch Domains:\n  - tail-example.ts.net\n\n=== System DNS configuration ===\n\nThis is the DNS configuration that Tailscale believes your operating system is using.\n\n  (reading the system DNS configuration is not supported on this platform)\n\n[this is a preliminary version of this command; the output format may change in the future]\n";

    // Shaped like the output with a resolver, a fallback and MagicDNS off (assembled from the client's source).
    const TEXT_MAGIC_OFF: &str = "=== 'Use Tailscale DNS' status ===\n\nTailscale DNS: disabled.\n\nTailscale is not configured to handle DNS queries on this device.\n\n=== MagicDNS configuration ===\n\nMagicDNS: disabled tailnet-wide.\n\nResolvers (in preference order):\n  - 1.1.1.1\n  - 9.9.9.9\n\nSplit DNS Routes:\n  - corp.example.com.              -> 10.0.0.53\n  (no routes)\n\nFallback Resolvers:\n  - 8.8.8.8\n\nSearch Domains:\n  - corp.example.com\n  - lab.example.com\n\nNameservers IP Addresses:\n  - 1.1.1.1\n  - 9.9.9.9\n";

    const JSON_MAGIC_ON: &str = r#"{
      "TailscaleDNS": true,
      "CurrentTailnet": { "MagicDNSEnabled": true, "MagicDNSSuffix": "tail-example.ts.net", "SelfDNSName": "laptop.tail-example.ts.net." },
      "SplitDNSRoutes": { "ts.net.": [ { "Addr": "192.0.2.53" }, { "Addr": "2001:db8::53" } ] },
      "SearchDomains": [ "tail-example.ts.net" ],
      "ExitNodeFilteredSet": [ ".ts.net" ],
      "SystemDNSError": "not supported on this platform"
    }"#;

    const JSON_MAGIC_OFF: &str = r#"{
      "TailscaleDNS": false,
      "CurrentTailnet": { "MagicDNSEnabled": false },
      "Resolvers": [ { "Addr": "1.1.1.1" }, { "Addr": "https://dns.example/dq" } ],
      "SplitDNSRoutes": { "corp.example.com.": [ { "Addr": "10.0.0.53" } ], "lab.example.com.": [] },
      "FallbackResolvers": [ { "Addr": "8.8.8.8" } ],
      "SearchDomains": [ "corp.example.com", "lab.example.com" ]
    }"#;

    #[test]
    fn json_with_magicdns_on_and_split_dns() {
        let s = parse_status_json(JSON_MAGIC_ON).unwrap();
        assert_eq!(s.source, "json");
        assert_eq!(s.tailscale_dns, Some(true));
        assert_eq!(s.magic_dns, Some(true));
        assert_eq!(s.magic_dns_suffix.as_deref(), Some("tail-example.ts.net"));
        assert_eq!(s.self_dns_name.as_deref(), Some("laptop.tail-example.ts.net"));
        assert!(s.resolvers.is_empty());
        assert_eq!(s.split_routes, vec![SplitRoute { domain: "ts.net.".into(), resolvers: vec!["192.0.2.53".into(), "2001:db8::53".into()] }]);
        assert_eq!(s.search_domains, vec!["tail-example.ts.net"]);
    }

    #[test]
    fn json_with_magicdns_off_resolvers_and_fallback() {
        let s = parse_status_json(JSON_MAGIC_OFF).unwrap();
        assert_eq!((s.tailscale_dns, s.magic_dns), (Some(false), Some(false)));
        assert!(s.magic_dns_suffix.is_none());
        assert_eq!(s.resolvers, vec!["1.1.1.1", "https://dns.example/dq"]);
        assert_eq!(s.split_routes.len(), 2);
        assert!(s.split_routes[1].resolvers.is_empty());
        assert_eq!(s.fallback_resolvers, vec!["8.8.8.8"]);
        assert_eq!(s.search_domains.len(), 2);
    }

    #[test]
    fn text_with_magicdns_on_groups_split_routes_by_domain() {
        let s = parse_status_text(TEXT_MAGIC_ON).unwrap();
        assert_eq!(s.source, "text");
        assert_eq!((s.tailscale_dns, s.magic_dns), (Some(true), Some(true)));
        assert_eq!(s.magic_dns_suffix.as_deref(), Some("tail-example.ts.net"));
        assert_eq!(s.self_dns_name.as_deref(), Some("laptop.tail-example.ts.net"));
        assert!(s.resolvers.is_empty(), "the 'no resolvers' note is not a resolver");
        assert_eq!(s.split_routes.len(), 1);
        assert_eq!(s.split_routes[0].resolvers, vec!["192.0.2.53", "2001:db8::53"]);
        assert_eq!(s.search_domains, vec!["tail-example.ts.net"]);
        assert!(s.raw.contains("preliminary version"));
    }

    #[test]
    fn text_with_magicdns_off_resolvers_and_fallbacks() {
        let s = parse_status_text(TEXT_MAGIC_OFF).unwrap();
        assert_eq!((s.tailscale_dns, s.magic_dns), (Some(false), Some(false)));
        assert!(s.magic_dns_suffix.is_none());
        assert_eq!(s.resolvers, vec!["1.1.1.1", "9.9.9.9"]);
        assert_eq!(s.split_routes, vec![SplitRoute { domain: "corp.example.com.".into(), resolvers: vec!["10.0.0.53".into()] }]);
        assert_eq!(s.fallback_resolvers, vec!["8.8.8.8"]);
        assert_eq!(s.search_domains, vec!["corp.example.com", "lab.example.com"]);
    }

    #[test]
    fn unrecognisable_text_and_json_are_not_parsed() {
        assert!(parse_status_text("some future format\nwith nothing known").is_none());
        assert!(parse_status_text("").is_none());
        assert!(parse_status_json("not json").is_none());
        assert!(parse_status_json("[]").is_none());
        assert!(parse_status_json("{\"Something\": 1}").is_none());
    }

    #[test]
    fn long_output_is_capped() {
        let raw = format!("Tailscale DNS: enabled.\n{}", "x".repeat(MAX_RAW_CHARS * 2));
        assert!(parse_status_text(&raw).unwrap().raw.chars().count() < MAX_RAW_CHARS + 50);
    }

    type Calls = Arc<Mutex<Vec<Vec<String>>>>;

    fn runner(responses: Vec<Result<String, String>>) -> (impl Fn(Vec<String>) -> std::future::Ready<Result<String, String>>, Calls) {
        let calls: Calls = Arc::new(Mutex::new(Vec::new()));
        let queue = Arc::new(Mutex::new(responses.into_iter()));
        let c = calls.clone();
        (
            move |args: Vec<String>| {
                c.lock().unwrap().push(args);
                std::future::ready(queue.lock().unwrap().next().unwrap_or_else(|| Err("unexpected extra call".into())))
            },
            calls,
        )
    }

    #[tokio::test]
    async fn status_prefers_json_and_falls_back_to_text_then_raw() {
        let (run, calls) = runner(vec![Ok(JSON_MAGIC_ON.into())]);
        assert_eq!(read_status(run).await.unwrap().source, "json");
        assert_eq!(calls.lock().unwrap().len(), 1);

        // Client without --json for this command.
        let (run, calls) = runner(vec![Err("flag provided but not defined: -json".into()), Ok(TEXT_MAGIC_ON.into())]);
        assert_eq!(read_status(run).await.unwrap().source, "text");
        assert_eq!(calls.lock().unwrap()[1], vec!["dns", "status"]);

        // JSON changed shape, text is understood.
        let (run, _) = runner(vec![Ok("{\"V2\":{}}".into()), Ok(TEXT_MAGIC_OFF.into())]);
        assert_eq!(read_status(run).await.unwrap().source, "text");

        // Neither is understood: raw text, not an error.
        let (run, _) = runner(vec![Ok("???".into()), Ok("a completely new layout".into())]);
        let s = read_status(run).await.unwrap();
        assert_eq!((s.source.as_str(), s.raw.as_str()), ("raw", "a completely new layout"));
        assert!(!s.understood());
    }

    #[tokio::test]
    async fn status_errors_when_the_command_cannot_run() {
        let (run, _) = runner(vec![Err("unknown command dns".into()), Err("unknown command dns".into())]);
        let err = read_status(run).await.unwrap_err();
        assert!(err.contains("1.74"), "{err}");
        let (run, _) = runner(vec![Err("failed to connect to local Tailscale service".into()), Err("failed to connect to local Tailscale service".into())]);
        assert!(read_status(run).await.unwrap_err().contains("failed to connect"));
    }

    #[test]
    fn query_names_and_types_are_validated() {
        assert_eq!(validate_query_name(" example.com ").unwrap(), "example.com");
        assert!(validate_query_name("_sip._tcp.example.com").is_ok());
        assert!(validate_query_name("laptop.tail-example.ts.net.").is_ok());
        assert!(validate_query_name("1.0.0.100.in-addr.arpa").is_ok());
        for bad in ["", "  ", "-h", "--json", ".example.com", "a b", "a;b", "a$(id)", "a\"b", "exämple.com", "a..b", "a/b", "a:b", "a\nb"] {
            assert!(validate_query_name(bad).is_err(), "should reject {bad:?}");
        }
        assert!(validate_query_name(&"a".repeat(254)).is_err());
        assert_eq!(validate_record_type("aaaa").unwrap(), "AAAA");
        assert!(validate_record_type("ANY").is_err());
        assert!(validate_record_type("--json").is_err());
    }

    const QUERY_JSON: &str = r#"{
      "Name": "laptop.tail-example.ts.net", "QueryType": "A",
      "Resolvers": [ { "Addr": "192.0.2.53" }, { "Addr": "2001:db8::53" } ],
      "ResponseCode": "RCodeSuccess",
      "Answers": [ { "Name": "laptop.tail-example.ts.net.", "TTL": 5, "Class": "ClassINET", "Type": "TypeA", "Body": "100.64.0.1" } ]
    }"#;

    const QUERY_TEXT: &str = "DNS query for \"laptop.tail-example.ts.net\" (A) using internal resolver:\n\nMultiple resolvers available:\n  - 192.0.2.53\n  - 2001:db8::53\n\nResponse code: RCodeSuccess\n\nName                                            TTL  Class      Type   Body\n----                                            ---  -----      ----   ----\nlaptop.tail-example.ts.net.  5    ClassINET  TypeA  100.64.0.1\n";

    #[test]
    fn query_json_and_text_agree() {
        let j = parse_query_json(QUERY_JSON).unwrap();
        let t = parse_query_text(QUERY_TEXT).unwrap();
        for r in [&j, &t] {
            assert!(r.ok);
            assert_eq!(r.response_code, "Success");
            assert_eq!(r.query_type, "A");
            assert_eq!(r.resolvers, vec!["192.0.2.53", "2001:db8::53"]);
            assert_eq!(r.answers, vec![DnsAnswer { name: "laptop.tail-example.ts.net.".into(), ttl: Some(5), record_type: "A".into(), body: "100.64.0.1".into() }]);
        }
        assert_eq!((j.source.as_str(), t.source.as_str()), ("json", "text"));
    }

    #[test]
    fn failed_and_empty_queries_are_reported_not_hidden() {
        let fail = parse_query_json(r#"{"Name":"example.com","QueryType":"A","ResponseCode":"RCodeServerFailure"}"#).unwrap();
        assert!(!fail.ok && fail.answers.is_empty());
        assert_eq!(fail.response_code, "ServerFailure");
        let txt = parse_query_text("DNS query for \"example.com\" (AAAA) using internal resolver:\n\nMultiple resolvers available:\n\nResponse code: RCodeServerFailure\n\nNo answers were returned.\n").unwrap();
        assert!(!txt.ok);
        assert_eq!(txt.query_type, "AAAA");
        assert!(txt.resolvers.is_empty());
        assert!(parse_query_text("garbage").is_none());
        assert!(parse_query_json("{}").is_none());
    }

    #[test]
    fn txt_answers_keep_their_whole_body() {
        let r = parse_query_text("Response code: RCodeSuccess\n\nName TTL Class Type Body\n---- --- ----- ---- ----\nexample.com. 60 ClassINET TypeTXT v=spf1 -all\n").unwrap();
        assert_eq!(r.answers[0].body, "v=spf1 -all");
        assert_eq!(r.answers[0].record_type, "TXT");
    }

    #[tokio::test]
    async fn query_runs_validated_arguments_only() {
        let (run, calls) = runner(vec![Ok(QUERY_JSON.into())]);
        let r = run_query("laptop.tail-example.ts.net", Some("a"), run).await.unwrap();
        assert!(r.ok);
        assert_eq!(calls.lock().unwrap()[0], vec!["dns", "query", "--json", "laptop.tail-example.ts.net", "A"]);

        let (run, calls) = runner(vec![]);
        assert!(run_query("--help", None, run).await.is_err());
        let (run, _) = runner(vec![]);
        assert!(run_query("example.com", Some("--json"), run).await.is_err());
        assert!(calls.lock().unwrap().is_empty(), "nothing ran for refused input");

        // Old client: no --json for query. Retried once, in text form.
        let (run, calls) = runner(vec![Err("flag provided but not defined: -json".into()), Ok(QUERY_TEXT.into())]);
        let r = run_query("laptop.tail-example.ts.net", None, run).await.unwrap();
        assert_eq!(r.source, "text");
        assert_eq!(calls.lock().unwrap()[1], vec!["dns", "query", "laptop.tail-example.ts.net"]);

        // Unparseable output degrades to raw.
        let (run, _) = runner(vec![Ok("new format".into())]);
        let r = run_query("example.com", None, run).await.unwrap();
        assert_eq!((r.source.as_str(), r.raw.as_str(), r.query_type.as_str()), ("raw", "new format", "A"));
    }
}
