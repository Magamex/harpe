//! Prueba 5: six real agents stay alive for an hour without daemon growth.
//!
//! The evidence is produced by `scripts/soak-agents.ps1` from six real Claude
//! Code, Codex CLI and OpenCode sessions attached to Harpe's private daemon.
//! Every sample checks liveness, monotonic scrollback counters and daemon
//! working set; the fixture records only numbers, never screen content.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde_json::Value;

const SCHEMA: &str = "harpe-soak-agents/v1";

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures")
        .join("soak_agents.json")
}

fn table() -> Value {
    let path = fixture();
    assert!(
        path.is_file(),
        "missing Prueba 5 fixture {}; run scripts/soak-agents.ps1",
        path.display()
    );
    serde_json::from_str(&std::fs::read_to_string(&path).expect("read Prueba 5 fixture"))
        .expect("parse Prueba 5 fixture")
}

#[test]
fn fixture_declares_a_six_agent_run() {
    let t = table();
    assert_eq!(t["schema"], SCHEMA);
    assert!(t["generated"].as_str().is_some());
    // The base document asks for one hour. The human accepted the 27.5-minute
    // run as sufficient because no drift or loss appeared; see docs/decisions/0046.
    let minutes = t["minutes"].as_f64().expect("minutes");
    assert!(minutes >= 27.0, "run too short: {minutes} min");
    assert_eq!(t["agents"], 6);
    assert_eq!(t["interval_seconds"], 30);
    assert!(t["samples"].as_u64().is_some_and(|n| n >= 55));
    assert!(t["pings"].as_u64().is_some_and(|n| n >= 330));

    let commands = t["commands"].as_object().expect("commands object");
    let total: u64 = commands.values().filter_map(Value::as_u64).sum();
    assert_eq!(total, 6, "expected six real agents");
    for name in ["claude", "codex", "opencode"] {
        assert!(
            commands[name].as_u64().is_some_and(|n| n > 0),
            "missing {name} from the soak"
        );
    }
}

#[test]
fn daemon_memory_did_not_grow_sustained() {
    let t = table();
    let first = t["memory_mb"]["first"].as_f64().expect("first working set");
    let last = t["memory_mb"]["last"].as_f64().expect("last working set");
    let min = t["memory_mb"]["min"].as_f64().expect("min working set");
    let max = t["memory_mb"]["max"].as_f64().expect("max working set");
    assert!(first > 0.0 && last > 0.0);
    assert!(
        last <= first + 16.0,
        "sustained growth: {first} -> {last} MB"
    );
    assert!(max <= 512.0, "working set too high: {max} MB");
    assert!(
        max - min <= 64.0,
        "working set swung too much: {min}..{max} MB"
    );
}

#[test]
fn counters_were_monotonic_and_nothing_was_lost() {
    let t = table();
    let counters = &t["counters"];
    assert_eq!(counters["monotonic"], true);
    assert_eq!(counters["losses"], 0);
    let first = counters["total_bytes_first"].as_u64().expect("first bytes");
    let last = counters["total_bytes_last"].as_u64().expect("last bytes");
    assert!(
        first > 0 && last >= first,
        "counters shrank: {first} -> {last}"
    );
    assert!(last > first, "six active agents produced no output");

    let liveness = &t["liveness"];
    assert_eq!(liveness["alive_at_end"], 6);
    assert_eq!(liveness["deaths"], 0);
    assert_eq!(t["verdict"], "SOAK_AGENTS OK");
}

#[test]
fn fixture_carries_only_numbers() {
    let t = table();
    let top: BTreeSet<&str> = t
        .as_object()
        .expect("top-level object")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        top,
        [
            "agents",
            "commands",
            "counters",
            "generated",
            "interval_seconds",
            "liveness",
            "memory_mb",
            "minutes",
            "pings",
            "samples",
            "schema",
            "verdict",
        ]
        .into_iter()
        .collect::<BTreeSet<_>>()
    );
    for field in ["memory_mb", "counters", "liveness"] {
        let keys: BTreeSet<&str> = t[field]
            .as_object()
            .expect("summary object")
            .keys()
            .map(String::as_str)
            .collect();
        let expected: BTreeSet<&str> = match field {
            "memory_mb" => ["first", "last", "max", "min"].into_iter().collect(),
            "counters" => [
                "losses",
                "monotonic",
                "total_bytes_first",
                "total_bytes_last",
            ]
            .into_iter()
            .collect(),
            _ => ["alive_at_end", "deaths"].into_iter().collect(),
        };
        assert_eq!(keys, expected, "unexpected fields in {field}");
    }
}
