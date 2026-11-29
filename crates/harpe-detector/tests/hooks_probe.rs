//! Prueba 6: verified hook table with one minimal real probe per agent.
//!
//! The fixtures are produced by `scripts/hooks-check.ps1` from real Claude Code
//! and Codex CLI processes in isolated directories. The scripts only write
//! project-local hook configuration and a local append-only log. No global
//! configuration is touched and no hook installs a package.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde_json::Value;

const TABLE_SCHEMA: &str = "harpe-hooks-probe/v1";

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures")
        .join(name)
}

fn read_log(name: &str) -> Vec<Value> {
    let path = fixture(name);
    assert!(
        path.is_file(),
        "missing hook probe fixture {}; run scripts/hooks-check.ps1",
        path.display()
    );
    let text = std::fs::read_to_string(&path).expect("read hook probe fixture");
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            serde_json::from_str(line).unwrap_or_else(|e| panic!("bad hook line: {e}\n{line}"))
        })
        .collect()
}

fn events(log: &[Value]) -> BTreeSet<String> {
    log.iter()
        .map(|entry| entry["event"].as_str().expect("event field").to_string())
        .collect()
}

fn table() -> Value {
    let path = fixture("hooks_table.json");
    assert!(
        path.is_file(),
        "missing hook table {}; run scripts/hooks-check.ps1",
        path.display()
    );
    serde_json::from_str(&std::fs::read_to_string(&path).expect("read hook table"))
        .expect("parse hook table")
}

fn verified(agent: &str) -> BTreeSet<String> {
    table()["agents"][agent]["verified"]
        .as_array()
        .expect("verified array")
        .iter()
        .map(|v| v.as_str().expect("verified event name").to_string())
        .collect()
}

#[test]
fn probe_table_declares_a_version_and_both_agents() {
    let t = table();
    assert_eq!(t["schema"], TABLE_SCHEMA);
    for agent in ["claude", "codex"] {
        let entry = &t["agents"][agent];
        assert!(
            entry["version"].as_str().is_some(),
            "{agent} has no version"
        );
        assert!(
            entry["config"].as_str().is_some(),
            "{agent} has no config path"
        );
        assert!(!verified(agent).is_empty(), "{agent} has no verified event");
    }
}

#[test]
fn claude_probe_log_is_well_formed_and_inherits_the_pane_id() {
    let log = read_log("hooks_claude.jsonl");
    assert!(!log.is_empty(), "claude hook probe logged nothing");
    for entry in &log {
        assert_eq!(entry["source"], "claude");
        assert!(entry["timestamp"].as_str().is_some(), "missing timestamp");
        assert!(
            !entry["event"].as_str().unwrap_or_default().is_empty(),
            "missing event"
        );
        assert!(
            !entry["session_id"].as_str().unwrap_or_default().is_empty(),
            "missing session id"
        );
        assert_eq!(entry["pane_id"], "probe-claude");
        // The log is a bounded observation: no prompt, transcript or token data.
        let keys: BTreeSet<&str> = entry
            .as_object()
            .expect("hook object")
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            [
                "event",
                "pane_id",
                "reason",
                "session_id",
                "source",
                "status",
                "timestamp"
            ]
            .into_iter()
            .collect::<BTreeSet<_>>()
        );
    }
    let ids: BTreeSet<&str> = log
        .iter()
        .map(|e| e["session_id"].as_str().expect("session id"))
        .collect();
    assert_eq!(ids.len(), 1, "session id changed inside one probe: {ids:?}");
}

#[test]
fn claude_probe_covers_the_verified_lifecycle_events() {
    let observed = events(&read_log("hooks_claude.jsonl"));
    let expected = verified("claude");
    let missing: BTreeSet<_> = expected.difference(&observed).collect();
    assert!(
        missing.is_empty(),
        "claude verified events not observed: {missing:?}; got {observed:?}"
    );
}

#[test]
fn codex_probe_log_is_well_formed_and_inherits_the_pane_id() {
    let log = read_log("hooks_codex.jsonl");
    assert!(!log.is_empty(), "codex hook probe logged nothing");
    for entry in &log {
        assert_eq!(entry["source"], "codex");
        assert!(entry["timestamp"].as_str().is_some(), "missing timestamp");
        assert!(
            !entry["event"].as_str().unwrap_or_default().is_empty(),
            "missing event"
        );
        assert!(
            !entry["session_id"].as_str().unwrap_or_default().is_empty(),
            "missing session id"
        );
        assert_eq!(entry["pane_id"], "probe-codex");
    }
    let ids: BTreeSet<&str> = log
        .iter()
        .map(|e| e["session_id"].as_str().expect("session id"))
        .collect();
    assert_eq!(ids.len(), 1, "session id changed inside one probe: {ids:?}");
}

#[test]
fn codex_probe_covers_the_verified_lifecycle_events() {
    let observed = events(&read_log("hooks_codex.jsonl"));
    let expected = verified("codex");
    let missing: BTreeSet<_> = expected.difference(&observed).collect();
    assert!(
        missing.is_empty(),
        "codex verified events not observed: {missing:?}; got {observed:?}"
    );
}

#[test]
fn codex_project_hooks_are_gated_by_trust() {
    let untrusted = read_log("hooks_codex_untrusted.jsonl");
    assert!(
        untrusted.is_empty(),
        "project hooks fired without trust: {:?}",
        events(&untrusted)
    );
    assert_eq!(table()["agents"]["codex"]["trust_gate"], true);
}

#[test]
fn tool_hooks_are_documented_but_not_claimed_as_verified() {
    let t = table();
    // StopFailure needs a real API failure, not a local "Not logged in" error.
    assert!(t["agents"]["claude"]["documented_only"]
        .as_array()
        .expect("documented_only array")
        .iter()
        .any(|v| v.as_str() == Some("StopFailure")));
    assert!(!verified("claude").contains("StopFailure"));
    for agent in ["claude", "codex"] {
        let documented: BTreeSet<String> = t["agents"][agent]["documented_only"]
            .as_array()
            .expect("documented_only array")
            .iter()
            .map(|v| v.as_str().expect("documented event name").to_string())
            .collect();
        for event in ["PreToolUse", "PostToolUse"] {
            assert!(
                documented.contains(event),
                "{agent} does not list {event} as documented only"
            );
            assert!(
                !verified(agent).contains(event),
                "{agent} claims {event} as verified without a real tool turn"
            );
        }
    }
}
