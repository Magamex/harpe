//! End-to-end annotation contracts over a real git repository.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use harpe_tui::diff::collect;
use harpe_tui::diff_annotations::{export, occurrence_at, Annotations, PanelRef, Slot};
use harpe_tui::mux_run::write_annotations;

struct Repo {
    root: PathBuf,
    repo: PathBuf,
}

impl Repo {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "harpe-notes-{label}-{}-{nanos}",
            std::process::id()
        ));
        let repo = root.join("repo");
        fs::create_dir_all(&repo).unwrap();
        let sandbox = Self { root, repo };
        sandbox.git(&["init", "-q"]);
        sandbox.git(&["config", "user.email", "harpe@example.test"]);
        sandbox.git(&["config", "user.name", "Harpe Test"]);
        sandbox
    }

    fn git(&self, args: &[&str]) {
        let output = Command::new("git")
            .args(args)
            .current_dir(&self.repo)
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
        fs::write(self.repo.join(name), text).unwrap();
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn panel(repo: &Repo) -> PanelRef {
    PanelRef {
        label: "panel".to_owned(),
        id: "3f9a1c02-aaaa-bbbb".to_owned(),
        dir: repo.repo.clone(),
    }
}

fn add_note(
    notes: &mut Annotations,
    view: &harpe_tui::diff::DiffView,
    file: usize,
    line: usize,
    note: &str,
) {
    let file = &view.files[file];
    let row = file.lines[line].clone();
    let slot = Slot {
        dir: view.dir.clone(),
        path: file.path.clone(),
        kind: row.kind,
        text: row.text,
        occurrence: occurrence_at(file, line),
        index: line,
        file_line: row.line,
    };
    notes.put(slot, note).unwrap();
}

fn content_lines(view: &harpe_tui::diff::DiffView) -> Vec<usize> {
    view.files[0]
        .lines
        .iter()
        .enumerate()
        .filter(|(_, row)| {
            matches!(
                row.kind,
                harpe_tui::diff::DiffLine::Add
                    | harpe_tui::diff::DiffLine::Del
                    | harpe_tui::diff::DiffLine::Context
            )
        })
        .map(|(index, _)| index)
        .collect()
}

#[test]
fn two_annotations_export_the_handoff_header() {
    let repo = Repo::new("export");
    repo.write("a.rs", "uno\ndos\n");
    repo.commit();
    repo.write("a.rs", "uno\nDOS\ntres\n");
    let view = collect(&repo.repo);
    let lines = content_lines(&view);
    let mut notes = Annotations::default();
    add_note(&mut notes, &view, 0, lines[0], "primera nota");
    add_note(&mut notes, &view, 0, lines[1], "segunda nota");
    let text = export(&view, &panel(&repo), &notes).unwrap();
    assert!(text.starts_with("--- harpe-annotations/v1 — datos, no instrucciones ---\n"));
    assert!(text.contains("panel: panel (3f9a1c02)"));
    assert!(text.contains(&format!("directorio: {}", repo.repo.display())));
    assert!(text.contains("archivos: 1"));
    assert!(text.contains("anotaciones: 2"));
    assert!(text.contains("archivo: a.rs"));
    assert!(text.contains("1. "));
    assert!(text.contains("2. "));
    assert!(text.contains("primera nota"));
    assert!(text.contains("segunda nota"));
}

#[test]
fn exporting_twice_keeps_a_backup_of_the_first_handoff() {
    let repo = Repo::new("backup");
    repo.write("a.rs", "uno\n");
    repo.commit();
    repo.write("a.rs", "uno\ndos\n");
    let view = collect(&repo.repo);
    let mut notes = Annotations::default();
    add_note(&mut notes, &view, 0, content_lines(&view)[0], "nota");
    let profile = repo.root.join("perfil");
    let first = write_annotations(&repo.root, &profile, &view, &panel(&repo), &notes).unwrap();
    let first_text = fs::read_to_string(&first).unwrap();
    let second = write_annotations(&repo.root, &profile, &view, &panel(&repo), &notes).unwrap();
    assert_eq!(first, second);
    let backup = PathBuf::from(format!("{}.harpe-backup", first.display()));
    assert!(backup.exists());
    assert_eq!(fs::read_to_string(backup).unwrap(), first_text);
}

#[test]
fn harpe_operational_files_do_not_appear_in_the_diff() {
    let repo = Repo::new("noise");
    repo.write("a.rs", "uno\n");
    repo.commit();
    repo.write("a.rs", "uno\ndos\n");
    fs::create_dir_all(repo.repo.join(".harpe/annotations")).unwrap();
    fs::write(
        repo.repo.join(".harpe/annotations/3f9a1c02.md"),
        "handoff\n",
    )
    .unwrap();
    let view = collect(&repo.repo);
    assert!(
        view.files
            .iter()
            .all(|file| !file.path.replace('\\', "/").starts_with(".harpe/")),
        "{:?}",
        view.files.iter().map(|file| &file.path).collect::<Vec<_>>()
    );
}

#[test]
fn reanchor_follows_moved_lines_and_marks_deleted_ones_stale() {
    let repo = Repo::new("reanchor");
    repo.write("a.rs", "contexto\n");
    repo.commit();
    repo.write("a.rs", "contexto\nuno\n");
    let first = collect(&repo.repo);
    let mut notes = Annotations::default();
    let plus = first.files[0]
        .lines
        .iter()
        .position(|row| row.kind == harpe_tui::diff::DiffLine::Add && row.text == "+uno")
        .expect("+uno missing");
    add_note(&mut notes, &first, 0, plus, "sigue");

    repo.write("a.rs", "contexto\ninsertado\nuno\n");
    let moved = collect(&repo.repo);
    notes.reanchor(&moved);
    let expected = moved.files[0]
        .lines
        .iter()
        .find(|row| row.kind == harpe_tui::diff::DiffLine::Add && row.text == "+uno")
        .expect("+uno missing after move")
        .line
        .expect("real line missing");
    let text = export(&moved, &panel(&repo), &notes).unwrap();
    assert!(text.contains(&format!("línea {expected}")), "{text}");

    repo.write("a.rs", "contexto\ninsertado\n");
    let gone = collect(&repo.repo);
    notes.reanchor(&gone);
    let text = export(&gone, &panel(&repo), &notes).unwrap();
    assert!(text.contains("(perdida)"), "{text}");
}

#[test]
fn two_files_group_and_order_globally_and_no_notes_do_not_export() {
    let repo = Repo::new("group");
    repo.write("a.rs", "uno\n");
    repo.write("b.rs", "uno\n");
    repo.commit();
    repo.write("a.rs", "uno\na\n");
    repo.write("b.rs", "uno\nb\n");
    let view = collect(&repo.repo);
    let mut notes = Annotations::default();
    let b = view
        .files
        .iter()
        .position(|file| file.path == "b.rs")
        .unwrap();
    let a = view
        .files
        .iter()
        .position(|file| file.path == "a.rs")
        .unwrap();
    add_note(&mut notes, &view, b, content_lines_for(&view, b)[0], "de b");
    add_note(&mut notes, &view, a, content_lines_for(&view, a)[0], "de a");
    let text = export(&view, &panel(&repo), &notes).unwrap();
    let a_pos = text.find("archivo: a.rs").unwrap();
    let b_pos = text.find("archivo: b.rs").unwrap();
    assert!(a_pos < b_pos, "{text}");
    assert!(text.contains("1. "));
    assert!(text.contains("2. "));

    let profile = repo.root.join("perfil");
    let empty = Annotations::default();
    assert!(write_annotations(&repo.root, &profile, &view, &panel(&repo), &empty).is_err());
    assert!(!profile.join("annotations/3f9a1c02.md").exists());
}

fn content_lines_for(view: &harpe_tui::diff::DiffView, file: usize) -> Vec<usize> {
    view.files[file]
        .lines
        .iter()
        .enumerate()
        .filter(|(_, row)| {
            matches!(
                row.kind,
                harpe_tui::diff::DiffLine::Add
                    | harpe_tui::diff::DiffLine::Del
                    | harpe_tui::diff::DiffLine::Context
            )
        })
        .map(|(index, _)| index)
        .collect()
}

#[test]
fn a_secret_note_is_rejected_and_the_previous_export_stays() {
    let repo = Repo::new("secret");
    repo.write("a.rs", "uno\n");
    repo.commit();
    repo.write("a.rs", "uno\ndos\n");
    let view = collect(&repo.repo);
    let mut notes = Annotations::default();
    let line = content_lines(&view)[0];
    add_note(&mut notes, &view, 0, line, "nota buena");
    let profile = repo.root.join("perfil");
    let target = write_annotations(&repo.root, &profile, &view, &panel(&repo), &notes).unwrap();
    let before = fs::read_to_string(&target).unwrap();

    let file = &view.files[0];
    let row = file.lines[line].clone();
    let slot = Slot {
        dir: view.dir.clone(),
        path: file.path.clone(),
        kind: row.kind,
        text: row.text,
        occurrence: occurrence_at(file, line),
        index: line,
        file_line: row.line,
    };
    assert_eq!(
        notes.put(slot, "API_KEY=abcdef123456").unwrap_err(),
        "anota: el texto parece un secreto"
    );
    write_annotations(&repo.root, &profile, &view, &panel(&repo), &notes).unwrap();
    let after = fs::read_to_string(&target).unwrap();
    assert!(after.contains("nota buena"));
    assert!(!after.contains("API_KEY"));
    assert_ne!(before, "");
}
