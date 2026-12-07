//! `harpe update --check` against local repos: no network, no writes.
//!
//! The binary is run with `HARPE_UPDATE_REMOTE` pointing at a throwaway
//! repository, so `git ls-remote` stays local and the tags are under control.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

/// Schema string shared with the CLI; kept literal to catch accidental renames.
const SCHEMA: &str = "harpe-update-check/v1";

struct Sandbox {
    root: PathBuf,
}

impl Sandbox {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "harpe-update-check-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&root).expect("temp");
        Self { root }
    }

    /// A real git repo with one commit and the requested tags.
    fn repo(&self, name: &str, tags: &[&str]) -> PathBuf {
        let repo = self.root.join(name);
        fs::create_dir_all(&repo).expect("repo");
        let git = |args: &[&str]| {
            let output = Command::new("git")
                .args(args)
                .current_dir(&repo)
                .output()
                .expect("git");
            assert!(
                output.status.success(),
                "git {args:?} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        };
        git(&["init", "-q"]);
        git(&["config", "user.email", "harpe@example.test"]);
        git(&["config", "user.name", "Harpe Test"]);
        fs::write(repo.join("README.md"), "semilla\n").expect("seed");
        git(&["add", "README.md"]);
        git(&["commit", "-q", "-m", "seed"]);
        for tag in tags {
            git(&["tag", tag]);
        }
        repo
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// Runs `harpe update ...` from the sandbox root, so any stray write would land
/// there and be caught by the no-write test.
fn harpe(root: &Path, args: &[&str], remote: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_harpe"))
        .args(args)
        .env("HARPE_UPDATE_REMOTE", remote)
        .current_dir(root)
        .output()
        .expect("no se pudo ejecutar harpe")
}

fn check(root: &Path, remote: &Path, json: bool) -> Output {
    let mut args = vec!["update", "--check"];
    if json {
        args.push("--json");
    }
    harpe(root, &args, remote)
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn code(output: &Output) -> i32 {
    output.status.code().expect("exit code")
}

fn json(output: &Output) -> Value {
    serde_json::from_str(&stdout(output))
        .unwrap_or_else(|err| panic!("JSON inválido ({err}): {}", stdout(output)))
}

/// `(major, minor, patch)` of the binary under test.
fn current_parts() -> (u64, u64, u64) {
    let text = env!("CARGO_PKG_VERSION");
    let mut parts = text
        .split('.')
        .map(|part| part.parse::<u64>().expect("number"));
    let tuple = (
        parts.next().expect("major"),
        parts.next().expect("minor"),
        parts.next().expect("patch"),
    );
    assert!(
        parts.next().is_none(),
        "versión con más de tres partes: {text}"
    );
    tuple
}

fn version((major, minor, patch): (u64, u64, u64)) -> String {
    format!("{major}.{minor}.{patch}")
}

fn newer() -> String {
    let (major, minor, patch) = current_parts();
    version((major, minor, patch + 1))
}

fn older() -> String {
    let (major, minor, patch) = current_parts();
    if patch > 0 {
        version((major, minor, patch - 1))
    } else if minor > 0 {
        version((major, minor - 1, 0))
    } else {
        version((major.saturating_sub(1), 0, 0))
    }
}

fn current() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

#[test]
fn update_check_reports_a_newer_tag() {
    let sandbox = Sandbox::new("newer");
    let repo = sandbox.repo(
        "remote",
        &[&format!("v{}", current()), &format!("v{}", newer())],
    );

    let output = check(&sandbox.root, &repo, false);
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    let text = stdout(&output);
    assert!(
        text.contains(&format!("harpe {} · última {}", current(), newer())),
        "{text}"
    );
    assert!(text.contains("actualización disponible"), "{text}");
    // A local remote never produces the GitHub release URL.
    assert!(!text.contains("https://"), "{text}");
    assert_eq!(text.lines().count(), 1, "{text}");

    let report = json(&check(&sandbox.root, &repo, true));
    assert_eq!(report["schema"], SCHEMA);
    assert_eq!(report["current"], current());
    assert_eq!(report["latest"], newer());
    assert_eq!(report["status"], "update");
    assert_eq!(report["url"], Value::Null);
    assert_eq!(
        report["remote"].as_str().expect("remote"),
        repo.to_string_lossy()
    );
}

#[test]
fn update_check_reports_up_to_date() {
    let sandbox = Sandbox::new("up-to-date");
    let repo = sandbox.repo("remote", &[&format!("v{}", current())]);

    let report = json(&check(&sandbox.root, &repo, true));
    assert_eq!(report["latest"], current());
    assert_eq!(report["status"], "up_to_date");

    let output = check(&sandbox.root, &repo, false);
    assert_eq!(code(&output), 0);
    assert!(stdout(&output).contains("· al día"), "{}", stdout(&output));
}

#[test]
fn update_check_reports_a_local_version_newer_than_the_tags() {
    let sandbox = Sandbox::new("local-newer");
    let repo = sandbox.repo("remote", &[&format!("v{}", older())]);

    let report = json(&check(&sandbox.root, &repo, true));
    assert_eq!(report["latest"], older());
    assert_eq!(report["status"], "local_newer");

    let output = check(&sandbox.root, &repo, false);
    assert_eq!(code(&output), 0);
    assert!(
        stdout(&output).contains("versión local más nueva"),
        "{}",
        stdout(&output)
    );
}

#[test]
fn update_check_ignores_tags_that_are_not_strict_versions() {
    let sandbox = Sandbox::new("unknown");
    let empty = sandbox.repo("empty", &[]);
    let invalid = sandbox.repo("invalid", &["v1.2", "foo", "v1.2.3-rc1"]);

    for repo in [&empty, &invalid] {
        let output = check(&sandbox.root, repo, false);
        assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
        assert!(
            stdout(&output).contains("sin tags válidos"),
            "{}",
            stdout(&output)
        );

        let report = json(&check(&sandbox.root, repo, true));
        assert_eq!(report["status"], "unknown");
        assert_eq!(report["latest"], Value::Null);
        assert_eq!(report["url"], Value::Null);
    }
}

#[test]
fn update_check_fails_with_exit_2_when_the_remote_is_missing() {
    let sandbox = Sandbox::new("missing");
    let missing = sandbox.root.join("no-existe");

    let output = check(&sandbox.root, &missing, false);
    assert_eq!(code(&output), 2, "stderr: {}", stderr(&output));
    assert!(stdout(&output).is_empty(), "{}", stdout(&output));
    assert!(!stderr(&output).trim().is_empty());

    let output = check(&sandbox.root, &missing, true);
    assert_eq!(code(&output), 2);
    let report = json(&output);
    assert_eq!(report["schema"], SCHEMA);
    assert_eq!(report["current"], current());
    assert_eq!(report["latest"], Value::Null);
    assert_eq!(report["status"], "error");
    assert_eq!(report["url"], Value::Null);
    assert_eq!(
        report["remote"].as_str().expect("remote"),
        missing.to_string_lossy()
    );
    assert!(!report["error"].as_str().expect("error").is_empty());
    assert!(!stderr(&output).trim().is_empty());
}

#[test]
fn update_without_check_explains_the_only_mode() {
    let sandbox = Sandbox::new("no-flag");
    let repo = sandbox.repo("remote", &[]);
    let output = harpe(&sandbox.root, &["update"], &repo);
    assert_eq!(code(&output), 2);
    assert!(
        stderr(&output).contains("harpe update --check"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn update_check_writes_nothing() {
    let sandbox = Sandbox::new("no-write");
    let repo = sandbox.repo("remote", &[&format!("v{}", newer())]);
    let before = snapshot(&sandbox.root);

    for json in [false, true] {
        let output = check(&sandbox.root, &repo, json);
        assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    }

    assert_eq!(
        snapshot(&sandbox.root),
        before,
        "el chequeo escribió archivos"
    );
    let status = Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(&repo)
        .output()
        .expect("git status");
    assert!(status.status.success());
    assert!(
        status.stdout.is_empty(),
        "git status sucio: {}",
        String::from_utf8_lossy(&status.stdout)
    );
}

/// Relative path + size of every entry under `root`, sorted: any new file,
/// directory or rewrite shows up as a difference.
fn snapshot(root: &Path) -> Vec<(String, u64)> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<(String, u64)>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let rel = path
                .strip_prefix(base)
                .unwrap_or(&path)
                .to_string_lossy()
                .into_owned();
            let metadata = entry.metadata().expect("metadata");
            if metadata.is_dir() {
                out.push((format!("{rel}/"), 0));
                walk(base, &path, out);
            } else {
                out.push((rel, metadata.len()));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}
