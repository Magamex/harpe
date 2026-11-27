//! Workflow states derived from files and the PTY.
//!
//! This is a small deterministic motor: the schema below declares the order in
//! which observations are considered, and `derive` returns the first matching
//! rule together with its id. It never asks the model what step comes next and
//! it never writes files. The four states are the ones in the base document:
//! `trabajando`, `verificando`, `listo` y `necesita decisión`.

use std::fmt;

/// The four workflow states shown in the sidebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkflowState {
    Working,
    Verifying,
    Ready,
    NeedsDecision,
}

impl fmt::Display for WorkflowState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Working => write!(f, "trabajando"),
            Self::Verifying => write!(f, "verificando"),
            Self::Ready => write!(f, "listo"),
            Self::NeedsDecision => write!(f, "necesita decisión"),
        }
    }
}

/// Everything the motor looks at: files plus the detector's PTY state.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkflowInputs {
    /// Detector state string, e.g. `WaitingPermission`.
    pub agent_state: String,
    /// Task documents with a non-empty `## Pendiente` section.
    pub open_tasks: usize,
    /// A task explicitly asks for a human decision in `## Pendiente`.
    pub decision_pending: bool,
    /// Verdict of the newest receipt, if there is one.
    pub latest_receipt_verdict: Option<String>,
}

/// A named condition in the declared schema.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Condition {
    WaitingPermission,
    DecisionPending,
    FailedReceipt,
    ReadyEvidence,
    VerifyingEvidence,
    Always,
}

/// One declared transition, evaluated in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Transition {
    pub id: &'static str,
    pub when: Condition,
    pub to: WorkflowState,
}

impl Transition {
    pub fn matches(&self, inputs: &WorkflowInputs) -> bool {
        match self.when {
            Condition::WaitingPermission => inputs.agent_state == "WaitingPermission",
            Condition::DecisionPending => inputs.decision_pending,
            Condition::FailedReceipt => inputs.latest_receipt_verdict.as_deref() == Some("fallo"),
            Condition::ReadyEvidence => {
                inputs.open_tasks == 0 && inputs.latest_receipt_verdict.as_deref() == Some("ok")
            }
            Condition::VerifyingEvidence => {
                inputs.open_tasks > 0 && inputs.latest_receipt_verdict.as_deref() == Some("ok")
            }
            Condition::Always => true,
        }
    }
}

/// The schema. Order is priority: a permission prompt wins over a failed
/// receipt, and evidence is only trusted after the explicit asks are handled.
pub const TRANSITIONS: &[Transition] = &[
    Transition {
        id: "permission",
        when: Condition::WaitingPermission,
        to: WorkflowState::NeedsDecision,
    },
    Transition {
        id: "decision_pending",
        when: Condition::DecisionPending,
        to: WorkflowState::NeedsDecision,
    },
    Transition {
        id: "failed_receipt",
        when: Condition::FailedReceipt,
        to: WorkflowState::NeedsDecision,
    },
    Transition {
        id: "ready",
        when: Condition::ReadyEvidence,
        to: WorkflowState::Ready,
    },
    Transition {
        id: "verifying",
        when: Condition::VerifyingEvidence,
        to: WorkflowState::Verifying,
    },
    Transition {
        id: "working",
        when: Condition::Always,
        to: WorkflowState::Working,
    },
];

/// Result of a decision: the state and the rule that produced it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkflowDecision {
    pub state: WorkflowState,
    pub rule: &'static str,
}

/// Return the first matching rule. The fallback guarantees a total function.
pub fn derive(inputs: &WorkflowInputs) -> WorkflowDecision {
    let rule = TRANSITIONS
        .iter()
        .find(|transition| transition.matches(inputs))
        .expect("the schema ends with an unconditional transition");
    WorkflowDecision {
        state: rule.to,
        rule: rule.id,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decision_rule_ids_are_unique() {
        let mut ids: Vec<&str> = TRANSITIONS.iter().map(|rule| rule.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), TRANSITIONS.len());
    }
}
