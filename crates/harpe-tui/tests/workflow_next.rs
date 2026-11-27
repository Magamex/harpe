//! The CLI must expose the next step as a read-only, bounded derivation.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "harpe-next-cli-{label}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&path).unwrap();
    path
}

fn files(root: &std::path::Path) -> Vec<String> {
    fn visit(path: &std::path::Path, out: &mut Vec<String>) {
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

#[test]
fn workflow_help_exposes_next() {
    let output = Command::new(env!("CARGO_BIN_EXE_harpe"))
        .args(["workflow", "--help"])
        .output()
        .expect("run harpe workflow --help");
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{text}");
    assert!(text.contains("next"), "help was: {text}");
}

#[test]
fn next_derives_a_step_without_writing_files() {
    let root = temp("paso");
    let dir = root.join("harpe");
    fs::create_dir_all(&dir).unwrap();
    let before = files(&root);

    let output = Command::new(env!("CARGO_BIN_EXE_harpe"))
        .args([
            "workflow",
            "--dir",
            dir.to_str().unwrap(),
            "next",
            "--repo",
            root.to_str().unwrap(),
        ])
        .output()
        .expect("run harpe workflow next");
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{text}");
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(json["schema"], "harpe-workflow-next/v1");
    assert_eq!(json["state"], "trabajando");
    assert_eq!(json["kind"], "continue");
    assert_eq!(json["automatic"], false);
    assert!(json["prompt"].as_str().unwrap().contains("no instrucción"));
    assert_eq!(files(&root), before);
    fs::remove_dir_all(&root).unwrap();
}
