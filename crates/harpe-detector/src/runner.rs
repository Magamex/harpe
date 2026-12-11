//! Recording runner: replays bytes and events, prints transitions and scores
//! them against ground-truth labels.
//!
//! Besides `start`/`output`/`resize`/`end`, recordings may contain:
//!   {"type":"ground_truth","at_ms":123,"state":"Working"}
//!   {"type":"plugin_event","at_ms":123,"event":{...}}
//!   {"timestamp":"...","kind":"event","payload":{...}}   (V2 plugin log)

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result};
use harpe_pty::recording::{b64_decode, read_jsonl, Event};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::detector::Detector;
use crate::rules::HeuristicsConfig;
use crate::state::{AgentState, SignalSource, Transition};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct GroundTruth {
    pub at_ms: u64,
    pub state: AgentState,
}

#[derive(Debug, Clone)]
pub struct Line {
    pub t_ms: u64,
    pub kind: LineKind,
}

#[derive(Debug, Clone)]
pub enum LineKind {
    Start { cols: u16, rows: u16 },
    Output { data: Vec<u8> },
    Resize { cols: u16, rows: u16 },
    End,
    GroundTruth(GroundTruth),
    PluginEvent(Value),
}

#[derive(Clone, Debug, Default)]
pub struct RunOptions {
    pub config: Option<PathBuf>,
    pub session_filter: Option<String>,
    /// Maximum time window for pairing an inferred transition with a label.
    pub tolerance_ms: u64,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct RunReport {
    pub recording: String,
    pub transitions: Vec<Transition>,
    pub ground_truth: Vec<GroundTruth>,
    pub matched: Vec<(GroundTruth, Transition)>,
    pub false_positives: Vec<Transition>,
    pub false_negatives: Vec<GroundTruth>,
    pub per_state: BTreeMap<String, (usize, usize)>,
    pub accuracy: Option<f64>,
    pub mean_offset_ms: Option<f64>,
    pub mean_feed_us: f64,
    pub feed_calls: usize,
    pub bytes: u64,
    pub errors: Vec<String>,
}

/// Converts a `harpe-pty` recording event into a runner line.
fn line_from_event(event: Event, errors: &mut Vec<String>) -> Option<Line> {
    let (t_ms, kind) = match event {
        Event::Start {
            t_ms, cols, rows, ..
        } => (t_ms, LineKind::Start { cols, rows }),
        Event::Output { t_ms, data_b64 } => match b64_decode(&data_b64) {
            Ok(data) => (t_ms, LineKind::Output { data }),
            Err(error) => {
                errors.push(format!("invalid base64 at {t_ms} ms: {error}"));
                return None;
            }
        },
        Event::Resize { t_ms, cols, rows } => (t_ms, LineKind::Resize { cols, rows }),
        Event::End { t_ms } => (t_ms, LineKind::End),
    };
    Some(Line { t_ms, kind })
}

/// Reads a recording. Canonical recordings come from `harpe-pty`; diagnostic
/// recordings mix in extra event types, so those use the permissive reader.
/// Unparseable lines are reported as non-fatal errors.
pub fn read_lines(path: &Path) -> Result<(Vec<Line>, Vec<String>)> {
    if let Ok(events) = read_jsonl(path) {
        let mut errors = Vec::new();
        let lines = events
            .into_iter()
            .filter_map(|event| line_from_event(event, &mut errors))
            .collect();
        return Ok((lines, errors));
    }
    read_diagnostic_lines(path)
}

fn read_diagnostic_lines(path: &Path) -> Result<(Vec<Line>, Vec<String>)> {
    let raw = std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    let mut lines = Vec::new();
    let mut errors = Vec::new();
    let mut t = 0u64;

    for (index, text) in raw.lines().enumerate() {
        if text.trim().is_empty() {
            continue;
        }
        let value: Value = match serde_json::from_str(text) {
            Ok(value) => value,
            Err(error) => {
                errors.push(format!("line {}: invalid JSON: {error}", index + 1));
                continue;
            }
        };
        let t_ms = value.get("t_ms").and_then(Value::as_u64).unwrap_or(t);
        t = t_ms;

        let event_type = value.get("type").and_then(Value::as_str).unwrap_or("");
        let kind = match event_type {
            "start" | "output" | "resize" | "end" => {
                match serde_json::from_value::<Event>(value.clone()) {
                    Ok(event) => line_from_event(event, &mut errors).map(|line| line.kind),
                    Err(error) => {
                        errors.push(format!("line {}: invalid event: {error}", index + 1));
                        None
                    }
                }
            }
            "ground_truth" => match serde_json::from_value::<GroundTruth>(value.clone()) {
                Ok(ground_truth) => Some(LineKind::GroundTruth(ground_truth)),
                Err(error) => {
                    errors.push(format!("line {}: invalid ground truth: {error}", index + 1));
                    None
                }
            },
            "plugin_event" => Some(LineKind::PluginEvent(
                value.get("event").cloned().unwrap_or(value),
            )),
            _ if value.get("kind").is_some() && value.get("payload").is_some() => {
                Some(LineKind::PluginEvent(value))
            }
            _ => {
                errors.push(format!("line {}: unknown type '{event_type}'", index + 1));
                None
            }
        };
        if let Some(kind) = kind {
            lines.push(Line { t_ms, kind });
        }
    }
    Ok((lines, errors))
}

pub fn run(path: &Path, options: &RunOptions) -> Result<RunReport> {
    let (lines, errors) = read_lines(path)?;
    let mut size = (80u16, 24u16);
    for line in &lines {
        if let LineKind::Start { cols, rows } = line.kind {
            size = (cols, rows);
            break;
        }
    }
    let config = match &options.config {
        Some(path) => HeuristicsConfig::load(path)?,
        None => HeuristicsConfig::embedded(),
    };
    let mut detector = Detector::new(size.0, size.1, config);
    if let Some(id) = &options.session_filter {
        detector = detector.with_session_filter(id.clone());
    }

    let mut ground_truth = Vec::new();
    let mut bytes = 0u64;
    let mut feed_us = 0f64;
    let mut feed_calls = 0usize;
    let mut ended = false;
    for line in &lines {
        detector.set_time_ms(line.t_ms);
        match &line.kind {
            LineKind::Start { .. } => {}
            LineKind::Output { data } => {
                let start = Instant::now();
                detector.feed_bytes(data);
                feed_us += start.elapsed().as_secs_f64() * 1_000_000.0;
                feed_calls += 1;
                bytes += data.len() as u64;
            }
            LineKind::Resize { cols, rows } => {
                let start = Instant::now();
                detector.resize(*cols, *rows);
                feed_us += start.elapsed().as_secs_f64() * 1_000_000.0;
                feed_calls += 1;
            }
            LineKind::End => ended = true,
            LineKind::GroundTruth(label) => ground_truth.push(label.clone()),
            LineKind::PluginEvent(event) => {
                let start = Instant::now();
                detector.feed_event(&event.to_string());
                feed_us += start.elapsed().as_secs_f64() * 1_000_000.0;
                feed_calls += 1;
            }
        }
    }
    if ended {
        detector.mark_closed();
    }

    let mut report = RunReport {
        recording: path.to_string_lossy().into_owned(),
        transitions: detector.transitions().to_vec(),
        ground_truth: ground_truth.clone(),
        bytes,
        feed_calls,
        mean_feed_us: if feed_calls > 0 {
            feed_us / feed_calls as f64
        } else {
            0.0
        },
        errors,
        ..Default::default()
    };
    score(&mut report, options.tolerance_ms);
    Ok(report)
}

/// One-to-one pairing by time proximity and matching destination state.
fn score(report: &mut RunReport, tolerance_ms: u64) {
    if report.ground_truth.is_empty() {
        report.accuracy = None;
        return;
    }
    let tolerance = tolerance_ms.max(1);
    let mut used = vec![false; report.transitions.len()];
    let mut matched = Vec::new();
    for label in &report.ground_truth {
        let mut best: Option<(usize, u64)> = None;
        for (index, transition) in report.transitions.iter().enumerate() {
            if used[index] || transition.to != label.state {
                continue;
            }
            let distance = transition.at_ms.abs_diff(label.at_ms);
            if distance <= tolerance && best.is_none_or(|(_, current)| distance < current) {
                best = Some((index, distance));
            }
        }
        if let Some((index, _)) = best {
            used[index] = true;
            matched.push((label.clone(), report.transitions[index].clone()));
        }
    }
    report.false_positives = report
        .transitions
        .iter()
        .enumerate()
        .filter(|(index, transition)| !used[*index] && transition.to != AgentState::Unknown)
        .map(|(_, transition)| transition.clone())
        .collect();
    report.false_negatives = report
        .ground_truth
        .iter()
        .filter(|label| {
            !matched.iter().any(|(candidate, _)| {
                candidate.at_ms == label.at_ms && candidate.state == label.state
            })
        })
        .cloned()
        .collect();
    for label in &report.ground_truth {
        let entry = report
            .per_state
            .entry(label.state.as_str().to_owned())
            .or_insert((0, 0));
        entry.1 += 1;
        if matched
            .iter()
            .any(|(candidate, _)| candidate.at_ms == label.at_ms && candidate.state == label.state)
        {
            entry.0 += 1;
        }
    }
    report.accuracy = Some(matched.len() as f64 / report.ground_truth.len() as f64);
    report.mean_offset_ms = if matched.is_empty() {
        None
    } else {
        Some(
            matched
                .iter()
                .map(|(label, transition)| transition.at_ms.abs_diff(label.at_ms) as f64)
                .sum::<f64>()
                / matched.len() as f64,
        )
    };
    report.matched = matched;
}

pub fn print_report(report: &RunReport) {
    println!("recording: {}", report.recording);
    println!(
        "bytes processed: {} | feed calls: {} | mean feed cost: {:.2} us",
        report.bytes, report.feed_calls, report.mean_feed_us
    );
    if report.transitions.is_empty() {
        println!("transitions: (none)");
    } else {
        println!("transitions (t_ms relative):");
        for transition in &report.transitions {
            let source = match transition.source {
                SignalSource::Plugin => "plugin",
                SignalSource::Declared => "declarado",
                SignalSource::Heuristic => "heuristic",
            };
            println!(
                "  {:>7} ms  {:>18} -> {:<18} [{}] {}",
                transition.at_ms,
                transition.from.as_str(),
                transition.to.as_str(),
                source,
                transition.rule
            );
        }
    }
    if report.ground_truth.is_empty() {
        println!("ground truth: none");
    } else {
        println!("ground truth: {} labels", report.ground_truth.len());
        println!(
            "accuracy: {:.1}% ({}/{})",
            100.0 * report.accuracy.unwrap_or(0.0),
            report.matched.len(),
            report.ground_truth.len()
        );
        let mut states: Vec<_> = report.per_state.iter().collect();
        states.sort_by_key(|(state, _)| *state);
        for (state, (ok, total)) in states {
            println!("  {state}: {ok}/{total}");
        }
        println!(
            "false positives: {} | false negatives: {}",
            report.false_positives.len(),
            report.false_negatives.len()
        );
        if let Some(offset) = report.mean_offset_ms {
            println!("mean time offset of matches: {offset:.1} ms");
        }
    }
    if !report.errors.is_empty() {
        println!("read warnings: {}", report.errors.len());
        for error in &report.errors {
            println!("  {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use harpe_pty::recording::{b64_encode, write_jsonl};

    use super::*;
    use std::io::Write;

    fn tmp(name: &str, content: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "harpe-detector-{name}-{}.jsonl",
            std::process::id()
        ));
        let mut file = std::fs::File::create(&path).unwrap();
        file.write_all(content.as_bytes()).unwrap();
        path
    }

    #[test]
    fn reads_canonical_recording_from_harpe_pty() {
        let path = tmp("canonical", "");
        write_jsonl(
            &path,
            &[
                Event::Start {
                    t_ms: 0,
                    cols: 80,
                    rows: 24,
                    command: vec!["opencode".into()],
                },
                Event::Output {
                    t_ms: 10,
                    data_b64: b64_encode(b"Load"),
                },
                Event::End { t_ms: 30 },
            ],
        )
        .unwrap();

        let (lines, errors) = read_lines(&path).unwrap();
        assert!(errors.is_empty());
        assert_eq!(lines.len(), 3);
        assert!(matches!(lines[1].kind, LineKind::Output { ref data } if data == b"Load"));
        assert!(matches!(lines[2].kind, LineKind::End));
    }

    #[test]
    fn reads_ground_truth_and_plugin_lines() {
        let path = tmp(
            "mixed",
            r#"{"type":"start","t_ms":0,"cols":80,"rows":24,"command":[]}
{"type":"output","t_ms":10,"data_b64":"TG9hZA=="}
{"type":"ground_truth","at_ms":10,"state":"Working"}
{"type":"plugin_event","at_ms":20,"event":{"type":"session.execution.succeeded","data":{"sessionID":"s"}}}
{"type":"end","t_ms":30}
"#,
        );
        let (lines, errors) = read_lines(&path).unwrap();
        assert!(errors.is_empty());
        assert_eq!(lines.len(), 5);
        assert!(matches!(lines[1].kind, LineKind::Output { .. }));
        assert!(matches!(lines[2].kind, LineKind::GroundTruth(_)));
        assert!(matches!(lines[3].kind, LineKind::PluginEvent(_)));
    }

    #[test]
    fn accuracy_and_false_positives() {
        let path = tmp(
            "score",
            r#"{"type":"ground_truth","at_ms":100,"state":"Working"}
{"type":"ground_truth","at_ms":200,"state":"Done"}
"#,
        );
        let mut report = run(&path, &RunOptions::default()).unwrap();
        report.transitions.push(Transition {
            at_ms: 105,
            from: AgentState::Unknown,
            to: AgentState::Working,
            source: SignalSource::Heuristic,
            rule: "r".into(),
        });
        score(&mut report, 50);
        assert_eq!(report.accuracy, Some(0.5));
        assert_eq!(report.false_negatives.len(), 1);
    }
}
