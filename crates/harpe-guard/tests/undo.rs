//! Contracts for undoing a Harpe-owned write from its single backup.
//!
//! A dry run never writes; an approved restore keeps the backup untouched;
//! sensitive paths stay denied even with an explicit outside allowance.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use harpe_guard::{backup_path, undo, UNDO_SCHEMA};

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
            "harpe-undo-test-{label}-{}-{nanos}",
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

fn seeded(root: &Path, name: &str) -> PathBuf {
    let target = root.join(name);
    fs::write(&target, b"# original").unwrap();
    fs::write(backup_path(&target), b"# original").unwrap();
    fs::write(&target, b"# reemplazado").unwrap();
    target
}

#[test]
fn a_dry_run_reports_without_writing_anything() {
    let dir = TempDir::new("dry");
    let target = seeded(dir.path(), "AGENTS.md");

    let report = undo(dir.path(), &target, false, false).unwrap();

    assert!(!report.restored);
    assert!(!report.approved);
    assert_eq!(report.schema, UNDO_SCHEMA);
    assert!(report.backup_exists);
    assert_eq!(fs::read(&target).unwrap(), b"# reemplazado");
    assert_eq!(fs::read(backup_path(&target)).unwrap(), b"# original");
}

#[test]
fn an_approved_undo_restores_the_backup_and_keeps_it() {
    let dir = TempDir::new("apply");
    let target = seeded(dir.path(), "AGENTS.md");
    let backup = backup_path(&target);

    let report = undo(dir.path(), &target, false, true).unwrap();

    assert!(report.restored);
    assert_eq!(fs::read(&target).unwrap(), b"# original");
    assert!(backup.exists(), "the backup is never deleted");
    assert_eq!(fs::read(&backup).unwrap(), b"# original");
    // A second undo is still possible: the backup survived the first one.
    fs::write(&target, b"# otro reemplazo").unwrap();
    undo(dir.path(), &target, false, true).unwrap();
    assert_eq!(fs::read(&target).unwrap(), b"# original");
}

#[test]
fn a_missing_backup_is_refused_without_creating_one() {
    let dir = TempDir::new("missing");
    let target = dir.path().join("AGENTS.md");
    fs::write(&target, b"# actual").unwrap();

    let error = undo(dir.path(), &target, false, true)
        .unwrap_err()
        .to_string();

    assert!(error.contains("no hay backup"), "{error}");
    assert!(!backup_path(&target).exists(), "no backup is invented");
    assert_eq!(fs::read(&target).unwrap(), b"# actual");
}

#[test]
fn a_second_undo_never_overwrites_the_earliest_backup() {
    let dir = TempDir::new("earliest");
    let target = seeded(dir.path(), "AGENTS.md");

    fs::write(&target, b"# tercero").unwrap();
    undo(dir.path(), &target, false, true).unwrap();

    assert_eq!(fs::read(backup_path(&target)).unwrap(), b"# original");
}

#[test]
fn sensitive_targets_stay_denied_even_with_allow_outside() {
    let dir = TempDir::new("sensitive");
    let ssh = dir.path().join(".ssh");
    fs::create_dir_all(&ssh).unwrap();
    let target = seeded(&ssh, "config");

    let error = undo(dir.path(), &target, true, true)
        .unwrap_err()
        .to_string();

    assert!(error.contains(".ssh"), "{error}");
    assert_eq!(fs::read(&target).unwrap(), b"# reemplazado");
}

#[test]
fn an_outside_target_needs_an_explicit_allowance() {
    let dir = TempDir::new("repo");
    let outside = TempDir::new("outside");
    let target = seeded(outside.path(), "nota.md");

    let error = undo(dir.path(), &target, false, true)
        .unwrap_err()
        .to_string();
    assert!(error.contains("fuera"), "{error}");
    assert_eq!(fs::read(&target).unwrap(), b"# reemplazado");

    let report = undo(dir.path(), &target, true, true).unwrap();
    assert!(report.restored);
    assert_eq!(fs::read(&target).unwrap(), b"# original");
}

#[test]
fn undo_can_recreate_a_deleted_target() {
    let dir = TempDir::new("deleted");
    let target = seeded(dir.path(), "AGENTS.md");
    fs::remove_file(&target).unwrap();

    let report = undo(dir.path(), &target, false, true).unwrap();

    assert!(report.restored);
    assert_eq!(fs::read(&target).unwrap(), b"# original");
    assert_eq!(fs::read(backup_path(&target)).unwrap(), b"# original");
}

#[test]
fn the_report_is_bounded_and_carries_no_file_contents() {
    let dir = TempDir::new("report");
    let secret = "# CLAVE_SECRETA=abcdefghijklmnopqrstuvwxyz";
    let target = dir.path().join("AGENTS.md");
    fs::write(&target, b"# publico").unwrap();
    fs::write(backup_path(&target), secret).unwrap();

    let report = undo(dir.path(), &target, false, true).unwrap();
    let json = serde_json::to_string(&report).unwrap();

    assert_eq!(report.sha256.len(), 64);
    assert!(report.sha256.chars().all(|c| c.is_ascii_hexdigit()));
    assert!(!json.contains("CLAVE_SECRETA"), "{json}");
    assert!(!json.contains("# publico"), "{json}");
}
