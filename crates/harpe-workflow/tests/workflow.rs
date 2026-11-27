//! Contracts for the four workflow states and their declared transitions.
//! The motor decides; the model is never asked what step comes next.

use harpe_workflow::{derive, Condition, Transition, WorkflowInputs, WorkflowState, TRANSITIONS};

fn inputs() -> WorkflowInputs {
    WorkflowInputs {
        agent_state: "Working".to_owned(),
        open_tasks: 1,
        decision_pending: false,
        latest_receipt_verdict: None,
    }
}

#[test]
fn the_four_states_are_named_in_spanish() {
    assert_eq!(WorkflowState::Working.to_string(), "trabajando");
    assert_eq!(WorkflowState::Verifying.to_string(), "verificando");
    assert_eq!(WorkflowState::Ready.to_string(), "listo");
    assert_eq!(
        WorkflowState::NeedsDecision.to_string(),
        "necesita decisión"
    );
}

#[test]
fn the_schema_declares_every_state_and_ends_in_working() {
    let targets: Vec<WorkflowState> = TRANSITIONS.iter().map(|rule| rule.to).collect();
    for state in [
        WorkflowState::Working,
        WorkflowState::Verifying,
        WorkflowState::Ready,
        WorkflowState::NeedsDecision,
    ] {
        assert!(targets.contains(&state), "{state} is not declared");
    }
    assert_eq!(TRANSITIONS.last().unwrap().when, Condition::Always);
    assert_eq!(TRANSITIONS.last().unwrap().to, WorkflowState::Working);
}

#[test]
fn no_files_yet_means_working() {
    let decision = derive(&WorkflowInputs::default());
    assert_eq!(decision.state, WorkflowState::Working);
    assert_eq!(decision.rule, "working");
}

#[test]
fn an_open_task_is_work_until_there_is_passing_evidence() {
    let mut input = inputs();
    assert_eq!(derive(&input).state, WorkflowState::Working);

    input.latest_receipt_verdict = Some("ok".to_owned());
    let decision = derive(&input);
    assert_eq!(decision.state, WorkflowState::Verifying);
    assert_eq!(decision.rule, "verifying");
}

#[test]
fn passing_evidence_without_open_tasks_is_ready() {
    let mut input = inputs();
    input.open_tasks = 0;
    input.latest_receipt_verdict = Some("ok".to_owned());

    let decision = derive(&input);
    assert_eq!(decision.state, WorkflowState::Ready);
    assert_eq!(decision.rule, "ready");
}

#[test]
fn a_permission_prompt_or_a_failed_receipt_needs_a_decision() {
    let mut input = inputs();
    input.agent_state = "WaitingPermission".to_owned();
    input.latest_receipt_verdict = Some("fallo".to_owned());

    let decision = derive(&input);
    assert_eq!(decision.state, WorkflowState::NeedsDecision);
    assert_eq!(decision.rule, "permission");

    input.agent_state = "Working".to_owned();
    let decision = derive(&input);
    assert_eq!(decision.rule, "failed_receipt");
    assert_eq!(decision.state, WorkflowState::NeedsDecision);
}

#[test]
fn a_task_can_explicitly_ask_for_a_human_decision() {
    let mut input = inputs();
    input.decision_pending = true;
    input.latest_receipt_verdict = Some("ok".to_owned());

    let decision = derive(&input);
    assert_eq!(decision.rule, "decision_pending");
    assert_eq!(decision.state, WorkflowState::NeedsDecision);
}

#[test]
fn a_receipt_without_checks_is_not_false_evidence() {
    let mut input = inputs();
    input.latest_receipt_verdict = Some("sin checks".to_owned());
    assert_eq!(derive(&input).state, WorkflowState::Working);
}

#[test]
fn a_declared_rule_can_be_checked_directly() {
    let rule = Transition {
        id: "permission",
        when: Condition::WaitingPermission,
        to: WorkflowState::NeedsDecision,
    };
    let mut input = inputs();
    input.agent_state = "WaitingPermission".to_owned();
    assert!(rule.matches(&input));
    input.agent_state = "Working".to_owned();
    assert!(!rule.matches(&input));
}
