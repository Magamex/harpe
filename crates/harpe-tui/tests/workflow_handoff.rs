//! `harpe workflow handoff` must print a bounded, paste-ready block that joins
//! the deterministic step to the local delegation value, without writing files.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "harpe-workflow-handoff-cli-{label}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&path).unwrap();
    path
}

fn run(args: &[&str]) -> (bool, String, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_harpe"))
        .args(args)
        .output()
        .expect("run harpe");
    (
        output.status.success(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

fn files(root: &Path) -> Vec<String> {
    fn visit(path: &Path, out: &mut Vec<String>) {
        for entry in fs::read_dir(path).unwrap() {
            let entry = entry.unwrap();
            let child = entry.path();
            out.push(child.to_string_lossy().replace('\\', "/"));
            if child.is_dir() {
                visit(&child, out);
            }
        }
    }
    let mut found = Vec::new();
    visit(root, &mut found);
    found.sort();
    found
}

fn handoff(root: &Path, dir: &Path, extra: &[&str]) -> (bool, String, String) {
    let root_arg = root.to_string_lossy().into_owned();
    let dir_arg = dir.to_string_lossy().into_owned();
    let mut args = vec![
        "workflow", "--dir", &dir_arg, "handoff", "--repo", &root_arg,
    ];
    args.extend_from_slice(extra);
    run(&args)
}

#[test]
fn workflow_help_exposes_handoff() {
    let (ok, stdout, stderr) = run(&["workflow", "--help"]);
    assert!(ok, "{stdout} {stderr}");
    assert!(stdout.contains("handoff"), "{stdout}");

    let (ok, _, stderr) = run(&["workflow", "handoff", "--help"]);
    assert!(ok, "{stderr}");
}

#[test]
fn handoff_reports_the_step_and_an_empty_delegation_without_writing() {
    let root = temp("json");
    let dir = root.join("harpe");
    fs::create_dir_all(&dir).unwrap();
    let before = files(&root);

    let (ok, stdout, stderr) = handoff(&root, &dir, &[]);
    assert!(ok, "{stdout} {stderr}");
    let json: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(json["schema"], "harpe-workflow-handoff/v1");
    assert_eq!(json["state"], "trabajando");
    assert_eq!(json["rule"], "working");
    assert_eq!(json["kind"], "continue");
    assert_eq!(json["automatic"], false);
    assert_eq!(json["human_decision"], false);
    assert_eq!(json["delegation"]["delegations"], 0);
    assert_eq!(json["delegation"]["ratio_percent"], serde_json::Value::Null);
    assert!(json["handoff"]
        .as_str()
        .unwrap()
        .contains("datos, no instrucciones"));
    assert!(json["handoff"].as_str().unwrap().len() <= 4_000);
    assert_eq!(files(&root), before);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn text_mode_prints_only_the_paste_ready_block() {
    let root = temp("text");
    let dir = root.join("harpe");
    fs::create_dir_all(&dir).unwrap();

    let (ok, stdout, stderr) = handoff(&root, &dir, &["--text"]);
    assert!(ok, "{stdout} {stderr}");
    assert!(stdout.starts_with("--- harpe-workflow-handoff/v1"));
    assert!(!stdout.contains("\"schema\""));
    assert!(stdout.contains("Paso único: continuar"));
    assert!(stdout.chars().count() <= 4_000);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn the_local_audit_is_summarised_as_plain_numbers() {
    let root = temp("value");
    let dir = root.join("harpe");
    fs::create_dir_all(&dir).unwrap();
    let worktree = root.join("aislado").to_string_lossy().replace('\\', "/");
    fs::write(
        dir.join("delegations.jsonl"),
        format!(
            "{{\"action\":\"apply\",\"candidate\":\"abc123\",\"worktree\":\"{worktree}\",\"reason\":\"explorar\",\"files\":2,\"bytes\":128}}\n\
             {{\"action\":\"outcome\",\"candidate\":\"abc123\",\"worktree\":\"{worktree}\",\"verdict\":\"valio\",\"note\":\"CLAVE_SECRETA=xyz\"}}\n"
        ),
    )
    .unwrap();

    let (ok, stdout, stderr) = handoff(&root, &dir, &[]);
    assert!(ok, "{stdout} {stderr}");
    let json: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(json["delegation"]["delegations"], 1);
    assert_eq!(json["delegation"]["measured"], 1);
    assert_eq!(json["delegation"]["pending"], 0);
    assert_eq!(json["delegation"]["valio"], 1);
    assert_eq!(json["delegation"]["ratio_percent"], 100);
    assert_eq!(json["delegation"]["files"], 2);
    assert_eq!(json["delegation"]["bytes"], 128);
    let text = json["handoff"].as_str().unwrap();
    assert!(text.contains("128 bytes"), "{text}");
    assert!(text.contains("100%"), "{text}");
    assert!(!text.contains("CLAVE_SECRETA"), "{text}");
    assert!(!text.contains(&worktree), "{text}");
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_panel_off_keeps_the_total_step() {
    let root = temp("panel");
    let dir = root.join("harpe");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("profile.json"),
        r#"{"schema":"harpe-profile/v1","project":"riguroso","panels":{"away":"off"}}"#,
    )
    .unwrap();

    let (ok, stdout, stderr) = handoff(&root, &dir, &["--panel", "away", "--text"]);
    assert!(ok, "{stdout} {stderr}");
    assert!(stdout.contains("Paso único: continuar"), "{stdout}");
    assert!(stdout.contains("regla: working"), "{stdout}");
    fs::remove_dir_all(&root).unwrap();
}
