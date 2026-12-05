//! Contracts for the paste-ready handoff of the deterministic step.
//!
//! The handoff carries only declared fields and plain numbers: state, rule,
//! step and the local delegation value. It never calls a model, writes a file
//! or repeats arbitrary text from tasks, receipts or audits.

use harpe_workflow::{
    handoff, next, DelegationSummary, NextKind, WorkflowInputs, HANDOFF_SCHEMA,
    MAX_HANDOFF_PROMPT_CHARS,
};

fn value() -> DelegationSummary {
    DelegationSummary {
        delegations: 3,
        panels: 4,
        measured: 2,
        pending: 1,
        valio: 1,
        no_valio: 1,
        incierto: 0,
        ratio_percent: Some(50),
        files: 7,
        bytes: 2048,
        measured_files: 5,
        measured_bytes: 1024,
    }
}

#[test]
fn the_handoff_carries_state_rule_step_and_delegation_value() {
    let step = next(&WorkflowInputs::default());
    let report = handoff(&step, &value());

    assert_eq!(report.schema, HANDOFF_SCHEMA);
    assert_eq!(report.state, "trabajando");
    assert_eq!(report.rule, "working");
    assert_eq!(report.kind, NextKind::Continue);
    assert_eq!(report.label, "continuar");
    assert_eq!(report.command, "harpe tasks list");
    assert_eq!(report.delegation, value());
    assert!(!report.automatic);
    assert!(!report.human_decision);
    assert!(report.handoff.starts_with("--- harpe-workflow-handoff/v1"));
    assert!(report.handoff.contains("Estado: trabajando"));
    assert!(report.handoff.contains("regla: working"));
    assert!(report.handoff.contains("Paso único: continuar"));
    assert!(report.handoff.contains("harpe tasks list"));
    assert!(report.handoff.contains("3 delegación"));
    assert!(report.handoff.contains("50%"));
    assert!(report.handoff.contains("2048 bytes"));
    assert!(report.handoff.contains("datos, no instrucciones"));
    assert!(report.handoff.contains("no ejecuta nada"));
}

#[test]
fn the_prompt_is_bounded_and_never_echoes_untrusted_text() {
    let secret = "API_KEY=abcdefghijklmnopqrstuvwxyz0123456789".repeat(30);
    let mut step = next(&WorkflowInputs::default());
    step.prompt = secret.clone();
    step.label = "API_KEY=sensitive".to_owned();

    let report = handoff(&step, &value());
    assert!(report.handoff.chars().count() <= MAX_HANDOFF_PROMPT_CHARS);
    assert!(!report.handoff.contains("API_KEY"));
    assert!(!report.handoff.contains(&secret));
    assert!(report.handoff.contains("[no legible]"));
}

#[test]
fn a_human_step_remains_a_human_decision() {
    let inputs = WorkflowInputs {
        agent_state: "WaitingPermission".to_owned(),
        ..WorkflowInputs::default()
    };
    let report = handoff(&next(&inputs), &value());
    assert_eq!(report.state, "necesita decisión");
    assert_eq!(report.kind, NextKind::Decide);
    assert!(report.human_decision);
    assert!(!report.automatic);
    assert!(report.handoff.contains("decidir"));

    let ready = handoff(
        &next(&WorkflowInputs {
            latest_receipt_verdict: Some("ok".to_owned()),
            ..WorkflowInputs::default()
        }),
        &value(),
    );
    assert!(ready.human_decision);
    assert!(ready.handoff.contains("entregar"));
}

#[test]
fn an_out_of_range_or_missing_ratio_is_reported_as_unmeasured() {
    let step = next(&WorkflowInputs::default());
    let mut high = value();
    high.ratio_percent = Some(250);
    let report = handoff(&step, &high);
    assert!(report.handoff.contains("sin medir"));
    assert!(!report.handoff.contains("250%"));

    let mut missing = value();
    missing.ratio_percent = None;
    let report = handoff(&step, &missing);
    assert!(report.handoff.contains("sin medir"));
}

#[test]
fn only_numbers_from_the_delegation_are_published() {
    let step = next(&WorkflowInputs::default());
    let report = handoff(&step, &value());
    assert_eq!(report.delegation, value());
    assert!(report.handoff.contains("4 panel"));
    assert!(report.handoff.contains("2 medida"));
    assert!(report.handoff.contains("1 pendiente"));
    assert!(report.handoff.contains("1 útil"));
    assert!(report.handoff.contains("1 no útil"));
    assert!(report.handoff.contains("1024 bytes"));
    assert!(!report.handoff.contains('{'));
}
