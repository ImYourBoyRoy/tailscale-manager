// ./src-tauri/src/control_server.rs
/*
 * Custom control servers (Headscale and similar).
 *
 * Self-hosters sign in with `tailscale login --login-server=<url>`. Everything the app has to decide
 * about that lives here as pure functions: whether a typed address is acceptable (strict: https, or
 * http only for a loopback development server), whether a server is Tailscale's own service, which
 * admin-console shortcuts make sense, why the live-view API credential does not apply, and which
 * printed link may be opened. The web layer only renders what these return.
 *
 * What is NOT verified here: behaviour against a real Headscale server (see docs/PLATFORM_TESTING.md).
 */

use serde::Serialize;
use std::net::Ipv6Addr;

/// The control server the client uses when none is given (shown by `tailscale debug prefs` as `ControlURL`).
pub const DEFAULT_CONTROL_URL: &str = "https://controlplane.tailscale.com";

/// Hosts that mean "Tailscale's own service": the current default and the historical login host.
const HOSTED_HOSTS: [&str; 2] = ["controlplane.tailscale.com", "login.tailscale.com"];

const MAX_URL_LEN: usize = 255;
const MAX_HOST_LEN: usize = 253;

/// A control server address split into the parts the rest of the code needs.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Parts {
    https: bool,
    /// Lower-case host; IPv6 literals keep their brackets.
    host: String,
    port: Option<u16>,
}

impl Parts {
    fn is_loopback(&self) -> bool {
        matches!(self.host.as_str(), "localhost" | "127.0.0.1" | "[::1]")
    }

    fn render(&self) -> String {
        let mut s = format!("{}://{}", if self.https { "https" } else { "http" }, self.host);
        if let Some(p) = self.port {
            s.push(':');
            s.push_str(&p.to_string());
        }
        s
    }
}

fn valid_label(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= 63
        && !label.starts_with('-')
        && !label.ends_with('-')
        && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

fn parse_parts(input: &str) -> Result<Parts, String> {
    let url = input.trim();
    if url.is_empty() {
        return Err("Enter the address of your control server, for example https://headscale.example.com".to_string());
    }
    if url.len() > MAX_URL_LEN {
        return Err(format!("The address is too long (at most {MAX_URL_LEN} characters)"));
    }
    if url.starts_with('-') {
        return Err("The address must start with https://".to_string());
    }
    if let Some(bad) = url.chars().find(|c| c.is_whitespace() || c.is_control()) {
        return Err(format!("The address must not contain spaces or control characters ({:?})", bad));
    }
    if !url.is_ascii() {
        return Err("Use the ASCII (punycode) form of the host name".to_string());
    }

    let lower = url.to_ascii_lowercase();
    let (https, rest) = if let Some(r) = lower.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = lower.strip_prefix("http://") {
        (false, r)
    } else {
        return Err("The address must start with https:// (http:// is only accepted for localhost development servers)".to_string());
    };

    let rest = rest.strip_suffix('/').unwrap_or(rest);
    if rest.contains('@') {
        return Err("The address must not contain a user name or password".to_string());
    }
    if rest.contains(['?', '#', '\\']) || rest.contains('/') {
        return Err("Give the server's base address only (no path, query or fragment), for example https://headscale.example.com".to_string());
    }

    // Split "host[:port]" (IPv6 literals are bracketed).
    let (host, port_text) = if let Some(after) = rest.strip_prefix('[') {
        let (inside, tail) = after.split_once(']').ok_or("Unbalanced [ ] in the address")?;
        inside.parse::<Ipv6Addr>().map_err(|_| "Invalid IPv6 address in the address".to_string())?;
        let port = match tail {
            "" => None,
            t => Some(t.strip_prefix(':').ok_or("Unexpected text after the IPv6 address")?),
        };
        (format!("[{inside}]"), port)
    } else {
        match rest.split_once(':') {
            Some((h, p)) => (h.to_string(), Some(p)),
            None => (rest.to_string(), None),
        }
    };

    if host.is_empty() {
        return Err("The address has no host name".to_string());
    }
    if !host.starts_with('[') && (host.len() > MAX_HOST_LEN || !host.split('.').all(valid_label)) {
        return Err("The host name is not valid (letters, digits, '-' and '.' only)".to_string());
    }
    let port = match port_text {
        None => None,
        Some(p) => {
            let n: u16 = p.parse().map_err(|_| "The port must be a number between 1 and 65535".to_string())?;
            if n == 0 {
                return Err("The port must be a number between 1 and 65535".to_string());
            }
            Some(n)
        }
    };

    let parts = Parts { https, host, port };
    if !parts.https && !parts.is_loopback() {
        return Err("http:// is only accepted for localhost, 127.0.0.1 and [::1]; use https:// for a real server".to_string());
    }
    Ok(parts)
}

/// Validates a control-server address typed by the user and returns its normalised form
/// (`scheme://host[:port]`, lower case, no trailing slash). The result is safe to hand to
/// `--login-server=` as one argument.
pub fn validate_login_server(input: &str) -> Result<String, String> {
    parse_parts(input).map(|p| p.render())
}

/// Lower-cases and strips a trailing slash from a `ControlURL` reported by the daemon. Empty means the default.
/// Anything the daemon reports is trusted for display, but never has to pass the strict input rules.
pub fn normalize_reported(url: &str) -> String {
    let t = url.trim().trim_end_matches('/').to_ascii_lowercase();
    if t.is_empty() { DEFAULT_CONTROL_URL.to_string() } else { t }
}

fn host_of(url: &str) -> String {
    let t = url.trim();
    let rest = t.split_once("://").map_or(t, |(_, r)| r);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let authority = authority.rsplit('@').next().unwrap_or("");
    if authority.starts_with('[') {
        return authority.split_once(']').map_or(authority, |(h, _)| h).trim_start_matches('[').to_ascii_lowercase();
    }
    authority.split(':').next().unwrap_or("").to_ascii_lowercase()
}

/// True when the address (or none at all) means Tailscale's own coordination service.
pub fn is_tailscale_hosted(url: &str) -> bool {
    let t = url.trim();
    t.is_empty() || HOSTED_HOSTS.contains(&host_of(t).as_str())
}

/// What the UI shows about the control server an account uses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ControlServer {
    /// False when it could not be determined (an account that was never connected while this app watched).
    pub known: bool,
    /// A server other than Tailscale's own service.
    pub custom: bool,
    /// Base address; empty when unknown.
    pub url: String,
    /// Host name (or IP) for display; empty when unknown.
    pub host: String,
}

/// Interprets a stored or reported control URL; `None` means it is not known.
pub fn describe(url: Option<&str>) -> ControlServer {
    match url {
        None => ControlServer { known: false, custom: false, url: String::new(), host: String::new() },
        Some(u) => {
            let url = normalize_reported(u);
            let custom = !is_tailscale_hosted(&url);
            ControlServer { known: true, custom, host: host_of(&url), url }
        }
    }
}

/// Tailscale admin-console shortcuts (only meaningful for Tailscale's own service).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AdminConsole {
    pub machines: String,
    pub acls: String,
    pub dns: String,
    pub keys: String,
}

/// The admin console links for an account, or `None` for a custom server: login.tailscale.com would
/// show a different tailnet (or none), and self-hosted servers have no equivalent web console of their own.
pub fn admin_console(server: &ControlServer) -> Option<AdminConsole> {
    if server.custom {
        return None;
    }
    let base = "https://login.tailscale.com/admin";
    Some(AdminConsole {
        machines: format!("{base}/machines"),
        acls: format!("{base}/acls"),
        dns: format!("{base}/dns"),
        keys: format!("{base}/settings/keys"),
    })
}

/// Why the Tailscale API live view cannot be used, or `None` when it can. The live view talks to
/// api.tailscale.com with a credential from the Tailscale admin console; a custom control server has neither.
pub fn live_view_blocked(server: &ControlServer) -> Option<String> {
    server.custom.then(|| {
        format!(
            "Live view uses the Tailscale API (api.tailscale.com), which does not manage devices on your own control server ({}). Switch to this account to see its devices; the app keeps a snapshot while it is connected.",
            server.host
        )
    })
}

/// The first URL in a line printed by `tailscale login|up`. `allow_http` is for a loopback development server only.
pub fn extract_sign_in_url(line: &str, allow_http: bool) -> Option<String> {
    let start = match (line.find("https://"), if allow_http { line.find("http://") } else { None }) {
        (Some(a), Some(b)) => a.min(b),
        (Some(a), None) => a,
        (None, Some(b)) => b,
        (None, None) => return None,
    };
    let candidate = line[start..].split_whitespace().next().unwrap_or("");
    (candidate.len() > "https://".len()).then(|| candidate.to_string())
}

/// Whether a printed sign-in link points at the server the user entered. A link that points
/// somewhere else is still shown (so the user can judge it) but is not opened automatically.
pub fn sign_in_link_matches(server_url: &str, link: &str) -> bool {
    let (a, b) = (host_of(server_url), host_of(link));
    !a.is_empty() && a == b
}

/// True for `http://` links to a loopback host: the one plain-http case the app opens (dev servers).
pub fn is_loopback_http(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("http://") && matches!(host_of(&lower).as_str(), "localhost" | "127.0.0.1" | "::1")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_and_normalises_good_addresses() {
        assert_eq!(validate_login_server("https://headscale.example.com").unwrap(), "https://headscale.example.com");
        assert_eq!(validate_login_server("  HTTPS://Headscale.Example.com/ ").unwrap(), "https://headscale.example.com");
        assert_eq!(validate_login_server("https://hs.example.com:8443").unwrap(), "https://hs.example.com:8443");
        assert_eq!(validate_login_server("https://192.0.2.10").unwrap(), "https://192.0.2.10");
        assert_eq!(validate_login_server("https://[2001:db8::1]:443").unwrap(), "https://[2001:db8::1]:443");
        assert_eq!(validate_login_server("http://localhost:8080").unwrap(), "http://localhost:8080");
        assert_eq!(validate_login_server("http://127.0.0.1:8080/").unwrap(), "http://127.0.0.1:8080");
        assert_eq!(validate_login_server("http://[::1]:8080").unwrap(), "http://[::1]:8080");
    }

    #[test]
    fn rejects_unsafe_or_malformed_addresses() {
        for bad in [
            "",
            "   ",
            "headscale.example.com",
            "ftp://hs.example.com",
            "http://hs.example.com",
            "http://192.168.1.5:8080",
            "https://user@hs.example.com",
            "https://user:pw@hs.example.com",
            "https://hs.example.com@evil.example",
            "https://hs.example.com/path",
            "https://hs.example.com?x=1",
            "https://hs.example.com#frag",
            "https://hs example.com",
            "https://hs.example.com\n--auth-key=x",
            "--login-server=https://x",
            "-https://hs.example.com",
            "https://",
            "https://:8080",
            "https://hs.example.com:0",
            "https://hs.example.com:99999",
            "https://hs.example.com:abc",
            "https://-bad.example.com",
            "https://bad_.example.com",
            "https://exämple.com",
            "https://[::1",
            "https://[nope]",
            "https://hs..example.com",
            "https://hs.example.com\\x",
        ] {
            assert!(validate_login_server(bad).is_err(), "should reject {bad:?}");
        }
        assert!(validate_login_server(&format!("https://{}.example.com", "a".repeat(250))).is_err(), "length cap");
        assert!(validate_login_server(&format!("https://{}.example.com", "a".repeat(64))).is_err(), "label cap");
    }

    #[test]
    fn recognises_tailscale_hosted_servers() {
        assert!(is_tailscale_hosted(""));
        assert!(is_tailscale_hosted("https://controlplane.tailscale.com"));
        assert!(is_tailscale_hosted("https://controlplane.tailscale.com/"));
        assert!(is_tailscale_hosted("https://login.tailscale.com"));
        assert!(!is_tailscale_hosted("https://headscale.example.com"));
        assert!(!is_tailscale_hosted("https://controlplane.tailscale.com.evil.example"));
        assert!(!is_tailscale_hosted("https://evil.example/login.tailscale.com"));
    }

    #[test]
    fn describes_reported_control_urls() {
        let unknown = describe(None);
        assert!(!unknown.known && !unknown.custom && unknown.url.is_empty());
        let default = describe(Some(""));
        assert!(default.known && !default.custom);
        assert_eq!(default.url, DEFAULT_CONTROL_URL);
        let hs = describe(Some("https://Headscale.Example.com:8443/"));
        assert!(hs.known && hs.custom);
        assert_eq!((hs.url.as_str(), hs.host.as_str()), ("https://headscale.example.com:8443", "headscale.example.com"));
        assert_eq!(describe(Some("http://[::1]:8080")).host, "::1");
    }

    #[test]
    fn admin_console_and_live_view_follow_the_server() {
        let hosted = describe(Some(DEFAULT_CONTROL_URL));
        assert!(admin_console(&hosted).unwrap().machines.starts_with("https://login.tailscale.com/admin/"));
        assert!(live_view_blocked(&hosted).is_none());
        // Unknown servers keep the Tailscale behaviour (the account was signed in before this app watched).
        assert!(admin_console(&describe(None)).is_some());
        let custom = describe(Some("https://hs.example.com"));
        assert!(admin_console(&custom).is_none());
        let why = live_view_blocked(&custom).unwrap();
        assert!(why.contains("hs.example.com") && why.contains("api.tailscale.com"));
    }

    #[test]
    fn extracts_sign_in_links() {
        assert_eq!(
            extract_sign_in_url("\tTo authenticate, visit: https://hs.example.com/register/mkey_abc123 ", false).as_deref(),
            Some("https://hs.example.com/register/mkey_abc123")
        );
        assert_eq!(extract_sign_in_url("http://localhost:8080/register/x", false), None);
        assert_eq!(extract_sign_in_url("visit http://localhost:8080/register/x", true).as_deref(), Some("http://localhost:8080/register/x"));
        assert_eq!(extract_sign_in_url("no link here", true), None);
        assert_eq!(extract_sign_in_url("https://", false), None);
    }

    #[test]
    fn links_must_match_the_entered_server_to_be_opened() {
        assert!(sign_in_link_matches("https://hs.example.com", "https://hs.example.com/register/x"));
        assert!(sign_in_link_matches("https://hs.example.com:8443", "https://HS.example.com/register/x"));
        assert!(!sign_in_link_matches("https://hs.example.com", "https://evil.example/register/x"));
        assert!(!sign_in_link_matches("https://hs.example.com", "https://hs.example.com.evil.example/x"));
    }

    #[test]
    fn plain_http_is_opened_for_loopback_only() {
        assert!(is_loopback_http("http://localhost:8080/register/x"));
        assert!(is_loopback_http("http://127.0.0.1:8080/x"));
        assert!(is_loopback_http("http://[::1]:8080/x"));
        assert!(!is_loopback_http("http://hs.example.com/x"));
        assert!(!is_loopback_http("http://localhost.evil.example/x"));
        assert!(!is_loopback_http("https://localhost/x"));
    }
}
