//! `path:line` references from the diff and annotation list.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use harpe_tui::diff::{collect, DiffFile, DiffLine, DiffRow, DiffView, Status};
use harpe_tui::diff_annotations::{line_ref, Annotations, Slot};
use harpe_tui::diff_overlay::{map_key, DiffKey, DiffState};
use harpe_tui::mux_run::diff_line_ref;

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
            "harpe-pathline-{label}-{}-{nanos}",
            std::process::id()
        ));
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

fn row(kind: DiffLine, text: &str, line: Option<u32>) -> DiffRow {
    DiffRow {
        kind,
        text: text.to_owned(),
        line,
    }
}

fn state(file: DiffFile, line: usize) -> DiffState {
    DiffState {
        view: DiffView {
            dir: PathBuf::from("C:/repo"),
            files: vec![file],
            notes: Vec::new(),
            truncated: false,
        },
        file: 0,
        line,
    }
}

#[test]
fn a_real_add_row_copies_path_and_line_42() {
    let repo = Repo::new("real");
    let original: String = (1..=50).map(|line| format!("linea {line}\n")).collect();
    repo.write("a.txt", &original);
    repo.commit();
    let changed: String = (1..=50)
        .map(|line| {
            if line == 42 {
                "linea 42 cambiada\n".to_owned()
            } else {
                format!("linea {line}\n")
            }
        })
        .collect();
    repo.write("a.txt", &changed);
    let view = collect(&repo.root);
    let file = view.files.iter().find(|file| file.path == "a.txt").unwrap();
    let (index, added) = file
        .lines
        .iter()
        .enumerate()
        .find(|(_, row)| row.kind == DiffLine::Add && row.text.contains("42 cambiada"))
        .unwrap();
    let state = state(file.clone(), index);
    assert_eq!(diff_line_ref(&state).unwrap(), "a.txt:42");
    assert_eq!(line_ref(&file.path, added.line), "a.txt:42");
}

#[test]
fn add_context_and_del_use_their_real_side_and_hunk_meta_fail() {
    let file = DiffFile {
        path: "src/a.rs".to_owned(),
        status: Status::Modified,
        added: 1,
        removed: 1,
        lines: vec![
            row(DiffLine::Hunk, "@@ -1 +1 @@", None),
            row(DiffLine::Add, "+nuevo", Some(42)),
            row(DiffLine::Context, " contexto", Some(43)),
            row(DiffLine::Del, "-viejo", Some(9)),
            row(DiffLine::Meta, "… recortado", None),
        ],
    };
    assert_eq!(
        diff_line_ref(&state(file.clone(), 1)).unwrap(),
        "src/a.rs:42"
    );
    assert_eq!(
        diff_line_ref(&state(file.clone(), 2)).unwrap(),
        "src/a.rs:43"
    );
    assert_eq!(
        diff_line_ref(&state(file.clone(), 3)).unwrap(),
        "src/a.rs:9"
    );
    assert_eq!(
        diff_line_ref(&state(file.clone(), 0)).unwrap_err(),
        "esta línea no tiene número"
    );
    assert_eq!(
        diff_line_ref(&state(file, 4)).unwrap_err(),
        "esta línea no tiene número"
    );
}

#[test]
fn l_maps_to_copy_line_and_y_keeps_copying_the_path() {
    assert_eq!(
        map_key(crossterm::event::KeyCode::Char('L')),
        Some(DiffKey::CopyLine)
    );
    assert_eq!(
        map_key(crossterm::event::KeyCode::Char('y')),
        Some(DiffKey::Copy)
    );
    assert_eq!(line_ref("src/a.rs", None), "src/a.rs");
}

#[test]
fn the_annotation_list_selection_formats_its_real_line() {
    let file = DiffFile {
        path: "src/a.rs".to_owned(),
        status: Status::Modified,
        added: 2,
        removed: 0,
        lines: vec![
            row(DiffLine::Add, "+uno", Some(42)),
            row(DiffLine::Add, "+dos", None),
        ],
    };
    let mut notes = Annotations::default();
    for (index, line) in [(0usize, Some(42)), (1, None)] {
        notes
            .put(
                Slot {
                    dir: PathBuf::from("C:/repo"),
                    path: file.path.clone(),
                    kind: DiffLine::Add,
                    text: file.lines[index].text.clone(),
                    occurrence: 1,
                    index,
                    file_line: line,
                },
                "nota",
            )
            .unwrap();
    }
    let items = notes.of_dir(&PathBuf::from("C:/repo"));
    let with_line = items.iter().find(|a| a.file_line == Some(42)).unwrap();
    let without_line = items.iter().find(|a| a.file_line.is_none()).unwrap();
    assert_eq!(
        line_ref(&with_line.path, with_line.file_line),
        "src/a.rs:42"
    );
    assert_eq!(
        line_ref(&without_line.path, without_line.file_line),
        "src/a.rs"
    );
}

#[test]
fn paths_with_spaces_and_backslashes_survive_the_reference() {
    assert_eq!(
        line_ref(r"C:\Mi carpeta\archivo.rs", Some(7)),
        r"C:\Mi carpeta\archivo.rs:7"
    );
    assert_eq!(
        line_ref(r"C:\Mi carpeta\archivo.rs", None),
        r"C:\Mi carpeta\archivo.rs"
    );
}
