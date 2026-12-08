// ./src-tauri/src/clipboard.rs
/*
 * Puts a Tailscale IP address on the system clipboard from the tray, where no web view is focused (a hidden
 * window cannot use the browser clipboard API). No dependency: each OS ships a command-line tool for this
 * (macOS `pbcopy`, Windows `clip`, Linux `wl-copy`, `xclip` or `xsel`, whichever is installed). Only a valid IP
 * address is ever accepted, so nothing else can reach the clipboard or a command line through here.
 */

use crate::tailscale::new_command;
use std::net::IpAddr;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncWriteExt;

const TOOL_TIMEOUT: Duration = Duration::from_secs(3);

/// A clipboard tool and its fixed arguments.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tool {
    pub program: &'static str,
    pub args: &'static [&'static str],
}

/// Tools to try, in order, for an OS (`std::env::consts::OS` value) and display server.
pub fn tools_for(os: &str, wayland: bool) -> Vec<Tool> {
    const WL: Tool = Tool { program: "wl-copy", args: &[] };
    const XCLIP: Tool = Tool { program: "xclip", args: &["-selection", "clipboard"] };
    const XSEL: Tool = Tool { program: "xsel", args: &["--clipboard", "--input"] };
    match os {
        "macos" => vec![Tool { program: "pbcopy", args: &[] }],
        "windows" => vec![Tool { program: "clip", args: &[] }],
        _ if wayland => vec![WL, XCLIP, XSEL],
        _ => vec![XCLIP, XSEL, WL],
    }
}

/// The text to copy, validated: only an IP address passes.
pub fn checked_ip(text: &str) -> Result<String, String> {
    text.trim().parse::<IpAddr>().map(|ip| ip.to_string()).map_err(|_| "Only an IP address can be copied from the tray".to_string())
}

fn on_wayland() -> bool {
    std::env::var("WAYLAND_DISPLAY").is_ok_and(|v| !v.is_empty()) || std::env::var("XDG_SESSION_TYPE").is_ok_and(|v| v.eq_ignore_ascii_case("wayland"))
}

async fn run(tool: Tool, text: &str) -> Result<(), String> {
    let mut child = new_command(tool.program)
        .args(tool.args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("{}: {}", tool.program, e))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(text.as_bytes()).await.map_err(|e| format!("{}: {}", tool.program, e))?;
        // Dropping stdin closes it, which is what tells the tool the text is complete.
    }
    match tokio::time::timeout(TOOL_TIMEOUT, child.wait()).await {
        Ok(Ok(status)) if status.success() => Ok(()),
        Ok(Ok(status)) => Err(format!("{} exited with {}", tool.program, status)),
        Ok(Err(e)) => Err(format!("{}: {}", tool.program, e)),
        Err(_) => Err(format!("{} did not finish in time", tool.program)),
    }
}

/// Copies an IP address to the clipboard with the first tool that works.
pub async fn copy_ip(text: &str) -> Result<(), String> {
    let ip = checked_ip(text)?;
    let tools = tools_for(std::env::consts::OS, on_wayland());
    let mut last = String::new();
    for tool in &tools {
        match run(*tool, &ip).await {
            Ok(()) => return Ok(()),
            Err(e) => last = e,
        }
    }
    let names: Vec<&str> = tools.iter().map(|t| t.program).collect();
    Err(format!("No clipboard tool worked (tried {}); last error: {}", names.join(", "), last))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_order_per_platform() {
        assert_eq!(tools_for("macos", false)[0].program, "pbcopy");
        assert_eq!(tools_for("windows", false)[0].program, "clip");
        let wl: Vec<_> = tools_for("linux", true).iter().map(|t| t.program).collect();
        assert_eq!(wl, ["wl-copy", "xclip", "xsel"]);
        let x11: Vec<_> = tools_for("linux", false).iter().map(|t| t.program).collect();
        assert_eq!(x11, ["xclip", "xsel", "wl-copy"]);
        assert_eq!(tools_for("linux", false)[0].args, ["-selection", "clipboard"]);
    }

    #[test]
    fn only_ip_addresses_pass() {
        assert_eq!(checked_ip(" 100.64.0.10 \n").unwrap(), "100.64.0.10");
        assert_eq!(checked_ip("fd7a:115c:a1e0::1").unwrap(), "fd7a:115c:a1e0::1");
        assert!(checked_ip("100.64.0.10; rm -rf /").is_err());
        assert!(checked_ip("host.example.com").is_err());
        assert!(checked_ip("").is_err());
    }

    #[tokio::test]
    async fn a_missing_tool_is_an_error_not_a_hang() {
        let t = Tool { program: "tailscale-manager-no-such-clipboard-tool", args: &[] };
        assert!(run(t, "100.64.0.1").await.is_err());
    }
}
