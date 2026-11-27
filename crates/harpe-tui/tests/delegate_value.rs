//! The CLI must expose the verdict without echoing the note on errors.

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
        "harpe-cli-value-{label}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&path).unwrap();
    path
}

#[test]
fn delegate_help_exposes_outcome_and_value() {
    let output = Command::new(env!("CARGO_BIN_EXE_harpe"))
        .args(["delegate", "--help"])
        .output()
        .expect("run harpe delegate --help");
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{text}");
    assert!(text.contains("outcome"), "help was: {text}");
    assert!(text.contains("value"), "help was: {text}");
}

#[test]
fn a_bad_verdict_fails_before_writing_and_never_echoes_the_note() {
    let root = temp("verdict");
    let output = Command::new(env!("CARGO_BIN_EXE_harpe"))
        .args([
            "delegate",
            "--dir",
            root.to_str().unwrap(),
            "outcome",
            "--worktree",
            root.join("panel").to_str().unwrap(),
            "--verdict",
            "quizá",
            "--note",
            "CLAVE_SECRETA=abcdef123456",
        ])
        .output()
        .expect("run harpe delegate outcome");
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    assert!(!output.status.success(), "{text}");
    assert!(text.contains("resultado"), "output was: {text}");
    assert!(
        !text.contains("CLAVE_SECRETA"),
        "the note was echoed: {text}"
    );
    assert!(!root.join("delegations.jsonl").exists());
    fs::remove_dir_all(&root).unwrap();
}
