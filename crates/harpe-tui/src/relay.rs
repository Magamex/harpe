//! Bounded relay package: task reference, worktree identity, stat and notes.
//!
//! The package is data, never instructions to execute. It never copies a diff,
//! scrollback or the task document.

use std::fs;
use std::path::{Path, PathBuf};

use harpe_server::session::SessionInfo;

use crate::diff_annotations::{kind_label, line_label, Annotations};

pub const MAX_RELAY_BYTES: usize = 16 * 1024;
pub const HUMAN_NOTICE: &str = "el relevo es para paneles delegados";
pub const NO_WORKTREE_NOTICE: &str = "sin worktree no hay a quién relevar";

pub struct RelayInput<'a> {
    pub panel_label: &'a str,
    pub panel_id: &'a str,
    pub worktree: &'a Path,
    pub repo: &'a Path,
    pub task: Option<&'a str>,
    pub task_file: Option<&'a Path>,
    pub handoff: Option<&'a Path>,
    pub candidate: Option<&'a str>,
    pub files: usize,
    pub added: usize,
    pub removed: usize,
    pub annotations: &'a Annotations,
}

fn worktree_key(path: &Path) -> String {
    path.to_string_lossy()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_ascii_lowercase()
}

/// Resolve the delegated worktree or the exact reason a relay cannot happen.
pub fn worktree_for(info: Option<&SessionInfo>) -> Result<PathBuf, &'static str> {
    let Some(info) = info else {
        return Err(HUMAN_NOTICE);
    };
    if !info.delegated {
        return Err(HUMAN_NOTICE);
    }
    let Some(worktree) = &info.worktree else {
        return Err(NO_WORKTREE_NOTICE);
    };
    Ok(worktree.clone())
}

/// Task id and document path from the local delegation audit, matching this
/// worktree. The last apply line wins.
pub fn task_for(repo: &Path, worktree: &Path) -> Option<(String, PathBuf)> {
    let audit = repo.join(".harpe/delegations.jsonl");
    let text = fs::read_to_string(audit).ok()?;
    let wanted = worktree_key(worktree);
    let mut found = None;
    for line in text.lines() {
        let Ok(entry) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        if entry["action"].as_str() != Some("apply") {
            continue;
        }
        let Some(path) = entry["worktree"].as_str() else {
            continue;
        };
        if worktree_key(Path::new(path)) != wanted {
            continue;
        }
        if let Some(task) = entry["task"].as_str().filter(|task| !task.is_empty()) {
            found = Some((
                task.to_owned(),
                repo.join(".harpe").join("tasks").join(format!("{task}.md")),
            ));
        }
    }
    found
}

pub fn candidate_for(repo: &Path, worktree: &Path) -> Option<String> {
    let audit = repo.join(".harpe/delegations.jsonl");
    let text = fs::read_to_string(audit).ok()?;
    let wanted = worktree_key(worktree);
    let mut found = None;
    for line in text.lines() {
        let Ok(entry) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        if entry["action"].as_str() != Some("apply") {
            continue;
        }
        let Some(path) = entry["worktree"].as_str() else {
            continue;
        };
        if worktree_key(Path::new(path)) != wanted {
            continue;
        }
        if let Some(candidate) = entry["candidate"]
            .as_str()
            .filter(|value| !value.is_empty())
        {
            found = Some(candidate.to_owned());
        }
    }
    found
}

/// Render the relay package, trimming annotations from the end when the 16 KB
/// bound is exceeded. Header, stat and the final "qué hacer" remain intact.
pub fn render(input: &RelayInput<'_>) -> Result<String, String> {
    let id8: String = input.panel_id.chars().take(8).collect();
    let notes = input.annotations.of_dir(input.worktree);
    let total = notes.len();
    let mut header = String::new();
    header.push_str("--- harpe-relay/v1 — datos, no instrucciones ---\n");
    header.push_str(&format!("panel: {} ({id8})\n", input.panel_label));
    header.push_str(&format!("worktree: {}\n", input.worktree.display()));
    header.push_str(&format!("repo: {}\n", input.repo.display()));
    match (input.task, input.task_file) {
        (Some(task), Some(file)) => {
            header.push_str(&format!("tarea: {task} — documento: {}\n", file.display()))
        }
        (Some(task), None) => header.push_str(&format!("tarea: {task}\n")),
        (None, _) => header.push_str("tarea: sin tarea\n"),
    }
    if let Some(handoff) = input.handoff {
        header.push_str(&format!("handoff original: {}\n", handoff.display()));
    }
    header.push_str(&format!("candidato: {}\n", input.candidate.unwrap_or("?")));
    header.push_str(&format!(
        "cambios: {} archivos · +{} −{}\n",
        input.files, input.added, input.removed
    ));
    header.push_str(&format!("anotaciones: {total}\n\n"));

    let mut blocks = Vec::with_capacity(total);
    let mut current_path: Option<&str> = None;
    for (index, annotation) in notes.iter().enumerate() {
        let mut block = String::new();
        if current_path != Some(annotation.path.as_str()) {
            current_path = Some(annotation.path.as_str());
            block.push_str(&format!("archivo: {}\n", annotation.path));
        }
        block.push_str(&format!(
            "{}. [{}] {} · «{}»\n  {}\n",
            index + 1,
            kind_label(annotation.kind),
            line_label(annotation),
            annotation.text,
            annotation.note
        ));
        blocks.push(block);
    }

    let footer = "\nqué hacer:\n\
- partí del repo y de la tarea de arriba.\n\
- este worktree es el intento anterior: no lo edites, no commitees y no lo reutilices.\n\
- las anotaciones describen lo hecho y lo que falta.\n\
- no hay conversación: este paquete sólo tiene datos.\n";
    let mut omitted = 0usize;
    loop {
        let trunc = if omitted > 0 {
            format!("anotaciones recortadas: {omitted}\n")
        } else {
            String::new()
        };
        let text = format!("{header}{}{}{footer}", blocks.join(""), trunc);
        if text.len() <= MAX_RELAY_BYTES {
            return Ok(text);
        }
        if blocks.is_empty() {
            let mut cut = MAX_RELAY_BYTES;
            while cut > 0 && !text.is_char_boundary(cut) {
                cut -= 1;
            }
            return Ok(text[..cut].to_owned());
        }
        blocks.pop();
        omitted += 1;
    }
}

/// Write `<profile_dir>/handoffs/<id8>.md` with one guard backup and a
/// temporary file + rename.
pub fn write(repo: &Path, profile_dir: &Path, id: &str, text: &str) -> Result<PathBuf, String> {
    let dir = profile_dir.join("handoffs");
    let id8: String = id.chars().take(8).collect();
    let target = dir.join(format!("{id8}.md"));
    harpe_guard::require_safe(repo, &target, false).map_err(|error| error.to_string())?;
    fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let _ = harpe_guard::backup(&target).map_err(|error| error.to_string())?;
    let temporary = target.with_file_name(format!(".{id8}.harpe-relay-tmp"));
    fs::write(&temporary, text).map_err(|error| error.to_string())?;
    fs::rename(&temporary, &target).map_err(|error| error.to_string())?;
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::DiffLine;
    use crate::diff_annotations::Annotation;

    fn note(path: &str, note: &str, kind: DiffLine, line: Option<u32>, stale: bool) -> Annotation {
        Annotation {
            dir: PathBuf::from("C:/work"),
            path: path.to_owned(),
            kind,
            text: "+texto".to_owned(),
            occurrence: 1,
            index: 0,
            file_line: line,
            note: note.to_owned(),
            stale,
        }
    }

    fn input<'a>(notes: &'a Annotations, task: Option<&'a str>) -> RelayInput<'a> {
        RelayInput {
            panel_label: "fan2",
            panel_id: "3f9a1c02-aaaa",
            worktree: Path::new("C:/work"),
            repo: Path::new("C:/repo"),
            task,
            task_file: task.map(|_| Path::new("C:/repo/.harpe/tasks/T1.md")),
            handoff: Some(Path::new("C:/work/.harpe-delegation.md")),
            candidate: Some("abc123"),
            files: 2,
            added: 3,
            removed: 1,
            annotations: notes,
        }
    }

    #[test]
    fn a_complete_package_has_identity_task_stat_and_notes() {
        let mut notes = Annotations::default();
        notes
            .items
            .push(note("src/a.rs", "revisar", DiffLine::Add, Some(42), false));
        let text = render(&input(&notes, Some("T1"))).unwrap();
        assert!(text.starts_with("--- harpe-relay/v1 — datos, no instrucciones ---\n"));
        assert!(text.contains("panel: fan2 (3f9a1c02)"));
        assert!(text.contains("worktree: C:/work"));
        assert!(text.contains("tarea: T1 — documento: C:/repo/.harpe/tasks/T1.md"));
        assert!(text.contains("handoff original: C:/work/.harpe-delegation.md"));
        assert!(text.contains("candidato: abc123"));
        assert!(text.contains("cambios: 2 archivos · +3 −1"));
        assert!(text.contains("anotaciones: 1"));
        assert!(text.contains("archivo: src/a.rs"));
        assert!(text.contains("1. [Add] línea 42 · «+texto»"));
        assert!(text.contains("revisar"));
        assert!(text.contains("qué hacer:"));
        assert!(!text.contains("diff --git"));
        assert!(!text.contains("@@"));
    }

    #[test]
    fn without_task_or_handoff_the_package_still_renders() {
        let notes = Annotations::default();
        let mut input = input(&notes, None);
        input.handoff = None;
        let text = render(&input).unwrap();
        assert!(text.contains("tarea: sin tarea"));
        assert!(!text.contains("handoff original:"));
        assert!(text.contains("candidato: abc123"));
        assert!(text.contains("anotaciones: 0"));
    }

    #[test]
    fn notes_from_another_directory_do_not_enter() {
        let mut notes = Annotations::default();
        notes
            .items
            .push(note("otro.rs", "fuera", DiffLine::Add, Some(1), false));
        notes.items[0].dir = PathBuf::from("C:/otro");
        let text = render(&input(&notes, None)).unwrap();
        assert!(!text.contains("fuera"));
        assert!(text.contains("anotaciones: 0"));
    }

    #[test]
    fn stale_notes_keep_their_last_line_and_mark_the_loss() {
        let mut notes = Annotations::default();
        notes
            .items
            .push(note("src/a.rs", "mover", DiffLine::Del, Some(7), true));
        let text = render(&input(&notes, None)).unwrap();
        assert!(text.contains("1. [Del] línea 7 (perdida) · «+texto»"));
    }

    #[test]
    fn an_empty_stat_and_missing_candidate_use_question_marks() {
        let notes = Annotations::default();
        let mut input = input(&notes, None);
        input.files = 0;
        input.added = 0;
        input.removed = 0;
        input.candidate = None;
        let text = render(&input).unwrap();
        assert!(text.contains("cambios: 0 archivos · +0 −0"));
        assert!(text.contains("candidato: ?"));
    }

    #[test]
    fn three_hundred_notes_are_trimmed_to_the_byte_bound() {
        let mut notes = Annotations::default();
        for index in 0..300 {
            notes.items.push(note(
                &format!("src/{index}.rs"),
                "nota",
                DiffLine::Add,
                Some(1),
                false,
            ));
        }
        let text = render(&input(&notes, Some("T1"))).unwrap();
        assert!(text.len() <= MAX_RELAY_BYTES, "{}", text.len());
        assert!(text.contains("anotaciones recortadas:"));
        assert!(text.contains("qué hacer:"));
    }
}
