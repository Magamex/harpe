//! Contracts for the fan comparison against real worktrees.
//! Git only reads; no commit, push or write is involved here.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use harpe_server::resources::ResourceUsage;
use harpe_server::session::SessionInfo;
use harpe_tui::diff::collect;
use harpe_tui::fan::{compare, Cell, FanEntry};
use harpe_tui::mux_run::fan_entry_label;

struct Sandbox {
    root: PathBuf,
    worktrees: Vec<PathBuf>,
}

impl Sandbox {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "harpe-fan-compare-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&root).unwrap();
        let repo = root.join("repo");
        fs::create_dir_all(&repo).unwrap();
        let git = |args: &[&str]| {
            let output = Command::new("git")
                .args(args)
                .current_dir(&repo)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        };
        git(&["init", "-q"]);
        git(&["config", "user.email", "harpe@example.test"]);
        git(&["config", "user.name", "Harpe Test"]);
        fs::write(repo.join("seed.txt"), "semilla\n").unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "seed"]);
        let mut worktrees = Vec::new();
        for index in 1..=3 {
            let path = root.join(format!("repo-fan{index}"));
            git(&[
                "worktree",
                "add",
                "--detach",
                path.to_str().unwrap(),
                "HEAD",
            ]);
            worktrees.push(path);
        }
        Self { root, worktrees }
    }

    fn write(&self, index: usize, name: &str, text: &str) {
        fs::write(self.worktrees[index].join(name), text).unwrap();
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn entry(sandbox: &Sandbox, index: usize) -> FanEntry {
    let dir = sandbox.worktrees[index].clone();
    FanEntry {
        label: format!("fan{}", index + 1),
        id: format!("id{}", index + 1),
        view: Some(collect(&dir)),
        dir: Some(dir),
        problem: None,
    }
}

fn info(id: &str, command: Vec<&str>) -> SessionInfo {
    SessionInfo {
        id: id.to_owned(),
        command: command.into_iter().map(str::to_owned).collect(),
        alive: true,
        cols: 80,
        rows: 24,
        state: "Working".to_owned(),
        needs_decision: false,
        lines: 1,
        bytes: 16,
        limit_lines: 10_000,
        pid: None,
        usage: ResourceUsage::default(),
        delegated: false,
        worktree: None,
        repo: None,
        cwd: None,
        title: None,
        declared: None,
    }
}

#[test]
fn the_same_file_with_different_content_differs_and_missing_in_the_third() {
    let sandbox = Sandbox::new("differs");
    sandbox.write(0, "file1", "uno\n");
    sandbox.write(1, "file1", "dos\n");
    let entries = [entry(&sandbox, 0), entry(&sandbox, 1), entry(&sandbox, 2)];
    let rows = compare(&entries);
    let row = rows
        .iter()
        .find(|row| row.path == "file1")
        .expect("file1 missing");
    assert_eq!(row.cells, [Cell::Differs, Cell::Differs, Cell::Missing]);
}

#[test]
fn an_untracked_file_in_one_worktree_is_only_there() {
    let sandbox = Sandbox::new("only");
    sandbox.write(0, "solo.txt", "uno\n");
    let entries = [entry(&sandbox, 0), entry(&sandbox, 1), entry(&sandbox, 2)];
    let rows = compare(&entries);
    let row = rows
        .iter()
        .find(|row| row.path == "solo.txt")
        .expect("solo.txt missing");
    assert_eq!(row.cells, [Cell::Only, Cell::Missing, Cell::Missing]);
}

#[test]
fn the_same_file_with_equal_content_is_equal() {
    let sandbox = Sandbox::new("equal");
    sandbox.write(0, "igual.txt", "mismo\n");
    sandbox.write(1, "igual.txt", "mismo\n");
    let entries = [entry(&sandbox, 0), entry(&sandbox, 1), entry(&sandbox, 2)];
    let rows = compare(&entries);
    let row = rows
        .iter()
        .find(|row| row.path == "igual.txt")
        .expect("igual.txt missing");
    assert_eq!(row.cells, [Cell::Equal, Cell::Equal, Cell::Missing]);
}

#[test]
fn a_deleted_worktree_is_a_problem_and_the_rest_still_compares() {
    let sandbox = Sandbox::new("missing");
    sandbox.write(0, "comun.txt", "mismo\n");
    sandbox.write(2, "comun.txt", "mismo\n");
    let deleted = sandbox.worktrees[1].clone();
    fs::remove_dir_all(&deleted).unwrap();
    let entries = [
        entry(&sandbox, 0),
        FanEntry {
            label: "fan2".to_owned(),
            id: "id2".to_owned(),
            dir: Some(deleted),
            view: None,
            problem: Some("sin worktree".to_owned()),
        },
        entry(&sandbox, 2),
    ];
    let rows = compare(&entries);
    let row = rows
        .iter()
        .find(|row| row.path == "comun.txt")
        .expect("comun.txt missing");
    assert_eq!(row.cells, [Cell::Equal, Cell::Missing, Cell::Equal]);
    assert_eq!(entries[1].problem.as_deref(), Some("sin worktree"));
}

#[test]
fn a_no_git_directory_is_a_problem_and_does_not_stop_the_others() {
    let sandbox = Sandbox::new("nogit");
    sandbox.write(0, "comun.txt", "mismo\n");
    sandbox.write(2, "comun.txt", "mismo\n");
    let plain = sandbox.root.join("sin-git");
    fs::create_dir_all(&plain).unwrap();
    let view = collect(&plain);
    assert!(view
        .notes
        .iter()
        .any(|note| note.contains("repositorio git")));
    let entries = [
        entry(&sandbox, 0),
        FanEntry {
            label: "otro".to_owned(),
            id: "id2".to_owned(),
            dir: Some(plain),
            view: Some(view),
            problem: Some("no es un repositorio git".to_owned()),
        },
        entry(&sandbox, 2),
    ];
    let rows = compare(&entries);
    let row = rows
        .iter()
        .find(|row| row.path == "comun.txt")
        .expect("comun.txt missing");
    assert_eq!(row.cells, [Cell::Equal, Cell::Missing, Cell::Equal]);
    assert_eq!(
        entries[1].problem.as_deref(),
        Some("no es un repositorio git")
    );
}

#[test]
fn labels_use_the_fan_suffix_or_the_command_and_short_id() {
    let delegated = info("id-fan2", vec!["opencode"]);
    let label = fan_entry_label(
        "id-fan2",
        "pane",
        Some(&delegated),
        Some(Path::new("repo-harpe-t1-fan2")),
    );
    assert_eq!(label, "fan2");

    let human = info("abcdefgh1234", vec!["opencode"]);
    let label = fan_entry_label(
        "abcdefgh1234",
        "pane",
        Some(&human),
        Some(Path::new("repo")),
    );
    assert_eq!(label, "opencode abcdefgh");
}
