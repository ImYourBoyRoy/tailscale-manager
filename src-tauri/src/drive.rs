//! Taildrive: folders this device shares with the tailnet (`tailscale drive`). Parsing and every rule are pure and
//! tested; the async functions only run the command around them.
//!
//! Two rules matter most. A share reads and writes files as the user who created it, so these commands never go
//! through the administrator prompt (see `tailscale::never_elevates`): that would share the folder as root. And
//! Tailscale silently replaces a share when its name is used again, so an existing name is refused here.

use crate::debug_logger::DebugLogger;
use crate::tailscale::TailscaleCli;
use serde::Serialize;
use serde_json::Value;
use std::path::Path;
use tauri::AppHandle;

/// Where every device with access finds the shares of the whole tailnet (WebDAV, answered by Tailscale itself).
pub const ADDRESS: &str = "http://100.100.100.100:8080";

/// What a tailnet admin adds to the policy: who may share and open folders, and who reaches which share.
pub const POLICY_EXAMPLE: &str = r#""nodeAttrs": [
  {
    "target": ["autogroup:member"],
    "attr": ["drive:share", "drive:access"]
  }
],
"grants": [
  {
    "src": ["autogroup:member"],
    "dst": ["autogroup:self"],
    "app": {
      "tailscale.com/cap/drive": [{ "shares": ["*"], "access": "rw" }]
    }
  }
]"#;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Share {
    pub name: String,
    pub path: String,
    /// The user whose file permissions apply, where Tailscale reports one.
    pub run_as: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Availability {
    Ready,
    /// The tailnet policy does not let this device share folders.
    NotAllowed,
    /// The macOS app keeps this to its own settings window.
    InTailscaleApp,
    /// The installed client has no `drive` command.
    TooOld,
    NotConnected,
}

#[derive(Debug, Clone, Serialize)]
pub struct DriveView {
    pub availability: Availability,
    pub shares: Vec<Share>,
    /// This device may open folders shared by others.
    pub can_open: bool,
    pub address: &'static str,
    pub policy_example: &'static str,
    /// What the last change did.
    pub notice: Option<String>,
}

/// Reads the table `tailscale drive list` prints. The row of dashes gives the column widths, so names and paths
/// with spaces survive. Anything that is not that table is an error, not an empty list.
pub fn parse_list(text: &str) -> Result<Vec<Share>, String> {
    let mut lines = text.lines();
    let unexpected = || "Tailscale printed its folder list in a format this app does not recognise.".to_string();
    let header = lines.next().ok_or_else(unexpected)?;
    let rule: Vec<char> = lines.next().ok_or_else(unexpected)?.trim_end().chars().collect();
    if !header.starts_with("name") || rule.is_empty() || rule.iter().any(|c| *c != '-' && *c != ' ') {
        return Err(unexpected());
    }
    let starts: Vec<usize> = (0..rule.len()).filter(|&i| rule[i] == '-' && (i == 0 || rule[i - 1] == ' ')).collect();
    let [name_at, path_at, as_at] = starts[..] else { return Err(unexpected()) };
    let cut = |line: &[char], from: usize, to: usize| -> String { line.get(from.min(line.len())..to.min(line.len())).unwrap_or_default().iter().collect::<String>().trim().to_string() };
    Ok(lines
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let c: Vec<char> = l.chars().collect();
            let run_as = cut(&c, as_at, usize::MAX);
            Share { name: cut(&c, name_at, path_at), path: cut(&c, path_at, as_at), run_as: (!run_as.is_empty()).then_some(run_as) }
        })
        .collect())
}

/// Whether this device has a node attribute. `None` when the status does not list attributes at all.
fn attribute(status: &Value, name: &str) -> Option<bool> {
    let me = &status["Self"];
    match (me["CapMap"].as_object(), me["Capabilities"].as_array()) {
        (Some(map), _) => Some(map.contains_key(name)),
        (None, Some(list)) => Some(list.iter().any(|c| c == name)),
        (None, None) => None,
    }
}

/// Why the list could not be read, when that is a known state and not a failure.
fn availability_from_error(e: &str) -> Option<Availability> {
    let e = e.to_lowercase();
    if e.contains("sharing not enabled") || e.contains("drive:share") {
        Some(Availability::NotAllowed)
    } else if e.contains("macos gui") {
        Some(Availability::InTailscaleApp)
    } else if e.contains("unknown subcommand") {
        Some(Availability::TooOld)
    } else {
        None
    }
}

fn friendly_error(e: &str) -> String {
    let low = e.to_lowercase();
    match availability_from_error(e) {
        Some(Availability::NotAllowed) => "Your tailnet's policy does not let this device share folders yet.".to_string(),
        Some(Availability::InTailscaleApp) => "The macOS Tailscale app manages shared folders itself: open its Settings.".to_string(),
        Some(_) => "This version of Tailscale cannot share folders. Update it first.".to_string(),
        None if low.contains("no such file") || low.contains("cannot find") => "That folder does not exist.".to_string(),
        None if low.contains("not a directory") => "That is a file. Only folders can be shared.".to_string(),
        None if low.contains("access denied") || low.contains("sudo") => {
            "This user may not change what Tailscale shares. On Linux, grant operator permission on the Accounts page and try again.".to_string()
        }
        None => e.trim().to_string(),
    }
}

/// Tailscale's own rule: lowercase letters, digits, underscore, parentheses and spaces.
pub fn share_name(input: &str) -> Result<String, String> {
    let name = input.trim().to_lowercase();
    if name.is_empty() {
        return Err("Give the shared folder a name.".to_string());
    }
    if name.len() > 64 || !name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | ' ' | '(' | ')')) {
        return Err("A name can have letters a to z, digits, spaces, underscores and parentheses, up to 64 characters.".to_string());
    }
    Ok(name)
}

/// The folder to share: a full path (`~` works), really a folder, and not one that contains everyone's files.
fn share_path(input: &str, home: Option<&Path>) -> Result<String, String> {
    let input = input.trim();
    let path = match (input.strip_prefix("~/").or((input == "~").then_some("")), home) {
        (Some(rest), Some(h)) => h.join(rest),
        _ => Path::new(input).to_path_buf(),
    };
    if !path.is_absolute() || input.chars().any(char::is_control) {
        return Err("Give the full path of the folder.".to_string());
    }
    if !path.is_dir() {
        return Err(if path.exists() { "That is a file. Only folders can be shared." } else { "That folder does not exist." }.to_string());
    }
    // Compared after following links, so a link cannot stand in for the whole disk.
    let real = path.canonicalize().map_err(|_| "That folder cannot be read.".to_string())?;
    let real_home = home.and_then(|h| h.canonicalize().ok());
    if real.parent().is_none() || real_home.is_some_and(|h| h != real && h.starts_with(&real)) {
        return Err("That would share the whole disk or every user's files. Pick a folder inside your home folder instead.".to_string());
    }
    path.to_str().map(str::to_string).ok_or_else(|| "The folder's path has characters that cannot be passed on.".to_string())
}

fn free_name(shares: &[Share], name: &str) -> Result<(), String> {
    match shares.iter().find(|s| s.name == name) {
        Some(s) => Err(format!("'{name}' already shares {}. Pick another name, or stop sharing that one first.", s.path)),
        None => Ok(()),
    }
}

fn known(shares: &[Share], name: &str) -> Result<(), String> {
    if shares.iter().any(|s| s.name == name) { Ok(()) } else { Err("That folder is no longer shared.".to_string()) }
}

/// Serialises read-check-write cycles.
static WRITE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub async fn view(app: Option<&AppHandle>, logger: &DebugLogger) -> Result<DriveView, String> {
    let raw = TailscaleCli::run_cmd(&["status", "--json", "--peers=false"], app, logger).await?;
    let status: Value = serde_json::from_str(&raw).map_err(|e| format!("Unreadable status: {e}"))?;
    let mut v = DriveView { availability: Availability::Ready, shares: vec![], can_open: attribute(&status, "drive:access") == Some(true), address: ADDRESS, policy_example: POLICY_EXAMPLE, notice: None };
    if status["BackendState"] != "Running" {
        v.availability = Availability::NotConnected;
    } else if attribute(&status, "drive:share") == Some(false) {
        // Known without asking: `drive list` would only fail.
        v.availability = Availability::NotAllowed;
    } else {
        match TailscaleCli::run_cmd(&["drive", "list"], app, logger).await {
            Ok(text) => v.shares = parse_list(&text)?,
            Err(e) => v.availability = availability_from_error(&e).ok_or_else(|| friendly_error(&e))?,
        }
    }
    Ok(v)
}

async fn current(app: Option<&AppHandle>, logger: &DebugLogger) -> Result<Vec<Share>, String> {
    let text = TailscaleCli::run_cmd(&["drive", "list"], app, logger).await.map_err(|e| friendly_error(&e))?;
    parse_list(&text)
}

/// Runs one change and reads the list back; `check` says whether the change is visible in it.
async fn change(args: &[&str], notice: String, check: impl Fn(&[Share]) -> bool, app: Option<&AppHandle>, logger: &DebugLogger) -> Result<DriveView, String> {
    TailscaleCli::run_cmd(args, app, logger).await.map_err(|e| friendly_error(&e))?;
    let mut v = view(app, logger).await?;
    if !check(&v.shares) {
        return Err("Tailscale accepted the change, but the list does not show it. Refresh to see what is shared.".to_string());
    }
    v.notice = Some(notice);
    Ok(v)
}

pub async fn share(name: &str, path: &str, app: Option<&AppHandle>, logger: &DebugLogger) -> Result<DriveView, String> {
    let name = share_name(name)?;
    let path = share_path(path, std::env::home_dir().as_deref())?;
    let _guard = WRITE_LOCK.lock().await;
    free_name(&current(app, logger).await?, &name)?;
    change(&["drive", "share", &name, &path], format!("Sharing {path} as '{name}'."), |s| s.iter().any(|x| x.name == name), app, logger).await
}

pub async fn rename(old: &str, new: &str, app: Option<&AppHandle>, logger: &DebugLogger) -> Result<DriveView, String> {
    let new = share_name(new)?;
    let _guard = WRITE_LOCK.lock().await;
    let shares = current(app, logger).await?;
    known(&shares, old)?;
    free_name(&shares, &new)?;
    change(&["drive", "rename", old, &new], format!("'{old}' is now called '{new}'."), |s| s.iter().any(|x| x.name == new), app, logger).await
}

pub async fn unshare(name: &str, app: Option<&AppHandle>, logger: &DebugLogger) -> Result<DriveView, String> {
    let _guard = WRITE_LOCK.lock().await;
    known(&current(app, logger).await?, name)?;
    change(&["drive", "unshare", name], format!("Stopped sharing '{name}'. The folder itself is untouched."), |s| s.iter().all(|x| x.name != name), app, logger).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const LIST: &str = "\
name         path                        as
---------    ------------------------    ----
docs         /home/alex/Documents        alex
my photos    /home/alex/My  Pictures     alex
";

    #[test]
    fn the_list_keeps_spaces_in_names_and_paths() {
        let s = parse_list(LIST).unwrap();
        assert_eq!(s.len(), 2);
        assert_eq!((s[1].name.as_str(), s[1].path.as_str(), s[1].run_as.as_deref()), ("my photos", "/home/alex/My  Pictures", Some("alex")));
    }

    #[test]
    fn an_empty_list_and_a_missing_user_are_fine_but_other_text_is_an_error() {
        assert_eq!(parse_list("name    path    as\n----    ----    --\n").unwrap(), vec![]);
        // Go pads by character while it measures bytes, so accents make the column wider, never narrower.
        let s = parse_list("name    path        as\n----    --------    --\ncafe    C:\\Dés      \n").unwrap();
        assert_eq!((s[0].path.as_str(), s[0].run_as.clone()), ("C:\\Dés", None));
        assert!(parse_list("").is_err());
        assert!(parse_list("Something else entirely\nok\n").is_err());
    }

    #[test]
    fn known_refusals_are_states_not_failures() {
        let denied = "Access denied: taildrive sharing not enabled, please add the attribute \"drive:share\" to this node in your ACLs' \"nodeAttrs\" section\n\nUse 'sudo tailscale drive list'.";
        assert_eq!(availability_from_error(denied), Some(Availability::NotAllowed), "not a missing permission on this computer");
        assert_eq!(availability_from_error("Taildrive CLI commands are not supported when using the macOS GUI app."), Some(Availability::InTailscaleApp));
        assert_eq!(availability_from_error("tailscale: unknown subcommand: drive"), Some(Availability::TooOld));
        assert_eq!(availability_from_error("connection refused"), None);
        assert!(friendly_error("Access denied: x\nUse 'sudo'").contains("operator"));
    }

    #[test]
    fn folder_commands_never_ask_for_administrator_rights() {
        for cmd in [["drive", "share"], ["drive", "unshare"], ["drive", "rename"], ["cert", "x"]] {
            assert!(crate::tailscale::never_elevates(&cmd), "{cmd:?} would act as root");
        }
        assert!(crate::tailscale::is_read_only(&["drive", "list"]) && !crate::tailscale::is_read_only(&["drive", "share"]));
    }

    #[test]
    fn names_follow_tailscales_rule() {
        assert_eq!(share_name("  My Docs (2) ").unwrap(), "my docs (2)");
        for bad in ["", "  ", "a/b", "--help", "caf\u{e9}", "a-b"] {
            assert!(share_name(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_name_in_use_is_refused_because_tailscale_would_replace_it() {
        let s = parse_list(LIST).unwrap();
        assert!(free_name(&s, "docs").unwrap_err().contains("/home/alex/Documents"));
        assert!(free_name(&s, "music").is_ok() && known(&s, "docs").is_ok() && known(&s, "music").is_err());
    }

    #[test]
    fn only_real_folders_that_are_not_the_whole_disk() {
        let root = std::env::temp_dir().join(format!("tsm-drive-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let home = root.join("home").join("alex");
        std::fs::create_dir_all(home.join("docs")).unwrap();
        std::fs::write(home.join("a.txt"), "x").unwrap();
        let check = |p: &Path| share_path(p.to_str().unwrap(), Some(&home));
        assert!(check(&home.join("docs")).is_ok());
        assert!(check(&home).is_ok(), "your own home folder is your decision");
        assert!(share_path("~/docs", Some(&home)).unwrap().ends_with("docs"));
        assert!(check(&home.join("a.txt")).unwrap_err().contains("file"));
        assert!(check(&home.join("nope")).unwrap_err().contains("does not exist"));
        assert!(check(&root.join("home")).unwrap_err().contains("every user"));
        assert!(check(home.ancestors().last().unwrap()).unwrap_err().contains("whole disk"));
        assert!(share_path("docs", Some(&home)).unwrap_err().contains("full path"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn attributes_are_read_from_either_form() {
        assert_eq!(attribute(&json!({"Self": {"CapMap": {"drive:share": null}}}), "drive:share"), Some(true));
        assert_eq!(attribute(&json!({"Self": {"CapMap": {}}}), "drive:share"), Some(false));
        assert_eq!(attribute(&json!({"Self": {"Capabilities": ["drive:share"]}}), "drive:share"), Some(true));
        assert_eq!(attribute(&json!({"Self": {}}), "drive:share"), None);
    }
}

/// The whole check, change, read-back flow for folders and certificates against a stand-in `tailscale` (a small
/// shell script that keeps its shares in a file). It checks the order and the exact arguments; it cannot prove the
/// real client agrees.
#[cfg(all(test, unix))]
mod shim_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    const SHIM: &str = r##"#!/bin/sh
d=$(dirname "$0"); touch "$d/shares"
echo "$*" >> "$d/calls"
case "$1 $2" in
  "status --json") echo '{"BackendState":"Running","CertDomains":["laptop.tail1234.ts.net"],"Self":{"ID":"n1","PublicKey":"k","HostName":"laptop","DNSName":"laptop.","OS":"linux","CapMap":{"drive:share":null,"drive:access":null}}}';;
  "drive list") printf '%-20s    %-200s    %s\n' name path as; printf '%s    %s    --\n' "$(printf %020d 0 | tr 0 -)" "$(printf %0200d 0 | tr 0 -)"
    while IFS='|' read -r n p; do printf '%-20s    %-200s    %s\n' "$n" "$p" me; done < "$d/shares";;
  "drive share") [ -e "$d/deny" ] && { echo "Access denied: nope. Use 'sudo tailscale drive share'" >&2; exit 1; }; echo "$3|$4" >> "$d/shares";;
  "drive rename") sed -i.bak "s/^$3|/$4|/" "$d/shares";;
  "drive unshare") grep -v "^$3|" "$d/shares" > "$d/n"; mv "$d/n" "$d/shares";;
  "cert "*) echo CERT > "${2#--cert-file=}"; echo KEY > "${3#--key-file=}"; echo "Wrote private key";;
  *) echo "unexpected: $*" >&2; exit 9;;
esac
"##;

    #[tokio::test]
    async fn folders_and_certificates_from_start_to_finish() {
        let _turn = crate::tailscale::TEST_CLI_TURN.lock().await;
        // The stand-in's path column is a fixed 200 wide (macOS temp folders are long); the real one fits its content.
        let dir = std::env::temp_dir().join(format!("tsm-dr-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("my docs")).unwrap();
        let bin = dir.join("tailscale");
        std::fs::write(&bin, SHIM).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        *crate::tailscale::TEST_CLI.lock() = Some(bin.to_string_lossy().into_owned());
        let log = DebugLogger::new(200);
        let docs = dir.join("my docs").to_string_lossy().into_owned();

        let v = view(None, &log).await.unwrap();
        assert!(v.availability == Availability::Ready && v.can_open && v.shares.is_empty());
        let v = share("My Docs", &docs, None, &log).await.unwrap();
        assert_eq!((v.shares[0].name.as_str(), v.shares[0].path.as_str(), v.shares[0].run_as.as_deref()), ("my docs", docs.as_str(), Some("me")));
        assert!(share("my docs", &docs, None, &log).await.unwrap_err().contains("already shares"));
        assert_eq!(rename("my docs", "papers", None, &log).await.unwrap().shares[0].name, "papers");
        assert!(rename("my docs", "x", None, &log).await.unwrap_err().contains("no longer shared"));
        assert!(unshare("papers", None, &log).await.unwrap().shares.is_empty());

        // A refusal is explained and never retried as administrator (that would share the folder as root).
        std::fs::write(dir.join("deny"), "").unwrap();
        assert!(share("docs", &docs, None, &log).await.unwrap_err().contains("operator"));
        assert!(log.get_logs().iter().all(|l| !l.message.contains("elevation")));

        let saved = crate::certs::save("laptop.tail1234.ts.net", &docs, None, &log).await.unwrap();
        assert!(saved.key_file.ends_with("laptop.tail1234.ts.net.key") && Path::new(&saved.key_file).is_file());
        assert!(log.get_logs().iter().all(|l| !format!("{l:?}").contains("KEY\n")), "the key is not in the log");

        let calls = std::fs::read_to_string(dir.join("calls")).unwrap();
        assert_eq!(calls.lines().filter(|c| c.starts_with("drive share")).count(), 2, "a refused name never reaches Tailscale:\n{calls}");
        *crate::tailscale::TEST_CLI.lock() = None;
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
