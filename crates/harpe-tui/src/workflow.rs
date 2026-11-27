//! File-side observations for the workflow motor.
//!
//! The dashboard passes the detector's PTY state separately, so this module
//! only reads the plain files written by `harpe tasks` and `harpe receipts`.
//! Missing directories are normal: they mean "no evidence yet", not an error.

use std::path::Path;

use harpe_receipts::ReceiptStore;
use harpe_tasks::TaskStore;
use harpe_workflow::WorkflowInputs;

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

/// A pending line that literally asks for a human decision. This is opt-in
/// plain text, so adding such a line is the only way a file can page someone.
fn asks_decision(line: &str) -> bool {
    let lower = line.trim().to_ascii_lowercase();
    lower.starts_with("decisión:") || lower.starts_with("decision:")
}

#[cfg(test)]
mod tests {
    use super::*;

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
