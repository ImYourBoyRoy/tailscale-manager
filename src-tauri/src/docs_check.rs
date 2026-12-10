//! Keeps the written documentation in step with the code. These checks read the documents at build time
//! and fail the test run when a tool, module, command or release is missing from them, so a change cannot
//! quietly leave the README or the architecture notes behind.

#![cfg(test)]

use crate::mcp_server::tool_definitions;
use std::collections::BTreeSet;

const README: &str = include_str!("../../README.md");
const ARCHITECTURE: &str = include_str!("../../docs/ARCHITECTURE.md");
const CHANGELOG: &str = include_str!("../../CHANGELOG.md");
const LIB: &str = include_str!("lib.rs");

/// (name, read_only) for every tool the server has.
fn tools() -> Vec<(String, bool)> {
    tool_definitions()
        .as_array()
        .expect("tool list is an array")
        .iter()
        .map(|t| (t["name"].as_str().unwrap().to_string(), t["annotations"]["readOnlyHint"] == true))
        .collect()
}

/// Every `backticked` span on a line.
fn code_spans(line: &str) -> Vec<&str> {
    line.split('`').skip(1).step_by(2).collect()
}

fn mentions(doc: &str, name: &str) -> bool {
    doc.contains(&format!("`{name}`")) || doc.contains(&format!("`{name}("))
}

#[test]
fn every_tool_is_documented_where_people_look() {
    for (name, _) in tools() {
        assert!(mentions(README, &name), "README.md does not mention the tool `{name}`");
        assert!(mentions(ARCHITECTURE, &name), "docs/ARCHITECTURE.md does not mention the tool `{name}`");
    }
}

#[test]
fn tool_lists_in_the_docs_name_real_tools_under_the_right_heading() {
    let all = tools();
    for (file, doc) in [("README.md", README), ("docs/ARCHITECTURE.md", ARCHITECTURE)] {
        for line in doc.lines() {
            let reads = line.starts_with("- Read-only:") || line.starts_with("- Read-only tools:");
            let writes = line.starts_with("- Change state:") || line.starts_with("- Write tools:");
            if !reads && !writes {
                continue;
            }
            for span in code_spans(line) {
                let looks_like_tool = span.chars().all(|c| c.is_ascii_lowercase() || c == '_') && !span.is_empty();
                if !looks_like_tool {
                    continue;
                }
                match all.iter().find(|(n, _)| n == span) {
                    None => panic!("{file}: `{span}` is listed as a tool but the server has no such tool"),
                    Some((_, read_only)) => assert_eq!(*read_only, reads, "{file}: `{span}` is under the wrong heading"),
                }
            }
        }
    }
}

#[test]
fn every_module_has_a_row_in_the_architecture_notes() {
    let mut missing = Vec::new();
    for line in LIB.lines() {
        let Some(m) = line.trim().strip_prefix("mod ").and_then(|r| r.strip_suffix(';')) else { continue };
        if m == "fake_http" || m == "events" || m == "docs_check" {
            continue; // test helper, and a module the notes cover in their Events section
        }
        if !ARCHITECTURE.contains(&format!("`{m}.rs`")) {
            missing.push(format!("{m}.rs"));
        }
    }
    assert!(missing.is_empty(), "docs/ARCHITECTURE.md has no row for: {}", missing.join(", "));
}

#[test]
fn every_ipc_command_is_in_the_architecture_notes() {
    let start = LIB.find("generate_handler").expect("command list");
    let block = &LIB[start..];
    let block = &block[..block.find("])").unwrap_or(block.len())];
    let names: BTreeSet<&str> = block
        .split("commands::")
        .skip(1)
        .map(|r| r.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).next().unwrap_or(""))
        .filter(|n| !n.is_empty())
        .collect();
    assert!(names.len() > 40, "found too few commands ({}): the parser is out of date", names.len());
    let missing: Vec<&&str> = names.iter().filter(|n| !mentions(ARCHITECTURE, n)).collect();
    assert!(missing.is_empty(), "docs/ARCHITECTURE.md does not list these commands: {missing:?}");
}

#[test]
fn every_changelog_release_has_a_compare_link() {
    for line in CHANGELOG.lines() {
        let Some(rest) = line.strip_prefix("## [") else { continue };
        let Some((label, _)) = rest.split_once(']') else { continue };
        assert!(CHANGELOG.contains(&format!("\n[{label}]: ")), "CHANGELOG.md has no link line for [{label}]");
    }
}
