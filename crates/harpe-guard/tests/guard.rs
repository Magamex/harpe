//! Contracts for sensitive-path denial, backups and read-only diagnosis.
//! The guard never decides what to write: it only refuses unsafe destinations
//! and keeps a copy before an existing file is replaced.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use harpe_guard::{
    backup, backup_path, check_target, diagnose, rules, sensitive_reason, TargetCheck,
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
            "harpe-guard-test-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn tree(root: &Path) -> Vec<String> {
    let mut paths = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            paths.push(
                path.strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
            );
            if path.is_dir() {
                pending.push(path);
            }
        }
    }
    paths.sort();
    paths
}

#[test]
fn the_denied_paths_are_declared_and_explainable() {
    let declared = rules();
    assert!(declared.len() > 10);
    assert!(declared.iter().any(|rule| rule.pattern == ".ssh"));
    assert!(declared.iter().any(|rule| rule.pattern == ".git"));
    assert!(declared.iter().any(|rule| rule.pattern == ".env"));
    assert!(declared.iter().any(|rule| rule.pattern == "id_rsa"));
    assert!(declared.iter().all(|rule| !rule.reason.is_empty()));
}

#[test]
fn sensitive_components_are_rejected_with_either_separator() {
    for path in [
        ".ssh/config",
        ".ssh\\config",
        "sub/.aws/credentials",
        "C:/Users/alguien/.ssh/id_rsa",
        "../.git/config",
        ".env",
        ".env.local",
        "claves/id_ed25519",
        "cert.pem",
    ] {
        assert!(
            sensitive_reason(Path::new(path)).is_some(),
            "{path} should be denied"
        );
    }
    for path in [
        "AGENTS.md",
        "CLAUDE.md",
        ".harpe/instructions/20261126-rust-abcd.md",
        "docs/decisions/0020.md",
    ] {
        assert!(
            sensitive_reason(Path::new(path)).is_none(),
            "{path} should be allowed"
        );
    }
}

#[test]
fn targets_must_stay_in_the_repo_unless_explicitly_allowed() {
    let dir = TempDir::new("target");
    let repo = dir.path();
    let inside = check_target(repo, Path::new("AGENTS.md"), false).unwrap();
    assert!(inside.allowed, "{inside:?}");
    assert!(!inside.exists);

    let outside = check_target(repo, Path::new("../fuera.md"), false).unwrap();
    assert!(!outside.allowed);
    assert!(outside.reason.unwrap().contains("fuera"));

    let allowed = check_target(repo, Path::new("../fuera.md"), true).unwrap();
    assert!(allowed.allowed, "{allowed:?}");

    let sensitive = check_target(repo, Path::new(".ssh/config"), true).unwrap();
    assert!(!sensitive.allowed);
    assert!(sensitive.reason.unwrap().contains(".ssh"));
}

#[test]
fn a_backup_is_written_before_the_first_overwrite() {
    let dir = TempDir::new("backup");
    let target = dir.path().join("AGENTS.md");
    fs::write(&target, "# Original").unwrap();

    assert_eq!(
        backup_path(&target),
        dir.path().join("AGENTS.md.harpe-backup")
    );
    let first = backup(&target).unwrap().unwrap();
    assert_eq!(fs::read(&first).unwrap(), b"# Original");
    assert_eq!(fs::read(&target).unwrap(), b"# Original");

    fs::write(&target, "# Reemplazado").unwrap();
    let second = backup(&target).unwrap().unwrap();
    assert_eq!(second, first);
    assert_eq!(fs::read(&second).unwrap(), b"# Original");

    let absent = dir.path().join("sin-archivo.md");
    assert!(backup(&absent).unwrap().is_none());
}

#[test]
fn diagnosis_is_read_only_and_reports_the_reasons() {
    let dir = TempDir::new("diagnosis");
    let repo = dir.path();
    fs::write(repo.join("AGENTS.md"), "# Proyecto").unwrap();
    let targets = vec![
        repo.join("AGENTS.md"),
        repo.join(".ssh/config"),
        repo.join("../fuera.md"),
    ];

    let before = tree(repo);
    let report = diagnose(repo, &targets, false).unwrap();
    assert_eq!(before, tree(repo), "diagnosis must not create files");
    assert_eq!(report.len(), 3);

    assert!(report[0].allowed);
    assert!(report[0].exists);
    assert!(report[0].backup.is_none());
    assert!(!report[1].allowed);
    assert!(report[2]
        .reason
        .as_deref()
        .is_some_and(|r| r.contains("fuera")));

    let json = serde_json::to_string(&report).unwrap();
    assert!(json.contains("AGENTS.md"), "{json}");
}

#[test]
fn a_check_is_json_friendly_and_names_the_target() {
    let dir = TempDir::new("json");
    let result = check_target(dir.path(), Path::new("AGENTS.md"), false).unwrap();
    let expected = TargetCheck {
        path: dir.path().join("AGENTS.md"),
        allowed: true,
        reason: None,
        exists: false,
        backup: None,
    };
    assert_eq!(result, expected);
}
