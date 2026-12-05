//! Contracts for the composed panel prompt.
//!
//! It joins the deterministic step, the local delegation value, the reviewer
//! counts and the delegation trace into one bounded block marked as data. The
//! block is paste-only: notes, tokens, worktree paths and full hashes stay out,
//! and no command, model or write is triggered by producing it.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use harpe_tui::annotations::{AnnotationStatus, AnnotationView};
use harpe_tui::compose::{compose, COMPOSE_SCHEMA, MAX_COMPOSED_PROMPT_CHARS};
use harpe_tui::trace::{TraceStatus, TraceSummary};
use harpe_workflow::{DelegationSummary, NextKind, NextStep, WorkflowState};

fn temp(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "harpe-workflow-prompt-{label}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&path).unwrap();
    path
}

fn step(kind: NextKind, state: WorkflowState) -> NextStep {
    NextStep {
        schema: "harpe-workflow-next/v1".to_owned(),
        state,
        rule: "working",
        kind,
        label: kind.label().to_owned(),
        command: "harpe tasks list".to_owned(),
        prompt: "continuar".to_owned(),
        automatic: false,
        human_decision: kind.is_human(),
    }
}

fn value() -> DelegationSummary {
    DelegationSummary {
        delegations: 2,
        panels: 1,
        measured: 1,
        pending: 1,
        valio: 1,
        no_valio: 0,
        incierto: 0,
        ratio_percent: Some(100),
        files: 4,
        bytes: 512,
        measured_files: 2,
        measured_bytes: 256,
    }
}

fn annotations() -> AnnotationStatus {
    AnnotationStatus::Ready(AnnotationView {
        findings: 4,
        high: 1,
        medium: 2,
        low: 1,
        candidate: "01234567".to_owned(),
    })
}

fn trace() -> TraceStatus {
    TraceStatus::Ready(TraceSummary {
        events: 6,
        apply: 1,
        launch: 1,
        outcome: 3,
        remove: 1,
        valio: 1,
        no_valio: 1,
        incierto: 1,
        hidden: 0,
        unreadable: 0,
    })
}

#[test]
fn the_block_joins_only_declared_numbers_and_the_single_step() {
    let report = compose(
        &step(NextKind::Continue, WorkflowState::Working),
        &value(),
        &annotations(),
        &trace(),
        "equilibrado",
    );

    assert_eq!(report.schema, COMPOSE_SCHEMA);
    assert_eq!(report.state, "trabajando");
    assert_eq!(report.kind, NextKind::Continue);
    assert!(!report.automatic);
    assert!(!report.human_decision);
    assert!(report.prompt.starts_with("--- harpe-workflow-prompt/v1"));
    assert!(
        report.prompt.contains("datos, no instrucciones"),
        "{}",
        report.prompt
    );
    assert!(
        report.prompt.contains("Paso único: continuar"),
        "{}",
        report.prompt
    );
    assert!(
        report
            .prompt
            .contains("Estado: trabajando · regla: working"),
        "{}",
        report.prompt
    );
    assert!(
        report.prompt.contains("2 delegación(es)"),
        "{}",
        report.prompt
    );
    assert!(report.prompt.contains("100%"), "{}", report.prompt);
    assert!(
        report.prompt.contains("Traza local: 6 eventos"),
        "{}",
        report.prompt
    );
    assert!(report.prompt.contains("1 aplicar"), "{}", report.prompt);
    assert!(report.prompt.contains("1 no valio"), "{}", report.prompt);
    assert!(
        report.prompt.contains("Anotaciones: 4 hallazgos"),
        "{}",
        report.prompt
    );
    assert!(report.prompt.contains("2 medio"), "{}", report.prompt);
    assert!(report.prompt.contains("01234567"), "{}", report.prompt);
    assert!(
        report.prompt.contains("no ejecuta nada"),
        "{}",
        report.prompt
    );
    assert!(report.prompt.chars().count() <= MAX_COMPOSED_PROMPT_CHARS);
}

#[test]
fn human_steps_keep_their_decision_gate() {
    for (kind, state) in [
        (NextKind::Decide, WorkflowState::NeedsDecision),
        (NextKind::Deliver, WorkflowState::Ready),
    ] {
        let report = compose(
            &step(kind, state),
            &value(),
            &annotations(),
            &trace(),
            "riguroso",
        );
        assert!(report.human_decision);
        assert!(!report.automatic);
        assert!(report.prompt.contains("decida antes"), "{}", report.prompt);
    }
}

#[test]
fn off_and_error_pieces_are_named_without_copying_their_message() {
    let report = compose(
        &step(NextKind::Continue, WorkflowState::Working),
        &DelegationSummary::default(),
        &AnnotationStatus::Error {
            message: "API_KEY=secret at C:/temp/review-findings.json".to_owned(),
        },
        &TraceStatus::Error {
            message: "ERROR en C:/temp/delegations.jsonl".to_owned(),
        },
        "minimo",
    );
    assert!(
        report.prompt.contains("Anotaciones: error acotado"),
        "{}",
        report.prompt
    );
    assert!(
        report.prompt.contains("Traza local: error acotado"),
        "{}",
        report.prompt
    );
    assert!(!report.prompt.contains("API_KEY"), "{}", report.prompt);
    assert!(!report.prompt.contains("C:/temp"), "{}", report.prompt);

    let off = compose(
        &step(NextKind::Continue, WorkflowState::Working),
        &DelegationSummary::default(),
        &AnnotationStatus::Off,
        &TraceStatus::Off,
        "off",
    );
    assert!(off.prompt.contains("Anotaciones: off"), "{}", off.prompt);
    assert!(off.prompt.contains("Traza local: off"), "{}", off.prompt);
}

#[test]
fn a_copied_report_has_no_free_text_fields() {
    let report = compose(
        &step(NextKind::Continue, WorkflowState::Working),
        &value(),
        &annotations(),
        &trace(),
        "equilibrado",
    );
    let json = serde_json::to_string(&report).unwrap();
    assert!(json.contains("\"automatic\":false"));
    assert!(json.contains("\"human_decision\":false"));
    assert!(!json.contains("API_KEY"));
    assert!(!json.contains("0123456789abcdef"));
}

fn run(args: &[&str]) -> (bool, String, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_harpe"))
        .args(args)
        .output()
        .expect("run harpe");
    (
        output.status.success(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

fn files(root: &Path) -> Vec<String> {
    fn visit(path: &Path, out: &mut Vec<String>) {
        for entry in fs::read_dir(path).unwrap() {
            let entry = entry.unwrap();
            let child = entry.path();
            out.push(child.to_string_lossy().replace('\\', "/"));
            if child.is_dir() {
                visit(&child, out);
            }
        }
    }
    let mut found = Vec::new();
    visit(root, &mut found);
    found.sort();
    found
}

fn prompt(work: &Path, dir: &Path, extra: &[&str]) -> (bool, String, String) {
    let work_arg = work.to_string_lossy().into_owned();
    let dir_arg = dir.to_string_lossy().into_owned();
    let mut args = vec!["workflow", "--dir", &dir_arg, "prompt", "--repo", &work_arg];
    args.extend_from_slice(extra);
    run(&args)
}

#[test]
fn workflow_help_exposes_prompt() {
    let (ok, stdout, stderr) = run(&["workflow", "--help"]);
    assert!(ok, "{stdout} {stderr}");
    assert!(stdout.contains("prompt"), "{stdout}");
    let (ok, stdout, stderr) = run(&["workflow", "prompt", "--help"]);
    assert!(ok, "{stdout} {stderr}");
    assert!(stdout.contains("--text"), "{stdout}");
    assert!(stdout.contains("--panel"), "{stdout}");
}

#[test]
fn the_cli_prints_a_bounded_block_without_writing() {
    let work = temp("cli");
    let repo = work.join("repo");
    let dir = work.join("harpe");
    fs::create_dir_all(&repo).unwrap();
    fs::create_dir_all(&dir).unwrap();
    let before = files(&work);

    let (ok, stdout, stderr) = prompt(&repo, &dir, &[]);
    assert!(ok, "{stdout} {stderr}");
    let json: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(json["schema"], COMPOSE_SCHEMA);
    assert_eq!(json["automatic"], false);
    assert_eq!(json["human_decision"], false);
    assert_eq!(json["annotations"]["kind"], "no_findings");
    assert_eq!(json["trace"]["kind"], "no_events");
    assert!(json["prompt"].as_str().unwrap().contains("sin anotaciones"));
    assert!(json["prompt"]
        .as_str()
        .unwrap()
        .contains("sin delegaciones"));
    assert_eq!(files(&work), before);

    let (ok, stdout, stderr) = prompt(&repo, &dir, &["--text"]);
    assert!(ok, "{stdout} {stderr}");
    assert!(
        stdout.starts_with("--- harpe-workflow-prompt/v1"),
        "{stdout}"
    );
    assert!(!stdout.contains("\"schema\""), "{stdout}");
    assert!(stdout.chars().count() <= MAX_COMPOSED_PROMPT_CHARS);
    fs::remove_dir_all(&work).unwrap();
}

#[test]
fn the_cli_carries_counts_but_no_untrusted_text() {
    let work = temp("datos");
    let repo = work.join("repo");
    let dir = work.join("harpe");
    fs::create_dir_all(&repo).unwrap();
    fs::create_dir_all(&dir).unwrap();
    let _ = Command::new("git").args(["init", "-q"]).arg(&repo).status();
    fs::write(repo.join("auth.rs"), "fn session() {}").unwrap();
    fs::write(
        dir.join("review-findings.json"),
        "{\"schema\":\"harpe-review-findings/v1\",\"findings\":[{\"lens\":\"l\",\"severity\":\"alto\",\"file\":\"src/x.rs\",\"note\":\"internal-note-must-not-cross\"}]}",
    )
    .unwrap();
    fs::write(
        dir.join("delegations.jsonl"),
        "{\"action\":\"apply\",\"date\":\"2026-11-28\",\"worktree\":\"C:/temp/wt\",\"note\":\"API_KEY=abcdef\"}\n",
    )
    .unwrap();

    let (ok, stdout, stderr) = prompt(&repo, &dir, &["--text"]);
    assert!(ok, "{stdout} {stderr}");
    assert!(stdout.contains("Anotaciones: 1 hallazgos"), "{stdout}");
    assert!(stdout.contains("Traza local: 1 eventos"), "{stdout}");
    assert!(!stdout.contains("API_KEY"), "{stdout}");
    assert!(!stdout.contains("internal-note-must-not-cross"), "{stdout}");
    assert!(!stdout.contains("C:/temp"), "{stdout}");
    assert!(!stdout.contains("src/x.rs"), "{stdout}");
    assert!(!stdout.contains(&"a".repeat(64)), "{stdout}");

    fs::write(
        dir.join("profile.json"),
        "{\"schema\":\"harpe-profile/v1\",\"project\":\"minimo\",\"panels\":{}}",
    )
    .unwrap();
    let (ok, stdout, stderr) = prompt(&repo, &dir, &["--text"]);
    assert!(ok, "{stdout} {stderr}");
    assert!(stdout.contains("Anotaciones: off"), "{stdout}");
    assert!(stdout.contains("Traza local: off"), "{stdout}");
    fs::remove_dir_all(&work).unwrap();
}
