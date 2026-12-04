//! Contracts for receipts of automatic checks: freeze the candidate, run the
//! configured checks and leave a verifiable, bounded record. Nothing here
//! commits, pushes or decides for the person.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use harpe_receipts::{
    bound_output, candidate_paths, findings, hash_paths, ChecksConfig, ReceiptStore, MAX_FINDINGS,
    MAX_OUTPUT,
};

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "harpe-receipts-test-{label}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn fixed_now() -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_795_651_200)
}

fn echo_command() -> Vec<String> {
    if cfg!(windows) {
        ["cmd.exe", "/c", "echo recibo-ok"]
    } else {
        ["/bin/sh", "-c", "echo recibo-ok"]
    }
    .iter()
    .map(|value| (*value).to_owned())
    .collect()
}

fn failing_command() -> Vec<String> {
    if cfg!(windows) {
        ["cmd.exe", "/c", "exit 7"]
    } else {
        ["/bin/sh", "-c", "exit 7"]
    }
    .iter()
    .map(|value| (*value).to_owned())
    .collect()
}

#[test]
fn candidate_hash_is_stable_and_content_sensitive() {
    let dir = TempDir::new("hash");
    std::fs::write(dir.path().join("b.rs"), "segundo").unwrap();
    std::fs::write(dir.path().join("a.rs"), "primero").unwrap();

    let paths = vec!["b.rs".to_owned(), "a.rs".to_owned()];
    let first = hash_paths(dir.path(), &paths).unwrap();
    assert_eq!(first.len(), 64, "{first}");
    assert_eq!(first, hash_paths(dir.path(), &paths).unwrap());
    assert_eq!(
        first,
        hash_paths(dir.path(), &["a.rs".to_owned(), "b.rs".to_owned()]).unwrap()
    );

    std::fs::write(dir.path().join("a.rs"), "primero cambiado").unwrap();
    assert_ne!(first, hash_paths(dir.path(), &paths).unwrap());
}

#[test]
fn candidate_paths_cannot_escape_the_repository() {
    let dir = TempDir::new("escape");
    assert!(hash_paths(dir.path(), &["../secreto".to_owned()]).is_err());
    assert!(hash_paths(dir.path(), &["sub/archivo".to_owned()]).is_err());
}

#[test]
fn output_and_findings_are_bounded() {
    let long = format!("error[E0001]: {}\n", "x".repeat(MAX_OUTPUT * 2));
    let bounded = bound_output(&long, MAX_OUTPUT);
    assert!(bounded.chars().count() <= MAX_OUTPUT, "{}", bounded.len());
    assert!(bounded.contains("(truncado)"), "{bounded}");

    let mut noisy = String::new();
    for i in 0..MAX_FINDINGS * 3 {
        noisy.push_str(&format!("error[E{i}]: fallo\n"));
    }
    let found = findings(&noisy, &["error[".to_owned()], MAX_FINDINGS);
    assert_eq!(found.len(), MAX_FINDINGS);
    assert!(found[0].starts_with("error[E0]"), "{:?}", found[0]);
}

#[test]
fn a_passing_check_is_recorded_with_its_command_and_timing() {
    let dir = TempDir::new("pass");
    let store = ReceiptStore::new(dir.path());
    let config = ChecksConfig {
        checks: vec![harpe_receipts::CheckSpec {
            name: "saludo".to_owned(),
            command: echo_command(),
        }],
        findings: Vec::new(),
    };

    let receipt = store.create(dir.path(), &[], &config, fixed_now()).unwrap();
    assert_eq!(receipt.checks.len(), 1);
    assert_eq!(receipt.checks[0].name, "saludo");
    assert_eq!(receipt.checks[0].command, echo_command());
    assert_eq!(receipt.checks[0].exit_code, Some(0));
    assert!(receipt.checks[0].ok);
    assert!(receipt.checks[0].output.contains("recibo-ok"));
    assert_eq!(receipt.passed, 1);
    assert_eq!(receipt.failed, 0);
    assert_eq!(receipt.verdict, "ok");
}

#[test]
fn a_failing_check_makes_the_receipt_fail_without_stopping_the_rest() {
    let dir = TempDir::new("fail");
    let store = ReceiptStore::new(dir.path());
    let config = ChecksConfig {
        checks: vec![
            harpe_receipts::CheckSpec {
                name: "falla".to_owned(),
                command: failing_command(),
            },
            harpe_receipts::CheckSpec {
                name: "saludo".to_owned(),
                command: echo_command(),
            },
        ],
        findings: Vec::new(),
    };

    let receipt = store.create(dir.path(), &[], &config, fixed_now()).unwrap();
    assert_eq!(receipt.checks.len(), 2);
    assert_eq!(receipt.failed, 1);
    assert_eq!(receipt.passed, 1);
    assert_eq!(receipt.verdict, "fallo");
    assert_eq!(receipt.checks[0].exit_code, Some(7));
    assert!(!receipt.checks[0].ok);
    assert!(receipt.checks[1].ok);
}

#[test]
fn a_receipt_is_json_that_can_be_listed_and_shown() {
    let dir = TempDir::new("json");
    let store = ReceiptStore::new(dir.path());
    let config = ChecksConfig {
        checks: vec![harpe_receipts::CheckSpec {
            name: "saludo".to_owned(),
            command: echo_command(),
        }],
        findings: Vec::new(),
    };

    let receipt = store.create(dir.path(), &[], &config, fixed_now()).unwrap();
    assert!(
        receipt.id.starts_with("2026-11-26-"),
        "{id}",
        id = receipt.id
    );
    let path = dir.path().join(format!("{}.json", receipt.id));
    assert!(path.is_file());
    let raw = std::fs::read_to_string(&path).unwrap();
    assert!(raw.contains("\"candidate\""), "{raw}");
    assert!(raw.contains("\"checks\""), "{raw}");

    assert_eq!(store.list().unwrap().len(), 1);
    assert_eq!(store.get(&receipt.id).unwrap(), receipt);
    assert!(store.get("../secreto").is_err());
    assert!(store.get("sub/recibo").is_err());
}

#[test]
fn the_latest_receipt_is_the_last_one_written_not_the_largest_id() {
    let dir = TempDir::new("latest");
    let store = ReceiptStore::new(dir.path());
    let config = ChecksConfig {
        checks: Vec::new(),
        findings: Vec::new(),
    };
    let older = store.create(dir.path(), &[], &config, fixed_now()).unwrap();
    let newer = store.create(dir.path(), &[], &config, fixed_now()).unwrap();
    let older_path = dir.path().join(format!("{}.json", older.id));
    let newer_path = dir.path().join(format!("{}.json", newer.id));
    assert_ne!(older.id, newer.id);

    let past = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    std::fs::File::options()
        .write(true)
        .open(&older_path)
        .unwrap()
        .set_times(std::fs::FileTimes::new().set_modified(past))
        .unwrap();
    std::fs::File::options()
        .write(true)
        .open(&newer_path)
        .unwrap()
        .set_times(std::fs::FileTimes::new().set_modified(past + Duration::from_secs(60)))
        .unwrap();

    let listed = store.list().unwrap();
    assert_eq!(listed[0].id, newer.id);
    assert_eq!(listed[1].id, older.id);
}

#[test]
fn an_empty_check_list_is_an_explicit_no_op() {
    let dir = TempDir::new("empty");
    let store = ReceiptStore::new(dir.path());
    let config = ChecksConfig {
        checks: Vec::new(),
        findings: Vec::new(),
    };

    let receipt = store.create(dir.path(), &[], &config, fixed_now()).unwrap();
    assert!(receipt.checks.is_empty());
    assert_eq!(receipt.verdict, "sin checks");
    assert_eq!(store.list().unwrap().len(), 1);
}

#[test]
fn candidate_paths_keeps_only_existing_files_inside_the_repository() {
    let dir = TempDir::new("paths");
    fs::write(dir.path().join("a.rs"), "a").unwrap();
    fs::create_dir_all(dir.path().join("sub")).unwrap();
    fs::write(dir.path().join("sub/b.rs"), "b").unwrap();
    let extra = [
        "a.rs".to_owned(),
        "sub/b.rs".to_owned(),
        "missing.rs".to_owned(),
        "../secreto".to_owned(),
        String::new(),
    ];

    let found = candidate_paths(dir.path(), &extra).unwrap();
    assert_eq!(found, vec!["a.rs".to_owned(), "sub/b.rs".to_owned()]);
}

#[test]
fn operational_paths_are_never_candidates() {
    let dir = TempDir::new("operational");
    fs::create_dir_all(dir.path().join(".harpe")).unwrap();
    fs::write(dir.path().join(".harpe/x"), "x").unwrap();
    fs::write(dir.path().join(".harpe-delegation.md"), "x").unwrap();
    fs::write(dir.path().join(".harpe-annotations.md"), "x").unwrap();
    fs::create_dir_all(dir.path().join("src/.harpe")).unwrap();
    fs::write(dir.path().join("src/a.rs"), "a").unwrap();
    fs::write(dir.path().join("src/.harpe/a.rs"), "a").unwrap();
    let extra = [
        ".harpe/x".to_owned(),
        ".harpe-delegation.md".to_owned(),
        ".harpe-annotations.md".to_owned(),
        "src/a.rs".to_owned(),
        "src/.harpe/a.rs".to_owned(),
    ];

    let found = candidate_paths(dir.path(), &extra).unwrap();
    assert_eq!(
        found,
        vec!["src/.harpe/a.rs".to_owned(), "src/a.rs".to_owned()]
    );
}

#[test]
fn a_missing_check_command_is_an_actionable_error_before_writing() {
    let dir = TempDir::new("missing");
    let store = ReceiptStore::new(dir.path());
    let config = ChecksConfig {
        checks: vec![harpe_receipts::CheckSpec {
            name: "inexistente".to_owned(),
            command: vec!["harpe-check-que-no-existe".to_owned()],
        }],
        findings: Vec::new(),
    };

    let error = store
        .create(dir.path(), &[], &config, fixed_now())
        .unwrap_err();
    assert!(error.to_string().contains("inexistente"), "{error:#}");
    assert!(store.list().unwrap().is_empty());
}
