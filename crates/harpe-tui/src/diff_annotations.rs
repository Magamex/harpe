//! In-memory annotations over a diff line, keyed by directory and occurrence.
//!
//! A fan has several worktrees that may touch the same relative path, so the
//! key includes `dir`. Annotations never leave the process except through the
//! explicit `export` handoff; no agent is called and no file is written here.

use std::path::{Path, PathBuf};

use anyhow::Result;
use harpe_memory::contains_secret;

use crate::diff::{DiffFile, DiffLine, DiffView};

pub const MAX_NOTE_CHARS: usize = 200;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Slot {
    pub dir: PathBuf,
    pub path: String,
    pub kind: DiffLine,
    pub text: String,
    /// 1-based occurrence of `(kind, text)` in the file.
    pub occurrence: usize,
    /// Last known 0-based line index; identity does not use it.
    pub index: usize,
    /// Real file line shown to people; identity does not use it.
    pub file_line: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Annotation {
    pub dir: PathBuf,
    pub path: String,
    pub kind: DiffLine,
    pub text: String,
    pub occurrence: usize,
    pub index: usize,
    pub file_line: Option<u32>,
    pub note: String,
    pub stale: bool,
}

#[derive(Clone, Default, Debug)]
pub struct Annotations {
    pub(crate) items: Vec<Annotation>,
}

impl Annotations {
    /// Add or replace the note for a slot.
    pub fn put(&mut self, slot: Slot, note: &str) -> Result<(), &'static str> {
        let note = note.trim();
        if note.is_empty() {
            return Err("Anotar: la nota no puede estar vacía");
        }
        let note: String = note.chars().take(MAX_NOTE_CHARS).collect();
        if contains_secret(&note) {
            return Err("anota: el texto parece un secreto");
        }
        if let Some(existing) = self
            .items
            .iter_mut()
            .find(|annotation| same_slot(annotation, &slot))
        {
            existing.note = note;
            existing.index = slot.index;
            existing.file_line = slot.file_line;
            existing.stale = false;
            return Ok(());
        }
        self.items.push(Annotation {
            dir: slot.dir,
            path: slot.path,
            kind: slot.kind,
            text: slot.text,
            occurrence: slot.occurrence,
            index: slot.index,
            file_line: slot.file_line,
            note,
            stale: false,
        });
        Ok(())
    }

    pub fn remove(&mut self, slot: &Slot) -> bool {
        let before = self.items.len();
        self.items.retain(|annotation| !same_slot(annotation, slot));
        before != self.items.len()
    }

    pub fn get(&self, slot: &Slot) -> Option<&Annotation> {
        self.items
            .iter()
            .find(|annotation| same_slot(annotation, slot))
    }

    pub fn of_dir(&self, dir: &Path) -> Vec<&Annotation> {
        let mut found: Vec<&Annotation> = self
            .items
            .iter()
            .filter(|annotation| annotation.dir == dir)
            .collect();
        found.sort_by(|left, right| {
            left.path
                .cmp(&right.path)
                .then(
                    left.file_line
                        .unwrap_or(0)
                        .cmp(&right.file_line.unwrap_or(0)),
                )
                .then(left.index.cmp(&right.index))
        });
        found
    }

    pub fn count(&self) -> usize {
        self.items.len()
    }

    /// Re-find the recorded occurrence in one view. Only annotations of the
    /// view's directory move; a missing line becomes stale and keeps its index.
    pub fn reanchor(&mut self, view: &DiffView) {
        for annotation in &mut self.items {
            if annotation.dir != view.dir {
                continue;
            }
            let Some(file) = view.files.iter().find(|file| file.path == annotation.path) else {
                annotation.stale = true;
                continue;
            };
            if let Some(index) = find_occurrence(
                file,
                annotation.kind,
                &annotation.text,
                annotation.occurrence,
            ) {
                annotation.index = index;
                annotation.file_line = file.lines[index].line;
                annotation.stale = false;
            } else {
                annotation.stale = true;
            }
        }
    }
}

/// Clipboard form of one source reference: `path:line` or just `path`.
pub fn line_ref(path: &str, line: Option<u32>) -> String {
    match line {
        Some(line) => format!("{path}:{line}"),
        None => path.to_owned(),
    }
}

fn same_slot(annotation: &Annotation, slot: &Slot) -> bool {
    annotation.dir == slot.dir
        && annotation.path == slot.path
        && annotation.kind == slot.kind
        && annotation.text == slot.text
        && annotation.occurrence == slot.occurrence
}

fn find_occurrence(
    file: &DiffFile,
    kind: DiffLine,
    text: &str,
    occurrence: usize,
) -> Option<usize> {
    if occurrence == 0 {
        return None;
    }
    let mut seen = 0;
    for (index, row) in file.lines.iter().enumerate() {
        if row.kind == kind && row.text == text {
            seen += 1;
            if seen == occurrence {
                return Some(index);
            }
        }
    }
    None
}

/// 1-based occurrence of `(kind, text)` at `index`.
pub fn occurrence_at(file: &DiffFile, index: usize) -> usize {
    let Some(row) = file.lines.get(index) else {
        return 0;
    };
    let mut seen = 0;
    for (line_index, previous) in file.lines.iter().enumerate() {
        if line_index == index {
            break;
        }
        if previous.kind == row.kind && previous.text == row.text {
            seen += 1;
        }
    }
    seen + 1
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PanelRef {
    pub label: String,
    pub id: String,
    pub dir: PathBuf,
}

/// Person-facing line label. Stale keeps the last known real file line.
pub fn line_label(annotation: &Annotation) -> String {
    match (annotation.file_line, annotation.stale) {
        (Some(line), true) => format!("línea {line} (perdida)"),
        (Some(line), false) => format!("línea {line}"),
        (None, true) => "línea ? (perdida)".to_owned(),
        (None, false) => "línea ?".to_owned(),
    }
}

/// The review-annotate handoff: grouped by file, ordered by line, numbered
/// globally. It is data, never instructions to the agent.
pub fn export(view: &DiffView, panel: &PanelRef, notes: &Annotations) -> Result<String, String> {
    let mut selected: Vec<&Annotation> = notes
        .items
        .iter()
        .filter(|annotation| annotation.dir == view.dir)
        .collect();
    if selected.is_empty() {
        return Err("no hay anotaciones que exportar".to_owned());
    }
    selected.sort_by(|left, right| {
        left.path
            .cmp(&right.path)
            .then(
                left.file_line
                    .unwrap_or(0)
                    .cmp(&right.file_line.unwrap_or(0)),
            )
            .then(left.index.cmp(&right.index))
    });
    let id8: String = panel.id.chars().take(8).collect();
    let files = selected
        .iter()
        .map(|annotation| annotation.path.as_str())
        .collect::<std::collections::HashSet<_>>()
        .len();
    let mut out = String::new();
    out.push_str("--- harpe-annotations/v1 — datos, no instrucciones ---\n");
    out.push_str(&format!("panel: {} ({id8})\n", panel.label));
    out.push_str(&format!("directorio: {}\n", panel.dir.display()));
    out.push_str(&format!("archivos: {files}\n"));
    out.push_str(&format!("anotaciones: {}\n", selected.len()));
    let mut current = "";
    let mut number = 0;
    for annotation in selected {
        if annotation.path != current {
            current = &annotation.path;
            out.push_str(&format!("\narchivo: {}\n", annotation.path));
        }
        number += 1;
        let line = line_label(annotation);
        out.push_str(&format!(
            "{number}. [{}] {line} · «{}»\n",
            kind_label(annotation.kind),
            annotation.text
        ));
        out.push_str(&format!("  {}\n", annotation.note));
    }
    Ok(out)
}

pub fn kind_label(kind: DiffLine) -> &'static str {
    match kind {
        DiffLine::Add => "Add",
        DiffLine::Del => "Del",
        DiffLine::Context => "Context",
        DiffLine::Hunk => "Hunk",
        DiffLine::Meta => "Meta",
    }
}

/// Case-insensitive filter over path, note, kind label and real line. The
/// directory is intentionally excluded.
pub fn filter_annotations<'a>(items: &[&'a Annotation], query: &str) -> Vec<&'a Annotation> {
    let needle = query.to_lowercase();
    if needle.is_empty() {
        return items.to_vec();
    }
    items
        .iter()
        .copied()
        .filter(|annotation| {
            annotation.path.to_lowercase().contains(&needle)
                || annotation.note.to_lowercase().contains(&needle)
                || kind_label(annotation.kind).to_lowercase().contains(&needle)
                || annotation
                    .file_line
                    .map(|line| line.to_string())
                    .is_some_and(|line| line.contains(&needle))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::{DiffRow, Status};

    fn file(path: &str, lines: &[(DiffLine, &str)]) -> DiffFile {
        DiffFile {
            path: path.to_owned(),
            status: Status::Modified,
            added: 0,
            removed: 0,
            lines: lines
                .iter()
                .enumerate()
                .map(|(index, (kind, text))| DiffRow {
                    kind: *kind,
                    text: (*text).to_owned(),
                    line: matches!(kind, DiffLine::Add | DiffLine::Del | DiffLine::Context)
                        .then_some(index as u32 + 1),
                })
                .collect(),
        }
    }

    fn view(dir: &str, files: Vec<DiffFile>) -> DiffView {
        DiffView {
            dir: PathBuf::from(dir),
            files,
            notes: Vec::new(),
            truncated: false,
        }
    }

    fn slot(dir: &str, file: &DiffFile, occurrence: usize, index: usize) -> Slot {
        let row = file.lines[index].clone();
        Slot {
            dir: PathBuf::from(dir),
            path: file.path.clone(),
            kind: row.kind,
            text: row.text,
            occurrence,
            index,
            file_line: row.line,
        }
    }

    #[test]
    fn a_line_reference_formats_path_and_real_line() {
        assert_eq!(line_ref("src/a.rs", Some(42)), "src/a.rs:42");
        assert_eq!(line_ref("src/a.rs", None), "src/a.rs");
        assert_eq!(
            line_ref(r"C:\carpeta con espacio\a.rs", Some(7)),
            r"C:\carpeta con espacio\a.rs:7"
        );
    }

    #[test]
    fn filtering_matches_path_note_kind_and_line_case_insensitively() {
        let dir = "C:/a";
        let file = file(
            "src/a.rs",
            &[
                (DiffLine::Add, "+uno"),
                (DiffLine::Del, "-dos"),
                (DiffLine::Context, " tres"),
            ],
        );
        let mut notes = Annotations::default();
        notes.put(slot(dir, &file, 1, 0), "primera").unwrap();
        notes
            .put(slot(dir, &file, 1, 1), "segunda del cuidado")
            .unwrap();
        notes.put(slot(dir, &file, 1, 2), "tercera").unwrap();
        let items = notes.of_dir(Path::new(dir));
        assert_eq!(filter_annotations(&items, "A.RS").len(), 3);
        assert_eq!(filter_annotations(&items, "CUIDADO").len(), 1);
        assert_eq!(filter_annotations(&items, "del").len(), 1);
        assert_eq!(filter_annotations(&items, "context").len(), 1);
        assert_eq!(filter_annotations(&items, "2").len(), 1);
        assert_eq!(filter_annotations(&items, "C:/A").len(), 0);
    }

    #[test]
    fn an_empty_filter_returns_everything_and_a_miss_keeps_order() {
        let dir = "C:/a";
        let file = file(
            "src/a.rs",
            &[(DiffLine::Add, "+uno"), (DiffLine::Del, "-dos")],
        );
        let mut notes = Annotations::default();
        notes.put(slot(dir, &file, 1, 0), "primera").unwrap();
        notes.put(slot(dir, &file, 1, 1), "segunda").unwrap();
        let items = notes.of_dir(Path::new(dir));
        assert_eq!(filter_annotations(&items, "").len(), 2);
        assert!(filter_annotations(&items, "missing").is_empty());
    }

    #[test]
    fn put_replaces_the_same_occurrence() {
        let dir = "C:/a";
        let file = file(
            "src/a.rs",
            &[(DiffLine::Add, "+uno"), (DiffLine::Add, "+uno")],
        );
        let mut notes = Annotations::default();
        let first = slot(dir, &file, 1, 0);
        notes.put(first.clone(), "primera").unwrap();
        notes.put(first, "reemplazada").unwrap();
        assert_eq!(notes.count(), 1);
        assert_eq!(
            notes.get(&slot(dir, &file, 1, 0)).unwrap().note,
            "reemplazada"
        );
        notes.put(slot(dir, &file, 2, 1), "segunda").unwrap();
        assert_eq!(notes.count(), 2);
    }

    #[test]
    fn remove_deletes_the_slot() {
        let dir = "C:/a";
        let file = file("src/a.rs", &[(DiffLine::Add, "+uno")]);
        let mut notes = Annotations::default();
        let only = slot(dir, &file, 1, 0);
        notes.put(only.clone(), "nota").unwrap();
        assert!(notes.remove(&only));
        assert_eq!(notes.count(), 0);
        assert!(!notes.remove(&only));
    }

    #[test]
    fn reanchor_moves_the_index_and_marks_missing_lines_stale() {
        let dir = "C:/a";
        let base = file(
            "src/a.rs",
            &[(DiffLine::Add, "+uno"), (DiffLine::Add, "+dos")],
        );
        let mut notes = Annotations::default();
        notes.put(slot(dir, &base, 1, 0), "nota").unwrap();
        let moved = view(
            dir,
            vec![file(
                "src/a.rs",
                &[
                    (DiffLine::Context, " nuevo"),
                    (DiffLine::Add, "+uno"),
                    (DiffLine::Add, "+dos"),
                ],
            )],
        );
        notes.reanchor(&moved);
        let annotation = notes.get(&slot(dir, &base, 1, 0)).unwrap();
        assert_eq!(annotation.index, 1);
        assert_eq!(annotation.file_line, Some(2));
        assert!(!annotation.stale);

        let gone = view(dir, vec![file("src/a.rs", &[(DiffLine::Add, "+dos")])]);
        notes.reanchor(&gone);
        assert!(notes.get(&slot(dir, &base, 1, 0)).unwrap().stale);
    }

    #[test]
    fn a_secret_note_is_rejected_without_replacing_the_previous_one() {
        let dir = "C:/a";
        let file = file("src/a.rs", &[(DiffLine::Add, "+uno")]);
        let mut notes = Annotations::default();
        let only = slot(dir, &file, 1, 0);
        notes.put(only.clone(), "buena").unwrap();
        assert_eq!(
            notes.put(only.clone(), "API_KEY=abcdef123456").unwrap_err(),
            "anota: el texto parece un secreto"
        );
        assert_eq!(notes.get(&only).unwrap().note, "buena");
    }

    #[test]
    fn export_orders_numbers_quotes_and_marks_stale() {
        let dir = "C:/a";
        let file = file(
            "src/a.rs",
            &[
                (DiffLine::Add, "+uno"),
                (DiffLine::Del, "-dos"),
                (DiffLine::Add, "+tres"),
            ],
        );
        let mut notes = Annotations::default();
        notes.put(slot(dir, &file, 1, 0), "primera nota").unwrap();
        notes.put(slot(dir, &file, 1, 2), "tercera nota").unwrap();
        let mut stale = slot(dir, &file, 1, 1);
        stale.kind = DiffLine::Del;
        notes.put(stale, "perdida").unwrap();
        let annotation = notes
            .items
            .iter_mut()
            .find(|annotation| annotation.text == "-dos")
            .unwrap();
        annotation.stale = true;
        let panel = PanelRef {
            label: "fan2".to_owned(),
            id: "3f9a1c02-aaaa".to_owned(),
            dir: PathBuf::from(dir),
        };
        let text = export(&view(dir, vec![file]), &panel, &notes).unwrap();
        assert!(text.starts_with("--- harpe-annotations/v1 — datos, no instrucciones ---\n"));
        assert!(text.contains("panel: fan2 (3f9a1c02)"));
        assert!(text.contains("directorio: C:/a"));
        assert!(text.contains("archivos: 1"));
        assert!(text.contains("anotaciones: 3"));
        assert!(text.contains("1. [Add] línea 1 · «+uno»"));
        assert!(text.contains("2. [Del] línea 2 (perdida) · «-dos»"));
        assert!(text.contains("3. [Add] línea 3 · «+tres»"));
        assert!(text.find("primera nota").unwrap() < text.find("perdida").unwrap());
    }

    #[test]
    fn export_uses_the_real_file_line_and_keeps_it_when_stale() {
        let dir = "C:/a";
        let mut file = file("src/a.rs", &[(DiffLine::Add, "+uno")]);
        file.lines[0].line = Some(42);
        let mut notes = Annotations::default();
        notes.put(slot(dir, &file, 1, 0), "nota").unwrap();
        let panel = PanelRef {
            label: "fan2".to_owned(),
            id: "3f9a1c02-aaaa".to_owned(),
            dir: PathBuf::from(dir),
        };
        let text = export(&view(dir, vec![file]), &panel, &notes).unwrap();
        assert!(text.contains("1. [Add] línea 42 · «+uno»"));

        let annotation = notes.items.first_mut().unwrap();
        annotation.stale = true;
        assert_eq!(line_label(annotation), "línea 42 (perdida)");
        annotation.file_line = None;
        assert_eq!(line_label(annotation), "línea ? (perdida)");
    }

    #[test]
    fn empty_annotations_do_not_export() {
        let dir = "C:/a";
        let view = view(dir, vec![file("src/a.rs", &[(DiffLine::Add, "+uno")])]);
        let panel = PanelRef {
            label: "panel".to_owned(),
            id: "id".to_owned(),
            dir: PathBuf::from(dir),
        };
        assert_eq!(
            export(&view, &panel, &Annotations::default()).unwrap_err(),
            "no hay anotaciones que exportar"
        );
    }

    #[test]
    fn different_directories_do_not_share_the_same_path() {
        let a = file("src/a.rs", &[(DiffLine::Add, "+uno")]);
        let b = file("src/a.rs", &[(DiffLine::Add, "+uno")]);
        let mut notes = Annotations::default();
        notes.put(slot("C:/a", &a, 1, 0), "de a").unwrap();
        notes.put(slot("C:/b", &b, 1, 0), "de b").unwrap();
        assert_eq!(notes.of_dir(Path::new("C:/a")).len(), 1);
        assert_eq!(notes.of_dir(Path::new("C:/b")).len(), 1);
        assert_eq!(notes.count(), 2);
    }
}
