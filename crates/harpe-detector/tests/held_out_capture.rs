//! Prueba 3: held-out capture with real PTY bytes and aligned plugin events.
//!
//! The fixture is captured by `scripts/detector-held-out-check.ps1` from a real
//! OpenCode V2 session running behind a private Harpe daemon. Ground-truth
//! labels are declared by the capture script from the plugin log, never from
//! the heuristic rules under test.

use std::path::{Path, PathBuf};

use harpe_detector::plugin_events::parse_event;
use harpe_detector::runner::{self, LineKind, RunOptions};
use harpe_detector::state::AgentState;

const TOLERANCE_MS: u64 = 5000;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures")
        .join(name)
}

fn run(name: &str) -> runner::RunReport {
    let path = fixture(name);
    assert!(
        path.is_file(),
        "missing held-out fixture {}; run scripts/detector-held-out-check.ps1",
        path.display()
    );
    runner::run(
        &path,
        &RunOptions {
            tolerance_ms: TOLERANCE_MS,
            ..Default::default()
        },
    )
    .expect("run held-out fixture")
}

#[test]
fn held_out_fixture_is_well_formed() {
    let path = fixture("held_out_v2.jsonl");
    let (lines, errors) = runner::read_lines(&path).expect("read held-out fixture");
    assert!(errors.is_empty(), "unreadable lines: {errors:?}");
    assert!(
        lines.len() > 20,
        "capture looks too short: {} lines",
        lines.len()
    );

    let mut last = 0u64;
    let mut outputs = 0;
    let mut events = 0;
    for line in &lines {
        assert!(line.t_ms >= last, "timestamps must be monotonic");
        last = line.t_ms;
        match line.kind {
            LineKind::Output { .. } => outputs += 1,
            LineKind::PluginEvent(_) => events += 1,
            _ => {}
        }
    }
    assert!(outputs > 5, "expected real PTY bytes, got {outputs} chunks");
    assert!(events > 5, "expected plugin events, got {events} events");
}

#[test]
fn held_out_labels_cover_the_required_states() {
    let report = run("held_out_v2.jsonl");
    let expected = [
        AgentState::Working,
        AgentState::Done,
        AgentState::WaitingPermission,
        AgentState::Error,
        AgentState::Retrying,
        AgentState::Closed,
    ];
    for state in expected {
        assert!(
            report.ground_truth.iter().any(|label| label.state == state),
            "no held-out label for {state}"
        );
    }
}

#[test]
fn plugin_events_are_time_aligned_with_labels() {
    let path = fixture("held_out_v2.jsonl");
    let (lines, _) = runner::read_lines(&path).expect("read held-out fixture");
    let event_times: Vec<u64> = lines
        .iter()
        .filter_map(|line| match line.kind {
            LineKind::PluginEvent(_) => Some(line.t_ms),
            _ => None,
        })
        .collect();
    for line in &lines {
        if let LineKind::GroundTruth(label) = &line.kind {
            if label.state == AgentState::Closed {
                continue; // process death has no plugin event by design
            }
            assert!(
                event_times
                    .iter()
                    .any(|t| t.abs_diff(label.at_ms) <= TOLERANCE_MS),
                "label {:?} at {} ms has no aligned plugin event",
                label.state,
                label.at_ms
            );
        }
    }
}

#[test]
fn detector_scores_at_least_95_percent_on_held_out() {
    let report = run("held_out_v2.jsonl");
    let accuracy = report.accuracy.unwrap_or(0.0);
    assert!(
        accuracy >= 0.95,
        "held-out accuracy {:.1}% is below 95%; false positives {:?}, false negatives {:?}",
        accuracy * 100.0,
        report.false_positives,
        report.false_negatives
    );
    assert!(
        report.false_negatives.is_empty(),
        "missed labels: {:?}",
        report.false_negatives
    );
}

#[test]
fn held_out_heuristics_still_recognise_work_and_idle() {
    let report = run("held_out_v2_heuristics.jsonl");
    for state in [AgentState::Working, AgentState::Done] {
        assert!(
            report.transitions.iter().any(|t| t.to == state),
            "heuristic-only replay never reached {state}: {:?}",
            report.transitions
        );
    }
}

#[test]
fn retry_hook_maps_to_retrying() {
    let signal = parse_event(
        r#"{"kind":"hook","payload":{"name":"session.retry","event":{"sessionID":"s1","decision":{"retry":true,"delay":0}}}}"#,
    )
    .expect("parse retry hook");
    assert_eq!(signal.state, Some(AgentState::Retrying));
    assert_eq!(signal.session_id.as_deref(), Some("s1"));
}
