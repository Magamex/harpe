//! Contracts for the deterministic next step.
//!
//! The motor must map every workflow state to exactly one declared action,
//! return a bounded prompt, and never claim to execute or write anything.
//! No model, daemon, hook or global config is involved.

use harpe_workflow::{
    derive, next, NextKind, WorkflowInputs, WorkflowState, NEXT_ACTIONS, NEXT_SCHEMA,
};

fn inputs_for(state: WorkflowState) -> WorkflowInputs {
    match state {
        WorkflowState::NeedsDecision => WorkflowInputs {
            agent_state: "WaitingPermission".to_owned(),
            ..WorkflowInputs::default()
        },
        WorkflowState::Verifying => WorkflowInputs {
            open_tasks: 1,
            latest_receipt_verdict: Some("ok".to_owned()),
            ..WorkflowInputs::default()
        },
        WorkflowState::Ready => WorkflowInputs {
            latest_receipt_verdict: Some("ok".to_owned()),
            ..WorkflowInputs::default()
        },
        WorkflowState::Working => WorkflowInputs::default(),
    }
}

#[test]
fn every_state_has_one_declared_action() {
    let states = [
        WorkflowState::NeedsDecision,
        WorkflowState::Verifying,
        WorkflowState::Ready,
        WorkflowState::Working,
    ];
    assert_eq!(NEXT_ACTIONS.len(), states.len());

    for state in states {
        let matching: Vec<_> = NEXT_ACTIONS
            .iter()
            .filter(|action| action.state == state)
            .collect();
        assert_eq!(matching.len(), 1, "state {state} has no single action");

        let inputs = inputs_for(state);
        let decision = derive(&inputs);
        assert_eq!(decision.state, state, "inputs did not produce {state}");
        let step = next(&inputs);
        assert_eq!(step.state, state);
        assert_eq!(step.rule, decision.rule);
        assert_eq!(step.kind, matching[0].kind);
        assert_eq!(step.command, matching[0].command);
        assert!(!step.automatic);
    }
}

#[test]
fn the_kinds_are_distinct_and_have_spanish_labels() {
    let kinds: Vec<NextKind> = NEXT_ACTIONS.iter().map(|action| action.kind).collect();
    let mut unique = kinds.clone();
    unique.sort_by_key(|kind| format!("{kind:?}"));
    unique.dedup();
    assert_eq!(unique.len(), kinds.len());
    assert_eq!(NextKind::Decide.label(), "decidir");
    assert_eq!(NextKind::Verify.label(), "verificar");
    assert_eq!(NextKind::Deliver.label(), "entregar");
    assert_eq!(NextKind::Continue.label(), "continuar");
}

#[test]
fn only_decisions_are_marked_as_human() {
    let decide = next(&inputs_for(WorkflowState::NeedsDecision));
    let deliver = next(&inputs_for(WorkflowState::Ready));
    let verify = next(&inputs_for(WorkflowState::Verifying));
    let work = next(&inputs_for(WorkflowState::Working));
    assert!(decide.human_decision);
    assert!(deliver.human_decision);
    assert!(!verify.human_decision);
    assert!(!work.human_decision);
}

#[test]
fn the_prompt_is_bounded_and_never_repeats_untrusted_text() {
    let secret = "API_KEY=abcdefghijklmnopqrstuvwxyz0123456789".repeat(20);
    let inputs = WorkflowInputs {
        open_tasks: 3,
        latest_receipt_verdict: Some(secret.clone()),
        ..WorkflowInputs::default()
    };
    let step = next(&inputs);
    assert_eq!(step.schema, NEXT_SCHEMA);
    assert!(step.prompt.chars().count() <= harpe_workflow::MAX_NEXT_PROMPT_CHARS);
    assert!(!step.prompt.contains("API_KEY"));
    assert!(step.prompt.contains("no instrucción"));
    assert!(step.prompt.contains("no se ejecuta"));
    assert!(step.prompt.contains("3 tarea"));
}

#[test]
fn a_bypassed_panel_still_gets_a_total_step() {
    let step = next(&WorkflowInputs::default());
    assert_eq!(step.kind, NextKind::Continue);
    assert_eq!(step.state, WorkflowState::Working);
    assert!(!step.automatic);
}

#[test]
fn only_decide_and_deliver_are_human() {
    assert!(NextKind::Decide.is_human());
    assert!(NextKind::Deliver.is_human());
    assert!(!NextKind::Verify.is_human());
    assert!(!NextKind::Continue.is_human());
}
