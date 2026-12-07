//! The CLI must expose the guided prune and keep it read-only until `--approve`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

/// `git worktree` records the canonical long path, so the audit and the test
/// must start from it too (Windows temp can be reached through a short name).
fn canonical_dir(path: PathBuf) -> PathBuf {
    let canonical = fs::canonicalize(&path).unwrap_or(path);
    #[cfg(windows)]
    {
        let text = canonical.to_string_lossy().into_owned();
        if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{rest}"));
        }
        if let Some(rest) = text.strip_prefix(r"\\?\") {
            return PathBuf::from(rest.to_owned());
        }
    }
    canonical
}

fn temp(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "harpe-cli-prune-{label}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&path).unwrap();
    canonical_dir(path)
}

fn git(repo: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(args)
        .current_dir(repo)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

fn init_repo(repo: &Path) {
    fs::create_dir_all(repo).unwrap();
    git(repo, &["init", "-q"]);
    git(repo, &["config", "user.email", "harpe@example.test"]);
    git(repo, &["config", "user.name", "Harpe Test"]);
    fs::write(repo.join("README.md"), "semilla\n").unwrap();
    git(repo, &["add", "README.md"]);
    git(repo, &["commit", "-q", "-m", "seed"]);
}

fn harpe(repo: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_harpe"))
        .args(args)
        .current_dir(repo)
        .output()
        .expect("run harpe")
}

fn text(output: &Output) -> String {
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    text
}

#[test]
fn delegate_and_prune_help_expose_the_commands_and_flags() {
    let output = Command::new(env!("CARGO_BIN_EXE_harpe"))
        .args(["delegate", "--help"])
        .output()
        .expect("run harpe delegate --help");
    let help = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{help}");
    assert!(help.contains("prune"), "help was: {help}");

    let output = Command::new(env!("CARGO_BIN_EXE_harpe"))
        .args(["delegate", "prune", "--help"])
        .output()
        .expect("run harpe delegate prune --help");
    let help = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{help}");
    for needle in ["--approve", "--include-unknown", "--text"] {
        assert!(help.contains(needle), "missing {needle}: {help}");
    }
}

#[test]
fn prune_dry_run_and_approve_never_touch_the_audit() {
    let root = temp("flujo");
    let repo = root.join("repo");
    init_repo(&repo);
    let worktree = root.join("repo-harpe-prune");
    let output = harpe(
        &repo,
        &[
            "delegate",
            "--repo",
            ".",
            "--dir",
            ".harpe",
            "apply",
            "--reason",
            "explorar",
            "--path",
            "README.md",
            "--worktree",
            worktree.to_str().unwrap(),
            "--approve",
        ],
    );
    assert!(output.status.success(), "{}", text(&output));
    fs::remove_dir_all(&worktree).unwrap();
    let audit = repo.join(".harpe/delegations.jsonl");
    let before = fs::read_to_string(&audit).unwrap();

    let output = harpe(
        &repo,
        &["delegate", "--repo", ".", "--dir", ".harpe", "prune"],
    );
    assert!(output.status.success(), "{}", text(&output));
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["schema"], "harpe-delegate-prune/v1");
    assert_eq!(report["prunable"], 1);
    assert_eq!(report["audited"], 1);
    assert_eq!(report["unknown"], 0);
    assert_eq!(report["approved"], false);
    let listed = git(&repo, &["worktree", "list", "--porcelain"]);
    assert!(listed.contains("prunable"), "{listed}");

    let output = harpe(
        &repo,
        &[
            "delegate",
            "--repo",
            ".",
            "--dir",
            ".harpe",
            "prune",
            "--approve",
        ],
    );
    assert!(output.status.success(), "{}", text(&output));
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["approved"], true);
    assert_eq!(report["remaining"], 0);
    let listed = git(&repo, &["worktree", "list", "--porcelain"]);
    assert_eq!(
        listed
            .lines()
            .filter(|line| line.starts_with("worktree "))
            .count(),
        1,
        "{listed}"
    );
    assert_eq!(fs::read_to_string(&audit).unwrap(), before);
    fs::remove_dir_all(&root).unwrap();
}
