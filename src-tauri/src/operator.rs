//! The Linux "operator" permission: lets the signed-in OS user change Tailscale without a password prompt
//! each time. Pure rules only (what to show, whether a grant is needed); the commands that read the daemon
//! and run the elevated `tailscale set --operator=...` live in `commands.rs` / `tailscale.rs`.

use serde::Serialize;

/// What the Accounts page needs to draw the Permissions card. Rust decides; the page only shows it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct OperatorStatus {
    /// Only Linux has this permission; the card is hidden elsewhere.
    pub supported: bool,
    /// The OS user this app runs as.
    pub user: String,
    /// The operator the daemon reports, if any.
    pub current: Option<String>,
    /// True when `current` is this user, so nothing needs granting.
    pub granted: bool,
}

/// The OS user name (empty when it cannot be determined).
pub fn login_user() -> String {
    // The variables are normally set, but a service, a container or a trimmed environment may lack them.
    first_name(["USER", "LOGNAME", "USERNAME"].map(|k| std::env::var(k).ok())).or_else(account_name).unwrap_or_default()
}

fn first_name(candidates: impl IntoIterator<Item = Option<String>>) -> Option<String> {
    candidates.into_iter().flatten().map(|s| s.trim().to_string()).find(|s| !s.is_empty())
}

/// What the system says this process runs as.
#[cfg(unix)]
fn account_name() -> Option<String> {
    let out = std::process::Command::new("id").arg("-un").output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned()).and_then(|s| first_name([Some(s)]))
}

#[cfg(not(unix))]
fn account_name() -> Option<String> {
    None
}

pub fn status(supported: bool, user: &str, current: Option<&str>) -> OperatorStatus {
    let current = current.map(str::trim).filter(|c| !c.is_empty()).map(str::to_string);
    // Without a user name there is nothing truthful to show or grant, so the card stays away.
    let supported = supported && !user.is_empty();
    let granted = supported && current.as_deref() == Some(user);
    OperatorStatus { supported, user: user.to_string(), current, granted }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn granted_only_when_the_daemon_names_this_user() {
        assert!(status(true, "alex", Some("alex")).granted);
        assert!(!status(true, "alex", Some("sam")).granted);
        assert!(!status(true, "alex", None).granted);
        assert!(!status(true, "alex", Some("")).granted);
        assert!(!status(true, "alex", Some("  ")).granted);
    }

    #[test]
    fn nothing_is_granted_without_support_or_a_user() {
        assert!(!status(false, "alex", Some("alex")).granted);
        assert!(!status(true, "", Some("")).granted);
    }

    #[test]
    fn names_are_trimmed_and_kept_for_display() {
        let s = status(true, "alex", Some(" sam "));
        assert_eq!(s.current.as_deref(), Some("sam"));
        assert_eq!(s.user, "alex");
    }

    #[test]
    fn the_user_name_comes_from_the_first_variable_that_has_one() {
        let n = |v: [Option<&str>; 3]| first_name(v.map(|o| o.map(String::from)));
        assert_eq!(n([None, Some("  "), Some("alex")]), Some("alex".to_string()));
        assert_eq!(n([Some("sam\n"), Some("alex"), None]), Some("sam".to_string()));
        assert_eq!(n([None, None, Some("")]), None);
    }

    #[test]
    fn an_unknown_user_is_never_offered_the_permission() {
        let st = status(true, "", Some("alex"));
        assert!(!st.supported && !st.granted);
    }

    #[cfg(unix)]
    #[test]
    fn the_system_names_the_account_when_the_environment_does_not() {
        assert!(account_name().is_some_and(|n| !n.is_empty()));
    }
}
