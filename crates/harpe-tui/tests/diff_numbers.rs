//! Real diff-line contracts: collected files, untracked previews, gutter
//! alignment and fan equality that ignores the line number.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use harpe_tui::diff::{collect, DiffFile, DiffLine, DiffRow, DiffView, Status};
use harpe_tui::diff_annotations::{Annotations, Slot};
use harpe_tui::diff_overlay::{self, DiffState, DiffUi};
use harpe_tui::fan::{compare, Cell, FanEntry};
use ratatui::backend::TestBackend;
use ratatui::layout::Rect;
use ratatui::Terminal;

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
            "harpe-diffnum-{label}-{}-{nanos}",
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

fn file(path: &str, lines: Vec<DiffRow>) -> DiffFile {
    DiffFile {
        path: path.to_owned(),
        status: Status::Modified,
        added: lines.iter().filter(|row| row.kind == DiffLine::Add).count(),
        removed: lines.iter().filter(|row| row.kind == DiffLine::Del).count(),
        lines,
    }
}

fn view(file: DiffFile) -> DiffView {
    DiffView {
        dir: PathBuf::from("C:/repo"),
        files: vec![file],
        notes: Vec::new(),
        truncated: false,
    }
}

fn flat(terminal: &Terminal<TestBackend>) -> String {
    let buffer = terminal.backend().buffer();
    let mut out = String::new();
    for y in 0..buffer.area.height {
        for x in 0..buffer.area.width {
            out.push_str(buffer[(x, y)].symbol());
        }
        out.push('\n');
    }
    out
}

#[test]
fn a_modification_on_line_forty_two_reports_line_42() {
    let repo = Repo::new("forty-two");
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
    let added = file
        .lines
        .iter()
        .find(|row| row.kind == DiffLine::Add && row.text.contains("42 cambiada"))
        .expect("changed line missing");
    assert_eq!(added.line, Some(42));
}

#[test]
fn deleting_ten_lines_and_adding_after_keeps_both_sides() {
    let repo = Repo::new("delete-ten");
    let original: String = (1..=15).map(|line| format!("vieja {line}\n")).collect();
    repo.write("a.txt", &original);
    repo.commit();
    repo.write(
        "a.txt",
        "vieja 1\nvieja 2\nvieja 3\nvieja 4\nvieja 5\nnueva 6\nnueva 7\n",
    );
    let view = collect(&repo.root);
    let file = view.files.iter().find(|file| file.path == "a.txt").unwrap();
    let deleted: Vec<u32> = file
        .lines
        .iter()
        .filter(|row| row.kind == DiffLine::Del)
        .filter_map(|row| row.line)
        .collect();
    let added: Vec<u32> = file
        .lines
        .iter()
        .filter(|row| row.kind == DiffLine::Add)
        .filter_map(|row| row.line)
        .collect();
    assert_eq!(deleted, (6..=15).collect::<Vec<_>>());
    assert_eq!(added, vec![6, 7]);
}

#[test]
fn an_untracked_preview_numbers_from_one() {
    let repo = Repo::new("untracked");
    repo.write("seed.txt", "semilla\n");
    repo.commit();
    repo.write("nuevo.txt", "uno\ndos\ntres\n");
    let view = collect(&repo.root);
    let file = view
        .files
        .iter()
        .find(|file| file.path == "nuevo.txt")
        .unwrap();
    assert_eq!(file.status, Status::Added);
    let numbers: Vec<Option<u32>> = file.lines.iter().map(|row| row.line).collect();
    assert_eq!(numbers, vec![Some(1), Some(2), Some(3)]);
}

#[test]
fn the_gutter_aligns_three_to_six_digit_numbers_within_sixty_four_columns() {
    let annotations = Annotations::default();
    let ui = DiffUi {
        annotations: &annotations,
        editor: None,
        list: false,
        cursor: 0,
        filter: "",
        editing_filter: false,
    };
    for (max_line, expected) in [(42u32, " 42 "), (1000u32, "1000 "), (100_000u32, "100000 ")] {
        let state = DiffState {
            view: view(file(
                "src/a.rs",
                vec![
                    row(DiffLine::Hunk, "@@ -1 +1 @@", None),
                    row(DiffLine::Add, "+cuarenta y dos", Some(max_line)),
                    row(DiffLine::Context, " contexto", Some(7)),
                    row(
                        DiffLine::Add,
                        "+una linea muy larga que debe recortarse con puntos suspensivos",
                        Some(max_line + 1),
                    ),
                ],
            )),
            file: 0,
            line: 0,
        };
        let mut terminal = Terminal::new(TestBackend::new(64, 20)).unwrap();
        terminal
            .draw(|frame| {
                diff_overlay::render(
                    frame,
                    Rect::new(0, 0, 64, 20),
                    " diff: C:/repo ",
                    &state,
                    None,
                    &ui,
                )
            })
            .unwrap();
        let text = flat(&terminal);
        assert!(text.contains(expected), "missing {expected:?} in {text}");
        assert!(text.lines().all(|line| line.chars().count() <= 64));
        assert!(text.contains('…'), "long text was not clipped: {text}");
    }
}

#[test]
fn the_annotation_list_uses_the_real_file_line() {
    let annotations = {
        let mut notes = Annotations::default();
        notes
            .put(
                Slot {
                    dir: PathBuf::from("C:/repo"),
                    path: "src/a.rs".to_owned(),
                    kind: DiffLine::Add,
                    text: "+cuarenta y dos".to_owned(),
                    occurrence: 1,
                    index: 0,
                    file_line: Some(42),
                },
                "nota real",
            )
            .unwrap();
        notes
    };
    let state = DiffState {
        view: view(file(
            "src/a.rs",
            vec![row(DiffLine::Add, "+cuarenta y dos", Some(42))],
        )),
        file: 0,
        line: 0,
    };
    let ui = DiffUi {
        annotations: &annotations,
        editor: None,
        list: true,
        cursor: 0,
        filter: "",
        editing_filter: false,
    };
    let mut terminal = Terminal::new(TestBackend::new(64, 20)).unwrap();
    terminal
        .draw(|frame| {
            diff_overlay::render(
                frame,
                Rect::new(0, 0, 64, 20),
                " diff: C:/repo ",
                &state,
                None,
                &ui,
            )
        })
        .unwrap();
    let text = flat(&terminal);
    assert!(text.contains("línea 42"), "{text}");
    assert!(!text.contains("línea 1"), "{text}");
}

#[test]
fn the_fan_hash_ignores_the_line_number() {
    let left = FanEntry {
        label: "fan1".to_owned(),
        id: "a".to_owned(),
        dir: Some(PathBuf::from("C:/repo")),
        view: Some(view(file(
            "src/a.rs",
            vec![row(DiffLine::Add, "+mismo", Some(3))],
        ))),
        problem: None,
    };
    let right = FanEntry {
        label: "fan2".to_owned(),
        id: "b".to_owned(),
        dir: Some(PathBuf::from("C:/repo")),
        view: Some(view(file(
            "src/a.rs",
            vec![row(DiffLine::Add, "+mismo", Some(900))],
        ))),
        problem: None,
    };
    let rows = compare(&[left, right]);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].cells, [Cell::Equal, Cell::Equal]);
}
