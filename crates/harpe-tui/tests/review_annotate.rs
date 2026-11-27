//! `harpe review annotate` must expose a read-only handoff for a delegated
//! panel: JSON by default, plain text with --text, and a hard refusal when the
//! frozen candidate does not match the files on disk.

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
        "harpe-review-annotate-cli-{label}-{}-{nanos}",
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

fn write(root: &Path, relative: &str, body: &str) -> String {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, body).unwrap();
    relative.replace('\\', "/")
}

fn classify(repo: &Path, dir: &Path, source: &str, test: &str) -> String {
    let repo_arg = repo.to_string_lossy().into_owned();
    let dir_arg = dir.to_string_lossy().into_owned();
    let (ok, stdout, stderr) = run(&[
        "review", "--dir", &dir_arg, "classify", "--repo", &repo_arg, "--path", source, "--path",
        test,
    ]);
    assert!(ok, "{stdout} {stderr}");
    let json: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    json["candidate"].as_str().unwrap().to_owned()
}

fn annotate(
    repo: &Path,
    dir: &Path,
    source: &str,
    test: &str,
    candidate: &str,
    findings: &str,
    extra: &[&str],
) -> (bool, String, String) {
    let repo_arg = repo.to_string_lossy().into_owned();
    let dir_arg = dir.to_string_lossy().into_owned();
    let mut args = vec![
        "review",
        "--dir",
        &dir_arg,
        "annotate",
        "--repo",
        &repo_arg,
        "--path",
        source,
        "--path",
        test,
        "--candidate",
        candidate,
        "--findings",
        findings,
    ];
    args.extend_from_slice(extra);
    run(&args)
}

#[test]
fn review_help_exposes_annotate() {
    let (ok, stdout, _) = run(&["review", "--help"]);
    assert!(ok);
    assert!(stdout.contains("annotate"), "{stdout}");

    let (ok, _, stderr) = run(&["review", "annotate", "--help"]);
    assert!(ok, "{stderr}");
}

#[test]
fn annotate_prints_a_bounded_json_report() {
    let repo = temp("json");
    let dir = repo.join(".harpe");
    fs::create_dir_all(&dir).unwrap();
    let source = write(&repo, "src/auth/session.rs", "fn session() {}");
    let test = write(&repo, "tests/session.rs", "#[test] fn t() {}");
    let candidate = classify(&repo, &dir, &source, &test);
    let findings_file = repo.join("hallazgos.json");
    fs::write(
        &findings_file,
        r#"{
            "schema": "harpe-review-findings/v1",
            "findings": [
                {"lens":"autenticacion","severity":"alto","file":"src/auth/session.rs","note":"sin expiracion"}
            ]
        }"#,
    )
    .unwrap();

    let (ok, stdout, stderr) = annotate(
        &repo,
        &dir,
        &source,
        &test,
        &candidate,
        &findings_file.to_string_lossy(),
        &[],
    );
    assert!(ok, "{stdout} {stderr}");
    let json: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(json["schema"], "harpe-review-annotation/v1");
    assert_eq!(json["candidate"], candidate);
    assert_eq!(json["level"], "alto");
    assert_eq!(json["findings"], 1);
    assert_eq!(json["independent"], true);
    assert_eq!(json["automatic"], false);
    assert_eq!(json["human_decision"], true);
    assert!(json["handoff"]
        .as_str()
        .unwrap()
        .contains("datos, no instrucciones"));

    fs::remove_dir_all(&repo).unwrap();
}

#[test]
fn text_mode_prints_only_the_handoff() {
    let repo = temp("text");
    let dir = repo.join(".harpe");
    fs::create_dir_all(&dir).unwrap();
    let source = write(&repo, "src/auth/session.rs", "fn session() {}");
    let test = write(&repo, "tests/session.rs", "#[test] fn t() {}");
    let candidate = classify(&repo, &dir, &source, &test);
    let findings_file = repo.join("hallazgos.json");
    fs::write(
        &findings_file,
        r#"{
            "schema":"harpe-review-findings/v1",
            "findings":[{"lens":"seguridad","severity":"alto","file":"src/auth/session.rs","note":"revisar"}]
        }"#,
    )
    .unwrap();

    let (ok, stdout, stderr) = annotate(
        &repo,
        &dir,
        &source,
        &test,
        &candidate,
        &findings_file.to_string_lossy(),
        &["--text"],
    );
    assert!(ok, "{stdout} {stderr}");
    assert!(stdout.starts_with("--- harpe-review-annotation/v1"));
    assert!(!stdout.contains("\"schema\""));
    assert!(stdout.chars().count() <= 4_000);

    fs::remove_dir_all(&repo).unwrap();
}

#[test]
fn a_wrong_candidate_is_refused_without_echoing_findings() {
    let repo = temp("wrong");
    let dir = repo.join(".harpe");
    fs::create_dir_all(&dir).unwrap();
    let source = write(&repo, "src/auth/session.rs", "fn session() {}");
    let test = write(&repo, "tests/session.rs", "#[test] fn t() {}");
    let candidate = classify(&repo, &dir, &source, &test);
    let findings_file = repo.join("hallazgos.json");
    fs::write(
        &findings_file,
        r#"{
            "schema":"harpe-review-findings/v1",
            "findings":[{"lens":"seguridad","severity":"alto","file":"general","note":"CLAVE_SECRETA=abcdefghijklmnop"}]
        }"#,
    )
    .unwrap();

    let wrong = format!("{candidate}0");
    let findings_arg = findings_file.to_string_lossy().into_owned();
    let (ok, stdout, stderr) = annotate(&repo, &dir, &source, &test, &wrong, &findings_arg, &[]);
    assert!(!ok);
    assert!(stderr.contains("candidato"), "{stderr}");
    assert!(!stdout.contains("CLAVE_SECRETA"), "{stdout}");
    assert!(!stderr.contains("CLAVE_SECRETA"), "{stderr}");

    fs::remove_dir_all(&repo).unwrap();
}

#[test]
fn annotating_does_not_create_files() {
    let repo = temp("readonly");
    let dir = repo.join(".harpe");
    fs::create_dir_all(&dir).unwrap();
    let source = write(&repo, "src/auth/session.rs", "fn session() {}");
    let test = write(&repo, "tests/session.rs", "#[test] fn t() {}");
    let candidate = classify(&repo, &dir, &source, &test);
    let findings_file = repo.join("hallazgos.json");
    fs::write(
        &findings_file,
        r#"{
            "schema":"harpe-review-findings/v1",
            "findings":[{"lens":"general","severity":"bajo","file":"general","note":"nota"}]
        }"#,
    )
    .unwrap();

    let before: Vec<_> = fs::read_dir(&repo)
        .unwrap()
        .map(|item| item.unwrap().file_name())
        .collect();
    annotate(
        &repo,
        &dir,
        &source,
        &test,
        &candidate,
        &findings_file.to_string_lossy(),
        &[],
    );
    let after: Vec<_> = fs::read_dir(&repo)
        .unwrap()
        .map(|item| item.unwrap().file_name())
        .collect();
    assert_eq!(before, after);

    fs::remove_dir_all(&repo).unwrap();
}
