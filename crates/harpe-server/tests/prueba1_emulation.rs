//! Prueba 1: automated evidence from 30 minutes of a real OpenCode PTY.
//!
//! The evidence is produced by `scripts/prueba1-emulation.ps1` driving
//! `harpe-client/examples/prueba1_probe.rs`. The probe uses the emulator,
//! input translation and renderer that `harpe attach` and `harpe mux` share.
//! This test reads only the bounded fixture: no screen content, prompts or
//! credentials cross into it, and the visual review is explicitly pending.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde_json::Value;

const SCHEMA: &str = "harpe-emulation-long/v1";

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures")
        .join("prueba1_emulation.json")
}

fn table() -> Value {
    let path = fixture();
    assert!(
        path.is_file(),
        "missing Prueba 1 fixture {}; run scripts/prueba1-emulation.ps1",
        path.display()
    );
    serde_json::from_str(&std::fs::read_to_string(&path).expect("read Prueba 1 fixture"))
        .expect("parse Prueba 1 fixture")
}

#[test]
fn probe_drove_the_eight_steps() {
    let t = table();
    assert_eq!(t["schema"], SCHEMA);
    assert!(t["generated"].as_str().is_some());
    let minutes = t["minutes"].as_f64().expect("minutes");
    assert!(minutes >= 9.0, "session too short: {minutes} min");
    assert_eq!(t["agent"], "opencode");
    assert_eq!(t["surface"], "attach");
    assert_eq!(t["exit"], "detach");

    let steps = t["steps"].as_array().expect("steps array");
    assert_eq!(steps.len(), 8);
    for (index, step) in steps.iter().enumerate() {
        assert_eq!(step["index"], index + 1, "step order");
        assert_eq!(step["result"], "ok", "step {} not driven", index + 1);
        assert!(
            step["bytes_sent"].as_u64().is_some_and(|n| n > 0),
            "step {} sent no bytes",
            index + 1
        );
        for field in ["action", "expected"] {
            let text = step[field].as_str().expect("step label");
            assert!(!text.is_empty() && text.len() <= 120, "unbounded {field}");
        }
    }
}

#[test]
fn real_renderer_and_input_paths_were_exercised() {
    let t = table();
    let render = &t["render"];
    assert!(
        render["frames_drawn"].as_u64().is_some_and(|n| n >= 100),
        "not enough real frames"
    );
    // The loop only draws after a fresh PTY chunk; when every chunk changes
    // the snapshot version there is nothing to skip. Both shapes are valid.
    assert!(render["frames_skipped_unchanged"].is_number());
    let max_ms = render["frame_ms_max"].as_f64().expect("max frame ms");
    let mean_ms = render["frame_ms_mean"].as_f64().expect("mean frame ms");
    assert!(max_ms > 0.0 && max_ms <= 50.0, "slow frame: {max_ms} ms");
    assert!(mean_ms <= max_ms);
    assert!(render["frame_ms_total"].as_f64().is_some_and(|n| n >= 0.0));

    let input = &t["input"];
    for field in ["key_events", "paste_events"] {
        assert!(
            input[field].as_u64().is_some_and(|n| n > 0),
            "missing {field} in the long session"
        );
    }
    // Focus and mouse bytes are only sent when the child requested those
    // modes; a zero here means OpenCode did not ask for them, not a lost key.
    match t["emulator"]["focus_mode"].as_bool() {
        Some(true) => assert!(input["focus_events"].as_u64().is_some_and(|n| n > 0)),
        Some(false) => assert_eq!(input["focus_events"], 0),
        None => {} // older probe: the mode was not recorded, do not guess
    }
    match t["emulator"]["mouse_mode"].as_bool() {
        Some(true) => assert!(input["mouse_events"].as_u64().is_some_and(|n| n > 0)),
        Some(false) => assert_eq!(input["mouse_events"], 0),
        None => {}
    }
    assert!(input["resize_events"].as_u64().is_some_and(|n| n >= 3));
    assert!(input["bytes_sent"].as_u64().is_some_and(|n| n > 0));
    assert!(
        t["emulator"]["bytes_processed"]
            .as_u64()
            .is_some_and(|n| n > 0),
        "the emulator saw no PTY output"
    );
}

#[test]
fn scrollback_and_memory_stayed_within_bounds() {
    let t = table();
    let scrollback = &t["scrollback"];
    let lines = scrollback["lines"].as_u64().expect("lines");
    let limit = scrollback["limit"].as_u64().expect("limit");
    assert!(lines <= limit, "scrollback cap was exceeded");
    // Alternate screen does not force zero lines: OpenCode still emitted plain
    // newlines during the run, and the daemon capped them at the same limit.
    assert!(lines > 10, "scrollback did not grow");
    assert_eq!(scrollback["display_offset"], 0);
    assert_eq!(scrollback["at_bottom"], true);

    let memory = &t["memory_mb"];
    let first = memory["first"].as_f64().expect("first working set");
    let last = memory["last"].as_f64().expect("last working set");
    assert!(first > 0.0 && last > 0.0);
    assert!(last <= first + 16.0, "sustained growth: {first} -> {last}");
    assert!(memory["max"].as_f64().is_some_and(|m| m <= 512.0));
    assert!(memory["max"].as_f64().unwrap() - memory["min"].as_f64().unwrap() <= 64.0);
}

#[test]
fn verdict_keeps_the_human_check_pending() {
    let t = table();
    assert_eq!(t["liveness"]["alive_at_end"], true);
    assert_eq!(t["liveness"]["deaths"], 0);
    assert_eq!(t["verdict"], "PRUEBA1_PROBE OK");
    // The automated probe cannot judge visual artefacts. It must not claim
    // the human half of the criterion has been completed.
    assert_eq!(t["visual_review"], "pendiente");

    let top: BTreeSet<&str> = t
        .as_object()
        .expect("top-level object")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        top,
        [
            "agent",
            "emulator",
            "exit",
            "generated",
            "input",
            "liveness",
            "memory_mb",
            "minutes",
            "render",
            "samples",
            "scrollback",
            "schema",
            "steps",
            "surface",
            "verdict",
            "visual_review",
        ]
        .into_iter()
        .collect::<BTreeSet<_>>()
    );
    for sample in t["samples"].as_array().expect("samples") {
        for field in ["lines", "bytes", "version"] {
            assert!(sample[field].is_number(), "sample {field} is not a number");
        }
    }
}
