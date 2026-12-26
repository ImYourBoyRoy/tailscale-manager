//! How the MCP tools describe themselves to clients beyond name and arguments: a readable title, behaviour
//! hints (can it disrupt something, is it safe to repeat, does it reach outside this computer) and, for the
//! tools agents build on most, the shape of the result. Pure data plus the function that builds a result.

use serde_json::{Value, json};

/// Tools that stay hidden and refused until the person switches them on: they can move data off this computer.
pub const OPT_IN: [&str; 1] = ["send_file"];

/// (title, destructive, idempotent, open world). For read-only tools the first two are fixed by the protocol.
fn behaviour(name: &str) -> (&'static str, bool, bool, bool) {
    match name {
        "get_status" => ("Tailscale status", false, true, false),
        "list_peers" => ("List devices", false, true, false),
        "run_netcheck" => ("Network check", false, true, true),
        "get_logs" => ("Recent app log", false, true, false),
        "run_diagnostics" => ("Setup check", false, true, false),
        "get_derp_regions" => ("Relay regions", false, true, false),
        "get_lock_status" => ("Tailnet Lock status", false, true, false),
        "list_accounts" => ("List accounts", false, true, false),
        "get_prefs" => ("Device settings", false, true, false),
        "list_routes" => ("Routes and exit nodes", false, true, false),
        "whois" => ("Who owns an address", false, true, false),
        "ping" => ("Ping a device", false, true, true),
        "get_serve_status" => ("Sharing status", false, true, false),
        "get_serve_config" => ("Shared services", false, true, false),
        "suggest_exit_node" => ("Suggest an exit node", false, true, false),
        "get_dns_status" => ("DNS setup", false, true, false),
        "get_metrics" => ("Traffic counters", false, true, false),
        "list_drive_shares" => ("Shared folders", false, true, false),
        "dns_query" => ("Look up a name", false, true, true),
        "list_admin_devices" => ("Devices (admin API)", false, true, true),
        "get_policy" => ("Access policy", false, true, true),
        "validate_policy" => ("Validate a policy", false, true, true),
        "connect" => ("Connect Tailscale", false, true, true),
        // These can cut off connections that are in use, including the agent's own.
        "disconnect" => ("Disconnect Tailscale", true, true, false),
        "switch_account" => ("Switch account", true, true, true),
        "set_exit_node" => ("Set the exit node", true, true, true),
        "set_prefs" => ("Change device settings", true, true, true),
        "serve_proxy" => ("Share a local service", false, false, true),
        "serve_remove" => ("Stop sharing a service", true, false, true),
        "send_file" => ("Send a file to a device", true, false, true),
        "approve_routes" => ("Approve routes", false, true, true),
        "propose_policy" => ("Propose a policy change", false, false, true),
        _ => ("", true, false, true),
    }
}

/// The standard MCP `annotations` of a tool.
pub fn annotations(name: &str, read_only: bool) -> Value {
    let (title, destructive, idempotent, open_world) = behaviour(name);
    json!({
        "title": title,
        "readOnlyHint": read_only,
        "destructiveHint": destructive,
        "idempotentHint": idempotent,
        "openWorldHint": open_world,
    })
}

/// An object schema from `(field, type, description)`; `type` may be `a|null`. Nothing is marked required and
/// extra fields are allowed: a different Tailscale version may leave out or add fields.
fn object(fields: &[(&str, &str, &str)]) -> Value {
    let properties: serde_json::Map<String, Value> = fields
        .iter()
        .map(|(name, kind, text)| {
            let kinds: Vec<&str> = kind.split('|').collect();
            (name.to_string(), json!({ "type": kinds, "description": text }))
        })
        .collect();
    json!({ "type": "object", "properties": properties })
}

/// The shape of `structuredContent`, for the tools agents build on. The others return an object too, just undescribed.
pub fn output_schema(name: &str) -> Option<Value> {
    let list = |what: &'static str| object(&[("items", "array", what)]);
    Some(match name {
        "get_status" => object(&[
            ("BackendState", "string", "Running when connected; also Stopped, NeedsLogin, NeedsMachineAuth, Starting"),
            ("TailscaleIPs", "array|null", "This device's addresses"),
            ("Self", "object|null", "This device"),
            ("Health", "array|null", "Problems Tailscale reports, as text"),
            ("CurrentTailnet", "object|null", "Name, MagicDNSSuffix, MagicDNSEnabled"),
            ("Peer", "object|null", "The other devices, keyed by public key (see list_peers)"),
            ("Version", "string|null", "Client version"),
        ]),
        "get_prefs" => object(&[
            ("wants_to_be_connected", "boolean", "Tailscale is switched on"),
            ("logged_out", "boolean", "No account is signed in"),
            ("accept_routes", "boolean", "Uses subnet routes from other devices"),
            ("accept_dns", "boolean", "Uses the tailnet's DNS settings"),
            ("subnet_routes", "array", "Every range this device advertises"),
            ("advertise_exit_node", "boolean", "Offers itself as an exit node"),
            ("exit_node", "string|null", "Exit node in use (address or id)"),
            ("exit_node_allow_lan_access", "boolean", "Local network stays reachable while an exit node is used"),
            ("shields_up", "boolean", "Blocks incoming connections"),
            ("ssh", "boolean", "Tailscale SSH server"),
            ("settable_through_agents", "array", "The names set_prefs accepts"),
        ]),
        "ping" => object(&[
            ("latency_ms", "number|null", "Latency of the last reply; null when there was none"),
            ("path", "string|null", "direct or relay"),
            ("via", "string|null", "Address or relay that answered"),
            ("raw", "string", "The command's output"),
        ]),
        "run_diagnostics" => object(&[
            ("overall", "string", "The worst state: ok, info, warn or fail"),
            ("checks", "array", "Each with id, title, state, detail, and fix when there is something to do"),
            ("cli_path", "string", "The tailscale command in use"),
            ("cli_version", "string|null", "Its version"),
        ]),
        "get_metrics" => object(&[
            ("rx_bytes", "integer", "Bytes received since the Tailscale service started"),
            ("tx_bytes", "integer", "Bytes sent"),
            ("direct_percent", "number|null", "Share of all bytes that went directly, not through a relay"),
            ("paths", "array", "Per path: path, label, relayed, rx_bytes, tx_bytes, percent"),
            ("dropped", "array", "Dropped packets: direction, reason, packets, harmless"),
            ("health_warnings", "integer", "Health messages right now"),
            ("advertised_routes", "integer", "Routes this device offers"),
            ("approved_routes", "integer", "Of those, approved"),
        ]),
        "list_accounts" => list("Accounts: id, nickname, tailnet, account, selected (the connected one)"),
        "get_derp_regions" => list("Relay regions: id, code, name"),
        "suggest_exit_node" => object(&[("suggested_exit_node", "string|null", "Name to pass to set_exit_node; null when there is no suggestion")]),
        "send_file" => object(&[
            ("sent", "string", "Name of the file that was sent"),
            ("bytes", "integer", "Its size"),
            ("target", "string", "The device it went to"),
        ]),
        _ => return None,
    })
}

/// A tool result: readable JSON text for every client, and the same data as `structuredContent` for clients that
/// use it. The protocol wants an object there, so a list goes under `items`.
pub fn json_result(value: Value) -> Value {
    let text = serde_json::to_string_pretty(&value).unwrap_or_default();
    let structured = match value {
        Value::Object(_) => value,
        Value::Null => json!({}),
        Value::Array(_) => json!({ "items": value }),
        other => json!({ "value": other }),
    };
    json!({ "content": [{ "type": "text", "text": text }], "structuredContent": structured })
}

/// The result of a command that printed JSON itself; plain text stays text.
pub fn raw_result(text: &str) -> Value {
    match serde_json::from_str::<Value>(text) {
        Ok(v @ (Value::Object(_) | Value::Array(_))) => json_result(v),
        _ => json!({ "content": [{ "type": "text", "text": text.trim() }] }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp_server::tool_definitions;

    /// Enough of JSON Schema for the schemas above: every described field that is present has an allowed type.
    fn conforms(schema: &Value, value: &Value) -> Result<(), String> {
        let object = value.as_object().ok_or("not an object")?;
        for (name, field) in schema["properties"].as_object().unwrap() {
            let Some(v) = object.get(name) else { return Err(format!("'{name}' is described but missing")) };
            let ok = field["type"].as_array().unwrap().iter().any(|t| match t.as_str().unwrap() {
                "string" => v.is_string(),
                "boolean" => v.is_boolean(),
                "array" => v.is_array(),
                "object" => v.is_object(),
                "number" => v.is_number(),
                "integer" => v.is_u64() || v.is_i64(),
                "null" => v.is_null(),
                other => panic!("unknown type {other}"),
            });
            if !ok {
                return Err(format!("'{name}' has the wrong type: {v}"));
            }
        }
        Ok(())
    }

    fn structured<T: serde::Serialize>(v: T) -> Value {
        json_result(serde_json::to_value(v).unwrap())["structuredContent"].clone()
    }

    #[test]
    fn every_described_result_matches_what_the_code_really_returns() {
        let status = crate::insights::tests::status("Running", None, true);
        let empty: crate::tailscale::TailscalePrefs = serde_json::from_str("{}").unwrap();
        let diagnostics = crate::diagnostics::Diagnostics { checks: vec![], overall: crate::diagnostics::CheckState::Ok, cli_path: "tailscale".into(), cli_version: None };
        let samples = [
            ("get_status", structured(&status)),
            ("get_prefs", structured(crate::agent_tools::prefs_view(&empty))),
            ("ping", structured(crate::tailscale::parse_ping("pong from nas (100.64.0.2) via DERP(nyc) in 12ms"))),
            ("run_diagnostics", structured(&diagnostics)),
            ("get_metrics", structured(crate::metrics::parse(crate::metrics::tests::SAMPLE))),
            ("list_accounts", structured(vec![crate::accounts::Profile::default()])),
            ("get_derp_regions", structured(Vec::<crate::tailscale::DerpRegion>::new())),
            ("suggest_exit_node", structured(json!({ "suggested_exit_node": null }))),
            ("send_file", structured(json!({ "sent": "a.txt", "bytes": 3, "target": "nas" }))),
        ];
        for tool in tool_definitions().as_array().unwrap() {
            let name = tool["name"].as_str().unwrap();
            let sample = samples.iter().find(|(n, _)| *n == name);
            assert_eq!(tool.get("outputSchema").is_some(), sample.is_some(), "{name}: a described result needs a sample here");
            if let Some((_, value)) = sample {
                conforms(&tool["outputSchema"], value).unwrap_or_else(|e| panic!("{name}: {e}"));
            }
        }
    }

    #[test]
    fn every_tool_has_a_title_and_sensible_hints() {
        for tool in tool_definitions().as_array().unwrap() {
            let a = &tool["annotations"];
            assert!(!a["title"].as_str().unwrap().is_empty(), "{} has no entry in behaviour()", tool["name"]);
            assert!(!(a["readOnlyHint"] == true && a["destructiveHint"] == true), "{} cannot be both", tool["name"]);
        }
        assert_eq!(annotations("disconnect", false)["destructiveHint"], true);
    }

    #[test]
    fn results_are_always_an_object_and_keep_the_text() {
        let r = json_result(json!([1, 2]));
        assert_eq!(r["structuredContent"], json!({ "items": [1, 2] }));
        assert!(r["content"][0]["text"].as_str().unwrap().starts_with('['));
        assert_eq!(json_result(Value::Null)["structuredContent"], json!({}));
        assert_eq!(raw_result(r#"{"Enabled":false}"#)["structuredContent"]["Enabled"], false);
        assert!(raw_result("not json\n").get("structuredContent").is_none());
    }
}
