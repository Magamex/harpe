//! File-side observations for the workflow motor.
//!
//! The dashboard passes the detector's PTY state separately, so this module
//! only reads the plain files written by `harpe tasks` and `harpe receipts`.
//! Missing directories are normal: they mean "no evidence yet", not an error.

use std::path::Path;

use harpe_profile::FlowPlan;
use harpe_receipts::ReceiptStore;
use harpe_tasks::TaskStore;
use harpe_workflow::{next, NextKind, WorkflowInputs};

/// Read task and receipt files under `dir` (`<dir>/tasks`, `<dir>/receipts`).
pub fn observe(dir: &Path) -> WorkflowInputs {
    let mut inputs = WorkflowInputs::default();

    let tasks = TaskStore::new(dir.join("tasks"));
    if let Ok(docs) = tasks.list() {
        for doc in docs {
            if doc.pending.iter().any(|line| asks_decision(line)) {
                inputs.decision_pending = true;
            }
            if !doc.pending.is_empty() {
                inputs.open_tasks += 1;
            }
        }
    }

    let receipts = ReceiptStore::new(dir.join("receipts"));
    if let Ok(list) = receipts.list() {
        inputs.latest_receipt_verdict = list.first().map(|receipt| receipt.verdict.clone());
    }

    inputs
}

/// Read the files the effective profile actually uses. A fast or bypassed
/// panel ignores task and receipt evidence instead of paging on it.
pub fn observe_for(dir: &Path, plan: &FlowPlan) -> WorkflowInputs {
    filter_for_plan(&observe(dir), plan)
}

/// Apply a plan to already-read observations, keeping the PTY state untouched.
pub fn filter_for_plan(inputs: &WorkflowInputs, plan: &FlowPlan) -> WorkflowInputs {
    let mut filtered = inputs.clone();
    if !plan.task_documents {
        filtered.open_tasks = 0;
        filtered.decision_pending = false;
    }
    if !plan.receipt_required {
        filtered.latest_receipt_verdict = None;
    }
    filtered
}

/// The one step valid for a panel, after its profile has filtered the file
/// evidence. The detector's PTY state is still honoured by `next`.
pub fn step_for(inputs: &WorkflowInputs, plan: &FlowPlan) -> NextKind {
    next(&filter_for_plan(inputs, plan)).kind
}

/// A pending line that literally asks for a human decision. This is opt-in
/// plain text, so adding such a line is the only way a file can page someone.
fn asks_decision(line: &str) -> bool {
    let lower = line.trim().to_ascii_lowercase();
    lower.starts_with("decisión:") || lower.starts_with("decision:")
}

#[cfg(test)]
mod tests {
    use super::*;
    use harpe_profile::{PanelMode, Profile};

    #[test]
    fn a_fast_plan_ignores_file_evidence() {
        let inputs = WorkflowInputs {
            open_tasks: 2,
            decision_pending: true,
            latest_receipt_verdict: Some("fallo".to_owned()),
            ..Default::default()
        };
        let fast = Profile::Minimal.plan_for(PanelMode::Inherit);
        assert_eq!(filter_for_plan(&inputs, &fast), WorkflowInputs::default());

        let balanced = Profile::Balanced.plan_for(PanelMode::Inherit);
        assert_eq!(filter_for_plan(&inputs, &balanced), inputs);

        let off = Profile::Balanced.plan_for(PanelMode::Off);
        assert_eq!(filter_for_plan(&inputs, &off), WorkflowInputs::default());
    }

    #[test]
    fn decision_markers_are_explicit() {
        assert!(asks_decision("Decisión: ¿aceptamos el rollback?"));
        assert!(asks_decision("decision: needs a human"));
        assert!(!asks_decision("falta revisar el rollback"));
        assert!(!asks_decision("la decisión fue aceptada"));
    }

    #[test]
    fn a_missing_directory_has_no_evidence() {
        let inputs = observe(Path::new("no-existe-harpe-workflow"));
        assert_eq!(inputs, WorkflowInputs::default());
    }
}
