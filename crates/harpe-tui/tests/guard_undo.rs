//! The CLI must expose the undo as a dry run by default and require an
//! explicit flag to write, with the same guardrails as every other write.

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
        "harpe-guard-undo-cli-{label}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&path).unwrap();
    path
}

fn run(repo: &Path, args: &[&str]) -> (bool, String, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_harpe"))
        .arg("guard")
        .arg("--repo")
        .arg(repo)
        .args(args)
        .output()
        .expect("run harpe guard");
    (
        output.status.success(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

fn seeded(root: &Path, name: &str) -> PathBuf {
    let target = root.join(name);
    fs::write(&target, b"# original").unwrap();
    fs::write(
        target.with_file_name(format!("{name}.harpe-backup")),
        b"# original",
    )
    .unwrap();
    fs::write(&target, b"# reemplazado").unwrap();
    target
}

#[test]
fn guard_help_exposes_undo() {
    let output = Command::new(env!("CARGO_BIN_EXE_harpe"))
        .args(["guard", "--help"])
        .output()
        .expect("run harpe guard --help");
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{text}");
    assert!(text.contains("undo"), "help was: {text}");

    let output = Command::new(env!("CARGO_BIN_EXE_harpe"))
        .args(["guard", "undo", "--help"])
        .output()
        .expect("run harpe guard undo --help");
    assert!(output.status.success());
}

#[test]
fn a_dry_run_prints_json_and_does_not_write() {
    let root = temp("dry");
    let target = seeded(&root, "AGENTS.md");
    let file = target.to_string_lossy().into_owned();

    let (ok, stdout, stderr) = run(&root, &["undo", "--file", &file]);
    assert!(ok, "{stdout} {stderr}");
    let json: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(json["schema"], "harpe-guard-undo/v1");
    assert_eq!(json["restored"], false);
    assert_eq!(json["approved"], false);
    assert_eq!(json["sha256"].as_str().unwrap().len(), 64);
    assert_eq!(fs::read(&target).unwrap(), b"# reemplazado");

    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn an_approved_undo_restores_and_keeps_the_backup() {
    let root = temp("apply");
    let target = seeded(&root, "AGENTS.md");
    let backup = target.with_file_name("AGENTS.md.harpe-backup");
    let file = target.to_string_lossy().into_owned();

    let (ok, stdout, stderr) = run(&root, &["undo", "--file", &file, "--approve"]);
    assert!(ok, "{stdout} {stderr}");
    let json: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(json["restored"], true);
    assert_eq!(json["approved"], true);
    assert_eq!(fs::read(&target).unwrap(), b"# original");
    assert_eq!(fs::read(&backup).unwrap(), b"# original");

    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_missing_backup_is_refused_without_echoing_contents() {
    let root = temp("missing");
    let target = root.join("AGENTS.md");
    fs::write(&target, b"# CLAVE_SECRETA=abcdefghijklmnopqrstuvwxyz").unwrap();
    let file = target.to_string_lossy().into_owned();

    let (ok, stdout, stderr) = run(&root, &["undo", "--file", &file, "--approve"]);
    assert!(!ok);
    assert!(stderr.contains("no hay backup"), "{stderr}");
    assert!(!stdout.contains("CLAVE_SECRETA"), "{stdout}");
    assert!(!stderr.contains("CLAVE_SECRETA"), "{stderr}");

    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_sensitive_target_is_refused_even_with_allow_outside() {
    let root = temp("sensitive");
    let ssh = root.join(".ssh");
    fs::create_dir_all(&ssh).unwrap();
    let target = seeded(&ssh, "config");
    let file = target.to_string_lossy().into_owned();

    let (ok, stdout, stderr) = run(
        &root,
        &["undo", "--file", &file, "--allow-outside", "--approve"],
    );
    assert!(!ok, "{stdout}");
    assert!(stderr.contains(".ssh"), "{stderr}");
    assert_eq!(fs::read(&target).unwrap(), b"# reemplazado");

    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn an_outside_target_needs_an_explicit_allowance() {
    let repo = temp("repo");
    let outside = temp("outside");
    let target = seeded(&outside, "nota.md");
    let file = target.to_string_lossy().into_owned();

    let (ok, _, stderr) = run(&repo, &["undo", "--file", &file, "--approve"]);
    assert!(!ok);
    assert!(stderr.contains("fuera"), "{stderr}");
    assert_eq!(fs::read(&target).unwrap(), b"# reemplazado");

    let (ok, stdout, stderr) = run(
        &repo,
        &["undo", "--file", &file, "--allow-outside", "--approve"],
    );
    assert!(ok, "{stdout} {stderr}");
    assert_eq!(fs::read(&target).unwrap(), b"# original");

    fs::remove_dir_all(&repo).unwrap();
    fs::remove_dir_all(&outside).unwrap();
}
