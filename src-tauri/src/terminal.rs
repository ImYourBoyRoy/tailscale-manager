// ./src-tauri/src/terminal.rs
/*
 * Opens a terminal window running `ssh <host>` for a device that offers Tailscale SSH. The window sends a
 * device ID, never a command: the host comes from `insights::ssh_command`, which only yields names that are
 * safe in a shell. The host is passed as its own argument everywhere a terminal allows it.
 */

use crate::insights::StatusBundle;
use crate::tailscale::new_command;
use std::path::{Path, PathBuf};
use std::process::Stdio;

/// Linux terminals and the arguments that make each run a command, most specific to the desktop first.
const LINUX: &[(&str, &[&str])] = &[
    ("xdg-terminal-exec", &[]),
    ("ptyxis", &["--new-window", "--"]),
    ("kgx", &["--"]),
    ("gnome-terminal", &["--"]),
    ("konsole", &["-e"]),
    ("xfce4-terminal", &["-x"]),
    ("mate-terminal", &["-x"]),
    ("tilix", &["-e"]),
    ("ghostty", &["-e"]),
    ("kitty", &[]),
    ("wezterm", &["start", "--"]),
    ("alacritty", &["-e"]),
    ("foot", &[]),
    ("x-terminal-emulator", &["-e"]),
    ("xterm", &["-e"]),
];

/// The host in an `ssh <host>` command built by `insights::ssh_command`, checked again before it is used.
pub fn host_of(ssh_command: &str) -> Option<&str> {
    let host = ssh_command.strip_prefix("ssh ")?;
    let safe = !host.is_empty() && !host.starts_with('-') && host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':'));
    safe.then_some(host)
}

/// Program and arguments for each terminal worth trying, in order.
pub fn candidates(os: &str, host: &str, found: impl Fn(&str) -> bool) -> Vec<(String, Vec<String>)> {
    let argv = |head: &[&str]| head.iter().map(|s| s.to_string()).chain(["ssh".to_string(), host.to_string()]).collect::<Vec<_>>();
    match os {
        // Terminal.app (or the person's own handler) answers ssh: links. An IPv6 address needs brackets in one.
        "macos" => vec![("open".into(), vec![if host.contains(':') { format!("ssh://[{host}]") } else { format!("ssh://{host}") }])],
        // Windows Terminal when installed; otherwise `start` gives ssh its own console window.
        "windows" => vec![("wt.exe".into(), argv(&[])), ("cmd.exe".into(), argv(&["/C", "start", ""]))],
        _ => LINUX.iter().filter(|(p, _)| found(p)).map(|(p, a)| (p.to_string(), argv(a))).collect(),
    }
}

fn on_path(program: &str) -> bool {
    let dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    dirs.iter().any(|d| Path::new(d).join(program).is_file())
}

/// The `ssh` command of the device with this ID, or why there is none.
pub fn command_for<'a>(b: &'a StatusBundle, id: &str) -> Result<&'a str, String> {
    let peer = b.insights.peers.get(id).ok_or("This device is no longer in your tailnet.")?;
    peer.ssh_command.as_deref().ok_or_else(|| "This device does not offer Tailscale SSH.".to_string())
}

/// Opens the first terminal that starts. It is left running on its own.
pub fn open_ssh(ssh_command: &str) -> Result<(), String> {
    let host = host_of(ssh_command).ok_or("This device has no address that can be used safely in a terminal.")?;
    for (program, args) in candidates(std::env::consts::OS, host, on_path) {
        let mut cmd = new_command(&program);
        // `new_command` hides consoles. Windows Terminal must not start hidden; for cmd.exe hiding is right: only
        // the helper is hidden, `start` gives ssh a new console window with its own keyboard and screen.
        #[cfg(windows)]
        if program == "wt.exe" {
            cmd.creation_flags(0);
        }
        if let Ok(mut child) = cmd.args(&args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
            // Reap it when it ends, so no zombie process is left behind.
            tauri::async_runtime::spawn(async move {
                let _ = child.wait().await;
            });
            return Ok(());
        }
    }
    Err(format!("No terminal was found. Run this in one yourself: {ssh_command}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_plain_host_is_accepted() {
        assert_eq!(host_of("ssh nas.x.ts.net"), Some("nas.x.ts.net"));
        assert_eq!(host_of("ssh fd7a:115c:a1e0::9"), Some("fd7a:115c:a1e0::9"));
        for bad in ["nas", "ssh ", "ssh -oProxyCommand=x", "ssh a;b", "ssh a b", "ssh $(x)", "ssh a&b"] {
            assert_eq!(host_of(bad), None, "{bad}");
        }
    }

    #[test]
    fn only_a_known_device_that_offers_ssh_has_a_command() {
        let mut b = crate::insights::bundle(crate::insights::tests::status("Running", None, true), crate::insights::tests::NOW);
        assert!(command_for(&b, "nope").unwrap_err().contains("no longer"));
        b.insights.peers.get_mut("a").unwrap().ssh_command = None;
        assert!(command_for(&b, "a").unwrap_err().contains("does not offer"));
        b.insights.peers.get_mut("a").unwrap().ssh_command = Some("ssh nas".into());
        assert_eq!(command_for(&b, "a"), Ok("ssh nas"));
    }

    #[test]
    fn each_system_gets_a_command_it_understands() {
        let linux = candidates("linux", "nas", |p| p == "konsole" || p == "xterm");
        assert_eq!(linux[0], ("konsole".to_string(), vec!["-e".to_string(), "ssh".into(), "nas".into()]));
        assert_eq!(linux.len(), 2, "only installed terminals");
        assert_eq!(candidates("macos", "nas", |_| false)[0].1, ["ssh://nas"]);
        assert_eq!(candidates("macos", "fd7a::9", |_| false)[0].1, ["ssh://[fd7a::9]"]);
        assert_eq!(candidates("windows", "nas", |_| false)[1].1, ["/C", "start", "", "ssh", "nas"]);
        assert!(candidates("linux", "nas", |_| false).is_empty());
    }
}
