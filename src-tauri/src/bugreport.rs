// ./src-tauri/src/bugreport.rs
/*
 * Bug-report helper (`tailscale bugreport`).
 *
 * What the command does, per Tailscale's CLI reference (https://tailscale.com/kb/1080/cli#bugreport):
 * it writes a random marker into the client's diagnostic logs and prints it, so Tailscale support can
 * find those logs when the marker is shared with them. `--diagnose` additionally logs verbose system
 * information. The command itself shares nothing; whether the client uploads its logs to Tailscale's
 * logging service is a setting of the Tailscale client, not of this app. The UI says exactly that and
 * only runs the command after an explicit click.
 *
 * This is deliberately not an MCP tool: it writes diagnostic data into logs another party can read.
 * It has not been run against a real daemon by the author of this module (see docs/PLATFORM_TESTING.md).
 */

use crate::debug_logger::{DebugLogger, LogLevel};
use crate::tailscale::{TailscaleCli, new_command};
use serde::Serialize;
use std::process::Stdio;
use std::time::Duration;
use tauri::AppHandle;

/// `--diagnose` collects more, so it gets more time.
const TIMEOUT_PLAIN: Duration = Duration::from_secs(60);
const TIMEOUT_DIAGNOSE: Duration = Duration::from_secs(180);

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BugReport {
    /// The identifier to give to Tailscale support (`BUG-...`).
    pub id: String,
    /// Extra system information was written to the logs too.
    pub diagnose: bool,
}

/// Finds the identifier in the command's output: a token such as `BUG-<hash>-<timestamp>-<hash>`.
pub fn parse_bug_id(output: &str) -> Option<String> {
    output
        .split_whitespace()
        .map(|t| t.trim_matches(|c: char| !(c.is_ascii_alphanumeric() || c == '-')))
        .find(|t| t.starts_with("BUG-") && t.len() > 8 && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        .map(str::to_string)
}

/// The argument vector. Fixed, with no user text: a free-form note is not offered, so nothing the
/// user types can become a CLI argument.
pub fn args(diagnose: bool) -> Vec<&'static str> {
    if diagnose { vec!["bugreport", "--diagnose"] } else { vec!["bugreport"] }
}

/// Turns the output of both streams into a report, or a readable error.
pub fn interpret(stdout: &str, stderr: &str, diagnose: bool) -> Result<BugReport, String> {
    parse_bug_id(stdout)
        .or_else(|| parse_bug_id(stderr))
        .map(|id| BugReport { id, diagnose })
        .ok_or_else(|| {
            let said = if stderr.trim().is_empty() { stdout.trim() } else { stderr.trim() };
            if said.is_empty() {
                "Tailscale did not print a bug report ID.".to_string()
            } else {
                format!("Tailscale did not print a bug report ID: {}", said.lines().next().unwrap_or(""))
            }
        })
}

impl TailscaleCli {
    /// Runs `tailscale bugreport [--diagnose]`. Both output streams are read because the client
    /// prints its progress and the ID on different ones depending on the version.
    pub async fn bugreport(diagnose: bool, app: Option<&AppHandle>, logger: &DebugLogger) -> Result<BugReport, String> {
        let bin = Self::get_binary_path();
        let argv = args(diagnose);
        logger.log(app, LogLevel::Query, "TailscaleCLI", &format!("Executing: {} {}", bin, argv.join(" ")), None);
        let limit = if diagnose { TIMEOUT_DIAGNOSE } else { TIMEOUT_PLAIN };
        let out = tokio::time::timeout(
            limit,
            new_command(&bin).args(&argv).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true).output(),
        )
        .await
        .map_err(|_| format!("`tailscale bugreport` timed out after {}s", limit.as_secs()))?
        .map_err(|e| format!("Failed to spawn '{}': {}. Is Tailscale installed?", bin, e))?;

        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        if !out.status.success() {
            let msg = if stderr.trim().is_empty() { stdout.trim() } else { stderr.trim() };
            let msg = if msg.is_empty() { format!("`tailscale bugreport` failed with {}", out.status) } else { msg.to_string() };
            logger.log(app, LogLevel::Error, "TailscaleCLI", &format!("bugreport failed: {}", msg), None);
            return Err(msg);
        }
        let report = interpret(&stdout, &stderr, diagnose)?;
        logger.log(app, LogLevel::Info, "TailscaleCLI", "Bug report ID created", Some(report.id.clone()));
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "BUG-1b7641a16971a9cd75822c0ed8043fee70ae88cf05b24e0c9b4e3dd6a77c2a5f-20210917173115Z-0c1a7e2f3b4d5a69";

    #[test]
    fn finds_the_id_in_plain_and_noisy_output() {
        assert_eq!(parse_bug_id(&format!("{ID}\n")).as_deref(), Some(ID));
        assert_eq!(parse_bug_id(&format!("Some progress line\n  {ID}  \nPress Enter")).as_deref(), Some(ID));
        assert_eq!(parse_bug_id(&format!("id: ({ID}).")).as_deref(), Some(ID));
        assert_eq!(parse_bug_id("nothing useful"), None);
        assert_eq!(parse_bug_id(""), None);
        assert_eq!(parse_bug_id("BUG-"), None);
        assert_eq!(parse_bug_id("NOTBUG-123456789"), None);
    }

    #[test]
    fn arguments_are_fixed_and_carry_no_user_text() {
        assert_eq!(args(false), vec!["bugreport"]);
        assert_eq!(args(true), vec!["bugreport", "--diagnose"]);
    }

    #[test]
    fn interpretation_reads_either_stream_and_explains_failures() {
        assert_eq!(interpret(ID, "", false).unwrap(), BugReport { id: ID.into(), diagnose: false });
        assert!(interpret("", ID, true).unwrap().diagnose);
        let err = interpret("", "bugreport: access denied\nmore", false).unwrap_err();
        assert!(err.contains("access denied") && !err.contains("more"), "{err}");
        assert!(interpret("", "", false).unwrap_err().contains("did not print"));
    }
}
