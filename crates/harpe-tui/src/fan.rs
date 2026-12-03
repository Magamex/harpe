//! Pure comparison of the fan-out panels: same paths, same changes?
//!
//! Each entry owns one collected `DiffView`. The comparison never runs git and
//! never writes: it only groups files by path and hashes their changed lines.

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};

use harpe_server::session::SessionInfo;

use crate::agents::label as agent_label;
use crate::diff::{DiffFile, DiffLine, DiffView};
use crate::panel_trust::Tokens;
use crate::workspaces::Workspaces;

/// One panel of the fan, already collected (or failed with a reason).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FanEntry {
    pub label: String,
    pub id: String,
    pub dir: Option<PathBuf>,
    pub view: Option<DiffView>,
    pub problem: Option<String>,
}

/// One panel of the active fan tab, before any git work.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FanTarget {
    pub id: String,
    pub label: String,
    pub problem: Option<String>,
    pub supports_paste: bool,
}

/// Enumerate the active tab panels with the same labels the compare overlay
/// uses. This is pure: no git, no files, no session.list.
pub fn targets(
    tree: &Workspaces,
    infos: &std::collections::HashMap<String, SessionInfo>,
    tokens: &Tokens,
    paste: &HashMap<String, bool>,
) -> Vec<FanTarget> {
    let mut rows: Vec<FanTarget> = tree
        .tab()
        .state
        .panes
        .iter()
        .map(|meta| {
            let info = infos.get(&meta.id);
            let dir = match info {
                Some(info) if info.delegated => info.worktree.as_deref(),
                _ => None,
            };
            let label = entry_label(&meta.id, &meta.label, info, dir);
            let problem = match info {
                None => Some("sin panel".to_owned()),
                Some(info) if !info.alive => Some("sin panel".to_owned()),
                Some(info) if info.delegated && !tokens.contains_key(&meta.id) => {
                    Some("sin token".to_owned())
                }
                _ => None,
            };
            FanTarget {
                id: meta.id.clone(),
                label,
                problem,
                supports_paste: paste.get(&meta.id).copied().unwrap_or(false),
            }
        })
        .collect();
    // A dead fan panel loses its worktree and therefore its `-fanN` suffix.
    // In a fan tab, fall back to the panel's position so the message still
    // says `fan2` instead of repeating the short id.
    if tree.tab().name.starts_with("fan-") {
        let mut used: HashSet<String> = rows
            .iter()
            .filter(|row| row.problem.as_deref() != Some("sin panel"))
            .map(|row| row.label.clone())
            .collect();
        for (index, row) in rows.iter_mut().enumerate() {
            if row.problem.as_deref() == Some("sin panel") {
                let mut number = index + 1;
                let mut candidate = format!("fan{number}");
                while used.contains(&candidate) {
                    number += 1;
                    candidate = format!("fan{number}");
                }
                used.insert(candidate.clone());
                row.label = candidate;
            }
        }
    }
    rows
}

/// Same label rules as `Prefijo+C`: `fanN` from the worktree suffix, else
/// `<command or label> <id8>`.
pub fn entry_label(
    id: &str,
    pane_label: &str,
    info: Option<&SessionInfo>,
    dir: Option<&Path>,
) -> String {
    if let Some(name) = dir
        .and_then(|dir| dir.file_name())
        .and_then(|name| name.to_str())
    {
        if let Some((_, suffix)) = name.rsplit_once("-fan") {
            if !suffix.is_empty() && suffix.chars().all(|ch| ch.is_ascii_digit()) {
                return format!("fan{suffix}");
            }
        }
    }
    let base = info
        .map(|info| agent_label(&info.command, id))
        .unwrap_or_else(|| pane_label.to_owned());
    let short: String = id.chars().take(8).collect();
    format!("{base} {short}")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cell {
    Missing,
    Equal,
    Differs,
    Only,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FanRow {
    pub path: String,
    pub cells: Vec<Cell>,
}

/// One row per path seen in any panel, in first-seen order.
pub fn compare(entries: &[FanEntry]) -> Vec<FanRow> {
    let mut paths: Vec<String> = Vec::new();
    let mut seen = HashSet::new();
    for entry in entries {
        if let Some(view) = &entry.view {
            for file in &view.files {
                if seen.insert(file.path.clone()) {
                    paths.push(file.path.clone());
                }
            }
        }
    }
    paths
        .into_iter()
        .map(|path| {
            let mut hashes: Vec<Option<u64>> = Vec::with_capacity(entries.len());
            for entry in entries {
                hashes.push(
                    entry
                        .view
                        .as_ref()
                        .and_then(|view| view.files.iter().find(|file| file.path == path))
                        .map(change_hash),
                );
            }
            let present = hashes.iter().filter(|hash| hash.is_some()).count();
            let distinct: HashSet<u64> = hashes.iter().flatten().copied().collect();
            let cells = hashes
                .into_iter()
                .map(|hash| match hash {
                    None => Cell::Missing,
                    Some(_) if present == 1 => Cell::Only,
                    Some(_) if distinct.len() == 1 => Cell::Equal,
                    Some(_) => Cell::Differs,
                })
                .collect();
            FanRow { path, cells }
        })
        .collect()
}

/// Hash of the changed content only: status and Add/Del lines. Hunk, context
/// and metadata lines do not change the result.
pub fn change_hash(file: &DiffFile) -> u64 {
    let mut hasher = DefaultHasher::new();
    (file.status as u8).hash(&mut hasher);
    for row in &file.lines {
        match row.kind {
            DiffLine::Add => {
                1u8.hash(&mut hasher);
                row.text.hash(&mut hasher);
            }
            DiffLine::Del => {
                2u8.hash(&mut hasher);
                row.text.hash(&mut hasher);
            }
            DiffLine::Context | DiffLine::Hunk | DiffLine::Meta => {}
        }
    }
    hasher.finish()
}

/// `N rutas solo en un panel · M difieren · K iguales`, bounded to 120 chars.
pub fn summary(rows: &[FanRow]) -> String {
    let mut only = 0;
    let mut differs = 0;
    let mut equal = 0;
    for row in rows {
        if row.cells.contains(&Cell::Only) {
            only += 1;
        } else if row.cells.contains(&Cell::Differs) {
            differs += 1;
        } else if row.cells.contains(&Cell::Equal) {
            equal += 1;
        }
    }
    let only = if only == 1 {
        "1 ruta solo en un panel".to_owned()
    } else {
        format!("{only} rutas solo en un panel")
    };
    let differs = if differs == 1 {
        "1 difiere".to_owned()
    } else {
        format!("{differs} difieren")
    };
    let equal = if equal == 1 {
        "1 igual".to_owned()
    } else {
        format!("{equal} iguales")
    };
    let text = format!("{only} · {differs} · {equal}");
    if text.chars().count() <= 120 {
        return text;
    }
    let mut clipped: String = text.chars().take(119).collect();
    clipped.push('…');
    clipped
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::{DiffLine, DiffRow, Status};

    fn row(kind: DiffLine, text: &str) -> DiffRow {
        DiffRow {
            kind,
            text: text.to_owned(),
            line: None,
        }
    }

    fn file(path: &str, lines: &[(DiffLine, &str)]) -> DiffFile {
        DiffFile {
            path: path.to_owned(),
            status: Status::Modified,
            added: lines
                .iter()
                .filter(|(kind, _)| *kind == DiffLine::Add)
                .count(),
            removed: lines
                .iter()
                .filter(|(kind, _)| *kind == DiffLine::Del)
                .count(),
            lines: lines.iter().map(|(kind, text)| row(*kind, text)).collect(),
        }
    }

    fn entry(label: &str, files: Vec<DiffFile>) -> FanEntry {
        FanEntry {
            label: label.to_owned(),
            id: label.to_owned(),
            dir: Some(PathBuf::from("C:/repo")),
            view: Some(DiffView {
                dir: PathBuf::from("C:/repo"),
                files,
                notes: Vec::new(),
                truncated: false,
            }),
            problem: None,
        }
    }

    #[test]
    fn the_same_change_in_two_panels_is_equal() {
        let changed = file("src/a.rs", &[(DiffLine::Add, "+uno")]);
        let rows = compare(&[
            entry("fan1", vec![changed.clone()]),
            entry("fan2", vec![changed]),
        ]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].cells, [Cell::Equal, Cell::Equal]);
    }

    #[test]
    fn the_same_path_with_another_change_differs() {
        let rows = compare(&[
            entry("fan1", vec![file("src/a.rs", &[(DiffLine::Add, "+uno")])]),
            entry("fan2", vec![file("src/a.rs", &[(DiffLine::Add, "+dos")])]),
        ]);
        assert_eq!(rows[0].cells, [Cell::Differs, Cell::Differs]);
    }

    #[test]
    fn a_path_only_in_one_panel_is_only_and_missing() {
        let rows = compare(&[
            entry("fan1", vec![file("src/a.rs", &[(DiffLine::Add, "+uno")])]),
            entry("fan2", Vec::new()),
        ]);
        assert_eq!(rows[0].cells, [Cell::Only, Cell::Missing]);
    }

    #[test]
    fn change_hash_ignores_hunks_and_context_but_sees_adds() {
        let base = file(
            "src/a.rs",
            &[
                (DiffLine::Hunk, "@@ -1 +1 @@"),
                (DiffLine::Context, " igual"),
                (DiffLine::Add, "+uno"),
            ],
        );
        let mut context = base.clone();
        context
            .lines
            .insert(0, row(DiffLine::Meta, "index 111..222"));
        context.lines.push(row(DiffLine::Context, " otro"));
        assert_eq!(change_hash(&base), change_hash(&context));
        let mut different = base.clone();
        different.lines.push(row(DiffLine::Add, "+dos"));
        assert_ne!(change_hash(&base), change_hash(&different));
    }

    #[test]
    fn summary_counts_categories_and_stays_bounded() {
        let rows = vec![
            FanRow {
                path: "a".to_owned(),
                cells: vec![Cell::Only, Cell::Missing],
            },
            FanRow {
                path: "b".to_owned(),
                cells: vec![Cell::Differs, Cell::Differs],
            },
            FanRow {
                path: "c".to_owned(),
                cells: vec![Cell::Equal, Cell::Equal],
            },
        ];
        assert_eq!(
            summary(&rows),
            "1 ruta solo en un panel · 1 difiere · 1 igual"
        );
        assert!(summary(&rows).chars().count() <= 120);
    }
}
