//! `workflow.json`: gates, labels and suggested commands without new states.

use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use harpe_workflow::{
    derive, derive_with, next, next_with, Config, Gates, NextKind, WorkflowInputs, WorkflowState,
};

fn temp(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "harpe-workflow-config-{label}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&path).expect("temp");
    path
}

fn capped() -> WorkflowInputs {
    WorkflowInputs {
        current_candidate: Some("a".repeat(64)),
        receipt_candidate: Some("a".repeat(64)),
        latest_receipt_verdict: Some("ok".to_owned()),
        review_on: true,
        ..Default::default()
    }
}

#[test]
fn the_default_config_decides_exactly_like_the_declared_schema() {
    let cases = [
        WorkflowInputs {
            agent_state: "WaitingPermission".to_owned(),
            ..Default::default()
        },
        WorkflowInputs {
            review_on: true,
            current_candidate: Some("a".repeat(64)),
            receipt_candidate: Some("a".repeat(64)),
            latest_receipt_verdict: Some("fallo".to_owned()),
            ..Default::default()
        },
        WorkflowInputs {
            review_on: true,
            current_candidate: Some("a".repeat(64)),
            ..Default::default()
        },
        WorkflowInputs {
            ack: true,
            ..capped()
        },
    ];
    let config = Config::default();
    for inputs in cases {
        assert_eq!(derive(&inputs), derive_with(&inputs, &config));
        assert_eq!(next(&inputs).label, next_with(&inputs, &config).label);
        assert_eq!(next(&inputs).command, next_with(&inputs, &config).command);
    }
    assert_eq!(
        derive_with(
            &WorkflowInputs {
                agent_state: "WaitingPermission".to_owned(),
                ..Default::default()
            },
            &config
        )
        .rule,
        "permission"
    );
    assert_eq!(
        derive_with(
            &WorkflowInputs {
                review_on: true,
                current_candidate: Some("a".repeat(64)),
                receipt_candidate: Some("a".repeat(64)),
                latest_receipt_verdict: Some("fallo".to_owned()),
                ..Default::default()
            },
            &config
        )
        .rule,
        "failed_receipt"
    );
}

#[test]
fn a_disabled_gate_is_skipped_and_the_ack_can_stop_being_required() {
    let failed = WorkflowInputs {
        review_on: true,
        current_candidate: Some("a".repeat(64)),
        receipt_candidate: Some("a".repeat(64)),
        latest_receipt_verdict: Some("fallo".to_owned()),
        ..Default::default()
    };
    const FAILED_OFF: &str =
        r#"{"schema":"harpe-workflow-config/v1","gates":{"failed_receipt":false}}"#;
    let config = Config::parse_text(FAILED_OFF).expect("config");
    let decision = derive_with(&failed, &config);
    assert_eq!(decision.state, WorkflowState::Working);
    assert_eq!(decision.rule, "working");

    let clean_without_ack = capped();
    assert_eq!(
        derive_with(&clean_without_ack, &Config::default()).rule,
        "ack-required"
    );
    assert_eq!(
        derive_with(&clean_without_ack, &Config::default()).state,
        WorkflowState::NeedsDecision
    );
    const ACK_OFF: &str = r#"{"schema":"harpe-workflow-config/v1","gates":{"ack_required":false}}"#;
    let ack_off = Config::parse_text(ACK_OFF).expect("config");
    let decision = derive_with(&clean_without_ack, &ack_off);
    assert_eq!(decision.state, WorkflowState::Ready);
    assert_eq!(decision.rule, "ready");
    assert!(!ack_off.gates.ack_required);
    assert!(Gates::default().ack_required);
    let step = next_with(&clean_without_ack, &ack_off);
    assert_eq!(step.kind, NextKind::Deliver);
    assert_eq!(step.label, "entregar");
}

#[test]
fn custom_labels_and_commands_reach_the_next_step() {
    const CUSTOM: &str = r#"{
        "schema":"harpe-workflow-config/v1",
        "labels":{"decide":"elegir"},
        "commands":{"decide":"harpe elegir --panel a"}
    }"#;
    let config = Config::parse_text(CUSTOM).expect("config");
    let inputs = WorkflowInputs {
        agent_state: "WaitingPermission".to_owned(),
        ..Default::default()
    };
    let step = next_with(&inputs, &config);
    assert_eq!(step.kind, NextKind::Decide);
    assert_eq!(step.label, "elegir");
    assert_eq!(step.command, "harpe elegir --panel a");
    assert!(step.prompt.contains("elegir"), "{}", step.prompt);
    assert!(step.prompt.contains("harpe elegir"), "{}", step.prompt);
    // The default is untouched: labels only change when declared.
    let default = next_with(&inputs, &Config::default());
    assert_eq!(default.label, "decidir");
    assert_eq!(default.command, "harpe agents");
}

#[test]
fn unknown_keys_long_labels_controls_and_broken_files_are_rejected() {
    let schema = "harpe-workflow-config/v1";
    assert!(Config::parse_text(&format!(r#"{{"schema":"{schema}","extra":true}}"#)).is_err());
    assert!(Config::parse_text(&format!(
        r#"{{"schema":"{schema}","gates":{{"permission":false}},"labels":{{"decide":"{}"}}}}"#,
        "x".repeat(25)
    ))
    .is_err());
    assert!(Config::parse_text(&format!(
        r#"{{"schema":"{schema}","commands":{{"verify":"echo\u0007"}}}}"#
    ))
    .is_err());
    assert!(Config::parse_text(r#"{"schema":"otro/v1","gates":{}}"#).is_err());

    let root = temp("load");
    fs::write(root.join("workflow.json"), "{ not json").expect("write");
    let (config, error) = Config::load(&root);
    assert_eq!(config, Config::default());
    let error = error.expect("bounded error");
    assert!(error.chars().count() <= 120, "{error}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_valid_file_loads_and_a_missing_one_is_silent() {
    let root = temp("valid");
    let raw = r#"{"schema":"harpe-workflow-config/v1","gates":{"permission":false,"ack_required":false}}"#;
    fs::write(root.join("workflow.json"), raw).expect("write");
    let (config, error) = Config::load(&root);
    assert_eq!(error, None);
    assert!(!config.gates.permission);
    assert!(!config.gates.ack_required);
    assert!(config.gates.decision_pending);
    assert_eq!(config.labels.decide, "decidir");
    assert_eq!(config.labels.continue_step, "continuar");
    assert!(config.commands.decide.is_none());
    let _ = fs::remove_dir_all(&root);

    let missing = root.join("no-existe");
    let (config, error) = Config::load(&missing);
    assert_eq!(config, Config::default());
    assert_eq!(error, None);
}
