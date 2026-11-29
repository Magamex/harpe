//! Prueba 4: the three agents start, accept keys and resize on ConPTY.
//!
//! The evidence is produced by `scripts/windows-agents-check.ps1` from real
//! Claude Code, Codex CLI and OpenCode processes attached to Harpe's private
//! daemon. No credentials are needed to exercise startup, keyboard forwarding
//! and resize because those happen before a model turn.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde_json::Value;

const SCHEMA: &str = "harpe-windows-agents/v1";

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures")
        .join("windows_agents.json")
}

fn table() -> Value {
    let path = fixture();
    assert!(
        path.is_file(),
        "missing Prueba 4 fixture {}; run scripts/windows-agents-check.ps1",
        path.display()
    );
    serde_json::from_str(&std::fs::read_to_string(&path).expect("read Prueba 4 fixture"))
        .expect("parse Prueba 4 fixture")
}

fn agent(name: &str) -> Value {
    table()["agents"][name]
        .as_object()
        .unwrap_or_else(|| panic!("missing probe for {name}"))
        .clone()
        .into()
}

#[test]
fn probe_table_declares_the_three_agents() {
    let t = table();
    assert_eq!(t["schema"], SCHEMA);
    let names: BTreeSet<&str> = t["agents"]
        .as_object()
        .expect("agents object")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        names,
        ["claude", "codex", "opencode"]
            .into_iter()
            .collect::<BTreeSet<_>>()
    );
    for name in ["claude", "codex", "opencode"] {
        let entry = agent(name);
        assert!(
            entry["version"].as_str().is_some_and(|v| !v.is_empty()),
            "{name} has no version"
        );
        assert!(
            entry["command"].as_str().is_some_and(|v| !v.is_empty()),
            "{name} has no command"
        );
    }
}

#[test]
fn every_agent_started_with_a_live_process_and_output() {
    for name in ["claude", "codex", "opencode"] {
        let entry = agent(name);
        assert!(
            entry["started"]["pid"].as_u64().is_some_and(|p| p > 0),
            "{name} has no pid"
        );
        assert_eq!(
            entry["started"]["alive"], true,
            "{name} was not alive at startup"
        );
        assert_eq!(
            entry["started"]["cols"], 100,
            "{name} started with wrong cols"
        );
        assert_eq!(
            entry["started"]["rows"], 30,
            "{name} started with wrong rows"
        );
        assert!(
            entry["started"]["bytes"].as_u64().is_some_and(|b| b > 0),
            "{name} produced no startup output"
        );
    }
}

#[test]
fn every_agent_was_resized_while_alive() {
    for name in ["claude", "codex", "opencode"] {
        let entry = agent(name);
        assert_eq!(entry["resize"]["ok"], true, "{name} refused the resize");
        assert_eq!(
            entry["resize"]["alive"], true,
            "{name} was dead before resize"
        );
        assert_eq!(entry["resize"]["cols"], 120, "{name} kept the old cols");
        assert_eq!(entry["resize"]["rows"], 40, "{name} kept the old rows");
    }
}

#[test]
fn every_agent_reacted_to_keyboard_input() {
    for name in ["claude", "codex", "opencode"] {
        let entry = agent(name);
        let keys = entry["keyboard"]["keys"].as_str().unwrap_or_default();
        assert!(!keys.is_empty(), "{name} probe sent no keys");
        let before = entry["keyboard"]["bytes_before"].as_u64().unwrap_or(0);
        let after = entry["keyboard"]["bytes_after"].as_u64().unwrap_or(0);
        assert!(before > 0, "{name} had no quiet baseline");
        assert!(
            after > before,
            "{name} did not react to keys: {before} -> {after}"
        );
    }
}

#[test]
fn probe_is_bounded_and_carries_no_free_text() {
    let t = table();
    assert!(t["generated"].as_str().is_some());
    assert!(t["probe_dir"].as_str().is_some());
    for name in ["claude", "codex", "opencode"] {
        let entry = agent(name);
        let keys: BTreeSet<&str> = entry
            .as_object()
            .expect("agent object")
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            ["command", "keyboard", "resize", "started", "version"]
                .into_iter()
                .collect::<BTreeSet<_>>()
        );
        let keyboard: BTreeSet<&str> = entry["keyboard"]
            .as_object()
            .expect("keyboard object")
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keyboard,
            ["bytes_after", "bytes_before", "keys"]
                .into_iter()
                .collect::<BTreeSet<_>>()
        );
    }
}
