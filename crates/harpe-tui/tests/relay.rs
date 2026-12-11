//! Relay package integration: task/stat, handoff backup and annotation lines.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use harpe_server::resources::ResourceUsage;
use harpe_server::session::SessionInfo;
use harpe_tui::diff::{collect, DiffLine, DiffView};
use harpe_tui::diff_annotations::{Annotations, Slot};
use harpe_tui::relay::{self, RelayInput, HUMAN_NOTICE, NO_WORKTREE_NOTICE};
use serde_json::json;

struct Repo {
    root: PathBuf,
}

impl Repo {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "harpe-relay-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&root).unwrap();
        let repo = Self { root };
        repo.git(&["init", "-q"]);
        repo.git(&["config", "user.email", "harpe@example.test"]);
        repo.git(&["config", "user.name", "Harpe Test"]);
        fs::write(repo.root.join(".gitignore"), ".harpe/\n").unwrap();
        fs::write(repo.root.join("a.txt"), "uno\n").unwrap();
        repo.commit();
        repo
    }

    fn git(&self, args: &[&str]) {
        let output = Command::new("git")
            .args(args)
            .current_dir(&self.root)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn commit(&self) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", "seed"]);
    }

    fn status(&self) -> String {
        Command::new("git")
            .args(["status", "--porcelain"])
            .current_dir(&self.root)
            .output()
            .unwrap()
            .stdout
            .into_iter()
            .map(char::from)
            .collect()
    }

    fn profile(&self) -> PathBuf {
        self.root.join(".harpe")
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn info(root: &Path, delegated: bool) -> SessionInfo {
    SessionInfo {
        id: "3f9a1c02-aaaa".to_owned(),
        command: vec!["opencode".to_owned()],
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
        delegated,
        worktree: delegated.then(|| root.to_path_buf()),
        repo: Some(root.to_path_buf()),
        cwd: None,
        title: None,
        declared: None,
    }
}

fn notes(root: &Path) -> Annotations {
    let mut notes = Annotations::default();
    notes
        .put(
            Slot {
                dir: root.to_path_buf(),
                path: "a.txt".to_owned(),
                kind: DiffLine::Add,
                text: "+dos".to_owned(),
                occurrence: 1,
                index: 1,
                file_line: Some(42),
            },
            "revisar esta línea",
        )
        .unwrap();
    notes
}

fn input<'a>(
    root: &'a Path,
    notes: &'a Annotations,
    task: Option<&'a str>,
    task_file: Option<&'a Path>,
) -> RelayInput<'a> {
    RelayInput {
        panel_label: "fan2",
        panel_id: "3f9a1c02-aaaa",
        worktree: root,
        repo: root,
        task,
        task_file,
        handoff: None,
        candidate: Some("abc123"),
        files: 1,
        added: 1,
        removed: 0,
        annotations: notes,
    }
}

#[test]
fn a_real_delegated_panel_writes_the_package_without_changing_git_status() {
    let repo = Repo::new("write");
    fs::write(repo.root.join("a.txt"), "uno\ndos\n").unwrap();
    let audit = repo.profile().join("delegations.jsonl");
    fs::create_dir_all(audit.parent().unwrap()).unwrap();
    fs::write(
        &audit,
        format!(
            "{}\n",
            json!({
                "action": "apply",
                "worktree": repo.root.to_string_lossy(),
                "task": "T1",
                "candidate": "abc123",
            })
        ),
    )
    .unwrap();
    let task_file = repo.profile().join("tasks/T1.md");
    fs::create_dir_all(task_file.parent().unwrap()).unwrap();
    fs::write(&task_file, "tarea\n").unwrap();

    let view = collect(&repo.root);
    let notes = notes(&repo.root);
    let (task, file) = relay::task_for(&repo.root, &repo.root).unwrap();
    let candidate = relay::candidate_for(&repo.root, &repo.root).unwrap();
    let status_before = repo.status();
    let text = relay::render(&RelayInput {
        panel_label: "fan2",
        panel_id: "3f9a1c02-aaaa",
        worktree: &repo.root,
        repo: &repo.root,
        task: Some(&task),
        task_file: Some(&file),
        handoff: None,
        candidate: Some(&candidate),
        files: view.files.len(),
        added: view.files.iter().map(|file| file.added).sum(),
        removed: view.files.iter().map(|file| file.removed).sum(),
        annotations: &notes,
    })
    .unwrap();
    let path = relay::write(&repo.root, &repo.profile(), "3f9a1c02-aaaa", &text).unwrap();
    assert_eq!(path, repo.profile().join("handoffs/3f9a1c02.md"));
    let written = fs::read_to_string(&path).unwrap();
    assert!(written.contains("tarea: T1 — documento:"));
    assert!(written.contains("cambios: 1 archivos · +1 −0"));
    assert!(written.contains("anotaciones: 1"));
    assert!(written.contains("línea 42"));
    assert_eq!(repo.status(), status_before, "git status changed");
}

#[test]
fn a_second_write_leaves_the_first_version_as_backup() {
    let repo = Repo::new("backup");
    let notes = notes(&repo.root);
    let first = relay::render(&input(&repo.root, &notes, None, None)).unwrap();
    let path = relay::write(&repo.root, &repo.profile(), "3f9a1c02", &first).unwrap();
    let second = first.replace("anotaciones: 1", "anotaciones: 1\nsegunda");
    relay::write(&repo.root, &repo.profile(), "3f9a1c02", &second).unwrap();
    let backup = path.with_file_name("3f9a1c02.md.harpe-backup");
    assert_eq!(fs::read_to_string(backup).unwrap(), first);
    assert!(fs::read_to_string(path).unwrap().contains("segunda"));
}

#[test]
fn human_and_missing_worktree_report_the_exact_notices() {
    let repo = Repo::new("notices");
    assert_eq!(
        relay::worktree_for(Some(&info(&repo.root, false))).unwrap_err(),
        HUMAN_NOTICE
    );
    let mut missing = info(&repo.root, true);
    missing.worktree = None;
    assert_eq!(
        relay::worktree_for(Some(&missing)).unwrap_err(),
        NO_WORKTREE_NOTICE
    );
    assert_eq!(HUMAN_NOTICE, "el relevo es para paneles delegados");
    assert_eq!(NO_WORKTREE_NOTICE, "sin worktree no hay a quién relevar");
    assert!(!repo.profile().join("handoffs").exists());
}

#[test]
fn annotations_keep_real_lines_and_mark_stale_ones() {
    let repo = Repo::new("annotations");
    let mut notes = notes(&repo.root);
    let empty = DiffView {
        dir: repo.root.clone(),
        files: Vec::new(),
        notes: Vec::new(),
        truncated: false,
    };
    notes.reanchor(&empty);
    let text = relay::render(&input(&repo.root, &notes, None, None)).unwrap();
    assert!(text.contains("1. [Add] línea 42 (perdida) · «+dos»"));
    assert!(text.contains("revisar esta línea"));
}
