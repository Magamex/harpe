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
    observe_with_status(dir).0
}

/// Same as `observe`, plus a one-line reason when either evidence directory
/// could not be read. Missing directories are normal and produce `None`.
pub fn observe_with_status(dir: &Path) -> (WorkflowInputs, Option<String>) {
    let mut inputs = WorkflowInputs::default();
    let mut problems = Vec::new();

    let tasks = TaskStore::new(dir.join("tasks"));
    match tasks.list() {
        Ok(docs) => {
            for doc in docs {
                if doc.pending.iter().any(|line| asks_decision(line)) {
                    inputs.decision_pending = true;
                }
                if !doc.pending.is_empty() {
                    inputs.open_tasks += 1;
                }
            }
        }
        Err(error) => problems.push(format!("tareas: {}", error.root_cause())),
    }

    let receipts = ReceiptStore::new(dir.join("receipts"));
    match receipts.newest() {
        Ok(newest) => {
            inputs.latest_receipt_verdict = newest.as_ref().map(|receipt| receipt.verdict.clone());
            inputs.receipt_candidate = newest.and_then(|receipt| {
                (!receipt.candidate.trim().is_empty()).then(|| receipt.candidate.clone())
            });
        }
        Err(error) => problems.push(format!("recibos: {}", error.root_cause())),
    }

    let evidence = (!problems.is_empty()).then(|| bounded_reason(&problems.join("; ")));
    (inputs, evidence)
}

/// One line, at most 120 characters, safe to put in a row or a detail pane.
fn bounded_reason(reason: &str) -> String {
    let flat: String = reason
        .chars()
        .map(|ch| if ch == '\n' || ch == '\r' { ' ' } else { ch })
        .collect();
    if flat.chars().count() <= 120 {
        flat
    } else {
        let mut clipped: String = flat.chars().take(119).collect();
        clipped.push('…');
        clipped
    }
}

/// Read the files the effective profile actually uses. A fast or bypassed
/// panel ignores task and receipt evidence instead of paging on it.
pub fn observe_for(dir: &Path, plan: &FlowPlan) -> WorkflowInputs {
    observe_for_with_status(dir, plan).0
}

/// Same as `observe_for`, keeping the bounded evidence reason.
pub fn observe_for_with_status(dir: &Path, plan: &FlowPlan) -> (WorkflowInputs, Option<String>) {
    let (inputs, evidence) = observe_with_status(dir);
    (filter_for_plan(&inputs, plan), evidence)
}

/// File observations plus the RDD binding: the current candidate the review
/// motor sees and whether a matching human ack exists. Review off leaves both
/// at their legacy defaults.
pub fn observe_rdd(dir: &Path, repo: &Path, plan: &FlowPlan) -> WorkflowInputs {
    let (inputs, _) = observe_with_status(dir);
    let mut inputs = filter_for_plan(&inputs, plan);
    inputs.review_on = plan.review_required;
    if !plan.review_required {
        return inputs;
    }
    if let crate::review::ReviewStatus::Ready(view) = crate::review::observe(repo, dir) {
        inputs.current_candidate = Some(view.candidate.clone());
        bind_receipt(&mut inputs, dir, &view.candidate);
        inputs.ack = harpe_review::rdd::read_ack(dir, &view.candidate).is_some();
    }
    inputs
}

/// Prefer the receipt produced for this exact candidate. The project `.harpe`
/// can hold receipts from sibling worktrees, so the newest one is not always
/// this panel's; without a match the newest stays and the stale/missing rules
/// keep their meaning.
pub fn bind_receipt(inputs: &mut WorkflowInputs, dir: &Path, candidate: &str) {
    let Ok(found) = ReceiptStore::new(dir.join("receipts")).for_candidate(candidate) else {
        return;
    };
    if let Some(receipt) = found {
        inputs.latest_receipt_verdict = Some(receipt.verdict.clone());
        inputs.receipt_candidate = Some(receipt.candidate.clone());
    }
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
    if !plan.review_required {
        filtered.current_candidate = None;
        filtered.receipt_candidate = None;
        filtered.ack = false;
        filtered.review_on = false;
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

    fn temp_dir(label: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "harpe-workflow-{label}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(root.join("receipts")).expect("root");
        root
    }

    fn receipt(candidate: &str, day: &str, suffix: &str, verdict: &str) -> harpe_receipts::Receipt {
        harpe_receipts::Receipt {
            id: format!("{day}-{}-{suffix}", &candidate[..12]),
            date: day.to_owned(),
            candidate: candidate.to_owned(),
            verdict: verdict.to_owned(),
            passed: 0,
            failed: 1,
            checks: Vec::new(),
        }
    }

    fn put(root: &std::path::Path, receipt: &harpe_receipts::Receipt, seconds_old: u64) {
        let path = root.join("receipts").join(format!("{}.json", receipt.id));
        std::fs::write(&path, serde_json::to_string(receipt).expect("json")).expect("write");
        let file = std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .expect("open");
        file.set_modified(
            std::time::SystemTime::now() - std::time::Duration::from_secs(seconds_old),
        )
        .expect("mtime");
    }

    #[test]
    fn a_renamed_receipt_gives_no_verdict() {
        let root = temp_dir("renamed");
        let mut odd = receipt(&"e".repeat(64), "2026-12-09", "00000000", "ok");
        odd.id = "2026-12-09-renamed".to_owned();
        std::fs::write(
            root.join("receipts/2026-12-09-renamed.json"),
            serde_json::to_string(&odd).expect("json"),
        )
        .expect("write");
        let (inputs, status) = observe_with_status(&root);
        assert_eq!(inputs.latest_receipt_verdict, None);
        assert_eq!(inputs.receipt_candidate, None);
        assert!(status.is_none(), "{status:?}");
        // With a diff (a candidate) but no usable receipt the flow verifies.
        let flow = WorkflowInputs {
            current_candidate: Some(odd.candidate.clone()),
            review_on: true,
            ..Default::default()
        };
        let step = next(&flow);
        assert_eq!(step.label, "verificar");
        assert_eq!(step.rule, "evidence-missing");
        // A candidate from the diff does not invent a binding either.
        let mut bound = WorkflowInputs::default();
        bind_receipt(&mut bound, &root, &odd.candidate);
        assert_eq!(bound.latest_receipt_verdict, None);
        assert_eq!(bound.receipt_candidate, None);
        // A receipt that follows the contract still counts.
        let good = receipt(&"f".repeat(64), "2026-12-08", "11111111", "fallo");
        put(&root, &good, 600);
        let (inputs, _) = observe_with_status(&root);
        assert_eq!(inputs.latest_receipt_verdict.as_deref(), Some("fallo"));
        assert_eq!(
            inputs.receipt_candidate.as_deref(),
            Some(good.candidate.as_str())
        );
        let _ = std::fs::remove_dir_all(&root);
    }
    #[test]
    fn a_broken_newest_receipt_keeps_the_older_verdict() {
        let root = temp_dir("broken");
        let good = receipt(&"a".repeat(64), "2026-12-08", "11111111", "fallo");
        put(&root, &good, 600);
        std::fs::write(
            root.join("receipts/2026-12-09-aaaaaaaaaaaa-22222222.json"),
            "{roto",
        )
        .expect("broken");
        let broken = root.join("receipts/2026-12-09-aaaaaaaaaaaa-22222222.json");
        std::fs::OpenOptions::new()
            .write(true)
            .open(&broken)
            .expect("open")
            .set_modified(std::time::SystemTime::now())
            .expect("mtime");
        let (inputs, status) = observe_with_status(&root);
        assert_eq!(inputs.latest_receipt_verdict.as_deref(), Some("fallo"));
        assert_eq!(
            inputs.receipt_candidate.as_deref(),
            Some(good.candidate.as_str())
        );
        assert!(status.is_none(), "{status:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn bind_receipt_finds_the_candidate_below_thirty_others() {
        let root = temp_dir("bind");
        let wanted = receipt(&"b".repeat(64), "2026-11-01", "33333333", "ok");
        put(&root, &wanted, 500_000);
        for index in 0..30u32 {
            let mut other = receipt(
                &format!("{:064x}", index + 1),
                "2026-12-09",
                &format!("{index:08x}"),
                "fallo",
            );
            other.candidate = format!("{:064x}", index + 1);
            put(&root, &other, 100 - u64::from(index));
        }
        let mut inputs = WorkflowInputs {
            receipt_candidate: Some("c".repeat(64)),
            latest_receipt_verdict: Some("fallo".to_owned()),
            ..Default::default()
        };
        bind_receipt(&mut inputs, &root, &wanted.candidate);
        assert_eq!(
            inputs.receipt_candidate.as_deref(),
            Some(wanted.candidate.as_str())
        );
        assert_eq!(inputs.latest_receipt_verdict.as_deref(), Some("ok"));
        // No receipt for this candidate: nothing changes.
        let mut untouched = WorkflowInputs {
            receipt_candidate: Some("c".repeat(64)),
            latest_receipt_verdict: Some("fallo".to_owned()),
            ..Default::default()
        };
        bind_receipt(&mut untouched, &root, &"d".repeat(64));
        assert_eq!(untouched.receipt_candidate, Some("c".repeat(64)));
        assert_eq!(untouched.latest_receipt_verdict.as_deref(), Some("fallo"));
        let _ = std::fs::remove_dir_all(&root);
    }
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
    fn an_off_review_plan_clears_the_rdd_binding() {
        let inputs = WorkflowInputs {
            current_candidate: Some("a".repeat(64)),
            receipt_candidate: Some("a".repeat(64)),
            ack: true,
            review_on: true,
            ..Default::default()
        };
        let off = Profile::Balanced.plan_for(PanelMode::Off);
        let filtered = filter_for_plan(&inputs, &off);
        assert!(filtered.current_candidate.is_none());
        assert!(filtered.receipt_candidate.is_none());
        assert!(!filtered.ack);
        assert!(!filtered.review_on);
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
        assert_eq!(
            observe_with_status(Path::new("no-existe-harpe-workflow")).1,
            None
        );
    }

    #[test]
    fn an_unreadable_tasks_path_is_reported_but_receipts_still_count() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("harpe-workflow-evidence-{nanos}"));
        std::fs::create_dir_all(dir.join("receipts")).expect("receipts");
        std::fs::write(dir.join("tasks"), "not a directory").expect("tasks file");
        // The store contract: `<date>-<candidate12>-<rest>`.
        std::fs::write(
            dir.join("receipts")
                .join("2026-12-04-cccccccccccc-11111111.json"),
            serde_json::json!({
                "id": "2026-12-04-cccccccccccc-11111111",
                "date": "2026-12-04",
                "candidate": "c".repeat(64),
                "verdict": "fallo",
                "passed": 0,
                "failed": 1,
                "checks": []
            })
            .to_string(),
        )
        .expect("receipt");

        let (inputs, evidence) = observe_with_status(&dir);

        assert_eq!(inputs.latest_receipt_verdict.as_deref(), Some("fallo"));
        let evidence = evidence.expect("partial evidence");
        assert!(evidence.contains("tareas:"), "{evidence}");
        assert!(evidence.chars().count() <= 120);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
