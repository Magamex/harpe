//! The flow overlay reads real files and never writes them.

use std::collections::HashMap;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use harpe_server::resources::ResourceUsage;
use harpe_server::session::SessionInfo;
use harpe_tasks::{Risk, TaskRequest, TaskStore, Understanding};
use harpe_tui::flow;
use harpe_tui::workflow::observe;
use harpe_tui::workspaces::{parse_tab_spec, Workspaces};
use harpe_workflow::{next, NextKind, NextStep, WorkflowState};

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("harpe-flow-{label}-{nanos}"));
        fs::create_dir_all(&path).expect("temp");
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn info(id: &str) -> SessionInfo {
    SessionInfo {
        id: id.to_owned(),
        command: vec!["opencode".to_owned()],
        alive: true,
        cols: 80,
        rows: 24,
        state: "Working".to_owned(),
        needs_decision: false,
        lines: 0,
        bytes: 0,
        limit_lines: 10_000,
        pid: None,
        usage: ResourceUsage::default(),
        delegated: false,
        worktree: None,
        repo: None,
        cwd: None,
        title: None,
        declared: None,
    }
}

fn tree(id: &str) -> Workspaces {
    Workspaces::from_specs(vec![parse_tab_spec(&format!("repo/tab1:{id}"), 1).unwrap()]).unwrap()
}

fn create_task(root: &Path) -> String {
    let store = TaskStore::new(root.join("tasks"));
    let id = store
        .create(&TaskRequest {
            title: "Elegir parser".to_owned(),
            understanding: Understanding::Unclear,
            risk: Risk::High,
            resumable_from_diff: false,
            spec: "Hay dos opciones viables.".to_owned(),
            now: UNIX_EPOCH + Duration::from_secs(1_795_651_200),
        })
        .expect("task")
        .id
        .expect("document");
    store
        .update(&id, None, Some("decisión: elegir parser"))
        .expect("pending");
    id
}

fn failed_receipt(root: &Path) {
    let dir = root.join("receipts");
    fs::create_dir_all(&dir).expect("receipts");
    // The store contract: `<date>-<candidate12>-<rest>`.
    let receipt = serde_json::json!({
        "id": "2026-12-04-abcabcabcabc-11111111",
        "date": "2026-12-04",
        "candidate": "abc",
        "verdict": "fallo",
        "passed": 0,
        "failed": 1,
        "checks": []
    });
    fs::write(
        dir.join("2026-12-04-abcabcabcabc-11111111.json"),
        serde_json::to_string_pretty(&receipt).unwrap(),
    )
    .expect("receipt");
}

fn step(root: &Path) -> NextStep {
    let mut inputs = observe(root);
    inputs.agent_state = "Working".to_owned();
    next(&inputs)
}

fn rows_for(id: &str, step: NextStep) -> Vec<flow::Row> {
    let tree = tree(id);
    let infos = HashMap::from([(id.to_owned(), info(id))]);
    let steps = HashMap::from([(id.to_owned(), step)]);
    flow::rows(&tree, &infos, &steps, &HashMap::new(), None)
}

#[test]
fn a_pending_decision_names_decidir() {
    let root = TempDir::new("decision");
    create_task(&root.path);
    let step = step(&root.path);
    assert_eq!(step.state, WorkflowState::NeedsDecision);
    assert_eq!(step.kind, NextKind::Decide);
    assert_eq!(step.rule, "decision_pending");

    let rows = rows_for("aaa", step);
    let text = flow::row_text(&rows[0], 118);
    assert!(text.contains("decidir"), "{text}");
    assert!(text.contains("necesita decisión"), "{text}");
}

#[test]
fn a_failed_receipt_needs_a_decision() {
    let root = TempDir::new("receipt");
    failed_receipt(&root.path);
    let step = step(&root.path);
    assert_eq!(step.state, WorkflowState::NeedsDecision);
    assert_eq!(step.kind, NextKind::Decide);
    assert_eq!(step.rule, "failed_receipt");

    let rows = rows_for("aaa", step);
    let text = flow::row_text(&rows[0], 62);
    assert!(text.contains("decidir"), "{text}");
    assert!(text.contains("regla: failed_receipt"), "{text}");
}

#[test]
fn a_pending_decision_wins_over_a_failed_receipt() {
    let root = TempDir::new("both");
    create_task(&root.path);
    failed_receipt(&root.path);
    let step = step(&root.path);
    assert_eq!(step.kind, NextKind::Decide);
    assert_eq!(step.rule, "decision_pending");
}

#[test]
fn reading_the_flow_does_not_write() {
    let root = TempDir::new("readonly");
    create_task(&root.path);
    failed_receipt(&root.path);
    let before = tree_hash(&root.path);

    let inputs = observe(&root.path);
    let step = next(&inputs);
    let rows = rows_for("aaa", step.clone());
    let text = flow::row_text(&rows[0], 62);
    let copied = flow::copy_block(&step);
    assert!(!text.is_empty());
    assert!(copied.starts_with("--- harpe-workflow-next/v1"));

    assert_eq!(tree_hash(&root.path), before);
}

fn tree_hash(root: &Path) -> u64 {
    fn visit(dir: &Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
        for entry in fs::read_dir(dir).expect("read dir") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                visit(&path, out);
            } else {
                let bytes = fs::read(&path).expect("read file");
                out.push((path, bytes));
            }
        }
    }
    let mut entries = Vec::new();
    visit(root, &mut entries);
    entries.sort_by(|left, right| left.0.cmp(&right.0));
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for (path, bytes) in entries {
        path.hash(&mut hasher);
        bytes.hash(&mut hasher);
    }
    hasher.finish()
}
