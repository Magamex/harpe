//! End-to-end contracts for the read-only git diff collector.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use harpe_tui::diff::{collect, DiffLine, Status};

struct Repo {
    root: PathBuf,
}

impl Repo {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("harpe-diff-{label}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let repo = Self { root };
        repo.git(&["init", "-q"]);
        repo.git(&["config", "user.email", "harpe@example.test"]);
        repo.git(&["config", "user.name", "Harpe Test"]);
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

    fn write(&self, name: &str, text: &str) {
        fs::write(self.root.join(name), text).unwrap();
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn a_modified_file_reports_counts_and_lines() {
    let repo = Repo::new("modified");
    repo.write("a.txt", "uno\ndos\n");
    repo.commit();
    repo.write("a.txt", "uno\ndos\ntres\n");
    let view = collect(&repo.root);
    assert_eq!(view.files.len(), 1);
    let file = &view.files[0];
    assert_eq!(file.status, Status::Modified);
    assert_eq!(file.added, 1);
    assert!(file.removed == 0);
    assert!(file
        .lines
        .iter()
        .any(|(kind, text)| *kind == DiffLine::Add && text == "+tres"));
}

#[test]
fn an_untracked_file_is_added_with_a_preview() {
    let repo = Repo::new("untracked");
    repo.write("seed.txt", "semilla\n");
    repo.commit();
    repo.write("nuevo.txt", "a\nb\nc\n");
    let view = collect(&repo.root);
    let file = view
        .files
        .iter()
        .find(|file| file.path == "nuevo.txt")
        .expect("untracked file missing");
    assert_eq!(file.status, Status::Added);
    assert_eq!(file.added, 3);
    assert_eq!(file.lines.len(), 3);
    assert!(file.lines.iter().all(|(kind, _)| *kind == DiffLine::Add));
}

#[test]
fn a_tracked_binary_is_marked_without_hunks() {
    let repo = Repo::new("binary");
    fs::write(repo.root.join("img.bin"), [0u8, 1, 2, 3]).unwrap();
    repo.commit();
    fs::write(repo.root.join("img.bin"), [0u8, 9, 2, 3]).unwrap();
    let view = collect(&repo.root);
    let file = view
        .files
        .iter()
        .find(|file| file.path == "img.bin")
        .expect("binary file missing");
    assert_eq!(file.status, Status::Binary);
    assert!(!file
        .lines
        .iter()
        .any(|(kind, _)| *kind == DiffLine::Add || *kind == DiffLine::Del));
}

#[test]
fn a_deleted_file_is_marked_and_counted() {
    let repo = Repo::new("deleted");
    repo.write("borrar.txt", "uno\ndos\n");
    repo.commit();
    fs::remove_file(repo.root.join("borrar.txt")).unwrap();
    let view = collect(&repo.root);
    let file = view
        .files
        .iter()
        .find(|file| file.path == "borrar.txt")
        .expect("deleted file missing");
    assert_eq!(file.status, Status::Deleted);
    assert!(file.removed >= 2, "{file:?}");
}

#[test]
fn a_directory_without_git_degrades_with_a_note() {
    let root = std::env::temp_dir().join(format!(
        "harpe-diff-nogit-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&root).unwrap();
    let view = collect(&root);
    assert!(view.files.is_empty());
    assert!(view
        .notes
        .iter()
        .any(|note| note.contains("repositorio git")));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_three_thousand_line_file_stops_at_the_per_file_cap() {
    let repo = Repo::new("long");
    let original: String = (0..3000).map(|line| format!("linea {line}\n")).collect();
    repo.write("largo.txt", &original);
    repo.commit();
    let changed: String = (0..3000).map(|line| format!("cambiada {line}\n")).collect();
    repo.write("largo.txt", &changed);
    let view = collect(&repo.root);
    let file = view
        .files
        .iter()
        .find(|file| file.path == "largo.txt")
        .expect("long file missing");
    assert!(file.lines.len() <= 1501, "{}", file.lines.len());
    assert!(file
        .lines
        .iter()
        .any(|(kind, text)| { *kind == DiffLine::Meta && text.starts_with('…') }));
}

#[test]
fn collecting_is_read_only() {
    let repo = Repo::new("readonly");
    repo.write("a.txt", "uno\n");
    repo.commit();
    repo.write("a.txt", "uno\ndos\n");
    // Warm the index so status itself does not rewrite its stat cache.
    let _ = collect(&repo.root);
    let index = repo.root.join(".git/index");
    let before_index = fs::read(&index).unwrap();
    let before_status = Command::new("git")
        .args(["status", "--porcelain=v1"])
        .current_dir(&repo.root)
        .output()
        .unwrap()
        .stdout;
    let first = collect(&repo.root);
    let second = collect(&repo.root);
    assert_eq!(first.files, second.files);
    assert_eq!(fs::read(&index).unwrap(), before_index);
    let after_status = Command::new("git")
        .args(["status", "--porcelain=v1"])
        .current_dir(&repo.root)
        .output()
        .unwrap()
        .stdout;
    assert_eq!(after_status, before_status);
}
