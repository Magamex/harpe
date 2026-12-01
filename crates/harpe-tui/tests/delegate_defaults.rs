//! The CLI freezes the real working tree by default, with an explicit opt-out.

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
        "harpe-cli-defaults-{label}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&path).unwrap();
    path
}

fn git(repo: &Path, args: &[&str]) {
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

fn write(repo: &Path, relative: &str, body: &str) {
    let path = repo.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, body).unwrap();
}

fn harpe(repo: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_harpe"))
        .args(args)
        .current_dir(repo)
        .output()
        .expect("run harpe")
}

fn output_text(output: &Output) -> String {
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    text
}

#[test]
fn the_help_exposes_the_opt_out_and_it_conflicts_with_path() {
    for args in [
        &["delegate", "plan", "--help"][..],
        &["delegate", "apply", "--help"][..],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_harpe"))
            .args(args)
            .output()
            .expect("run harpe delegate --help");
        let text = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{text}");
        assert!(text.contains("--no-candidate"), "help was: {text}");
        assert!(text.contains("--path"), "help was: {text}");
    }

    let root = temp("conflicto");
    init_repo(&root);
    let output = harpe(
        &root,
        &[
            "delegate",
            "plan",
            "--reason",
            "explorar",
            "--path",
            "README.md",
            "--no-candidate",
        ],
    );
    let text = output_text(&output);
    assert!(!output.status.success(), "{text}");
    assert!(text.contains("no-candidate"), "{text}");
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn the_plan_freezes_the_real_working_tree_unless_the_opt_out_is_asked() {
    let root = temp("real");
    init_repo(&root);
    fs::write(root.join("README.md"), "cambio sin commit\n").unwrap();
    write(&root, "src/nuevo.txt", "nuevo\n");
    write(&root, ".harpe/delegations.jsonl", "{\"schema\":\"x\"}\n");

    let output = harpe(
        &root,
        &[
            "delegate", "--repo", ".", "--dir", ".harpe", "plan", "--reason", "explorar",
        ],
    );
    assert!(output.status.success(), "{}", output_text(&output));
    let plan: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(plan["files"], 2, "plan was: {plan}");
    assert!(plan["bytes"].as_u64().unwrap() > 0, "plan was: {plan}");
    let prompt = plan["prompt"].as_str().unwrap();
    assert!(prompt.contains("README.md"), "prompt was: {prompt}");
    assert!(prompt.contains("src/nuevo.txt"), "prompt was: {prompt}");
    assert!(!prompt.contains(".harpe/"), "prompt was: {prompt}");

    let output = harpe(
        &root,
        &[
            "delegate",
            "--repo",
            ".",
            "--dir",
            ".harpe",
            "plan",
            "--reason",
            "explorar",
            "--no-candidate",
        ],
    );
    assert!(output.status.success(), "{}", output_text(&output));
    let plan: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(plan["files"], 0, "plan was: {plan}");
    assert_eq!(plan["bytes"], 0, "plan was: {plan}");

    fs::remove_dir_all(&root).unwrap();
}
