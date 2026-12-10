//! Freeze/ack bind a receipt to one candidate and unlock `listo`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        // Parallel tests share labels (`seed`): pid and a counter keep the
        // directory unique even when two threads read the same clock value.
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "harpe-rdd-cli-{label}-{}-{id}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(path.join("repo")).expect("repo");
        Self { path }
    }

    fn repo(&self) -> PathBuf {
        self.path.join("repo")
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn harpe() -> Command {
    Command::new(env!("CARGO_BIN_EXE_harpe"))
}

fn git(repo: &Path, args: &[&str]) {
    let output = Command::new("git")
        .args(args)
        .current_dir(repo)
        .output()
        .expect("git");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn seed() -> TempDir {
    seed_with(true)
}

fn seed_without_ignore() -> TempDir {
    seed_with(false)
}

fn seed_with(ignore_harpe: bool) -> TempDir {
    let temp = TempDir::new("seed");
    let repo = temp.repo();
    git(&repo, &["init", "-q"]);
    git(&repo, &["config", "user.email", "harpe@example.test"]);
    git(&repo, &["config", "user.name", "Harpe Test"]);
    if ignore_harpe {
        fs::write(repo.join(".gitignore"), ".harpe/\n").expect("gitignore");
    }
    fs::write(repo.join("a.txt"), "uno\n").expect("seed");
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "seed"]);
    fs::write(repo.join("a.txt"), "uno\ndos\n").expect("edit");
    temp
}

fn run(repo: &Path, args: &[&str]) -> Output {
    let mut command = harpe();
    command.current_dir(repo);
    command.args(args);
    command.output().expect("harpe")
}

fn json(output: &Output) -> Value {
    assert!(
        output.status.success(),
        "command failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("json")
}

fn freeze(repo: &Path) -> String {
    let output = run(repo, &["review", "freeze", "--path", "a.txt", "--approve"]);
    json(&output)["candidate"]
        .as_str()
        .expect("candidate")
        .to_owned()
}

fn receipt(repo: &Path, candidate: &str, suffix: &str) {
    // The store contract: `<date>-<candidate12>-<rest>`.
    let id = format!("2026-12-04-{}-{suffix}", &candidate[..12]);
    let dir = repo.join(".harpe").join("receipts");
    fs::create_dir_all(&dir).expect("receipts");
    let body = serde_json::json!({
        "id": id,
        "date": "2026-12-04",
        "candidate": candidate,
        "verdict": "ok",
        "passed": 1,
        "failed": 0,
        "checks": []
    });
    fs::write(
        dir.join(format!("{id}.json")),
        serde_json::to_string_pretty(&body).unwrap(),
    )
    .expect("receipt");
}

fn ack(repo: &Path, candidate: &str) {
    let output = run(
        repo,
        &[
            "review",
            "ack",
            "--candidate",
            candidate,
            "--path",
            "a.txt",
            "--approve",
        ],
    );
    json(&output);
}

fn state(repo: &Path) -> Value {
    let output = run(
        repo,
        &["workflow", "--dir", ".harpe", "state", "--repo", "."],
    );
    json(&output)
}

#[test]
fn freeze_ack_and_matching_receipt_are_listo() {
    let temp = seed();
    let repo = temp.repo();
    let candidate = freeze(&repo);
    receipt(&repo, &candidate, "ok");
    ack(&repo, &candidate);

    let state = state(&repo);
    assert_eq!(state["state"], "listo");
    assert_eq!(state["rule"], "ready");
    assert_eq!(state["ack"], true);
    assert_eq!(state["review_on"], true);
    assert_eq!(state["current_candidate"], candidate);
}

#[test]
fn changing_the_candidate_makes_the_receipt_stale() {
    let temp = seed();
    let repo = temp.repo();
    let candidate = freeze(&repo);
    receipt(&repo, &candidate, "ok");
    ack(&repo, &candidate);
    assert_eq!(state(&repo)["state"], "listo");

    fs::write(repo.join("a.txt"), "uno\ntres\n").expect("edit B");
    let state = state(&repo);
    assert_eq!(state["state"], "verificando");
    assert_eq!(state["rule"], "evidence-stale");
}

#[test]
fn a_copied_ack_is_ignored_for_the_new_candidate() {
    let temp = seed();
    let repo = temp.repo();
    let first = freeze(&repo);
    receipt(&repo, &first, "a");
    ack(&repo, &first);

    fs::write(repo.join("a.txt"), "uno\ntres\n").expect("edit B");
    let second = freeze(&repo);
    receipt(&repo, &second, "b");
    let old_ack = repo
        .join(".harpe")
        .join("reviews")
        .join(format!("{first}.ack.json"));
    let copied = repo
        .join(".harpe")
        .join("reviews")
        .join(format!("{second}.ack.json"));
    fs::copy(old_ack, copied).expect("copy ack");

    let state = state(&repo);
    assert_eq!(state["state"], "necesita decisión");
    assert_eq!(state["rule"], "ack-required");
    assert_eq!(state["ack"], false);
}

#[test]
fn review_on_without_a_candidate_stays_working() {
    let temp = seed();
    let repo = temp.repo();
    fs::write(repo.join("a.txt"), "uno\n").expect("restore");
    receipt(&repo, &"a".repeat(64), "old");

    let state = state(&repo);
    assert_eq!(state["state"], "trabajando");
    assert_eq!(state["rule"], "working");
    assert_eq!(state["review_on"], true);
    assert!(state["current_candidate"].is_null());
}

#[test]
fn harpe_artifacts_never_change_the_candidate() {
    let temp = seed_without_ignore();
    let repo = temp.repo();

    let first = run(&repo, &["review", "freeze", "--approve"]);
    let first = json(&first)["candidate"].as_str().expect("hash").to_owned();
    let second = run(&repo, &["review", "freeze", "--approve"]);
    let second = json(&second)["candidate"]
        .as_str()
        .expect("hash")
        .to_owned();
    assert_eq!(first, second);

    fs::write(repo.join("a.txt"), "uno\n").expect("revert");
    let output = run(&repo, &["review", "freeze", "--approve"]);
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("HEAD limpio"), "{stderr}");
}

#[test]
fn without_approval_nothing_is_written() {
    let temp = seed();
    let repo = temp.repo();
    let before = tree_hash(&repo);

    let output = run(&repo, &["review", "freeze", "--path", "a.txt"]);
    assert!(!output.status.success());
    assert_eq!(tree_hash(&repo), before);

    let candidate = freeze(&repo);
    receipt(&repo, &candidate, "ok");
    let before_ack = tree_hash(&repo);
    let output = run(
        &repo,
        &[
            "review",
            "ack",
            "--candidate",
            &candidate,
            "--path",
            "a.txt",
        ],
    );
    assert!(!output.status.success());
    assert_eq!(tree_hash(&repo), before_ack);
}

fn tree_hash(root: &Path) -> u64 {
    use std::hash::{Hash, Hasher};
    fn visit(dir: &Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
        for entry in fs::read_dir(dir).expect("read dir") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                visit(&path, out);
            } else {
                // Ignore git's own bookkeeping: only decisions matter here.
                if path.components().any(|part| part.as_os_str() == ".git") {
                    continue;
                }
                let bytes = fs::read(&path).expect("read file");
                out.push((path, bytes));
            }
        }
    }
    let mut entries = Vec::new();
    visit(root, &mut entries);
    entries.sort_by(|left, right| left.0.cmp(&right.0));
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for (path, bytes) in entries {
        path.hash(&mut hasher);
        bytes.hash(&mut hasher);
    }
    hasher.finish()
}
