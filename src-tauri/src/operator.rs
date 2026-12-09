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
    std::env::var("USER").or_else(|_| std::env::var("USERNAME")).unwrap_or_default()
}

pub fn status(supported: bool, user: &str, current: Option<&str>) -> OperatorStatus {
    let current = current.map(str::trim).filter(|c| !c.is_empty()).map(str::to_string);
    let granted = supported && !user.is_empty() && current.as_deref() == Some(user);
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
}
