//! The CLI must expose the trace without echoing anything from hand-written
//! audit lines. Only the declared actions, short hashes and safe panel names
//! reach stdout.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

fn temp(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "harpe-cli-trace-{label}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&path).unwrap();
    path
}

fn run(dir: &Path, extra: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_harpe"));
    command
        .args(["delegate", "--dir"])
        .arg(dir)
        .args(["--repo"])
        .arg(dir);
    command.arg("trace").args(extra);
    command.output().expect("run harpe delegate trace")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn hash(seed: char) -> String {
    seed.to_string().repeat(64)
}

fn write_audit(dir: &Path, lines: &[String]) {
    fs::write(
        dir.join("delegations.jsonl"),
        format!("{}\n", lines.join("\n")),
    )
    .unwrap();
}

#[test]
fn delegate_help_exposes_trace_flags() {
    let output = Command::new(env!("CARGO_BIN_EXE_harpe"))
        .args(["delegate", "--help"])
        .output()
        .expect("run harpe delegate --help");
    let text = stdout(&output);
    assert!(output.status.success(), "{text}");
    assert!(text.contains("trace"), "help was: {text}");

    let output = Command::new(env!("CARGO_BIN_EXE_harpe"))
        .args(["delegate", "trace", "--help"])
        .output()
        .expect("run harpe delegate trace --help");
    let text = stdout(&output);
    assert!(output.status.success(), "{text}");
    assert!(text.contains("--worktree"), "help was: {text}");
    assert!(text.contains("--candidate"), "help was: {text}");
    assert!(text.contains("--text"), "help was: {text}");
}

#[test]
fn an_absent_audit_produces_a_quiet_report_without_writing() {
    let root = temp("vacio");
    let output = run(&root, &[]);
    let text = stdout(&output);
    assert!(output.status.success(), "{text}");
    let report: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(report["schema"], "harpe-delegate-trace/v1");
    assert_eq!(report["lines"], 0);
    assert_eq!(report["events"].as_array().unwrap().len(), 0);
    assert!(report["text"].as_str().unwrap().contains("Sin eventos"));
    assert!(!root.join("delegations.jsonl").exists());
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn text_mode_prints_only_the_paste_ready_block() {
    let root = temp("texto");
    let candidate = hash('a');
    write_audit(
        &root,
        &[format!(
            "{{\"action\":\"apply\",\"date\":\"2026-11-27\",\"reason\":\"explorar\",\"candidate\":\"{candidate}\",\"worktree\":\"C:/temp/wt-uno\"}}"
        )],
    );
    let output = run(&root, &["--text"]);
    let text = stdout(&output);
    assert!(output.status.success(), "{text}");
    assert!(text.starts_with("--- harpe-delegate-trace/v1"));
    assert!(!text.contains("\"schema\""));
    assert!(text.contains("aaaaaaaa"));
    assert!(text.contains("no ejecuta nada"));
    assert!(text.chars().count() <= 4_000);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn the_trace_can_be_filtered_from_the_cli() {
    let root = temp("filtro");
    let first = hash('a');
    let second = hash('b');
    write_audit(
        &root,
        &[
            format!(
                "{{\"action\":\"apply\",\"date\":\"2026-11-27\",\"reason\":\"explorar\",\"candidate\":\"{first}\",\"worktree\":\"C:/temp/wt-uno\"}}"
            ),
            format!(
                "{{\"action\":\"launch\",\"date_unix\":1764201600,\"candidate\":\"{second}\",\"worktree\":\"C:/temp/wt-dos\",\"panels\":1}}"
            ),
        ],
    );

    let output = run(&root, &["--worktree", r"c:\temp\WT-DOS"]);
    let text = stdout(&output);
    assert!(output.status.success(), "{text}");
    let report: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(report["events"].as_array().unwrap().len(), 1);
    assert_eq!(report["events"][0]["action"], "lanzar");

    let output = run(&root, &["--candidate", "AAAA"]);
    let text = stdout(&output);
    assert!(output.status.success(), "{text}");
    let report: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(report["events"].as_array().unwrap().len(), 1);
    assert_eq!(report["events"][0]["candidate"], "aaaaaaaa");
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn hand_written_secrets_never_reach_stdout() {
    let root = temp("secretos");
    write_audit(
        &root,
        &["{\"action\":\"apply\",\"date\":\"CLAVE_SECRETA=123\",\"reason\":\"CONTRASEÑA=abc\",\"candidate\":\"zz-no-hash\",\"worktree\":\"C:/temp/CLAVE_SECRETA/wt\",\"note\":\"API_KEY=abcdef123456\",\"token\":\"TOKEN_SECRETO=xyz\"}".to_owned()],
    );
    let output = run(&root, &[]);
    let text = stdout(&output);
    assert!(output.status.success(), "{text}");
    for secret in [
        "CLAVE_SECRETA",
        "CONTRASEÑA",
        "API_KEY",
        "TOKEN_SECRETO",
        "zz-no-hash",
    ] {
        assert!(!text.contains(secret), "{secret} leaked: {text}");
    }
    let report: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(report["events"][0]["reason"], "sin motivo");
    assert_eq!(report["events"][0]["date"], "no legible");
    assert_eq!(report["events"][0]["candidate"], "no legible");
    assert_eq!(report["events"][0]["panel"], "wt");
    fs::remove_dir_all(&root).unwrap();
}
