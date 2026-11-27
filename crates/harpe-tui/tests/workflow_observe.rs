//! The TUI observes plain files from the other workflow slices; it does not
//! ask the model and does not change the daemon protocol.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use harpe_receipts::{CheckSpec, ChecksConfig, ReceiptStore};
use harpe_tasks::{Risk, TaskRequest, TaskStore, Understanding};
use harpe_tui::workflow::{observe, step_for};
use harpe_workflow::{derive, NextKind, WorkflowState};

fn temp(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!("harpe-observe-{label}-{nanos}"));
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn command(text: &str) -> Vec<String> {
    let parts: &[&str] = if cfg!(windows) {
        &["cmd.exe", "/c", text]
    } else {
        &["/bin/sh", "-c", text]
    };
    parts.iter().map(|value| (*value).to_owned()).collect()
}

#[test]
fn tasks_and_receipts_become_workflow_observations() {
    let dir = temp("files");
    let tasks = TaskStore::new(dir.join("tasks"));
    let plan = tasks
        .create(&TaskRequest {
            title: "Migrar el esquema".to_owned(),
            understanding: Understanding::Unclear,
            risk: Risk::Low,
            resumable_from_diff: true,
            spec: "Hay que decidir el formato.".to_owned(),
            now: SystemTime::now(),
        })
        .unwrap();
    let id = plan.id.unwrap();
    tasks
        .update(&id, None, Some("decisión: ¿aceptamos el rollback?"))
        .unwrap();

    let receipts = ReceiptStore::new(dir.join("receipts"));
    receipts
        .create(
            Path::new(&dir),
            &[],
            &ChecksConfig {
                checks: vec![CheckSpec {
                    name: "saludo".to_owned(),
                    command: command("echo recibo-ok"),
                }],
                findings: Vec::new(),
            },
            SystemTime::now(),
        )
        .unwrap();

    let inputs = observe(&dir);
    assert_eq!(inputs.open_tasks, 1);
    assert!(inputs.decision_pending);
    assert_eq!(inputs.latest_receipt_verdict.as_deref(), Some("ok"));
    assert_eq!(derive(&inputs).state, WorkflowState::NeedsDecision);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_step_respects_the_panel_profile() {
    use harpe_profile::{PanelMode, ProfileConfig};

    let inputs = harpe_workflow::WorkflowInputs {
        decision_pending: true,
        ..Default::default()
    };
    let full = ProfileConfig::default().plan(None);
    assert_eq!(step_for(&inputs, &full), NextKind::Decide);

    let mut config = ProfileConfig::default();
    config.set_panel("s1", PanelMode::Off);
    assert_eq!(
        step_for(&inputs, &config.plan(Some("s1"))),
        NextKind::Continue
    );
}

#[test]
fn an_absent_directory_is_not_an_error_and_means_working() {
    let dir = temp("absent");
    let missing = dir.join("no-hay-nada");
    let inputs = observe(&missing);
    assert_eq!(inputs, harpe_workflow::WorkflowInputs::default());
    assert_eq!(derive(&inputs).state, WorkflowState::Working);

    let _ = std::fs::remove_dir_all(&dir);
}
